//! Fill the research note's `{{key}}` placeholders from the two JSON reports.
use crate::fetch::Status;
use crate::hist::PERIOD;
use crate::report::{find, ConcentrationRow, Historical};
use crate::sim::{Paired, Rule, SimReport, PRIMARY};
use crate::{write_atomic, Ratio};
use anyhow::{bail, ensure, Context, Result};
use std::{collections::BTreeMap, fs, path::Path};

fn group(n: &str) -> String {
    let (sign, digits) = n.strip_prefix('-').map_or(("", n), |d| ("-", d));
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    format!("{sign}{out}")
}

fn int(n: i64) -> String {
    group(&n.to_string())
}

fn pct(r: &Ratio) -> String {
    r.value.map_or("undefined".into(), |v| format!("{:.2}%", 100.0 * v))
}

fn dec(r: &Ratio) -> String {
    r.value.map_or("undefined".into(), |v| format!("{v:.4}"))
}

/// Convert wei to ETH with integer math and truncate to two decimal places.
fn eth(wei: &str) -> Result<String> {
    let v: i128 = wei.parse()?;
    ensure!(v >= 0, "negative amount");
    let one = 10i128.pow(18);
    Ok(format!("{}.{:02}", group(&(v / one).to_string()), v % one / (one / 100)))
}

/// Show a sign unless the result rounds to zero. Nobody needs a negative zero.
fn signed(x: f64) -> String {
    let s = format!("{x:+.2}");
    if matches!(s.as_str(), "+0.00" | "-0.00") {
        "0.00".into()
    } else {
        s
    }
}

fn change(a: &Ratio, b: &Ratio) -> String {
    match (a.value, b.value) {
        (Some(a), Some(b)) => signed(100.0 * (a - b)),
        _ => "undefined".into(),
    }
}

fn short(key: &str) -> String {
    format!("`{}…{}`", &key[..10], &key[key.len() - 4..])
}

fn table(head: &[&str], rows: Vec<Vec<String>>) -> String {
    let mut s = format!("| {} |\n|{}", head.join(" | "), "---|".repeat(head.len()));
    for r in rows {
        s += &format!("\n| {} |", r.join(" | "));
    }
    s
}

fn sum_by<'a, T>(rows: impl Iterator<Item = &'a T>, name: impl Fn(&'a T) -> &'a str, n: fn(&T) -> i64) -> Vec<(String, i64)>
where
    T: 'a,
{
    let mut m: BTreeMap<String, i64> = BTreeMap::new();
    for r in rows {
        *m.entry(name(r).to_owned()).or_default() += n(r);
    }
    let mut v: Vec<_> = m.into_iter().collect();
    v.sort_by_key(|(k, n)| (std::cmp::Reverse(*n), k.clone()));
    v
}

type Values = BTreeMap<String, String>;

