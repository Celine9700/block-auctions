//! Load the files listed in the manifest into DuckDB and read the totals from `sql/pipeline.sql`.
use crate::config::Config;
use crate::fetch::{matches_lock, partition_path, Manifest, Status};
use anyhow::{bail, ensure, Context, Result};
use chrono::NaiveDate;
use duckdb::{params, Connection};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub const PERIOD: &str = "ALL";
const DELIVERY_COLUMNS: &str = "slot UINTEGER, relay_name BLOB, block_hash BLOB, builder_pubkey BLOB, value BLOB, meta_network_name BLOB, meta_client_version BLOB, event_date_time TIMESTAMP WITH TIME ZONE";
const CANONICAL_COLUMNS: &str =
    "slot UINTEGER, slot_start_date_time UINTEGER, block_root BLOB, execution_payload_block_hash BLOB, meta_network_name BLOB";

/// One UTC day and the files that cover it. `None` is a recorded absence.
#[derive(Clone, Debug)]
pub struct Day {
    pub day: String,
    pub first_slot: i64,
    pub last_slot: i64,
    pub delivery: Option<PathBuf>,
    pub canonical: Option<PathBuf>,
}

impl Day {
    pub fn complete(&self) -> bool {
        self.delivery.is_some() && self.canonical.is_some()
    }
}

#[derive(PartialEq, Eq, Debug, Default, Clone, Copy)]
pub struct Wins {
    pub wins: i64,
    pub valued_wins: i64,
    pub value_wei: i128,
}

#[derive(PartialEq, Eq, Debug, Default, Clone, Copy)]
pub struct Concentration {
    pub usable: i64,
    pub wins: i64,
    pub top1: i64,
    pub top3: i64,
    pub sum_squares: i128,
    pub valued_wins: i64,
    pub value_wei: i128,
}

/// SQL and `audit` each compute these totals. They must agree exactly.
/// An empty relay key ("") includes all relays.
#[derive(PartialEq, Eq, Debug, Default)]
pub struct Results {
    pub dispositions: BTreeMap<(String, String), i64>,
    pub slots: BTreeMap<(String, String, String), i64>,
    pub builders: BTreeMap<(String, String, String), Wins>,
    pub concentration: BTreeMap<(String, String), Concentration>,
    pub key_pairs: BTreeMap<(String, String), i64>,
}

/// Slots whose start time falls inside the UTC day.
pub fn slot_range(genesis: i64, day: NaiveDate) -> (i64, i64) {
    let start = day.and_hms_opt(0, 0, 0).expect("midnight exists").and_utc().timestamp();
    let first = (start - genesis).div_euclid(12) + i64::from((start - genesis).rem_euclid(12) != 0);
    let last = (start + 86_400 - 1 - genesis).div_euclid(12);
    (first, last)
}

/// Find each day in the manifest. Reject unlisted files and any that have changed.
pub fn resolve(cfg: &Config, manifest: &Manifest, raw_dir: &Path) -> Result<Vec<Day>> {
    ensure!(manifest.network == cfg.study.network, "manifest is for network {}", manifest.network);
    let file = |table: &str, day| -> Result<Option<PathBuf>> {
        let e = manifest.find(table, day).with_context(|| format!("{table} {day} is not in the manifest; run `fetch`"))?;
        match e.status {
            Status::Absent => Ok(None),
            Status::Excluded => bail!("{table} is excluded by the manifest"),
            Status::Present => {
                let p = partition_path(raw_dir, table, day);
                ensure!(matches_lock(&p, e)?, "{} is missing or differs from the manifest; run `fetch`", p.display());
                Ok(Some(p))
            }
        }
    };
    cfg.days()
        .into_iter()
        .map(|d| {
            let (first_slot, last_slot) = slot_range(cfg.study.genesis_time, d);
            Ok(Day {
                day: d.to_string(),
                first_slot,
                last_slot,
                delivery: file(&cfg.study.delivery_table, d)?,
                canonical: file(&cfg.study.canonical_table, d)?,
            })
        })
        .collect()
}

pub fn sql_str(p: &Path) -> Result<String> {
    Ok(p.to_str().context("path is not UTF-8")?.replace('\'', "''"))
}

