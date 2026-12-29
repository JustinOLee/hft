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
