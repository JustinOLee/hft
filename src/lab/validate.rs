//! Validate once before a recorded observation reaches any simulator in a sweep.
use super::feeds::{COINBASE_CONN, KRAKEN_CONN, POLY_WS_CONN, WINDOW_S};
use super::pmbook::{to_price, to_ticks};
use crate::event::{Event, Kind};
use serde_json::Value;
use std::collections::BTreeSet;

fn number(v: &Value) -> Option<f64> {
    v.as_str()?.parse::<f64>().ok().filter(|n| n.is_finite())
}

fn quote(bid: Option<f64>, ask: Option<f64>) -> bool {
    matches!((bid, ask), (Some(b), Some(a)) if b > 0.0 && b <= a && (b + a).is_finite())
}

fn token(v: &Value) -> bool {
    v.as_str().is_some_and(|s| !s.is_empty())
}

fn level(v: &Value, allow_zero: bool) -> Result<i64, &'static str> {
    let p = number(&v["price"]).ok_or("invalid price")?;
    let s = number(&v["size"]).ok_or("invalid size")?;
    if !(0.0..=1.0).contains(&p) || to_price(to_ticks(p)) != p {
        return Err("price outside dollar tick grid");
    }
    if s < 0.0 || (!allow_zero && s == 0.0) {
        return Err("invalid level size");
    }
    Ok(to_ticks(p))
}

fn poly(m: &Value) -> Result<(), &'static str> {
    match m["event_type"].as_str() {
        Some("book") => {
            if !token(&m["asset_id"]) {
                return Err("missing snapshot token");
            }
            let mut best = [None, None];
            for (i, side) in ["bids", "asks"].iter().enumerate() {
                let mut prices = BTreeSet::new();
                for row in m[*side].as_array().ok_or("missing snapshot side")? {
                    if !prices.insert(level(row, false)?) {
                        return Err("duplicate snapshot level");
                    }
                }
                best[i] = if i == 0 { prices.last() } else { prices.first() }.copied();
            }
            if matches!(best, [Some(b), Some(a)] if b >= a) {
                return Err("crossed snapshot");
            }
        }
        Some(kind @ ("price_change" | "last_trade_price")) => {
            let delta = kind == "price_change";
            let entries = if delta {
                m["price_changes"].as_array().filter(|v| !v.is_empty())
                    .ok_or("missing price changes")?.as_slice()
            } else {
                std::slice::from_ref(m)
            };
            for c in entries {
                if !token(&c["asset_id"]) || !matches!(c["side"].as_str(), Some("BUY" | "SELL")) {
                    return Err("invalid token or side");
                }
                level(c, delta)?;
            }
        }
        Some("tick_size_change" | "best_bid_ask" | "new_market" | "market_resolved") => {}
        _ => return Err("unsupported Polymarket event"),
    }
    Ok(())
}

pub(super) fn message(ev: &Event) -> Result<Option<Value>, &'static str> {
    let text = match &ev.kind {
        Kind::Other(k, d) if k == "market" => {
            let start = d["start"].as_u64().ok_or("invalid market start")?;
            let end = d["end"].as_u64().ok_or("invalid market end")?;
            if start < 60 || end > u64::MAX / 1_000_000_000 || end.checked_sub(start) != Some(WINDOW_S)
                || !token(&d["up_token"]) || !token(&d["down_token"]) || d["up_token"] == d["down_token"]
            {
                return Err("invalid market window or outcome tokens");
            }
            return Ok(None);
        }
        Kind::Other(k, d) if k == "resolution" => {
            if !d["start"].is_u64() || !d["up_won"].is_boolean() {
                return Err("invalid resolution");
            }
            return Ok(None);
        }
        Kind::WsIn(s) if ev.conn == POLY_WS_CONN && s == "PONG" => return Ok(None),
        Kind::WsIn(s) if matches!(ev.conn, COINBASE_CONN | KRAKEN_CONN | POLY_WS_CONN) => s,
        _ => return Ok(None),
    };
    let v: Value = serde_json::from_str(text).map_err(|_| "invalid WebSocket JSON")?;
    match ev.conn {
        COINBASE_CONN => match v["type"].as_str() {
            Some("ticker") if v.get("product_id").is_none_or(|id| id == "BTC-USD")
                && quote(number(&v["best_bid"]), number(&v["best_ask"])) => {}
            Some("subscriptions" | "heartbeat") => return Ok(None),
            _ => return Err("invalid Coinbase ticker or control"),
        },
        KRAKEN_CONN => match v["channel"].as_str() {
            Some("ticker") => {
                let data = v["data"].as_array().ok_or("missing Kraken data")?;
                if data.len() != 1 || data[0].get("symbol").is_some_and(|id| id != "BTC/USD")
                    || !quote(data[0]["bid"].as_f64(), data[0]["ask"].as_f64()) {
                    return Err("invalid Kraken quote");
                }
            }
            Some("heartbeat" | "status") => return Ok(None),
            None if v["method"] == "subscribe" && v["success"] == true => return Ok(None),
            _ => return Err("invalid Kraken ticker or control"),
        },
        POLY_WS_CONN => match v.as_array() {
            Some(rows) => {
                for row in rows { poly(row)?; }
            }
            None => poly(&v)?,
        },
        _ => unreachable!(),
    }
    Ok(Some(v))
}
