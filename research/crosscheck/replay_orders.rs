//! Scripted orders for our simulator, for a throwaway copy of the source.
//!
//! Not part of the build. `run_ours.sh` copies `src/` elsewhere and adds one line
//! to the copy's sim.rs, `mod crosscheck;`, so this file can reach the private lists of
//! orders on their way. Nothing in the simulator changes. Orders skip the
//! strategy, the cash check and the share limit, and are canceled one by one.
use super::*;
use crate::lab::merge::MergedReader;
use crate::lab::trace::OrderEventKind as Did;
use crate::queue::EventReader;
use serde_json::json;
use std::io::Write;

const LATENCY_NS: u64 = 100_000_000;

/// Replays every folder in CROSS_DIRS (separated by colons), front and back.
#[test]
fn scripted_orders() {
    for dir in std::env::var("CROSS_DIRS").unwrap().split(':') {
        for queue in ["front", "back"] {
            run(dir, &std::env::var("CROSS_DATA").unwrap_or(dir.into()), queue);
        }
    }
}

fn run(dir: &str, data: &str, queue: &str) {
    let text = std::fs::read_to_string(format!("{dir}/orders.jsonl")).unwrap();
    let orders: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let cfg = Config {
        strategy: "none".into(), // and it is never asked: the next time is a day away
        eval_ms: 86_400_000,
        max_spot_age_ms: 86_400_000,
        maker_queue: queue.into(),
        budget: 1e12,
        latency_ms: LATENCY_NS / 1_000_000,
        ..Config::default()
    };
    let mut sim = Sim::new(cfg).unwrap();
    sim.record_orders();
    // (time, cancels first, order)
    let mut todo: Vec<(u64, bool, usize)> = Vec::new();
    for (i, o) in orders.iter().enumerate() {
        todo.push((o["t"].as_u64().unwrap(), true, i));
        todo.extend(o["cancel"].as_u64().map(|t| (t, false, i)));
    }
    todo.sort();
    let mut todo = todo.into_iter().peekable();
    let mut events = MergedReader::open_dir(data, false).unwrap();
    while let Some(ev) = events.next_event().unwrap() {
        let msg = parse_message(&ev).unwrap();
        sim.update_parsed(&ev, msg.as_ref()).unwrap();
        if ev.conn != POLY_WS_CONN { continue; }
        while let Some((_, new, i)) = todo.next_if(|&(t, ..)| t <= ev.ts) {
            let o = &orders[i];
            let (seq, due) = (o["id"].as_u64().unwrap(), ev.ts + LATENCY_NS);
            assert_eq!(o[if new { "t" } else { "cancel" }], ev.ts, "decided on a message");
            if !new {
                for r in sim.resting.iter_mut().filter(|r| r.seq == seq) { r.dead_from = due; }
                continue;
            }
            let window = o["window"].as_u64().unwrap();
            let outcome = if o["side"] == "UP" { Outcome::Up } else { Outcome::Down };
            let (size, price) = (o["size"].as_i64().unwrap(), pmbook::to_price(o["price"].as_i64().unwrap()));
            if o["maker"] == true {
                sim.resting.push(Resting { live_from: due, dead_from: u64::MAX, seq, window, outcome, price,
                                           remaining: size, ahead: 0, counted: 0, live: false });
            } else {
                let intent = Intent { outcome, shares: size as f64 / 100.0, limit: price, maker: false };
                sim.pending.push(Pending { due, seq, window, intent });
            }
        }
    }
    assert!(todo.next().is_none(), "orders after the last message");
    let (report, record) = sim.finish_with_orders().unwrap();
    let mut out = std::fs::File::create(format!("{dir}/ours-{queue}.jsonl")).unwrap();
    for o in &orders {
        let (mut fills, mut end) = (Vec::new(), String::new());
        for e in record.iter().filter(|e| Some(e.order) == o["id"].as_u64()) {
            match e.kind {
                Did::Fill { hundredths, price, fee, cause } =>
                    fills.push(json!([e.ts_ns, hundredths as f64 / 100.0, price, fee, format!("{cause:?}")])),
                Did::Ended { reason, .. } => end = format!("{reason:?}"),
                _ => {}
            }
        }
        writeln!(out, "{}", json!({"id": o["id"], "end": end, "fills": fills})).unwrap();
    }
    println!("{queue}: {} fills, {:?}", report.fills, report.exclusions);
}
