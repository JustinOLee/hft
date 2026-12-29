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
