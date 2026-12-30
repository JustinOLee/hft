//! Read a session folder (several log files) back as ONE stream of events,
//! in time order.
//!
//! Each feed wrote its own file, and each file is already in time order.
//! So at every step we look at the next event of every file and take the
//! earliest. (This is the "merge" step of merge sort.) If two events have
//! the same timestamp, the file whose name sorts first wins, so the order
//! is the same every time: the merge is deterministic.

use crate::event::Event;
use crate::queue::EventReader;
use super::sim::{is_boundary, parse_message, Sim};
use super::source::Source;
use crate::Error;

pub struct MergedReader {
    pub(super) sources: Vec<Source>,
    /// The next unread event of each source (None = that file is finished).
    heads: Vec<Option<Event>>,
    owners: [Option<usize>; 3],
    pub(super) cutoff_ns: Option<u64>,
}

impl MergedReader {
    /// Open every `*.log` and `*.log.gz` file in `dir`.
    pub fn open_dir(dir: &str, allow_incomplete: bool) -> Result<MergedReader, Error> {
        let mut paths: Vec<String> = std::fs::read_dir(dir)?
            .collect::<std::io::Result<Vec<_>>>()?.into_iter()
            .map(|e| e.path().to_string_lossy().into_owned())
            .filter(|p| p.ends_with(".log") || p.ends_with(".log.gz"))
            .collect();
        paths.sort();
        if paths.is_empty() {
            return Err(format!("no .log files in {dir}").into());
        }
        MergedReader::open(&paths, allow_incomplete)
    }

    fn open(paths: &[String], allow_incomplete: bool) -> Result<MergedReader, Error> {
        let mut sources = Vec::new();
        let mut heads = Vec::new();
        for p in paths {
            let mut r = Source::open(p)?;
            if allow_incomplete { r.allow_incomplete(); }
            heads.push(r.next()?);
            sources.push(r);
        }
        let mut names = std::collections::BTreeSet::new();
        let mut expected = std::collections::BTreeSet::new();
        for (source, head) in sources.iter().zip(&heads) {
            let name = source.coverage.file.trim_end_matches(".gz");
            if !names.insert(name) {
                return Err(format!("duplicate stream {name}").into());
            }
            if let Some(Event { kind: crate::event::Kind::Start(d), .. }) = head {
                if d.get("feed_schema").is_some() && d["feed_schema"] != 1 {
                    return Err("unsupported session schema".into());
                }
                if let Some(feeds) = d["feeds"].as_array() {
                    for feed in feeds {
                        let feed = feed.as_str().ok_or("invalid session feed")?;
                        if !expected.insert(feed) {
                            return Err(format!("duplicate session feed {feed}").into());
                        }
                        let path = format!("{feed}.log");
                        let data = sources.iter().find(|s| s.coverage.file.trim_end_matches(".gz") == path)
                            .ok_or_else(|| format!("missing declared feed {feed}"))?;
                        if d["feed_schema"] == 1 && data.coverage.schema != Some(1) {
                            return Err(format!("unsequenced data for {feed}").into());
                        }
                    }
                }
            } else if source.coverage.schema.is_none() {
                eprintln!("{}: legacy input, sequence and completion unverified", source.coverage.file);
            }
        }
        if sources.iter().all(|s| s.coverage.session_header) {
            return Err("no market data streams".into());
        }
        Ok(MergedReader { sources, heads, owners: [None; 3], cutoff_ns: None })
    }

    /// Run the whole session through every simulator. Each message is parsed
    /// ONCE, and parsing is most of the work, so a sweep of 20 configs costs
    /// little more than one. The sims share nothing, so each gets exactly the
    /// result it would get alone.
    ///
    /// A lost connection beats an order arriving at the same instant, even if
    /// other events of that instant were recorded first. So we collect all the
    /// events of one timestamp and tell the sims which connections it loses,
    /// then apply the events in recorded order. Moving the boundary itself
    /// could let an older snapshot restore the book it lost.
    pub(super) fn replay(&mut self, sims: &mut [Sim]) -> Result<(), Error> {
        while let Some(first) = self.next_event()? {
            let ts = first.ts;
            let mut tied = vec![first];
            // Records after a cut-off must not affect the result.
            while self.cutoff_ns.is_none() && self.earliest().is_some_and(|(t, _)| t == ts) {
                tied.extend(self.take_earliest()?);
            }
            // A boundary that comes first needs no help.
            for ev in tied.iter().skip(1).filter(|ev| is_boundary(ev)) {
                for sim in sims.iter_mut() {
                    sim.boundary_ahead(ts, ev.conn);
                }
            }
            for ev in &tied {
                let msg = parse_message(ev)?;
                for sim in sims.iter_mut() {
                    sim.update_parsed(ev, msg.as_ref())?;
                }
            }
        }
        Ok(())
    }

