//! Recalculate the SQL totals from the raw Parquet columns in Rust.
//! Use separate queries and tables so a mistake in `sql/pipeline.sql` can show up here.
use crate::config::Config;
use crate::hist::{sql_str, Concentration, Day, Results, Wins, PERIOD};
use anyhow::{bail, Context, Result};
use duckdb::Connection;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

struct Row {
    slot: i64,
    relay: String,
    hash: String,
    key: String,
    /// `None` means the collector skipped this amount. A recorded zero is still a value.
    value: Option<i128>,
}

fn text(b: Option<Vec<u8>>) -> Option<String> {
    b.and_then(|b| String::from_utf8(b).ok())
}

fn hex_id(s: &str, digits: usize) -> bool {
    s.len() == digits + 2 && s.starts_with("0x") && s[2..].bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Little-endian 256-bit integer that must fit in a non-negative i128.
pub fn decode_wei(raw: &[u8]) -> Option<i128> {
    let (low, high) = raw.split_at_checked(16)?;
    if high.len() != 16 || high.iter().any(|b| *b != 0) {
        return None;
    }
    i128::try_from(u128::from_le_bytes(low.try_into().ok()?)).ok()
}

type Canon = BTreeMap<i64, BTreeSet<(String, String)>>;

fn slot_state(d: &Day, canon: &Canon, slot: i64) -> Result<String, String> {
    if !d.complete() {
        return Err("partition_missing".into());
    }
    let Some(rows) = canon.get(&slot) else { return Err("no_canonical_row".into()) };
    if rows.len() > 1 {
        return Err("conflicting_canonical_rows".into());
    }
    let hash = &rows.first().expect("nonempty set").1;
    if hash.is_empty() || hash.trim_start_matches("0x").bytes().all(|b| b == b'0') {
        return Err("no_execution_payload_hash".into());
    }
    Ok(hash.clone())
}

enum Slot {
    Win(String, Option<i128>),
    Lost(&'static str),
}

fn decide<'a>(rows: impl Iterator<Item = &'a Row>, hash: &str) -> Slot {
    let (mut any, mut keys, mut values) = (false, BTreeSet::new(), BTreeSet::new());
    for r in rows {
        any = true;
        if r.hash == hash {
            keys.insert(&r.key);
            values.extend(r.value);
        }
    }
    match (any, keys.len(), values.len()) {
        (false, ..) => Slot::Lost("no_delivery_observed"),
        (_, 0, _) => Slot::Lost("delivery_hash_mismatch"),
        (_, 1, 0 | 1) => Slot::Win((*keys.first().expect("one key")).clone(), values.first().copied()),
        (_, 1, _) => Slot::Lost("conflicting_value"),
        _ => Slot::Lost("conflicting_builder_key"),
    }
}

pub fn recompute(cfg: &Config, days: &[Day]) -> Result<Results> {
    let c = Connection::open_in_memory()?;
    let mut out = Results::default();
    let mut per_day = vec![];
    let mut relays = BTreeSet::from([String::new()]);
    for d in days {
        let canon = read_canonical(&c, d)?;
        let rows = read_deliveries(&c, cfg, d, &mut out)?;
        if d.complete() {
            relays.extend(rows.iter().map(|r| r.relay.clone()));
        }
        per_day.push((d, canon, rows));
    }
    for (d, canon, rows) in &per_day {
        let mut by_slot: HashMap<i64, Vec<&Row>> = HashMap::new();
        for r in rows {
            by_slot.entry(r.slot).or_default().push(r);
        }
        for slot in d.first_slot..=d.last_slot {
            let here = by_slot.get(&slot).map(Vec::as_slice).unwrap_or_default();
            let state = slot_state(d, canon, slot);
            for withheld in &relays {
                let decision = match &state {
                    Err(reason) => Err(reason.clone()),
                    Ok(hash) => Ok(decide(here.iter().copied().filter(|r| r.relay != *withheld), hash)),
                };
                if withheld.is_empty() {
                    settle_rows(&mut out, d, here, &state, &decision);
                }
                let status = match decision {
                    Err(reason) => reason,
                    Ok(Slot::Lost(reason)) => reason.into(),
                    Ok(Slot::Win(key, value)) => {
                        let w = out.builders.entry((withheld.clone(), d.day.clone(), key)).or_default();
                        add(w, Wins { wins: 1, valued_wins: value.is_some().into(), value_wei: value.unwrap_or(0) })?;
                        "win".into()
                    }
                };
                *out.slots.entry((withheld.clone(), d.day.clone(), status)).or_default() += 1;
            }
        }
    }
    concentrate(&mut out, days, &relays)?;
    Ok(out)
}

fn add(to: &mut Wins, x: Wins) -> Result<()> {
    to.wins += x.wins;
    to.valued_wins += x.valued_wins;
    to.value_wei = to.value_wei.checked_add(x.value_wei).context("wei total overflows i128")?;
    Ok(())
}

/// Give each remaining observation one reason and collect conflicting pairs of keys.
fn settle_rows(out: &mut Results, d: &Day, rows: &[&Row], state: &Result<String, String>, decision: &Result<Slot, String>) {
    let mut represented = false;
    let mut keys = BTreeSet::new();
    for r in rows {
        let reason = match (state, decision) {
            (Err(reason), _) | (_, Err(reason)) => reason.as_str(),
            (Ok(hash), _) if r.hash != *hash => "delivery_hash_mismatch",
            (_, Ok(Slot::Lost(reason))) => {
                keys.insert(&r.key);
                reason
            }
            (_, Ok(Slot::Win(..))) if !represented => {
                represented = true;
                "win"
            }
            _ => "agreeing_relay",
        };
        *out.dispositions.entry((d.day.clone(), reason.into())).or_default() += 1;
    }
    let keys: Vec<_> = keys.into_iter().collect();
    for (i, a) in keys.iter().enumerate() {
        for b in &keys[i + 1..] {
            *out.key_pairs.entry(((*a).clone(), (*b).clone())).or_default() += 1;
        }
    }
}

fn concentrate(out: &mut Results, days: &[Day], relays: &BTreeSet<String>) -> Result<()> {
    const NOT_USABLE: [&str; 3] = ["no_canonical_row", "conflicting_canonical_rows", "no_execution_payload_hash"];
    let complete: Vec<_> = days.iter().filter(|d| d.complete()).map(|d| d.day.as_str()).collect();
    for relay in relays {
        let mut periods: Vec<(&str, Vec<&str>)> = complete.iter().map(|d| (*d, vec![*d])).collect();
        if !complete.is_empty() {
            periods.push((PERIOD, complete.clone()));
        }
        for (name, members) in periods {
            let mut by_key: HashMap<&str, Wins> = HashMap::new();
            for ((r, day, key), w) in &out.builders {
                if r == relay && members.contains(&day.as_str()) {
                    add(by_key.entry(key).or_default(), *w)?;
                }
            }
            let mut c = Concentration::default();
            for ((r, day, status), n) in &out.slots {
                if r == relay && members.contains(&day.as_str()) && !NOT_USABLE.contains(&status.as_str()) {
                    c.usable += n;
                }
            }
            let mut wins: Vec<i64> = by_key.values().map(|w| w.wins).collect();
            wins.sort_unstable_by(|a, b| b.cmp(a));
            c.wins = wins.iter().sum();
            c.top1 = wins.iter().take(1).sum();
            c.top3 = wins.iter().take(3).sum();
            c.sum_squares = wins.iter().map(|w| i128::from(*w).pow(2)).sum();
            for w in by_key.values() {
                c.valued_wins += w.valued_wins;
                c.value_wei = c.value_wei.checked_add(w.value_wei).context("wei total overflows i128")?;
            }
            out.concentration.insert((relay.clone(), name.into()), c);
        }
    }
    Ok(())
}

fn read_canonical(c: &Connection, d: &Day) -> Result<Canon> {
    let mut canon = Canon::new();
    if let Some(p) = &d.canonical {
        let mut st = c.prepare(&format!("SELECT slot, block_root, execution_payload_block_hash FROM read_parquet('{}')", sql_str(p)?))?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            let root = text(r.get(1)?).context("canonical block_root is not text")?;
            canon.entry(r.get(0)?).or_default().insert((root, text(r.get(2)?).unwrap_or_default()));
        }
    }
    Ok(canon)
}

