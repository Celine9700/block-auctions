//! Turns verified aggregates into JSON, CSV, Parquet and the dashboard data file.
use crate::config::{hex, Config, Licence};
use crate::fetch::{Entry, Manifest, Status};
use crate::hist::{self, count, sql_str, Concentration, Day, PERIOD};
use crate::{write_atomic, write_js, write_json, Ratio};
use anyhow::{ensure, Context, Result};
use duckdb::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::Path};

#[derive(Serialize, Deserialize)]
pub struct Historical {
    pub label: String,
    pub question: String,
    pub network: String,
    pub config_sha256: String,
    pub manifest_sha256: String,
    pub licence: Licence,
    pub days: Vec<DayRow>,
    /// Relays seen on complete days. An empty `withheld` field includes every relay.
    pub relays: Vec<RelayRow>,
    pub keys: Vec<String>,
    pub slots: Vec<SlotRow>,
    pub builders: Vec<BuilderRow>,
    pub concentration: Vec<ConcentrationRow>,
    pub dispositions: Vec<DispositionRow>,
    pub key_pairs: Vec<KeyPair>,
    pub top_key_bounds: Option<Bounds>,
    pub collectors: Vec<Collector>,
    pub partitions: Vec<Entry>,
}

#[derive(Serialize, Deserialize)]
pub struct DayRow {
    pub day: String,
    pub complete: bool,
    pub missing_tables: Vec<String>,
    pub calendar_slots: i64,
}

#[derive(Serialize, Deserialize)]
pub struct RelayRow {
    pub relay: String,
    pub observations: i64,
    pub with_recorded_value: i64,
}

#[derive(Serialize, Deserialize)]
pub struct SlotRow {
    pub withheld: String,
    pub day: String,
    pub status: String,
    pub slots: i64,
}

#[derive(Serialize, Deserialize)]
pub struct BuilderRow {
    pub withheld: String,
    pub day: String,
    /// Index into `keys`.
    pub key: usize,
    pub wins: i64,
    pub valued_wins: i64,
    pub value_wei: String,
}

#[derive(Serialize, Deserialize)]
pub struct ConcentrationRow {
    pub withheld: String,
    pub period: String,
    pub coverage: Ratio,
    pub top1: Ratio,
    pub top3: Ratio,
    pub hhi: Ratio,
    pub valued_wins: i64,
    pub value_wei: String,
}

#[derive(Serialize, Deserialize)]
pub struct DispositionRow {
    pub day: String,
    pub reason: String,
    pub rows: i64,
}

#[derive(Serialize, Deserialize)]
pub struct KeyPair {
    pub key_a: String,
    pub key_b: String,
    pub slots: i64,
}

/// Bounds on the leader's share if it won none or all of the disputed slots that name its key.
#[derive(Serialize, Deserialize)]
pub struct Bounds {
    pub key: String,
    pub quarantined: i64,
    pub quarantined_naming_key: i64,
    pub low: Ratio,
    pub high: Ratio,
}

#[derive(Serialize, Deserialize)]
pub struct Collector {
    pub version: String,
    pub rows: i64,
    pub zero_value_rows: i64,
    pub first_collected_utc: String,
    pub last_collected_utc: String,
}

fn conc_row(withheld: &str, period: &str, c: &Concentration) -> ConcentrationRow {
    let w = i128::from(c.wins);
    ConcentrationRow {
        withheld: withheld.into(),
        period: period.into(),
        coverage: Ratio::new(w, c.usable.into()),
        top1: Ratio::new(c.top1.into(), w),
        top3: Ratio::new(c.top3.into(), w),
        hhi: Ratio::new(c.sum_squares, w * w),
        valued_wins: c.valued_wins,
        value_wei: c.value_wei.to_string(),
    }
}

fn bounds(c: &Connection, r: &hist::Results) -> Result<Option<Bounds>> {
    let mut wins: BTreeMap<&str, i64> = BTreeMap::new();
    for ((withheld, _, key), w) in &r.builders {
        if withheld.is_empty() {
            *wins.entry(key).or_default() += w.wins;
        }
    }
    let Some((key, n)) = wins.iter().max_by_key(|(k, n)| (**n, std::cmp::Reverse(**k))) else { return Ok(None) };
    let all: i64 = wins.values().sum();
    let quarantined =
        count(c, "SELECT count(*) FROM slot_result WHERE withheld = '' AND status IN ('conflicting_builder_key', 'conflicting_value')")?;
    let naming: i64 = c.query_row(
        "SELECT count(DISTINCT (r.day, r.slot)) FROM slot_result r JOIN obs o USING (day, slot)
         WHERE r.withheld = '' AND r.status IN ('conflicting_builder_key', 'conflicting_value') AND o.block_hash = r.block_hash AND o.builder_key = ?",
        params![key], |x| x.get(0))?;
    let den = i128::from(all + quarantined);
    Ok(Some(Bounds {
        key: (*key).into(),
        quarantined,
        quarantined_naming_key: naming,
        low: Ratio::new((*n).into(), den),
        high: Ratio::new((n + naming).into(), den),
    }))
}

