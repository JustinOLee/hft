//! Follow a file as another thread appends to it (like `tail -f`).
//!
//! The tricky part is the same framing problem as before: when we hit the end
//! of the file, the writer may be halfway through a line. We must never hand
//! out half a line, so we keep the partial text and wait for the rest.
//!
//! This is a deliberately simple stand-in for a real inter-thread queue.
//! queue.rs wraps it behind the EventReader interface (plan step 9).

use std::fs::File;
use std::io::{self, BufRead, BufReader, ErrorKind};

use flate2::read::MultiGzDecoder;
use std::thread;
use std::time::{Duration, Instant};

/// Keep checking without sleeping for this long after the last new data.
/// Busy-polling ("spinning") reacts within microseconds but keeps one CPU
/// core fully busy, so we fall back to sleeping once things go quiet.
const SPIN_FOR: Duration = Duration::from_millis(100);

use crate::Error;

/// Answers "will nothing more ever be written?". It must stay true once true,
/// and be true only when the last write is already visible in the file.
pub type WriterEnded = Box<dyn Fn() -> bool>;

pub struct Tailer {
    reader: Box<dyn BufRead>,
    /// Bytes read so far for the current, possibly incomplete, line. Bytes
    /// rather than text, because a cut can fall in the middle of a character.
    partial: Vec<u8>,
    /// `None`: stop at end of file (used by replay). `Some`: wait for more
    /// until this says the writer has ended.
    writer_ended: Option<WriterEnded>,
    /// Replay only: fail on an incomplete last line or a cut-off .gz file,
    /// instead of stopping there.
    strict: bool,
    /// When we last got new data.
    last_data: Instant,
}

impl Tailer {
    pub fn open(path: &str, writer_ended: Option<WriterEnded>) -> Result<Tailer, Error> {
        let file = File::open(path)?;
        let reader: Box<dyn BufRead> = if path.ends_with(".gz") {
            if writer_ended.is_some() {
                return Err("can't follow a .gz log live (it's written in compressed blocks)".into());
            }
            Box::new(BufReader::new(MultiGzDecoder::new(file)))
        } else {
            Box::new(BufReader::new(file))
        };
        Ok(Tailer { reader, partial: Vec::new(), writer_ended, strict: false, last_data: Instant::now() })
    }

    /// Read a finished file that must be whole up to its physical end.
    pub fn open_strict(path: &str) -> Result<Tailer, Error> {
        Ok(Tailer { strict: true, ..Tailer::open(path, None)? })
    }

    /// How many bytes of an incomplete line are held back.
    pub fn unfinished(&self) -> usize {
        self.partial.len()
    }

    /// Return the next complete line, waiting for one if necessary.
    /// Returns `None` at end of file when not following, or when the writer
    /// has ended and every complete line has been returned.
    pub fn next_line(&mut self) -> Result<Option<String>, Error> {
        // Set BEFORE a read, so that the read sees everything ever written.
        let mut last_look = false;
        loop {
            // read_until appends whatever is available, up to and including '\n'.
            let n = match self.reader.read_until(b'\n', &mut self.partial) {
                Ok(n) => n,
                // A .gz recording that was cut off (crash, Ctrl-C) ends
                // without its proper trailer. Treat that as the end, unless
                // the file has to be whole.
                Err(e) if e.kind() == ErrorKind::UnexpectedEof && self.writer_ended.is_none() => {
                    if self.strict {
                        return Err("the compressed log is cut off".into());
                    }
                    return Ok(None);
                }
                Err(e) => return Err(e.into()),
            };
            if self.partial.ends_with(b"\n") {
                self.last_data = Instant::now();
                self.partial.pop(); // drop the '\n'
                // `take` moves the bytes out and leaves an empty Vec behind.
                return Ok(Some(text(std::mem::take(&mut self.partial))?));
            }
            if n > 0 {
                self.last_data = Instant::now();
                continue;
            }
            // End of file, and any partial line is still incomplete.
            let Some(writer_ended) = &self.writer_ended else {
                if self.strict && !self.partial.is_empty() {
                    return Err("the last line is incomplete".into());
                }
                text(self.partial.clone())?; // replay refuses broken text
                return Ok(None);
            };
            if last_look {
                return Ok(None);
            }
            // The writer may have added lines since the read above and then
            // ended, so its end is not enough: read to the end once more.
            if writer_ended() {
                last_look = true;
                continue;
            }
            // While data is flowing, spin: check again immediately.
            // Once quiet, sleep 1 ms between checks to save CPU (an
            // event arriving then can wait up to 1 ms).
            if self.last_data.elapsed() < SPIN_FOR {
                std::hint::spin_loop();
            } else {
                thread::sleep(Duration::from_millis(1));
            }
        }
    }
}

