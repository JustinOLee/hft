//! Immutable offline input. Recovery can discard a broken tail, never skip
//! a bad record and resume, and never create a replacement terminal marker.
use super::feeds::{COINBASE_CONN, KRAKEN_CONN, POLY_REST_CONN, POLY_WS_CONN};
use crate::{event::Event, Error};
use flate2::read::MultiGzDecoder;
use serde::Serialize;
use serde_json::Value;
use std::fs::File;
use std::io::{self, BufRead, BufReader, ErrorKind, Read};

enum Input {
    Plain(File),
    Gzip(Box<MultiGzDecoder<File>>),
}

impl Read for Input {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(file) => file.read(buf),
            Self::Gzip(gzip) => gzip.read(buf),
        }
    }
}

#[derive(Default, Serialize)]
pub struct Coverage {
    pub file: String,
    pub schema: Option<u64>,
    pub session_header: bool,
    pub events: u64,
    pub replayed_events: u64,
    pub first_ns: Option<u64>,
    pub last_ns: Option<u64>,
    pub feed_errors: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub incomplete_reason: Option<&'static str>,
}

pub struct Source {
    reader: BufReader<Input>,
    allow_incomplete: bool,
    pub coverage: Coverage,
    pub path: String,
}

impl Source {
    pub fn open(path: &str) -> Result<Self, Error> {
        let file = File::open(path)?;
        let reader = BufReader::new(if path.ends_with(".gz") {
            Input::Gzip(Box::new(MultiGzDecoder::new(file)))
        } else {
            Input::Plain(file)
        });
        let name = std::path::Path::new(path).file_name().ok_or("missing file name")?;
        let coverage = Coverage { file: name.to_string_lossy().into_owned(), ..Coverage::default() };
        Ok(Self { reader, coverage, path: path.into(), allow_incomplete: false })
    }

    pub(super) fn allow_incomplete(&mut self) {
        self.allow_incomplete = true;
    }

    pub fn next(&mut self) -> Result<Option<Event>, Error> {
        self.read().map_err(|e| format!("{} line {}: {e}", self.path, self.coverage.events + 1).into())
    }

    fn incomplete(&mut self, reason: &'static str) -> Result<Option<Event>, Error> {
        if !self.allow_incomplete || self.coverage.events == 0 || self.coverage.session_header {
            return Err(reason.into());
        }
        self.coverage.incomplete_reason = Some(reason);
        Ok(None)
    }

    fn truncated_gzip(&self, err: &io::Error) -> bool {
        // Never swallow a checksum/deflate error or garbage after a complete
        // member (an incomplete *next header* also reports UnexpectedEof).
        err.kind() == ErrorKind::UnexpectedEof
            && matches!(self.reader.get_ref(), Input::Gzip(gz) if gz.header().is_some())
    }

