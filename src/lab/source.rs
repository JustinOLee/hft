//! Offline lab input is immutable. Unlike following a live file, an incomplete
//! line or gzip member here is a failed recording, even after a valid prefix.
use super::feeds::{COINBASE_CONN, KRAKEN_CONN, POLY_REST_CONN, POLY_WS_CONN};
use crate::{event::Event, Error};
use flate2::read::MultiGzDecoder;
use serde::Serialize;
use serde_json::Value;
use std::io::{BufRead, BufReader};

#[derive(Default, Serialize)]
pub struct Coverage {
    pub file: String,
    pub schema: Option<u64>,
    pub session_header: bool,
    pub events: u64,
    pub first_ns: Option<u64>,
    pub last_ns: Option<u64>,
    pub feed_errors: u64,
}

pub struct Source {
    reader: Box<dyn BufRead>,
    pub coverage: Coverage,
    pub path: String,
}

impl Source {
    pub fn open(path: &str) -> Result<Self, Error> {
        let file = std::fs::File::open(path)?;
        let reader: Box<dyn BufRead> = if path.ends_with(".gz") {
            Box::new(BufReader::new(MultiGzDecoder::new(file)))
        } else {
            Box::new(BufReader::new(file))
        };
        let name = std::path::Path::new(path).file_name().ok_or("missing file name")?;
        let coverage = Coverage { file: name.to_string_lossy().into_owned(), ..Coverage::default() };
        Ok(Self { reader, coverage, path: path.into() })
    }

    pub fn next(&mut self) -> Result<Option<Event>, Error> {
        self.read().map_err(|e| format!("{} line {}: {e}", self.path, self.coverage.events + 1).into())
    }

    fn read(&mut self) -> Result<Option<Event>, Error> {
        let c = &mut self.coverage;
        let mut line = String::new();
        if self.reader.read_line(&mut line)? == 0 {
            if c.events == 0 { return Err("empty source".into()); }
            if c.schema.is_some() { return Err("missing feed_end".into()); }
            return Ok(None);
        }
        if !line.ends_with('\n') {
            return Err("incomplete final line".into());
        }
        let v: Value = serde_json::from_str(&line)?;
        let ev = Event::from_value(&v)?;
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
            if c.schema.is_none() || c.events == 0 || ev.conn != 0 || !self.reader.fill_buf()?.is_empty() {
                return Err("invalid feed_end or trailing bytes".into());
            }
            return Ok(None); // metadata must never trigger a decision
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
}