/// Bytes as text. The error is the standard library's own, which doesn't quote
/// the line.
fn text(bytes: Vec<u8>) -> io::Result<String> {
    String::from_utf8(bytes).or_else(|e| io::read_to_string(e.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::io::Write;
    use std::rc::Rc;

    /// A log file to follow, deleted at the end of the test.
    struct Temp(String, File);

    impl Temp {
        fn new(name: &str) -> Temp {
            let path = std::env::temp_dir().join(format!("hft-tail-{name}-{}.log", std::process::id()));
            let path = path.to_str().unwrap().to_string();
            let file = File::create(&path).unwrap();
            Temp(path, file)
        }
        fn append(&self, bytes: &[u8]) {
            (&self.1).write_all(bytes).unwrap();
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[test]
    fn a_line_written_just_before_the_end_is_not_lost() {
        let file = Rc::new(Temp::new("race"));
        file.append(b"one\n");
        // Forces the worst order: the reader has just seen the end of the
        // file when the last lines land and the writer ends.
        let (late, wrote) = (file.clone(), Cell::new(false));
        let ended = move || {
            if !wrote.replace(true) {
                late.append(b"two\nthree\n");
            }
            true
        };
        let mut tail = Tailer::open(&file.0, Some(Box::new(ended))).unwrap();
        for expected in [Some("one"), Some("two"), Some("three"), None] {
            assert_eq!(tail.next_line().unwrap().as_deref(), expected);
        }
        assert_eq!(tail.unfinished(), 0);
    }

    #[test]
    fn a_half_written_line_is_held_back_and_counted() {
        let file = Temp::new("half");
        // Cut in the middle of the two-byte character "é".
        file.append(b"one\n{\"data\":\"\xc3");
        let mut tail = Tailer::open(&file.0, Some(Box::new(|| true))).unwrap();
        assert_eq!(tail.next_line().unwrap().as_deref(), Some("one"));
        assert_eq!(tail.next_line().unwrap(), None);
        assert_eq!(tail.unfinished(), 10);
        // Text that is whole but for its newline could still have been cut.
        let file = Temp::new("no-newline");
        file.append(b"{}");
        let mut tail = Tailer::open(&file.0, Some(Box::new(|| true))).unwrap();
        assert_eq!(tail.next_line().unwrap(), None);
        assert_eq!(tail.unfinished(), 2);
    }

    #[test]
    fn a_quiet_log_is_followed_until_more_arrives() {
        let file = Rc::new(Temp::new("quiet"));
        file.append(b"one\ntw");
        // The writer stays alive and quiet for far longer than SPIN_FOR, then
        // finishes its line. If the reader gave up, it would return None.
        let (writer, opened, wrote) = (file.clone(), Instant::now(), Cell::new(false));
        let ended = move || {
            if opened.elapsed() > SPIN_FOR * 4 && !wrote.replace(true) {
                writer.append(b"o\n");
            }
            false
        };
        let mut tail = Tailer::open(&file.0, Some(Box::new(ended))).unwrap();
        assert_eq!(tail.next_line().unwrap().as_deref(), Some("one"));
        assert_eq!(tail.next_line().unwrap().as_deref(), Some("two"));
    }

    #[test]
    fn replay_still_stops_quietly_at_the_end() {
        let file = Temp::new("replay");
        file.append(b"one\ntw");
        let mut tail = Tailer::open(&file.0, None).unwrap();
        assert_eq!(tail.next_line().unwrap().as_deref(), Some("one"));
        assert_eq!(tail.next_line().unwrap(), None);
    }
}