fn historical(h: &Historical, v: &mut Values) -> Result<()> {
    let mut set = |k: &str, x: String| v.insert(k.into(), x);
    let all = find(h, "", PERIOD).context("the report has no complete day")?;
    let complete: Vec<_> = h.days.iter().filter(|d| d.complete).collect();
    set("question", h.question.clone());
    set("days.first", h.days.first().context("no days")?.day.clone());
    set("days.last", h.days.last().context("no days")?.day.clone());
    set("days.count", h.days.len().to_string());
    set("days.complete", complete.len().to_string());
    set("licence.data", h.licence.data.clone());
    set("licence.url", h.licence.url.clone());
    set("licence.attribution", h.licence.attribution.clone());
    set("hash.config", h.config_sha256.clone());
    set("hash.manifest", h.manifest_sha256.clone());
    let present: Vec<_> = h.partitions.iter().filter(|e| e.status == Status::Present).collect();
    set("files.count", present.len().to_string());
    set("files.mb", format!("{:.1}", present.iter().filter_map(|e| e.bytes).sum::<u64>() as f64 / 1e6));
    set("files.absent", h.partitions.iter().filter(|e| e.status == Status::Absent).count().to_string());
    let excluded: Vec<_> = h.partitions.iter().filter(|e| e.status == Status::Excluded).collect();
    set("excluded.table", excluded.first().context("no excluded table")?.table.clone());
    set("excluded.gb", format!("{:.1}", excluded.iter().filter_map(|e| e.bytes).sum::<u64>() as f64 / 1e9));
    let period = |k: &str, r: &ConcentrationRow, set: &mut dyn FnMut(&str, String) -> Option<String>| -> Result<()> {
        set(&format!("{k}.coverage"), pct(&r.coverage));
        set(&format!("{k}.wins"), group(&r.coverage.num));
        set(&format!("{k}.usable"), group(&r.coverage.den));
        set(&format!("{k}.top1"), pct(&r.top1));
        set(&format!("{k}.top3"), pct(&r.top3));
        set(&format!("{k}.hhi"), dec(&r.hhi));
        set(&format!("{k}.valued"), int(r.valued_wins));
        set(&format!("{k}.unvalued"), int(r.coverage.num.parse::<i64>()? - r.valued_wins));
        set(&format!("{k}.eth"), eth(&r.value_wei)?);
        Ok(())
    };
    period("all", all, &mut set)?;
    period("day1", find(h, "", &h.days[0].day).context("the first day is missing")?, &mut set)?;

    let daily: Vec<_> = complete.iter().filter_map(|d| find(h, "", &d.day)).collect();
    for (k, f) in [("top1", (|r| &r.top1) as fn(&ConcentrationRow) -> &Ratio), ("coverage", |r| &r.coverage), ("hhi", |r| &r.hhi)] {
        let by = |a: &&&ConcentrationRow, b: &&&ConcentrationRow| f(a).value.unwrap_or(0.0).total_cmp(&f(b).value.unwrap_or(0.0));
        let show = if k == "hhi" { dec } else { pct };
        set(&format!("daily.{k}.min"), show(f(daily.iter().min_by(by).context("no days")?)));
        set(&format!("daily.{k}.max"), show(f(daily.iter().max_by(by).context("no days")?)));
    }
    set(
        "table.days",
        table(
            &["Day", "Usable slots", "Matched", "Coverage", "Top-1", "Top-3", "Sum of squared shares", "Recorded value (ETH)", "Wins with a value"],
            h.days
                .iter()
                .map(|d| {
                    Ok(match find(h, "", &d.day) {
                        Some(r) => vec![
                            d.day.clone(),
                            group(&r.coverage.den),
                            group(&r.coverage.num),
                            pct(&r.coverage),
                            pct(&r.top1),
                            pct(&r.top3),
                            dec(&r.hhi),
                            eth(&r.value_wei)?,
                            int(r.valued_wins),
                        ],
                        None => vec![
                            d.day.clone(),
                            "missing".into(),
                            "missing".into(),
                            "missing".into(),
                            "missing".into(),
                            "missing".into(),
                            "missing".into(),
                            "missing".into(),
                            "missing".into(),
                        ],
                    })
                })
                .collect::<Result<_>>()?,
        ),
    );

    let withheld: Vec<_> = h.relays.iter().filter_map(|r| find(h, &r.relay, PERIOD)).collect();
    let quarantined =
        |relay: &str| -> i64 { h.slots.iter().filter(|s| s.withheld == relay && s.status.starts_with("conflicting_builder")).map(|s| s.slots).sum() };
    let leader = |relay: &str| {
        let keys = sum_by(h.builders.iter().filter(|b| b.withheld == relay), |b| &h.keys[b.key], |b| b.wins);
        keys.first().map_or("none".into(), |k| short(&k.0))
    };
    set(
        "table.relays",
        table(
            &[
                "Withheld relay",
                "Coverage",
                "Change (points)",
                "Leading key",
                "Top-1",
                "Change (points)",
                "Top-3",
                "Change (points)",
                "Sum of squared shares",
                "Quarantined slots",
            ],
            std::iter::once(all)
                .chain(withheld.iter().copied())
                .map(|r| {
                    let delta = |x: &Ratio, base: &Ratio| if r.withheld.is_empty() { String::new() } else { change(x, base) };
                    let name = if r.withheld.is_empty() { "none".into() } else { r.withheld.clone() };
                    vec![
                        name,
                        pct(&r.coverage),
                        delta(&r.coverage, &all.coverage),
                        leader(&r.withheld),
                        pct(&r.top1),
                        delta(&r.top1, &all.top1),
                        pct(&r.top3),
                        delta(&r.top3, &all.top3),
                        dec(&r.hhi),
                        int(quarantined(&r.withheld)),
                    ]
                })
                .collect(),
        ),
    );
    let same = withheld.iter().filter(|r| leader(&r.withheld) == leader("")).count();
    set("relays.same_leader", format!("{same} of {}", withheld.len()));
    let moved = |r: &&&ConcentrationRow, f: fn(&ConcentrationRow) -> &Ratio| (f(r).value.unwrap_or(0.0) - f(all).value.unwrap_or(0.0)).abs();
    let top = withheld.iter().max_by(|a, b| moved(a, |r| &r.top1).total_cmp(&moved(b, |r| &r.top1))).context("no relays")?;
    set("worst.top1.relay", top.withheld.clone());
    set("worst.top1.change", change(&top.top1, &all.top1));
    set("worst.top1.value", pct(&top.top1));
    let cov = withheld.iter().max_by(|a, b| moved(a, |r| &r.coverage).total_cmp(&moved(b, |r| &r.coverage))).context("no relays")?;
    set("worst.coverage.relay", cov.withheld.clone());
    set("worst.coverage.change", change(&cov.coverage, &all.coverage));
    set("worst.coverage.value", pct(&cov.coverage));

    let slots = sum_by(h.slots.iter().filter(|s| s.withheld.is_empty()), |s| &s.status, |s| s.slots);
    let rows = sum_by(h.dispositions.iter(), |d| &d.reason, |d| d.rows);
    let total = |v: &[(String, i64)]| v.iter().map(|x| x.1).sum::<i64>();
    let named = |v: &[(String, i64)], k: &str| v.iter().find(|x| x.0 == k).map_or(0, |x| x.1);
    let share = |n: i64, t: i64| pct(&Ratio::new(n.into(), t.into()));
    set("slots.total", int(total(&slots)));
    set("rows.total", int(total(&rows)));
    let usable: i64 = all.coverage.den.parse()?;
    for k in ["conflicting_builder_key", "conflicting_value", "no_delivery_observed", "no_canonical_row", "delivery_hash_mismatch"] {
        set(&format!("slots.{k}"), int(named(&slots, k)));
        set(&format!("slots.{k}.share"), share(named(&slots, k), usable));
        set(&format!("rows.{k}"), int(named(&rows, k)));
    }
    set("table.slots", table(&["Slot outcome", "Slots"], slots.iter().map(|(k, n)| vec![format!("`{k}`"), int(*n)]).collect()));
    set("table.rows", table(&["Record outcome", "Records"], rows.iter().map(|(k, n)| vec![format!("`{k}`"), int(*n)]).collect()));

    let mut by_key: BTreeMap<usize, (i64, i64, i128)> = BTreeMap::new();
    for b in h.builders.iter().filter(|b| b.withheld.is_empty()) {
        let e = by_key.entry(b.key).or_default();
        *e = (e.0 + b.wins, e.1 + b.valued_wins, e.2 + b.value_wei.parse::<i128>()?);
    }
    let mut keys: Vec<_> = by_key.into_iter().collect();
    keys.sort_by_key(|(k, x)| (std::cmp::Reverse(x.0), *k));
    set("keys.count", keys.len().to_string());
    let wins: i64 = all.coverage.num.parse()?;
    set(
        "table.keys",
        table(
            &["Builder key", "Wins", "Share", "Recorded value (ETH)", "Wins with a value"],
            keys.iter()
                .take(10)
                .map(|(k, x)| Ok(vec![short(&h.keys[*k]), int(x.0), share(x.0, wins), eth(&x.2.to_string())?, int(x.1)]))
                .collect::<Result<_>>()?,
        ),
    );

    let b = h.top_key_bounds.as_ref().context("no wins")?;
    set("bounds.key", short(&b.key));
    set("bounds.quarantined", int(b.quarantined));
    set("bounds.naming", int(b.quarantined_naming_key));
    set("bounds.low", pct(&b.low));
    set("bounds.high", pct(&b.high));
    set("pairs.count", h.key_pairs.len().to_string());
    set(
        "table.pairs",
        table(
            &["Key A", "Key B", "Slots with both"],
            h.key_pairs.iter().take(5).map(|p| vec![short(&p.key_a), short(&p.key_b), int(p.slots)]).collect(),
        ),
    );

    set(
        "table.collectors",
        table(
            &["Collector version", "Records", "Records with value zero", "First collected (UTC)", "Last collected (UTC)"],
            h.collectors
                .iter()
                .map(|c| {
                    vec![format!("`{}`", c.version), int(c.rows), int(c.zero_value_rows), c.first_collected_utc.clone(), c.last_collected_utc.clone()]
                })
                .collect(),
        ),
    );
    set(
        "table.relay_values",
        table(
            &["Relay", "Distinct observations", "With a recorded value"],
            h.relays.iter().map(|r| vec![r.relay.clone(), int(r.observations), int(r.with_recorded_value)]).collect(),
        ),
    );
    let blind = h.relays.iter().filter(|r| r.with_recorded_value == 0).map(|r| r.relay.clone()).collect::<Vec<_>>();
    set("relays.never_valued", if blind.is_empty() { "none".into() } else { blind.join(" and ") });
    Ok(())
}

