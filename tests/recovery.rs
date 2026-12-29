//! `--allow-incomplete` through the real binary. Every input is synthetic.
use flate2::{write::GzEncoder, Compression};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const CONFIG: &str = "lab/demo/config.json";
const POLY: &str = include_str!("../lab/demo/polymarket.log");

/// A session folder that is removed when the test ends.
struct Session(PathBuf);

impl Session {
    fn new(name: &str, files: &[(&str, &[u8])]) -> Self {
        let dir = std::env::temp_dir().join(format!("hft-recovery-{name}-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        for (file, bytes) in files {
            std::fs::write(dir.join(file), bytes).unwrap();
        }
        Session(dir)
    }

    fn path(&self) -> &str {
        self.0.to_str().unwrap()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn hft(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hft"))
        .args(args)
        .env_remove("LAB_FIRST_WINDOW")
        .env_remove("LAB_LAST_WINDOW")
        .output()
        .unwrap()
}

/// (stdout, stderr) of a command that must succeed.
fn ok(args: &[&str]) -> (String, String) {
    let o = hft(args);
    let err = String::from_utf8(o.stderr).unwrap();
    assert!(o.status.success(), "{args:?}: {err}");
    (String::from_utf8(o.stdout).unwrap(), err)
}

fn fails(mode: &str, dir: &Session, allow: bool, why: &str) {
    let mut args = vec!["lab", mode, dir.path(), CONFIG];
    if allow {
        args.push("--allow-incomplete");
    }
    let o = hft(&args);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(!o.status.success() && err.contains(why), "{args:?}: expected {why:?}, got {err}");
}

fn tick(sec: u64) -> String {
    let data = r#"{"type":"ticker","best_bid":"9999","best_ask":"10001"}"#;
    format!("{}\n", json!({"ts": sec * 1_000_000_000, "conn": 10, "kind": "ws_in", "data": data}))
}

/// Compressed and flushed, but never finished: no final block and no trailer.
fn unfinished_gzip(text: &str) -> Vec<u8> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
    enc.write_all(text.as_bytes()).unwrap();
    enc.flush().unwrap();
    enc.get_ref().clone()
}

fn gzip(text: &str) -> Vec<u8> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
    enc.write_all(text.as_bytes()).unwrap();
    enc.finish().unwrap()
}

fn csv_times(csv: &str) -> Vec<&str> {
    csv.lines().skip(1).map(|l| l.split(',').next().unwrap()).collect()
}

#[test]
fn a_cut_feed_stops_the_whole_replay_and_is_labelled() {
    let good = tick(1200);
    let partial = format!("{good}{}", &tick(1201)[..30]);
    let trailerless = gzip(&good);
    let cases: [(&str, &str, Vec<u8>, &str); 4] = [
        ("plain", "coinbase.log", partial.clone().into_bytes(), "incomplete final line"),
        ("mid-deflate", "coinbase.log.gz", unfinished_gzip(&partial), "truncated gzip"),
        ("sync-flush", "coinbase.log.gz", unfinished_gzip(&good), "truncated gzip"),
        ("trailer", "coinbase.log.gz", trailerless[..trailerless.len() - 8].to_vec(), "truncated gzip"),
    ];
    for (name, file, bytes, reason) in cases {
        // The other feed is whole, and on its own would trade again at 1203.
        let dir = Session::new(name, &[(file, &bytes), ("polymarket.log", POLY.as_bytes())]);
        for mode in ["backtest", "export", "audit"] {
            fails(mode, &dir, false, reason);
        }

        let (out, err) = ok(&["lab", "backtest", "--allow-incomplete", dir.path(), CONFIG]);
        assert!(out.starts_with("INCOMPLETE: replay stopped at 1200000000000 ns\n"), "{out}");
        assert!(err.contains(&format!("INCOMPLETE: {file} ({reason}")), "{err}");
        let row = out.lines().find(|l| l.starts_with("synthetic ")).unwrap();
        assert_eq!(row.split_whitespace().nth(2), Some("0"), "no fill after the cut: {row}");

        let (csv, err) = ok(&["lab", "export", dir.path(), CONFIG, "--allow-incomplete"]);
        assert!(csv.starts_with("ts_ns,window,") && !csv.contains("INCOMPLETE"), "{csv}");
        assert_eq!(csv_times(&csv), ["1200000000000"]);
        assert!(err.contains("INCOMPLETE:"), "{err}");

        let (out, err) = ok(&["lab", "audit", "--allow-incomplete", dir.path(), CONFIG]);
        assert!(err.contains("INCOMPLETE:"), "{err}");
        let m: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(m["integrity"], "incomplete");
        assert_eq!(m["replay_cutoff_ns"], 1200000000000u64);
        let cut = &m["sources"][0]["coverage"];
        assert_eq!(cut["incomplete_reason"], reason);
        assert_eq!((&cut["first_ns"], &cut["last_ns"]), (&json!(1200000000000u64), &json!(1200000000000u64)));
        let whole = &m["sources"][1]["coverage"];
        assert!(whole.get("incomplete_reason").is_none());
        // All eight records were checked; only those up to the cut were replayed.
        assert_eq!((&whole["events"], &whole["replayed_events"]), (&json!(8), &json!(2)));

        assert_eq!(std::fs::read(Path::new(dir.path()).join(file)).unwrap(), bytes, "original changed");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2, "nothing was written");
    }
}