fn collectors(c: &Connection) -> Result<Vec<Collector>> {
    let mut st = c.prepare(
        "SELECT coalesce(version, '(none)'), count(*), count(*) FILTER (value_raw = repeat('\\x00', 32)::BLOB),
         strftime(min(collected), '%Y-%m-%dT%H:%M:%SZ'), strftime(max(collected), '%Y-%m-%dT%H:%M:%SZ')
         FROM raw_delivery GROUP BY 1 ORDER BY 1",
    )?;
    let rows = st.query_map([], |r| {
        Ok(Collector {
            version: r.get(0)?,
            rows: r.get(1)?,
            zero_value_rows: r.get(2)?,
            first_collected_utc: r.get(3)?,
            last_collected_utc: r.get(4)?,
        })
    })?;
    Ok(rows.collect::<duckdb::Result<_>>()?)
}

fn relays(c: &Connection) -> Result<Vec<RelayRow>> {
    let mut st = c.prepare("SELECT relay, count(*), count(value_wei) FROM obs JOIN calendar USING (day) WHERE complete GROUP BY 1 ORDER BY 1")?;
    let rows = st.query_map([], |r| Ok(RelayRow { relay: r.get(0)?, observations: r.get(1)?, with_recorded_value: r.get(2)? }))?;
    Ok(rows.collect::<duckdb::Result<_>>()?)
}

/// Write the analysis to `out`. The label distinguishes the historical data from the test fixture.
pub fn report(cfg: &Config, manifest_path: &Path, raw_dir: &Path, out: &Path, dashboard: Option<(&Path, &str)>, label: &str) -> Result<Historical> {
    let manifest = Manifest::load(manifest_path)?;
    let days = hist::resolve(cfg, &manifest, raw_dir)?;
    let (c, r) = hist::analyse(cfg, &days)?;
    check_totals(&c, &r)?;
    let mut keys: Vec<String> = r.builders.keys().map(|k| k.2.clone()).collect();
    keys.sort();
    keys.dedup();
    let h = Historical {
        label: label.into(),
        question: cfg.study.question.clone(),
        network: cfg.study.network.clone(),
        config_sha256: cfg.sha256.clone(),
        manifest_sha256: hex(&Sha256::digest(fs::read(manifest_path)?)),
        licence: manifest.licence.clone(),
        days: days.iter().map(|d| day_row(cfg, d)).collect(),
        relays: relays(&c)?,
        slots: r.slots.iter().map(|((w, d, s), n)| SlotRow { withheld: w.clone(), day: d.clone(), status: s.clone(), slots: *n }).collect(),
        builders: r
            .builders
            .iter()
            .map(|((w, d, k), v)| BuilderRow {
                withheld: w.clone(),
                day: d.clone(),
                key: keys.binary_search(k).expect("key was just collected"),
                wins: v.wins,
                valued_wins: v.valued_wins,
                value_wei: v.value_wei.to_string(),
            })
            .collect(),
        concentration: r.concentration.iter().map(|((w, p), v)| conc_row(w, p, v)).collect(),
        dispositions: r.dispositions.iter().map(|((d, s), n)| DispositionRow { day: d.clone(), reason: s.clone(), rows: *n }).collect(),
        key_pairs: {
            let mut v: Vec<_> = r.key_pairs.iter().map(|((a, b), n)| KeyPair { key_a: a.clone(), key_b: b.clone(), slots: *n }).collect();
            v.sort_by(|a, b| b.slots.cmp(&a.slots).then_with(|| (&a.key_a, &a.key_b).cmp(&(&b.key_a, &b.key_b))));
            v
        },
        top_key_bounds: bounds(&c, &r)?,
        collectors: collectors(&c)?,
        partitions: manifest.entries.into_iter().filter(|e| e.day >= cfg.study.first_day && e.day <= cfg.study.last_day).collect(),
        keys,
    };
    write_json(&out.join("historical.json"), &h)?;
    if let Some((path, name)) = dashboard {
        write_js(path, name, &h)?;
    }
    write_csvs(out, &h)?;
    export_rows(&c, out)?;
    Ok(h)
}

fn day_row(cfg: &Config, d: &Day) -> DayRow {
    let missing = [(&cfg.study.delivery_table, &d.delivery), (&cfg.study.canonical_table, &d.canonical)];
    DayRow {
        day: d.day.clone(),
        complete: d.complete(),
        missing_tables: missing.iter().filter(|(_, p)| p.is_none()).map(|(t, _)| (*t).clone()).collect(),
        calendar_slots: d.last_slot - d.first_slot + 1,
    }
}

