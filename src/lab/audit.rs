//! Offline audit of a closed session. Extra hashing passes stay out of backtests.
use super::{config::Config, merge::MergedReader, sim::Sim};
use crate::Error;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{io::{Read, Write}, path::Path, process::Command};

fn fingerprint(path: &Path) -> Result<(u64, String), Error> {
    let mut file = std::fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut size = 0;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 { break; }
        hash.update(&buf[..n]);
        size += n as u64;
    }
    Ok((size, hash.finalize().iter().map(|b| format!("{b:02x}")).collect()))
}

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// How far a replayed recording can be trusted, as every JSON result names it.
pub(super) fn integrity(events: &MergedReader) -> &'static str {
    let legacy = events.sources.iter().any(|s| !s.coverage.session_header && s.coverage.schema.is_none());
    if events.cutoff_ns.is_some() { "incomplete" } else if legacy { "legacy_unverified" } else { "sequenced" }
}

pub(super) fn run(dir: &str, mut cfg: Config, allow_incomplete: bool) -> Result<(), Error> {
    cfg.verbose = false;
    let mut sim = Sim::new(cfg.clone())?;
    let mut events = MergedReader::open_dir(dir, allow_incomplete)?;
    let before = events.sources.iter().map(|s| fingerprint(Path::new(&s.path)))
        .collect::<Result<Vec<_>, _>>()?;
    events.replay(std::slice::from_mut(&mut sim))?;
    let report = sim.finish()?;
    let mut files = Vec::new();
    let mut errors = 0;
    for (s, digest) in events.sources.iter().zip(before) {
        if fingerprint(Path::new(&s.path))? != digest {
            return Err(format!("{} changed during audit", s.path).into());
        }
        let c = &s.coverage;
        errors += c.feed_errors;
        files.push(json!({"coverage":c, "bytes":digest.0, "sha256":digest.1}));
    }
    let (_, binary) = fingerprint(&std::env::current_exe()?)?;
    // Stderr, like the other modes: stdout is the manifest alone.
    super::warn_fee_mismatch(report.fee_mismatch);
    let fees = cfg.fees()?;
    let assumptions = fees.describe(&cfg.model);
    // The resolved config shows the numbers charged, whoever supplied them.
    (cfg.fee_rate, cfg.maker_fee_rate) = (Some(fees.taker), Some(fees.maker));
    let manifest = json!({
        "manifest_version": 1,
        "checkout_revision": git(&["rev-parse", "HEAD"]),
        "checkout_dirty": git(&["status", "--porcelain"]).map(|s| !s.is_empty()),
        "binary_sha256": binary,
        "config": cfg, "sources": files, "maker_queue": report.maker_queue,
        "clock": "local event time, unix ns",
        "replay_cutoff_ns": events.cutoff_ns,
        "integrity": integrity(&events),
        "feed_errors": errors, "exclusions": report.exclusions,
        "forecasts_scored": report.forecasts, "windows_with_results": report.windows,
        "official_results": report.official, "unsettled": report.unsettled,
        "estimated_results": report.estimated, "conflicting_results": report.conflicting,
        "unknown_results": report.unknown, "unmatched_resolutions": report.unmatched,
        "pnl": report.pnl, "est_pnl": report.est_pnl, "open_cost": report.open_cost,
        "trimmed_shares": report.trimmed_shares, "conflict_paid": report.conflict_paid,
        "depth_blocked": report.depth_blocked,
        "late_orders": report.late_orders,
        "assumptions": assumptions, "fee_mismatch": report.fee_mismatch,
        "fee_evidence": {"confirmed": report.fee_confirmed, "mismatched": report.fee_mismatch,
                         "without_evidence": report.fee_without_evidence},
    });
    let mut out = std::io::stdout().lock();
    serde_json::to_writer_pretty(&mut out, &manifest)?;
    writeln!(out)?;
    out.flush()?;
    Ok(())
}