/// Read one day of deliveries and record why we dropped each duplicate or unusable row.
fn read_deliveries(c: &Connection, cfg: &Config, d: &Day, out: &mut Results) -> Result<Vec<Row>> {
    let Some(p) = &d.delivery else { return Ok(vec![]) };
    let mut st = c.prepare(&format!(
        "SELECT slot, relay_name, block_hash, builder_pubkey, value, meta_network_name, meta_client_version FROM read_parquet('{}')",
        sql_str(p)?
    ))?;
    let mut rows = st.query([])?;
    let mut drop = |reason: &str| *out.dispositions.entry((d.day.clone(), reason.into())).or_default() += 1;
    let (mut seen, mut recorded) = (HashMap::new(), HashSet::new());
    while let Some(r) = rows.next()? {
        if text(r.get(5)?).as_deref() != Some(&cfg.study.network) {
            drop("wrong_network");
            continue;
        }
        let fields =
            (r.get::<_, Option<i64>>(0)?, text(r.get(1)?), text(r.get(2)?), text(r.get(3)?), r.get::<_, Option<Vec<u8>>>(4)?, text(r.get(6)?));
        let (Some(slot), Some(relay), Some(hash), Some(key), Some(raw), Some(version)) = fields else {
            drop("malformed_field");
            continue;
        };
        if relay.is_empty() || !hex_id(&hash, 64) || !hex_id(&key, 96) || raw.len() != 32 {
            drop("malformed_field");
        } else if !(d.first_slot..=d.last_slot).contains(&slot) {
            drop("outside_partition_day");
        } else if let Some(wei) = decode_wei(&raw) {
            let unrecorded = cfg.study.value_unrecorded_client_versions.contains(&version);
            let id = (slot, relay, hash, key);
            if !unrecorded {
                recorded.insert(id.clone());
            }
            *seen.entry((id, (!unrecorded).then_some(wei))).or_insert(0i64) += 1;
        } else {
            drop("value_out_of_range");
        }
    }
    let mut kept = vec![];
    for ((id, value), copies) in seen {
        if value.is_none() && recorded.contains(&id) {
            (0..copies).for_each(|_| drop("unrecorded_value_superseded"));
            continue;
        }
        (1..copies).for_each(|_| drop("repeated_observation"));
        let (slot, relay, hash, key) = id;
        kept.push(Row { slot, relay, hash, key, value });
    }
    Ok(kept)
}

/// Report the first total where the two calculations disagree.
pub fn compare(sql: &Results, rust: &Results) -> Result<()> {
    fn diff<K: Ord + std::fmt::Debug, V: PartialEq + std::fmt::Debug>(name: &str, a: &BTreeMap<K, V>, b: &BTreeMap<K, V>) -> Result<()> {
        for k in a.keys().chain(b.keys()) {
            if a.get(k) != b.get(k) {
                bail!("SQL and Rust disagree on {name} {k:?}: {:?} vs {:?}", a.get(k), b.get(k));
            }
        }
        Ok(())
    }
    diff("dispositions", &sql.dispositions, &rust.dispositions)?;
    diff("slots", &sql.slots, &rust.slots)?;
    diff("builders", &sql.builders, &rust.builders)?;
    diff("concentration", &sql.concentration, &rust.concentration)?;
    diff("key_pairs", &sql.key_pairs, &rust.key_pairs)
}