fn check_schema(c: &Connection, path: &Path, wanted: &str) -> Result<()> {
    let mut st = c.prepare(&format!("DESCRIBE SELECT * FROM read_parquet('{}')", sql_str(path)?))?;
    let have =
        st.query_map([], |r| Ok(format!("{} {}", r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.collect::<duckdb::Result<BTreeSet<_>>>()?;
    for col in wanted.split(", ") {
        ensure!(have.contains(col), "{}: expected column `{col}`", path.display());
    }
    Ok(())
}

pub fn count(c: &Connection, sql: &str) -> Result<i64> {
    c.query_row(sql, [], |r| r.get(0)).with_context(|| sql.to_owned())
}

/// Load the days and run the pipeline. The connection keeps the tables for exports.
pub fn run_sql(cfg: &Config, days: &[Day]) -> Result<Connection> {
    let c = Connection::open_in_memory()?;
    c.execute_batch(
        "SET TimeZone = 'UTC'; SET memory_limit = '2GB'; SET threads = 4;
         CREATE TABLE cfg(network VARCHAR);
         CREATE TABLE unrecorded(version VARCHAR);
         CREATE TABLE calendar(day VARCHAR, first_slot BIGINT, last_slot BIGINT, complete BOOLEAN);
         CREATE TABLE raw_delivery(day VARCHAR, slot BIGINT, relay VARCHAR, block_hash VARCHAR, builder_key VARCHAR,
                                   value_raw BLOB, network VARCHAR, version VARCHAR, collected TIMESTAMPTZ);
         CREATE TABLE raw_canonical(day VARCHAR, slot BIGINT, block_root VARCHAR, block_hash VARCHAR);",
    )?;
    c.execute("INSERT INTO cfg VALUES (?)", params![cfg.study.network])?;
    for v in &cfg.study.value_unrecorded_client_versions {
        c.execute("INSERT INTO unrecorded VALUES (?)", params![v])?;
    }
    for d in days {
        c.execute("INSERT INTO calendar VALUES (?, ?, ?, ?)", params![d.day, d.first_slot, d.last_slot, d.complete()])?;
        if let Some(p) = &d.delivery {
            check_schema(&c, p, DELIVERY_COLUMNS)?;
            c.execute(
                &format!(
                    "INSERT INTO raw_delivery SELECT ?, slot, decode(relay_name), decode(block_hash), decode(builder_pubkey), value,
                 decode(meta_network_name), decode(meta_client_version), event_date_time FROM read_parquet('{}')",
                    sql_str(p)?
                ),
                params![d.day],
            )?;
        }
        if let Some(p) = &d.canonical {
            load_canonical(&c, cfg, d, p)?;
        }
    }
    c.execute_batch(include_str!("../sql/pipeline.sql"))?;
    let bad = count(&c, "SELECT count(*) FROM norm WHERE is_unrecorded AND decoded <> 0")?;
    ensure!(bad == 0, "{bad} rows from a version listed in value_unrecorded_client_versions carry a nonzero value; the rule no longer holds");
    Ok(c)
}

/// The canonical rows determine coverage. Dropping a bad row could change the denominator, so stop here.
fn load_canonical(c: &Connection, cfg: &Config, d: &Day, p: &Path) -> Result<()> {
    check_schema(c, p, CANONICAL_COLUMNS)?;
    let src = format!("read_parquet('{}')", sql_str(p)?);
    let bad: i64 = c.query_row(
        &format!(
            "SELECT count(*) FROM {src} WHERE slot IS NULL OR slot NOT BETWEEN ? AND ? OR slot_start_date_time IS DISTINCT FROM ? + 12 * slot::BIGINT
             OR decode(meta_network_name) IS DISTINCT FROM ? OR NOT coalesce(regexp_full_match(decode(block_root), '0x[0-9a-f]{{64}}'), false)
             OR NOT regexp_full_match(decode(coalesce(execution_payload_block_hash, ''::BLOB)), '(0x[0-9a-f]{{64}})?')"
        ),
        params![d.first_slot, d.last_slot, cfg.study.genesis_time, cfg.study.network],
        |r| r.get(0),
    )?;
    ensure!(bad == 0, "{}: {bad} canonical rows fail validation (network, slot range, start time or hash format)", p.display());
    c.execute(
        &format!("INSERT INTO raw_canonical SELECT ?, slot, decode(block_root), decode(execution_payload_block_hash) FROM {src}"),
        params![d.day],
    )?;
    Ok(())
}

pub fn read_results(c: &Connection) -> Result<Results> {
    let mut out = Results::default();
    let mut st = c.prepare("SELECT day, reason, count(*) FROM disposition GROUP BY ALL")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        out.dispositions.insert((r.get(0)?, r.get(1)?), r.get(2)?);
    }
    let mut st = c.prepare("SELECT withheld, day, status, count(*) FROM slot_result GROUP BY ALL")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        out.slots.insert((r.get(0)?, r.get(1)?, r.get(2)?), r.get(3)?);
    }
    let mut st = c.prepare("SELECT withheld, day, builder_key, wins, valued_wins, value_wei FROM builder_day")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        let w = Wins { wins: r.get(3)?, valued_wins: r.get(4)?, value_wei: r.get(5)? };
        out.builders.insert((r.get(0)?, r.get(1)?, r.get(2)?), w);
    }
    let mut st = c.prepare("SELECT withheld, period, usable, wins, top1, top3, sum_squares, valued_wins, value_wei FROM concentration")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        let v = Concentration {
            usable: r.get(2)?,
            wins: r.get(3)?,
            top1: r.get(4)?,
            top3: r.get(5)?,
            sum_squares: r.get(6)?,
            valued_wins: r.get(7)?,
            value_wei: r.get(8)?,
        };
        out.concentration.insert((r.get(0)?, r.get(1)?), v);
    }
    let mut st = c.prepare("SELECT key_a, key_b, slots FROM key_pair")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        out.key_pairs.insert((r.get(0)?, r.get(1)?), r.get(2)?);
    }
    Ok(out)
}

/// Run the SQL and check every total against a fresh calculation in Rust before continuing.
pub fn analyse(cfg: &Config, days: &[Day]) -> Result<(Connection, Results)> {
    let c = run_sql(cfg, days)?;
    let sql = read_results(&c)?;
    let rust = crate::audit::recompute(cfg, days)?;
    crate::audit::compare(&sql, &rust)?;
    Ok((c, sql))
}
