//! Append-only event log: one JSON object per line.
//!
//! Every line looks like:
//!   {"ts":1763661180123456789,"conn":1,"kind":"ws_in","data":"..."}
//!
//! - `ts`   local wall-clock time in nanoseconds since the Unix epoch
//! - `conn` which connection the event belongs to (0 = not connection-specific)
//! - `kind` what happened (tcp_open, http_request, ws_out, ws_in, ...)
//! - `data` the payload, stored exactly as sent or received
//!
//! This file is the source of truth. Later, the state machine will be driven
//! purely by reading these lines, so replaying a file reproduces a session.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::time::{SystemTime, UNIX_EPOCH};

use flate2::write::GzEncoder;
use flate2::Compression;
use serde_json::{json, Value};

pub struct EventLog {
    sink: Sink,
    lab_seq: Option<u64>,
    lab_failed: bool,
}

enum Sink {
    /// Plain text: every line is visible to readers immediately (live mode).
    Plain(File),
    /// gzip-compressed, about 10x smaller. Lines sit in the compressor's
    /// memory until the next flush, so nobody can follow this file live.
    /// Used by the lab's recorder, where disk space matters more.
    Gz { enc: GzEncoder<File>, last_flush: u64 },
}

/// Periodically make compressed data readable while recording. A crash
/// can still leave the final sequence marker or gzip trailer missing.
const GZ_FLUSH_NS: u64 = 1_000_000_000;

impl EventLog {
    /// Create a NEW log file. Fails if the file already exists: one file per
    /// session, so we never mix two sessions together by accident.
    pub fn create(path: &str) -> io::Result<EventLog> {
        let file = OpenOptions::new().create_new(true).append(true).open(path)?;
        let sink = if path.ends_with(".gz") {
            Sink::Gz { enc: GzEncoder::new(file, Compression::fast()), last_flush: now_nanos() }
        } else {
            Sink::Plain(file)
        };
        Ok(EventLog { sink, lab_seq: None, lab_failed: false })
    }

    /// Only lab feed files opt into sequencing. Core and BRTI logs stay unchanged.
    pub fn create_lab(path: &str) -> io::Result<Self> {
        let mut log = Self::create(path)?;
        log.lab_seq = Some(0);
        Ok(log)
    }

    /// A network failure is retryable. A partial log write can leave a
    /// sequence gap or a broken compressor, even if the next write succeeds.
    pub fn lab_failed(&self) -> bool {
        self.lab_failed
    }

    pub fn finish_lab(mut self) -> io::Result<()> {
        if self.lab_seq == Some(0) {
            return Err(io::Error::other("empty feed, no events recorded"));
        }
        self.write(0, "feed_end", Value::Null)?;
        if let Sink::Gz { enc, .. } = self.sink {
            enc.finish()?;
        }
        Ok(())
    }

    /// Write one event. For plain files, `File` is unbuffered, so each call
    /// is a single `write` syscall: the line is in the OS's hands by the time
    /// this returns, and another thread tailing the file can see it at once.
    pub fn write(&mut self, conn: u64, kind: &str, data: Value) -> io::Result<()> {
        if self.lab_failed {
            return Err(io::Error::other("previous lab log write failed"));
        }
        let result = self.write_event(conn, kind, data);
        self.lab_failed = self.lab_seq.is_some() && result.is_err();
        result
    }

    fn write_event(&mut self, conn: u64, kind: &str, data: Value) -> io::Result<()> {
        let ts = now_nanos();
        let mut event = json!({
            "ts": ts,
            "conn": conn,
            "kind": kind,
            "data": data,
        });
        if let Some(seq) = &mut self.lab_seq {
            *seq += 1;
            event["lab_version"] = json!(1);
            event["lab_seq"] = json!(*seq);
        }
        let mut line = event.to_string();
        line.push('\n');
        match &mut self.sink {
            Sink::Plain(f) => f.write_all(line.as_bytes()),
            Sink::Gz { enc, last_flush } => {
                enc.write_all(line.as_bytes())?;
                if ts.saturating_sub(*last_flush) >= GZ_FLUSH_NS {
                    enc.flush()?; // a "sync flush": everything so far becomes readable
                    *last_flush = ts;
                }
                Ok(())
            }
        }
    }
}

/// Nanoseconds since 1970-01-01. This is the ONLY place the program reads the
/// clock. Everything downstream must use the `ts` stored in the event instead,
/// or replays won't be deterministic (plan step 3).
pub fn now_nanos() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock is before 1970")
        .as_nanos() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_lab_log_is_not_marked_complete() {
        let path = std::env::temp_dir().join(format!("hft-empty-{}.log.gz", std::process::id()));
        let log = EventLog::create_lab(path.to_str().unwrap()).unwrap();
        assert!(log.finish_lab().is_err());
        let mut text = String::new();
        io::Read::read_to_string(&mut flate2::read::GzDecoder::new(File::open(&path).unwrap()), &mut text).unwrap();
        assert!(text.is_empty());
        std::fs::remove_file(path).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_failed_lab_write_is_latched() {
        // Every write to /dev/full fails with "no space left on device".
        let file = OpenOptions::new().write(true).open("/dev/full").unwrap();
        let mut log = EventLog { sink: Sink::Plain(file), lab_seq: Some(0), lab_failed: false };
        assert!(log.write(10, "timer", Value::Null).is_err());
        assert!(log.lab_failed());
        assert!(log.finish_lab().is_err());
    }
}
