use std::process::Command;

fn demo(mode: &str) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_hft"))
        .args(["lab", mode, "lab/demo", "lab/demo/config.json"])
        .env_remove("LAB_FIRST_WINDOW")
        .env_remove("LAB_LAST_WINDOW")
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn synthetic_disconnect_and_recovery() {
    let report = demo("backtest");
    assert_eq!(report, demo("backtest"));
    let row = report.lines().find(|s| s.starts_with("synthetic ")).unwrap();
    let fields: Vec<_> = row.split_whitespace().collect();
    // 10 shares pay $10, cost $5 plus 10 * 0.05 * 0.5 * 0.5 = $0.125.
    assert_eq!(&fields[1..6], &["+4.88", "1", "0.12", "1", "1"]);
    assert!(row.contains("missing_book=2) ignored_deltas=1 dropped_orders=1"));
    assert!(row.contains("official=1 estimated=0 conflicting=0 unknown=0 unmatched=0 est_pnl=+0.00 open_cost=0.00"));
    let csv = demo("export");
    let times: Vec<_> = csv.lines().skip(1).map(|l| l.split(',').next().unwrap()).collect();
    assert_eq!(times, ["1200000000000", "1203000000000"]);
}

#[test]
fn audit_declares_legacy_limits_and_identifies_raw_inputs() {
    let manifest: serde_json::Value = serde_json::from_str(&demo("audit")).unwrap();
    assert_eq!(manifest["integrity"], "legacy_unverified");
    assert_eq!(manifest["config"]["budget"], 1000.0);
    assert_eq!(manifest["exclusions"]["missing_book"], 2);
    assert_eq!(manifest["sources"][0]["coverage"]["first_ns"], 1200000000000u64);
    assert_eq!(manifest["sources"][1]["coverage"]["events"], 8);
    // Independently checked with sha256sum on the raw synthetic fixture.
    assert_eq!(manifest["sources"][0]["sha256"],
               "462e8aa5eae99361d0f59a4620548a1804d3b5e54d2bda1d293e73afad0d43ab");
}

#[test]
fn recovered_prefix_counts_cross_and_resumes_only_after_snapshot() {
    use serde_json::{json, Value};
    use std::fs;

    // Replace the demo disconnect with a locked Up book 50 ms before arrival.
    // Down stays usable. A fresh Up snapshot alone suffices at t=1202.
    let dir = std::env::temp_dir().join(format!("hft-recovered-cross-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::copy("lab/demo/coinbase.log", dir.join("coinbase.log")).unwrap();
    let mut records: Vec<Value> = include_str!("../lab/demo/polymarket.log")
        .lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    let change = json!({"event_type":"price_change", "price_changes":[
        {"asset_id":"U", "side":"SELL", "price":"0.38", "size":"10"}
    ]});
    records[2] = json!({"ts":1200050000000u64, "conn":20, "kind":"ws_in", "data":change.to_string()});
    let mut data = records.iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
    data.push_str("\n{\"ts\":");
    fs::write(dir.join("polymarket.log"), data).unwrap();

    let result = Command::new(env!("CARGO_BIN_EXE_hft"))
        .args(["lab", "backtest", "--allow-incomplete"])
        .arg(&dir)
        .arg("lab/demo/config.json")
        .env_remove("LAB_FIRST_WINDOW")
        .env_remove("LAB_LAST_WINDOW")
        .output()
        .unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let report = String::from_utf8(result.stdout).unwrap();
    assert!(report.to_lowercase().contains("incomplete"), "{report}");
    let row = report.lines().find(|s| s.starts_with("synthetic ")).unwrap();
    for expected in ["crossed_books=1", "missing_book=1", "ignored_deltas=1", "dropped_orders=1"] {
        assert!(row.split([' ', ')', ',']).any(|field| field == expected), "{row}");
    }
    assert_eq!(row.split_whitespace().nth(2), Some("1"));
}