/// Account for every delivery and calendar slot. Each win must have exactly one representative row.
fn check_totals(c: &Connection, r: &hist::Results) -> Result<()> {
    let raw = count(c, "SELECT count(*) FROM raw_delivery")?;
    let explained: i64 = r.dispositions.values().sum();
    ensure!(raw == explained, "{raw} delivery rows were read but {explained} have a disposition");
    let calendar = count(c, "SELECT coalesce(sum(last_slot - first_slot + 1), 0)::BIGINT FROM calendar")?;
    let slots: i64 = r.slots.iter().filter(|((w, ..), _)| w.is_empty()).map(|(_, n)| n).sum();
    ensure!(calendar == slots, "{calendar} calendar slots but {slots} have a status");
    let wins: i64 = r.builders.iter().filter(|((w, ..), _)| w.is_empty()).map(|(_, w)| w.wins).sum();
    let win_rows: i64 = r.dispositions.iter().filter(|((_, s), _)| s == "win").map(|(_, n)| n).sum();
    ensure!(wins == win_rows, "{wins} wins but {win_rows} representative rows");
    Ok(())
}

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.into()
    }
}

fn csv(path: &Path, head: &str, rows: impl Iterator<Item = Vec<String>>) -> Result<()> {
    let mut t = format!("{head}\n");
    for r in rows {
        t.push_str(&r.iter().map(|f| csv_field(f)).collect::<Vec<_>>().join(","));
        t.push('\n');
    }
    write_atomic(path, t.as_bytes())
}

fn write_csvs(out: &Path, h: &Historical) -> Result<()> {
    let none = |s: &str| if s.is_empty() { "(none)".to_owned() } else { s.to_owned() };
    csv(
        &out.join("concentration.csv"),
        "withheld_relay,period,usable_slots,wins,top1_wins,top3_wins,sum_squared_wins,wins_with_recorded_value,recorded_value_wei",
        h.concentration
            .iter()
            .map(|r| {
                vec![
                    none(&r.withheld),
                    r.period.clone(),
                    r.coverage.den.clone(),
                    r.coverage.num.clone(),
                    r.top1.num.clone(),
                    r.top3.num.clone(),
                    r.hhi.num.clone(),
                    r.valued_wins.to_string(),
                    r.value_wei.clone(),
                ]
            })
            .chain(h.days.iter().filter(|d| !d.complete).map(|d| {
                let mut row = vec!["(none)".into(), d.day.clone()];
                row.resize(9, "missing".into());
                row
            })),
    )?;
    csv(
        &out.join("builders.csv"),
        "withheld_relay,day,builder_key,wins,wins_with_recorded_value,recorded_value_wei",
        h.builders.iter().map(|b| {
            vec![none(&b.withheld), b.day.clone(), h.keys[b.key].clone(), b.wins.to_string(), b.valued_wins.to_string(), b.value_wei.clone()]
        }),
    )?;
    csv(
        &out.join("slot_waterfall.csv"),
        "withheld_relay,day,status,slots",
        h.slots.iter().map(|s| vec![none(&s.withheld), s.day.clone(), s.status.clone(), s.slots.to_string()]),
    )?;
    csv(
        &out.join("row_dispositions.csv"),
        "day,reason,rows",
        h.dispositions.iter().map(|d| vec![d.day.clone(), d.reason.clone(), d.rows.to_string()]),
    )
}

/// Export each slot and group the other delivery rows by the reason they did not count as wins.
fn export_rows(c: &Connection, out: &Path) -> Result<()> {
    for (name, query) in [
        ("slots.parquet", "SELECT day, slot, status, block_hash, builder_key, value_wei::VARCHAR AS value_wei, relay_count FROM slot_result WHERE withheld = '' ORDER BY slot"),
        ("exclusions.parquet", "SELECT day, slot, relay, block_hash, builder_key, reason, count(*) AS rows FROM disposition WHERE reason <> 'win' GROUP BY ALL ORDER BY ALL"),
    ] {
        let part = out.join(format!("{name}.part"));
        c.execute_batch(&format!("COPY ({query}) TO '{}' (FORMAT parquet, COMPRESSION zstd)", sql_str(&part)?))?;
        fs::rename(&part, out.join(name)).with_context(|| format!("publish {name}"))?;
    }
    Ok(())
}

pub fn find<'a>(h: &'a Historical, withheld: &str, period: &str) -> Option<&'a ConcentrationRow> {
    h.concentration.iter().find(|r| r.withheld == withheld && r.period == period)
}

/// Short text summary for the terminal.
pub fn summary(h: &Historical) -> String {
    let mut s = String::new();
    for d in &h.days {
        s += &match find(h, "", &d.day) {
            Some(r) => format!("{}  coverage {}/{}  top-1 {}/{}\n", d.day, r.coverage.num, r.coverage.den, r.top1.num, r.top1.den),
            None => format!("{}  MISSING: {}\n", d.day, d.missing_tables.join(", ")),
        };
    }
    if let Some(r) = find(h, "", PERIOD) {
        s += &format!(
            "{PERIOD}         coverage {}/{}  top-1 {}/{}  SQL = Rust on every aggregate\n",
            r.coverage.num, r.coverage.den, r.top1.num, r.top1.den
        );
    }
    let absent = h.partitions.iter().filter(|e| e.status == Status::Absent).count();
    s + &format!("absent partitions: {absent}\n")
}
