# Ethereum block auctions: who won, and what if a relay is missing?

A reproducible study in two separate parts:

- **Historical (real mainnet data).** Which builder keys won the relay auctions from 10 to 16 March 2025, what the data cannot show, and how the answer changes when each relay is withheld.
- **Simulation (synthetic).** How a runner-up payment rule changes wins, participation and payments under stated bidding behaviour.

Read the results in [reports/research-note.md](reports/research-note.md), or open [dashboard/index.html](dashboard/index.html) in a browser (no server needed).

## Run

Needs Rust, Node 18+ and the prebuilt DuckDB 2.0.1 library: `DUCKDB_LIB_DIR`, `DUCKDB_INCLUDE_DIR` and `LD_LIBRARY_PATH` must point to it. On the project machine, `. ~/.local/seven-tools/env.sh` sets them.

```text
make setup      compile
make test       offline tests; also the frozen real day if data/raw is present
make demo       offline: fixture report and simulation for the dashboard
make study      download or verify ~25 MB, then rebuild every report, the note and the dashboard data
make test-real  fail unless 2025-03-10 is reproduced from the locked files
```

Without make: `cargo run -- fetch`, `report`, `sim` and `note`. Run with no arguments for the options.

## How it works

```text
config/study.toml ─┬─ fetch ── data/raw/*.parquet + data/manifest.json (size, SHA-256, absences)
                   │              │
                   │              ├─ sql/pipeline.sql (DuckDB) ─┐
                   │              └─ src/audit.rs (Rust)       ─┴─ must be equal ── reports/historical ─┐
                   └─ sim ── reports/synthetic ─────────────────────────────────────────────────────────┴─ note, dashboard
```

Every delivery record and every calendar slot ends with exactly one reason code. Counts are checked against the raw row and slot totals. Column meanings are in [reports/data-dictionary.md](reports/data-dictionary.md).

## Decisions

- **A zero amount from collector `v1.0.24-5f6adb7` means "not recorded".** All of its rows are zero, while later collectors saw positive amounts for the same deliveries. The rule names that version in the config, and the run stops if it is ever contradicted.
- **Conflicting keys are quarantined.** Relays name different keys for the same block in some slots. The note gives bounds for the leading key instead of picking one.
- **The manifest is a lock.** Changed upstream bytes, or a partition that appears after being recorded as absent, stop the fetch. Remove the manifest entry to accept a new version.
- **Amounts are exact.** Wei are 256-bit in the source, `HUGEINT` in SQL, `i128` in Rust and decimal text in JSON. Values of 2^127 wei or more are rejected with a reason.
- **No day-level confidence interval.** Seven neighbouring days are too few to resample. The note reports the daily range.

Deviations from the specification:

| Specification | Here | Why |
|---|---|---|
| Python, NumPy, pandas | Rust | Owner's language rule |
| `config/study.yml` | `config/study.toml` | The common Rust YAML crate is no longer maintained |
| Read `mev_relay_bid_trace` | Recorded as excluded | About 2.6 GB per day. Losing bids stay unobserved |
| Python operator suite runs in the project | Ported to Rust, same cases | No Python in the project. The original suite was run once in place |

## Acceptance

| Task | Tests | Status |
|---|---|---|
| P7-01 | `p7_01_*` (3), `Auction-study/model.test.js` | pass |
| P7-02 | `p7_02_*` (3), including a real `SIGKILL` during a download | pass |
| P7-03 | `p7_03_*` (3) | pass |
| P7-04 | `p7_04_*` (2) | pass |
| P7-05 | `p7_05_*` (4) | pass |
| P7-06 | `p7_06_*` (3), `dashboard/logic.test.js` | pass |
| P7-07 to P7-09 | extensions | not started |

## Limitations

- One week of 2025. Keys are not operators, and no grouping is applied.
- A slot without an observed delivery may be locally built or sold through a relay outside the dataset.
- Titan Relay amounts were never recorded, so ETH totals are incomplete.
- "Independent" means separate code for the same definitions. A wrong definition would pass both. Both use DuckDB to read Parquet.
- Simulated behaviour is stipulated, not fitted and not an equilibrium. The primary result follows from the shading assumption.
- The dashboard has no automated browser test. Its logic is tested in Node and its pages were checked by eye.

## Code licence

The original code is licensed under [Apache 2.0](LICENSE). The Xatu data has its own licence below.

## Data licence

Xatu dataset by [ethPandaOps](https://github.com/ethpandaops/xatu-data), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). `tests/fixtures/slice` holds selected columns of 400 slots plus 100 canonical rows, re-encoded. The reports are aggregates and filtered rows.
