//! The lab: a playground for prediction ideas. Real data, paper money.
//!
//!   hft lab record [--minutes N] [--feeds a,b] [DIR]   save live public data
//!   hft lab backtest [-v] [--allow-incomplete] DIR CONFIG...     run each config over DIR
//!   hft lab backtest --json [--allow-incomplete] DIR CONFIG...   the same as JSON (results.rs)
//!   hft lab export [--allow-incomplete] DIR CONFIG > out.csv     one CSV row per evaluation
//!   hft lab audit [--allow-incomplete] DIR CONFIG   JSON manifest of inputs and exclusions
//!   hft lab explain [--allow-incomplete] DIR CONFIG --market START [--order N] [--predict]
//!                one market in plain text: what happened to every order (explain.rs)
//!
//! These refuse a cut-off recording. `--allow-incomplete` replays its
//! complete records, stops every feed at that point, and says so.
//!
//! The pieces, in the order data flows through them:
//!
//!   feeds.rs     record Coinbase BTC + Polymarket 5-minute books to files
//!   merge.rs     read a session's files back as one time-ordered stream
//!   sim.rs       the deterministic state machine that runs a backtest
//!     vol.rs       how jumpy BTC is right now
//!     model.rs     fair value: P(BTC ends the window up)
//!     pmbook.rs    the Polymarket order books
//!     strategy.rs  look at it all, decide what to buy
//!     paper.rs     fill orders against the real book, with fake money
//!     trace.rs     optional record of what happened to each order
//!   results.rs     backtest results as one versioned JSON object
//!   explain.rs     one market's orders and totals in plain sentences
//!   config.rs    every lever, loaded from a JSON file (see lab/configs/)
//!   assumptions.rs  named fee schedules and the one supported contract
//!
//! See docs/LAB.md for the plan and docs/STRATEGIES.md for the ideas.

pub mod assumptions;
pub mod config;
pub mod feeds;
pub mod merge;
pub mod model;
pub mod paper;
pub mod pmbook;
pub mod sim;
pub mod strategy;
pub mod vol;
mod validate;
mod results;
mod source;
mod audit;
mod trace;
mod explain;

use crate::eventlog::now_nanos;
use crate::Error;

const USAGE: &str = "usage: hft lab record [--minutes N] [--feeds coinbase,kraken,polymarket] [DIR]\n       hft lab backtest [-v] [--allow-incomplete] DIR CONFIG.json...\n       hft lab backtest --json [--allow-incomplete] DIR CONFIG.json...\n       hft lab export [--allow-incomplete] DIR CONFIG.json > out.csv\n       hft lab audit [--allow-incomplete] DIR CONFIG.json\n       hft lab explain [--allow-incomplete] DIR CONFIG.json --market START [--order N] [--predict]";