fn simulation(s: &SimReport, v: &mut Values) -> Result<()> {
    let mut set = |k: &str, x: String| v.insert(k.into(), x);
    let c = |k: &str| s.config.get(k).with_context(|| format!("simulation config lacks {k}"));
    let n = |k: &str| -> Result<i64> { c(k)?.as_i64().with_context(|| format!("{k} is not an integer")) };
    let text = |k: &str| -> Result<&str> { c(k)?.as_str().with_context(|| format!("{k} is not text")) };
    let bps = |k: &str| -> Result<String> { Ok(format!("{}%", n(k)? as f64 / 100.0)) };
    set("sim.seeds", int(n("seeds")?));
    set("sim.slots", int(n("slots_per_seed")?));
    set("sim.near", bps("near_best_bps")?);
    set("sim.confidence", bps("confidence_bps")?);
    set("sim.resamples", int(n("bootstrap_resamples")?));
    set("sim.small", text("small_builder")?.into());
    let primary = text("primary_scenario")?;
    set("sim.primary", primary.into());
    set(
        "sim.hypotheses",
        c("hypotheses")?
            .as_array()
            .context("hypotheses is not a list")?
            .iter()
            .filter_map(|h| h.as_str())
            .map(|h| format!("- {h}"))
            .collect::<Vec<_>>()
            .join("\n"),
    );
    let points = |x: f64| signed(100.0 * x);
    let interval = |p: &Paired, k: f64| p.interval.map_or("undefined".into(), |[a, b]| format!("{} to {}", signed(k * a), signed(k * b)));
    let row = |name: &str, p: &Paired, k: f64, show: fn(&Ratio) -> String| {
        vec![name.to_owned(), show(&p.first_price), show(&p.second_price), p.difference.map_or("undefined".into(), |d| signed(k * d)), interval(p, k)]
    };
    let get = |sc: &'_ crate::sim::ScenarioResult, o: &str| {
        sc.comparisons.iter().find(|p| p.outcome == o).cloned().with_context(|| format!("no outcome {o}"))
    };
    for sc in &s.scenarios {
        let p = get(sc, PRIMARY)?;
        set(&format!("sim.{}.first", sc.name), pct(&p.first_price));
        set(&format!("sim.{}.second", sc.name), pct(&p.second_price));
        set(&format!("sim.{}.difference", sc.name), p.difference.map_or("undefined".into(), points));
        set(&format!("sim.{}.interval", sc.name), interval(&p, 100.0));
        for (rule, k) in [(Rule::FirstPrice, "first"), (Rule::SecondPrice, "second")] {
            let t = &sc.totals[&rule];
            set(&format!("sim.{}.{k}.near", sc.name), group(&t.near_best_slots.to_string()));
            set(&format!("sim.{}.{k}.wins", sc.name), group(&t.near_best_wins.to_string()));
            set(&format!("sim.{}.{k}.abstained", sc.name), group(&t.near_best_abstentions.to_string()));
        }
    }
    let base = s.scenarios.iter().find(|x| x.name == primary).context("primary scenario is missing")?;
    set(
        "table.sim.primary",
        table(
            &["Scenario", "First price", "Second price", "Difference (points)", "Interval (points)"],
            s.scenarios
                .iter()
                .map(|sc| Ok(row(&format!("`{}`{}", sc.name, if sc.name == primary { " (primary)" } else { "" }), &get(sc, PRIMARY)?, 100.0, pct)))
                .collect::<Result<_>>()?,
        ),
    );
    let credits = |r: &Ratio| r.value.map_or("undefined".into(), |v| format!("{v:.2}"));
    let mut rows = vec![];
    for sc in &s.scenarios {
        rows.push(row(&format!("`{}` payment per slot (credits)", sc.name), &get(sc, "payment_per_slot")?, 1.0, credits));
        rows.push(row(&format!("`{}` participation (points)", sc.name), &get(sc, "participation_rate")?, 100.0, pct));
        rows.push(row(&format!("`{}` winning value over best eligible (points)", sc.name), &get(sc, "allocation_efficiency")?, 100.0, pct));
    }
    set("table.sim.secondary", table(&["Scenario and outcome", "First price", "Second price", "Difference", "Interval"], rows));
    let pay = |r: Rule| Ratio::new(base.totals[&r].payments.into(), base.totals[&r].slots.into());
    set("sim.repriced.payment", credits(&pay(Rule::Repriced)));
    set("sim.first.payment", credits(&pay(Rule::FirstPrice)));
    set("sim.second.payment", credits(&pay(Rule::SecondPrice)));
    Ok(())
}

pub fn render(historical_json: &Path, sim_json: &Path, template: &Path, out: &Path) -> Result<()> {
    let read = |p: &Path| fs::read_to_string(p).with_context(|| format!("read {}", p.display()));
    let h: Historical = serde_json::from_str(&read(historical_json)?)?;
    let s: SimReport = serde_json::from_str(&read(sim_json)?)?;
    ensure!(h.config_sha256 == s.config_sha256, "the two reports come from different configurations");
    ensure!(h.label == "historical" && s.label == "synthetic", "wrong report files");
    let mut values = Values::new();
    historical(&h, &mut values)?;
    simulation(&s, &mut values)?;
    let text = read(template)?;
    let mut done = String::new();
    let mut rest = text.as_str();
    while let Some(i) = rest.find("{{") {
        let j = rest[i..].find("}}").context("unclosed {{ in template")? + i;
        let key = &rest[i + 2..j];
        let Some(value) = values.get(key) else { bail!("template uses unknown value {{{{{key}}}}}") };
        done += &rest[..i];
        done += value;
        rest = &rest[j + 2..];
    }
    done += rest;
    write_atomic(out, done.as_bytes())
}
