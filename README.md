# Market data and replay lab

## Set up

Everything below runs offline on synthetic data once the toolchain and
dependencies are installed. No credentials or exchange recordings are needed.

You need Git, a C compiler and linker, `gzip`, Python 3.12, and
[rustup](https://rustup.rs). On Ubuntu 24.04,
`sudo apt install build-essential git python3` covers all but rustup.
The Python tests use only the standard library. With registry access, run once
from the repository root:

```sh
rustup toolchain install 1.100.1 --profile minimal
cargo +1.100.1 fetch --locked
```

## Run the checks

[Every pull request and push to `main`](.github/workflows/tests.yml) runs these
on x86-64 Ubuntu 24.04. From the repository root, with `LAB_FIRST_WINDOW` and
`LAB_LAST_WINDOW` unset:

```sh
cargo +1.100.1 test --locked --offline
python3 -B -m unittest discover -s research -p 'test_*.py'
scripts/test_python.sh
sh discovery/scripts/check.sh
sh discovery/scripts/test-packet.sh
```

`scripts/test_python.sh` runs every other Python test. It finds tracked
`test_*.py` files outside `research/` and runs each one separately, so
`git add` a new test file before running it. Tests import from the repository
root, for example `from quant.qr003 import paired`.

## Replay a synthetic disconnect

From the repository root with `LAB_FIRST_WINDOW` and `LAB_LAST_WINDOW` unset:

```sh
cargo run --locked --offline -- lab backtest lab/demo lab/demo/config.json
cargo run --locked --offline -- lab export lab/demo lab/demo/config.json
```

The [fixture](lab/demo/) contains nine hand-constructed events. At second
1200 the simulated buyer sees both books. A disconnect coincides with order
arrival 100 ms later. The simulator drops that order and ignores a one-cent
offer sent as a delta before a snapshot. At 1202 only Up has recovered.
At 1203 Down recovers too. The second order fills at 50 cents per share.

Expect two eligible CSV rows (1200 and 1203 seconds), one dropped order,
one ignored delta, two evaluations missing books, and one fill. The synthetic
resolution pays $10 on 10 shares costing $5 plus a $0.125 fee. The table
rounds the $4.875 difference to +4.88. This is a check of replay arithmetic.
All inputs, including the event labeled as an official result, are invented.

To see why each order did or didn't fill, in plain words:

```sh
cargo run --locked --offline -- lab explain lab/demo lab/demo/config.json --market 1200
```

Add `--order 2 --predict` to see an order only up to the moment it is sent, and guess what happens next.

See the [platform backlog](docs/PLATFORM_BACKLOG.md), [lab notes](docs/LAB.md)
and [research notes](docs/RESEARCH.md) for capabilities and limitations.

## Audit the inputs

```sh
cargo run --locked --offline -- lab audit lab/demo lab/demo/config.json
```

The demo uses the legacy format, so expect `legacy_unverified`. The
[session integrity guide](docs/tickets/P-06-integrity.md) covers sequence
checks, manifest fields, compatibility and private retention.

## Interrupted lab recordings

On Linux and macOS, press Ctrl-C once and wait for the lab recorder to exit.
Stopping the machine (SIGTERM) or closing the terminal (SIGHUP) does the same, unless
you started it with `nohup`, which keeps it running after the terminal closes.
It asks feed workers to stop and finalize their files. An outstanding network
call may delay shutdown. A second Ctrl-C or SIGTERM quits at once and leaves
files cut off. Stopping early can leave outcomes unresolved.

Use strict replay first. For an older or abruptly interrupted session with a
truncated tail, preserve the original and explicitly request prefix recovery.
For example, with `DIR` set to the recording directory, run these offline:

```sh
cargo run --locked --offline -- lab audit --allow-incomplete "$DIR" lab/demo/config.json
cargo run --locked --offline -- lab backtest --allow-incomplete "$DIR" lab/demo/config.json
```

Use the study's actual config for analysis. Keep the audit beside any recovered
results. See the [recovery rules](docs/tickets/P-06-integrity.md#prefix-recovery)
for cutoffs, warnings, and errors that still stop replay.
