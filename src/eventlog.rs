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
        self.finish()
    }

    /// Close the file. For gzip this writes the trailer (checksum and length).
    /// Dropping the encoder would also try, but would hide a failure.
    /// Adds no line: the caller writes its own end record first.
    pub fn finish(self) -> io::Result<()> {
        if let Sink::Gz { enc, .. } = self.sink {
            enc.finish()?;
        }
        Ok(())
    }

    /// Test only: make every later write to this gzip file fail, as a full
    /// disk would, leaving what is already in the real file cut off.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn fill_disk(&mut self) {
        let Sink::Gz { enc, .. } = &mut self.sink else { panic!("not a gzip log") };
        *enc.get_mut() = OpenOptions::new().write(true).open("/dev/full").unwrap();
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

    /// E-01e AC4: time per logged line, plain against gzip. Not a pass/fail test.
    /// cargo test --release --locked --offline log_write_cost -- --ignored --nocapture
    #[test]
    #[ignore = "benchmark"]
    fn log_write_cost() {
        // Deterministic book traffic shaped like Kalshi's: mostly small deltas
        // with changing numbers, and a full snapshot every 1000th line.
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut random = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let messages: Vec<String> = (1..=500_000u64)
            .map(|seq| {
                let market = r#""market_ticker":"KXBTC15M-26DEC231415-15","market_id":"9b0f6b4e-3c1a-4d2e-9f57-1a2b3c4d5e6f""#;
                if seq % 1000 == 1 {
                    let mut side = || {
                        (1..100).map(|c| format!(r#"["0.{c:02}00","{}.00"]"#, 1 + random(5000))).collect::<Vec<_>>().join(",")
                    };
                    let (yes, no) = (side(), side());
                    format!(r#"{{"type":"orderbook_snapshot","sid":1,"seq":{seq},"msg":{{{market},"yes_dollars_fp":[{yes}],"no_dollars_fp":[{no}]}}}}"#)
                } else {
                    let (price, delta) = (1 + random(99), random(4000) as i64 - 2000);
                    let side = ["yes", "no"][random(2) as usize];
                    format!(r#"{{"type":"orderbook_delta","sid":1,"seq":{seq},"msg":{{{market},"price_dollars":"0.{price:02}00","delta_fp":"{delta}.00","side":"{side}","ts_ms":{}}}}}"#, 1798052400000 + seq * 3 + random(3))
                }
            })
            .collect();
        for run in 1..=5 {
            for name in ["plain.log", "gzip.log.gz"] {
                let path = std::env::temp_dir().join(format!("hft-bench-{}-{name}", std::process::id()));
                let mut log = EventLog::create(path.to_str().unwrap()).unwrap();
                // Warm-up lines go into the same file but are not timed.
                for m in &messages[..10_000] {
                    log.write(1, "ws_in", json!(m)).unwrap();
                }
                let mut ns = Vec::with_capacity(messages.len());
                let start = std::time::Instant::now();
                for m in &messages {
                    let t = std::time::Instant::now();
                    log.write(1, "ws_in", json!(m.as_str())).unwrap();
                    ns.push(t.elapsed().as_nanos() as u64);
                }
                let total = start.elapsed().as_secs_f64();
                log.finish().unwrap();
                let bytes = std::fs::metadata(&path).unwrap().len();
                std::fs::remove_file(path).unwrap();
                ns.sort_unstable();
                let at = |percent: usize| ns[(percent * ns.len()).div_ceil(100) - 1] as f64 / 1e3;
                println!(
                    "run {run} {name}: median {:.2} us, p99 {:.2} us, max {:.0} us, burst {total:.2} s, {bytes} bytes",
                    at(50), at(99), at(100)
                );
            }
        }
    }
}
