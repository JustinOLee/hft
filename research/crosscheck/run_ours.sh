#!/bin/bash
# run_ours.sh COPY_DIR TARGET_DIR DIRS [DATA_DIR]
# Replay DIRS (separated by colons) with our simulator, in a throwaway copy of the
# source. DATA_DIR is the recording, if it is not in the same folder as the orders.
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
mkdir -p "$1"
cp -r "$repo"/{src,Cargo.toml,Cargo.lock} "$1/"
cp "$repo/research/crosscheck/replay_orders.rs" "$1/src/lab/crosscheck.rs"
printf '\n#[cfg(test)]\n#[path = "crosscheck.rs"]\nmod crosscheck;\n' >> "$1/src/lab/sim.rs"
export CROSS_DIRS=$3 CARGO_TARGET_DIR=$2
if [ $# -gt 3 ]; then export CROSS_DATA=$4; fi
cargo test --release --locked --offline -j 1 --manifest-path "$1/Cargo.toml" --bin hft \
    lab::sim::crosscheck -- --nocapture --test-threads 1