pub fn cli(args: &[String]) -> Result<(), Error> {
    match args.first().map(String::as_str) {
        Some("record") => {
            let mut minutes = None;
            let mut dir = None;
            let mut list: Vec<String> = feeds::ALL_FEEDS.iter().map(|s| s.to_string()).collect();
            let mut seen_feeds = false;
            let mut it = args[1..].iter();
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--minutes" if minutes.is_none() => minutes = Some(it.next().ok_or(USAGE)?.parse()?),
                    "--feeds" if !seen_feeds => {
                        seen_feeds = true;
                        list = it.next().ok_or(USAGE)?.split(',').map(String::from).collect();
                    }
                    d if !d.starts_with('-') && dir.is_none() => dir = Some(d.to_string()),
                    _ => return Err(USAGE.into()),
                }
            }
            let dir = dir.unwrap_or_else(|| format!("data/{}", now_nanos() / 1_000_000_000));
            feeds::record(&dir, minutes, &list)
        }
        Some("explain") => explain::cli(&args[1..]),
        Some(mode @ ("backtest" | "audit" | "export")) => {
            let mut verbose = false;
            let mut allow_incomplete = false;
            let mut json = false;
            let mut rest = Vec::new();
            for arg in &args[1..] {
                match arg.as_str() {
                    "-v" if mode == "backtest" => verbose = true,
                    "--allow-incomplete" if !allow_incomplete => allow_incomplete = true,
                    "--json" if mode == "backtest" && !json => json = true,
                    a if !a.starts_with('-') => rest.push(arg),
                    _ => return Err(USAGE.into()),
                }
            }
            let [dir, configs @ ..] = rest.as_slice() else { return Err(USAGE.into()) };
            if configs.is_empty() || (json && verbose) { return Err(USAGE.into()); }
            if mode == "backtest" {
                return backtest(dir, configs, verbose, allow_incomplete, json);
            }
            let [cfg] = configs else { return Err(USAGE.into()) };
            if mode == "audit" {
                return audit::run(dir, resolved(cfg)?, allow_incomplete);
            }
            // Every evaluation becomes a row; the strategy still runs (its
            // holdings show in nothing here, but config levers apply).
            let mut cfg = config::Config::load(cfg)?;
            cfg.verbose = false; // stdout is reserved for CSV
            let mut sim = sim::Sim::new(cfg)?;
            sim.export_to(Box::new(std::io::BufWriter::new(std::io::stdout())))?;
            let mut events = merge::MergedReader::open_dir(dir, allow_incomplete)?;
            events.replay(std::slice::from_mut(&mut sim))?;
            let r = sim.finish()?;
            eprintln!("exported; {} windows with results", r.windows);
            warn_fee_mismatch(r.fee_mismatch);
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

/// One warning however many configs ran; each row and audit has its count.
fn warn_fee_mismatch(markets: u32) {
    if markets > 0 {
        eprintln!("warning: the recorded fee differs from the fee charged in up to {markets} market(s); \
                   see fee_mismatch. The run's own rates were charged.");
    }
}

fn resolved(path: &str) -> Result<config::Config, Error> {
    let mut cfg = config::Config::load(path)?;
    // Command-line overrides, for train/test splits without editing files.
    if let Ok(v) = std::env::var("LAB_FIRST_WINDOW") {
        cfg.first_window = v.parse()?;
    }
    if let Ok(v) = std::env::var("LAB_LAST_WINDOW") {
        cfg.last_window = v.parse()?;
    }
    cfg.validate()?;
    Ok(cfg)
}

const FRONT_QUEUE_NOTE: &str = "maker results with maker_queue=front assume first place in line (hopeful); set maker_queue to \"back\" for the cautious case.";

fn backtest(dir: &str, configs: &[&String], verbose: bool, allow_incomplete: bool, json: bool) -> Result<(), Error> {
    let mut sims = Vec::new();
    let mut resolved_configs = Vec::new();
    // Whether any maker result below is the hopeful one.
    let mut first_in_line = false;
    for path in configs {
        let mut cfg = resolved(path)?;
        // In JSON mode stdout holds the document alone.
        cfg.verbose = !json && (cfg.verbose || verbose);
        first_in_line |= cfg.strategy == "fair_value_maker" && cfg.maker_queue == "front";
        resolved_configs.push(cfg.clone());
        sims.push(sim::Sim::new(cfg)?);
    }
    let mut events = merge::MergedReader::open_dir(dir, allow_incomplete)?;
    events.replay(&mut sims)?;
    let reports: Vec<sim::Report> = sims.into_iter().map(|s| s.finish()).collect::<Result<_, _>>()?;

    warn_fee_mismatch(reports.iter().map(|r| r.fee_mismatch).max().unwrap_or(0));
    if json {
        if first_in_line {
            eprintln!("{FRONT_QUEUE_NOTE}");
        }
        let out = &mut std::io::stdout().lock();
        return results::write(out, audit::integrity(&events), events.cutoff_ns, &resolved_configs, &reports);
    }
    if let Some(ns) = events.cutoff_ns {
        println!("INCOMPLETE: replay stopped at {ns} ns");
    }
    let r0 = &reports[0];
    println!(
        "session {dir}: {} windows with results ({} official), Coinbase proxy matched official {}/{}\n",
        r0.windows, r0.official, r0.proxy_agreed, r0.proxy_checked
    );
    println!("{}", sim::Report::header());
    for r in &reports {
        println!("{}", r.row());
        if r.unsettled > 0 {
            println!("{:<22} ({} window(s) with shares not settled: result unknown or conflicting)", "", r.unsettled);
        }
    }
    println!("\nbrier: 0 = perfect, 0.25 = coin flip. 'brier' is our model, 'market' is the Up mid price.");
    if first_in_line {
        println!("{FRONT_QUEUE_NOTE}");
    }
    Ok(())
}