    fn read(&mut self) -> Result<Option<Event>, Error> {
        // Keep bytes until framing is known. EOF can split a UTF-8 character.
        let mut line = Vec::new();
        let tail = match self.reader.read_until(b'\n', &mut line) {
            Ok(0) if self.coverage.events == 0 => return Err("empty source".into()),
            Ok(0) if self.coverage.schema.is_some() => return self.incomplete("missing feed_end"),
            Ok(0) => return Ok(None),
            Ok(_) if line.ends_with(b"\n") => None,
            Ok(_) => Some("incomplete final line"),
            Err(e) if self.truncated_gzip(&e) => Some("truncated gzip"),
            Err(e) => return Err(e.into()),
        };
        let v: Value = match serde_json::from_slice(&line) {
            Ok(v) => v,
            Err(e) if e.is_eof() && tail.is_some() => {
                if let Err(err) = std::str::from_utf8(&line) {
                    if err.error_len().is_some() { return Err(err.into()); }
                }
                return self.incomplete(tail.unwrap());
            }
            Err(e) => return Err(e.into()),
        };
        let ev = Event::from_value(&v)?;
        let c = &mut self.coverage;
        if c.last_ns.is_some_and(|ts| ev.ts < ts) {
            return Err("event time regressed".into());
        }
        if c.events == 0 && v.get("lab_version").is_some() {
            c.schema = Some(1);
        }
        if c.schema.is_some() {
            if v["lab_version"] != 1 || v["lab_seq"] != c.events + 1 {
                return Err("invalid lab version or sequence gap".into());
            }
        } else if v.get("lab_version").is_some() || v.get("lab_seq").is_some() {
            return Err("mixed or incomplete lab schema".into());
        }
        if v["kind"] == "feed_end" {
            if c.schema.is_none() || c.events == 0 || ev.conn != 0 {
                return Err("invalid feed_end".into());
            }
            if let Some(reason) = tail { return self.incomplete(reason); }
            // Reading past the marker also checks the gzip trailer.
            // `map` drops the borrow of the buffer before we need `self` again.
            return match self.reader.fill_buf().map(<[u8]>::is_empty) {
                Ok(true) => Ok(None), // metadata must never trigger a decision
                Ok(false) => Err("trailing bytes after feed_end".into()),
                Err(e) if self.truncated_gzip(&e) => self.incomplete("truncated gzip"),
                Err(e) => Err(e.into()),
            };
        }
        let stream = c.file.trim_end_matches(".gz").trim_end_matches(".log");
        let valid_conn = match stream {
            "coinbase" => ev.conn == COINBASE_CONN,
            "kraken" => ev.conn == KRAKEN_CONN,
            "polymarket" => matches!(ev.conn, POLY_REST_CONN | POLY_WS_CONN),
            _ => true,
        };
        if !valid_conn && !(ev.conn == 0 && v["kind"] == "feed_error") {
            return Err("event on wrong feed".into());
        }
        if v["kind"] == "start" {
            if c.events != 0 || c.schema.is_some() { return Err("unexpected session start".into()); }
            c.session_header = true;
        } else if c.session_header {
            return Err("extra records in session header".into());
        }
        if let Some(reason) = tail {
            // A complete JSON value with no newline is still unframed.
            super::sim::parse_message(&ev)?;
            return self.incomplete(reason);
        }
        c.events += 1;
        c.first_ns.get_or_insert(ev.ts);
        c.last_ns = Some(ev.ts);
        c.feed_errors += u64::from(v["kind"] == "feed_error");
        Ok(Some(ev))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eventlog::EventLog;
    use serde_json::json;

    fn consume(path: &str) -> Result<u64, Error> {
        let mut source = Source::open(path)?;
        while source.next()?.is_some() {}
        Ok(source.coverage.events)
    }

    #[test]
    fn check_sequence_time_and_terminal_marker() {
        let file = std::env::temp_dir().join(format!("hft-sequence-{}.log", std::process::id()));
        let path = file.to_str().unwrap();
        let line = |seq: u64, ts: u64, kind: &str| {
            format!("{}\n", json!({"ts":ts, "conn":0, "kind":kind, "data":null,
                                   "lab_version":1, "lab_seq":seq}))
        };
        let a = line(1, 1, "timer");
        let end = line(2, 2, "feed_end");
        std::fs::write(path, a.clone() + &end).unwrap();
        assert_eq!(consume(path).unwrap(), 1);
        for bad in [
            a.clone(), a.clone() + &line(3, 2, "feed_end"),
            a.clone() + &line(2, 0, "feed_end"), a.clone() + &end + &end,
            a.clone() + &line(1, 2, "feed_end"), a + end.trim_end(),
        ] {
            std::fs::write(path, bad).unwrap();
            assert!(consume(path).is_err());
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn missing_gzip_trailer_is_never_clean_eof() {
        let file = std::env::temp_dir().join(format!("hft-trailer-{}.log.gz", std::process::id()));
        let path = file.to_str().unwrap();
        let mut log = EventLog::create_lab(path).unwrap();
        log.write(10, "timer", Value::Null).unwrap();
        log.finish_lab().unwrap();
        assert_eq!(consume(path).unwrap(), 1);
        let bytes = std::fs::read(path).unwrap();
        std::fs::write(path, &bytes[..bytes.len()-4]).unwrap();
        assert!(consume(path).is_err());
        std::fs::remove_file(path).unwrap();
    }

    /// Cut a recording at every byte offset, as an interrupted write could.
    /// Recovery must fail only when no complete record survives.
    #[test]
    fn every_truncation_offset_yields_only_complete_records() {
        for gzip in [false, true] {
            for sequenced in [false, true] {
                let name = format!("hft-offsets-{gzip}-{sequenced}-{}.log", std::process::id());
                let file = std::env::temp_dir().join(if gzip { name + ".gz" } else { name });
                let path = file.to_str().unwrap();
                let mut log = if sequenced { EventLog::create_lab(path) } else { EventLog::create(path) }.unwrap();
                // Escapes and multi-byte characters give the cut somewhere awkward to land.
                for data in [json!("plain"), json!("quote \" and é€"), json!({"a":[true, null, -1.5e-7]})] {
                    log.write(0, "timer", data).unwrap();
                }
                if sequenced {
                    log.finish_lab().unwrap();
                } else {
                    drop(log); // a legacy gzip file still gets its trailer on drop
                }
                let bytes = std::fs::read(path).unwrap();
                let mut most = 0;
                for len in 0..=bytes.len() {
                    std::fs::write(path, &bytes[..len]).unwrap();
                    let mut source = Source::open(path).unwrap();
                    source.allow_incomplete();
                    let result = loop {
                        match source.next() {
                            Ok(Some(_)) => {}
                            other => break other.map(|_| ()),
                        }
                    };
                    let c = &source.coverage;
                    assert_eq!(result.is_ok(), c.events > 0, "{path} at {len}: {result:?}");
                    assert!(c.events >= most, "{path} at {len}");
                    most = c.events;
                    if !gzip {
                        // The third record is followed by feed_end when sequenced.
                        let lines = bytes[..len].iter().filter(|&&b| b == b'\n').count() as u64;
                        assert_eq!(c.events, lines.min(3), "{path} at {len}");
                    }
                    let clean = len == bytes.len()
                        || (!gzip && !sequenced && len > 0 && bytes[len - 1] == b'\n');
                    if c.events > 0 {
                        assert_eq!(c.incomplete_reason.is_none(), clean, "{path} at {len}");
                    }
                    assert_eq!(consume(path).is_ok(), clean, "strict {path} at {len}");
                }
                assert_eq!(most, 3);
                std::fs::remove_file(path).unwrap();
            }
        }
    }
}