    /// Time and source of the next event.
    fn earliest(&self) -> Option<(u64, usize)> {
        // (ts, index): comparing tuples compares ts first, then index.
        self.heads.iter().enumerate().filter_map(|(i, h)| h.as_ref().map(|e| (e.ts, i))).min()
    }

    fn take_earliest(&mut self) -> Result<Option<Event>, Error> {
        let Some((_, i)) = self.earliest() else { return Ok(None) };
        let ev = self.heads[i].take().expect("selected nonempty head");
        // Identify streams by connection too, so a renamed copy cannot
        // double-count trades. The recorder puts both Poly connections together.
        use super::feeds::{COINBASE_CONN, KRAKEN_CONN, POLY_REST_CONN, POLY_WS_CONN};
        let stream = match ev.conn {
            COINBASE_CONN => Some(0),
            KRAKEN_CONN => Some(1),
            POLY_REST_CONN | POLY_WS_CONN => Some(2),
            _ => None,
        };
        if let Some(slot) = stream {
            if *self.owners[slot].get_or_insert(i) != i {
                return Err(format!("duplicate stream for connection {}", ev.conn).into());
            }
        }
        if self.cutoff_ns.is_none() {
            self.sources[i].coverage.replayed_events += 1;
        }
        self.heads[i] = self.sources[i].next()?;
        if let Some(reason) = self.sources[i].coverage.incomplete_reason {
            let cutoff = self.cutoff_ns.get_or_insert(ev.ts);
            eprintln!("INCOMPLETE: {} ({reason}, last event {} ns), replay cutoff {cutoff} ns",
                      self.sources[i].coverage.file, ev.ts);
        }
        Ok(Some(ev))
    }
}

impl EventReader for MergedReader {
    fn next_event(&mut self) -> Result<Option<Event>, Error> {
        // The read-ahead detects a cut while returning that feed's last
        // good event. Stop there, including in deterministic timestamp ties.
        // Still check every remaining record without advancing simulated time.
        if self.cutoff_ns.is_some() {
            while let Some(ev) = self.take_earliest()? {
                super::sim::parse_message(&ev)?;
            }
            return Ok(None);
        }
        self.take_earliest()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renamed_stream_and_missing_declared_feed_fail() {
        let dir = std::env::temp_dir().join(format!("hft-source-test-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let line = r#"{"ts":1,"conn":10,"kind":"timer","data":null}"#;
        for name in ["a.log", "b.log"] {
            std::fs::write(dir.join(name), format!("{line}\n")).unwrap();
        }
        let mut reader = MergedReader::open_dir(dir.to_str().unwrap(), false).unwrap();
        reader.next_event().unwrap();
        assert!(reader.next_event().unwrap_err().to_string().contains("duplicate"));
        let header = r#"{"ts":1,"conn":0,"kind":"start","data":{"feeds":["kraken"]}}"#;
        std::fs::write(dir.join("session.log"), format!("{header}\n")).unwrap();
        assert!(MergedReader::open_dir(dir.to_str().unwrap(), false).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn merges_by_time_with_stable_ties() {
        let dir = std::env::temp_dir().join(format!("hft-merge-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let line = |ts: u64, conn: u64| format!("{{\"ts\":{ts},\"conn\":{conn},\"kind\":\"timer\",\"data\":null}}\n");
        std::fs::write(dir.join("a.log"), line(1, 1) + &line(5, 1) + &line(7, 1)).unwrap();
        std::fs::write(dir.join("b.log"), line(2, 2) + &line(5, 2)).unwrap();
        let mut r = MergedReader::open_dir(dir.to_str().unwrap(), false).unwrap();
        let mut got = Vec::new();
        while let Some(e) = r.next_event().unwrap() {
            got.push((e.ts, e.conn));
        }
        assert_eq!(got, vec![(1, 1), (2, 2), (5, 1), (5, 2), (7, 1)]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