#[test]
fn a_sequenced_source_without_its_end_marker_needs_the_option() {
    let line = json!({"ts": 1200000000000u64, "conn": 10, "kind": "timer", "data": null,
                      "lab_version": 1, "lab_seq": 1});
    let dir = Session::new("no-end", &[("coinbase.log", format!("{line}\n").as_bytes())]);
    fails("audit", &dir, false, "missing feed_end");
    let (out, _) = ok(&["lab", "audit", "--allow-incomplete", dir.path(), CONFIG]);
    let m: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(m["integrity"], "incomplete");
    assert_eq!(m["sources"][0]["coverage"]["incomplete_reason"], "missing feed_end");
}

#[test]
fn the_option_does_not_excuse_damage() {
    let good = tick(1200);
    let next = tick(1201);
    let finished = gzip(&good);
    let mut bad_crc = finished.clone();
    let crc = bad_crc.len() - 8;
    bad_crc[crc] ^= 1;
    let mut garbage = finished.clone();
    garbage.extend_from_slice(b"not a gzip member");
    let numbered = |seq: u64| {
        format!("{}\n", json!({"ts": 1200000000000u64, "conn": 10, "kind": "timer", "data": null,
                               "lab_version": 1, "lab_seq": seq}))
    };
    let cases: [(&str, &str, Vec<u8>, &str); 10] = [
        ("empty", "coinbase.log", Vec::new(), "empty source"),
        ("no-line", "coinbase.log", good[..20].into(), "incomplete final line"),
        ("gzip-header", "coinbase.log.gz", finished[..10].to_vec(), "truncated gzip"),
        ("interior", "coinbase.log", format!("{good}{{\"ts\":\n{next}").into_bytes(), "line 2"),
        ("bad-last", "coinbase.log", format!("{good}{{\"ts\":1}}x").into_bytes(), "line 2"),
        ("crc", "coinbase.log.gz", bad_crc, "checksum"),
        ("garbage", "coinbase.log.gz", garbage, "invalid gzip header"),
        ("gap", "coinbase.log", (numbered(1) + &numbered(3)).into_bytes(), "sequence gap"),
        ("regress", "coinbase.log", format!("{next}{good}").into_bytes(), "regressed"),
        ("message", "coinbase.log", format!("{}{}", good, good.replace("ticker", "junk")).into_bytes(), "malformed"),
    ];
    for (name, file, bytes, why) in cases {
        let dir = Session::new(name, &[(file, &bytes)]);
        fails("audit", &dir, true, why);
    }
}

#[test]
fn damage_in_another_feed_after_the_cutoff_still_fails() {
    let cut = format!("{}{{", tick(1200));
    for (name, broken, why) in [
        ("late-line", format!("{POLY}not json\n"), "line 9"),
        ("late-time", format!("{POLY}{}\n", POLY.lines().next().unwrap()), "regressed"),
        ("late-message", POLY.replace("PONG", "junk"), "malformed"),
    ] {
        let dir = Session::new(name, &[("coinbase.log", cut.as_bytes()), ("polymarket.log", broken.as_bytes())]);
        for mode in ["backtest", "export", "audit"] {
            fails(mode, &dir, true, why);
        }
    }
}

#[test]
fn intact_input_is_unchanged_by_the_option() {
    for mode in ["backtest", "export", "audit"] {
        let (strict, _) = ok(&["lab", mode, "lab/demo", CONFIG]);
        let (allowed, err) = ok(&["lab", mode, "--allow-incomplete", "lab/demo", CONFIG]);
        assert_eq!(strict, allowed);
        assert!(!err.contains("INCOMPLETE") && !allowed.contains("INCOMPLETE"));
    }
}

#[test]
fn only_offline_commands_take_the_option() {
    // `--minutes 0` is refused before any connection, should parsing ever accept the flag.
    let dir = std::env::temp_dir().join(format!("hft-recovery-record-{}", std::process::id()));
    for args in [
        vec!["lab", "record", "--allow-incomplete", "--minutes", "0", dir.to_str().unwrap()],
        vec!["lab", "backtest", "--allow-incomplete", "--allow-incomplete", "lab/demo", CONFIG],
        vec!["lab", "export", "-v", "lab/demo", CONFIG],
        vec!["lab", "audit", "--allow-incomplet", "lab/demo", CONFIG],
    ] {
        let o = hft(&args);
        assert!(!o.status.success(), "{args:?}");
        assert!(String::from_utf8_lossy(&o.stderr).contains("usage"), "{args:?}");
    }
    assert!(!dir.exists());
}
