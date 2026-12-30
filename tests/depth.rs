//! Paper orders use up the depth they buy (P-05a), through the real binary.
//! Every input is synthetic.
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Command;

const NS: u64 = 1_000_000_000;

/// A session and its config, in a folder removed when the test ends.
struct Session(PathBuf);

impl Session {
    fn new(name: &str, config: Value, coinbase: Vec<String>, polymarket: Vec<String>) -> Self {
        let dir = std::env::temp_dir().join(format!("hft-depth-{name}-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("config.json"), config.to_string()).unwrap();
        for (file, lines) in [("coinbase.log", coinbase), ("polymarket.log", polymarket)] {
            std::fs::write(dir.join(file), lines.join("\n") + "\n").unwrap();
        }
        Session(dir)
    }

    fn run(&self, mode: &str) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_hft"))
            .args(["lab", mode])
            .arg(&self.0)
            .arg(self.0.join("config.json"))
            .env_remove("LAB_FIRST_WINDOW")
            .env_remove("LAB_LAST_WINDOW")
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn line(ms: u64, conn: u64, kind: &str, data: Value) -> String {
    json!({"ts": ms * (NS / 1000), "conn": conn, "kind": kind, "data": data}).to_string()
}

fn tick(ms: u64) -> String {
    let data = json!({"type":"ticker", "best_bid":"9999", "best_ask":"10001"});
    line(ms, 10, "ws_in", json!(data.to_string()))
}

/// AC1. Up offers 10 shares at 40c and the book never changes. The model says
/// 0.5, so at 1200, 1201 and 1202 the taker sends an order for 10. Each takes
/// 3.5 s to arrive, so all three are sent before the first fills (at 1206).
/// Only 10 were for sale: one fill, 20 shares blocked. Up wins:
/// 10 - 4 - 0.05 * 10 * 0.4 * 0.6 = +5.88.
#[test]
fn the_same_shares_cannot_be_bought_twice() {
    let book = |token: &str, ask: &str| json!({"event_type":"book", "asset_id":token,
        "bids":[{"price":"0.38","size":"100"}], "asks":[{"price":ask,"size":"10"}]});
    let poly = vec![
        line(1_199_000, 21, "market", json!({"start":1200, "end":1500, "up_token":"U", "down_token":"D"})),
        line(1_199_000, 20, "ws_in", json!(json!([book("U", "0.40"), book("D", "0.62")]).to_string())),
        line(1_600_000, 21, "resolution", json!({"start":1200, "up_won":true})),
    ];
    let coinbase = [1_200_000, 1_201_000, 1_202_000, 1_206_000].map(tick).to_vec();
    let config = json!({"name":"depth", "model":"point", "strategy":"fair_value_taker", "edge":0.05,
        "shares":10, "max_shares":100, "fee_rate":0.05, "latency_ms":3500});
    let s = Session::new("repeat", config, coinbase, poly);
    let out = s.run("backtest");
    assert_eq!(out, s.run("backtest"), "replays differ"); // AC10
    let row = out.lines().find(|l| l.starts_with("depth ")).unwrap();
    let money: Vec<_> = row.split_whitespace().take(4).collect();
    assert_eq!(money, ["depth", "+5.88", "1", "0.12"], "{row}");
    let fields: Vec<_> = row.split_whitespace().collect();
    assert!(fields.contains(&"depth_blocked=20.00"), "{row}");
    assert!(fields.contains(&"late_orders=0"), "{row}");
    let audit: Value = serde_json::from_str(&s.run("audit")).unwrap();
    assert_eq!(audit["depth_blocked"], 20.0);
}
