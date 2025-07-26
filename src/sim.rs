//! Run synthetic auctions in whole credits. Each draw depends only on the seed, slot,
//! builder and purpose. That keeps values, arrivals, shading noise and skip draws
//! the same across rules and scenarios.
use crate::config::{Scenario, Sim};
use crate::{starter::top_two, Ratio};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const PRIMARY: &str = "small_builder_near_best_win_rate";
const BPS: u64 = 10_000;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    /// Builders shade their bids. The winner pays its own bid.
    FirstPrice,
    /// Builders bid their true values. The winner pays the runner-up's bid.
    SecondPrice,
    /// Keep the first-price bids and change only the payment to the runner-up's bid.
    Repriced,
}

#[derive(Clone, Copy)]
enum Draw {
    Common = 1,
    Private,
    Arrival,
    Shade,
    Skip,
}

fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Uniform in 0..n. The multiply-shift bias is below n / 2^64.
fn uniform(key: [u64; 4], n: u64) -> u64 {
    let h = key.iter().fold(0, |h, k| mix(h ^ k));
    ((u128::from(h) * u128::from(n)) >> 64) as u64
}

pub struct Slot {
    pub values: Vec<u64>,
    /// `None` means the builder stayed out, skipped, arrived late or bid below the reserve.
    pub bids: Vec<Option<u64>>,
}

pub fn slot(cfg: &Sim, sc: &Scenario, rule: Rule, seed: u64, slot: u64) -> Slot {
    let draw = |b: usize, what: Draw, n: u64| uniform([seed, slot, b as u64, what as u64], n);
    let common = draw(0, Draw::Common, cfg.common_value_max + 1);
    let values: Vec<u64> = cfg.builders.iter().enumerate().map(|(i, b)| common + draw(i, Draw::Private, b.private_value_max + 1)).collect();
    let mut bids: Vec<Option<u64>> = cfg
        .builders
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let v = values[i];
            let (bid, margin) = if rule == Rule::SecondPrice {
                (v, v * b.second_price_margin_bps / BPS)
            } else {
                let share = sc
                    .uniform_shade_bps
                    .unwrap_or_else(|| (b.shade_bps + draw(i, Draw::Shade, 2 * b.shade_noise_bps + 1)).saturating_sub(b.shade_noise_bps));
                let shade = v * share / BPS;
                (v - shade, shade)
            };
            let enters = b.win_belief_bps * margin >= sc.entry_cost * BPS;
            let skips = draw(i, Draw::Skip, BPS) < sc.skip_bps;
            let late = draw(i, Draw::Arrival, cfg.arrival_window_ms) >= cfg.bid_cutoff_ms;
            (enters && !skips && !late && bid >= cfg.reserve).then_some(bid)
        })
        .collect();
    if let [a, b] = sc.coordinated.as_slice() {
        let at = |n: &String| cfg.builders.iter().position(|x| x.name == *n).expect("checked by Config");
        let (a, b) = (at(a), at(b));
        // If both partners bid, keep the one with the higher value. A lone bid stays in.
        if bids[a].is_some() && bids[b].is_some() {
            bids[if values[a] >= values[b] { b } else { a }] = None;
        }
    }
    Slot { values, bids }
}

/// Totals for one seed and one auction rule, in whole units.
#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
pub struct Totals {
    pub slots: u64,
    pub sold: u64,
    pub payments: u64,
    pub realized_value: u64,
    pub best_eligible_value: u64,
    pub builder_slots: u64,
    pub submitted_bids: u64,
    pub near_best_slots: u64,
    pub near_best_wins: u64,
    pub near_best_abstentions: u64,
    pub wins: Vec<u64>,
}

impl Totals {
    fn add(&self, o: &Totals) -> Totals {
        Totals {
            slots: self.slots + o.slots,
            sold: self.sold + o.sold,
            payments: self.payments + o.payments,
            realized_value: self.realized_value + o.realized_value,
            best_eligible_value: self.best_eligible_value + o.best_eligible_value,
            builder_slots: self.builder_slots + o.builder_slots,
            submitted_bids: self.submitted_bids + o.submitted_bids,
            near_best_slots: self.near_best_slots + o.near_best_slots,
            near_best_wins: self.near_best_wins + o.near_best_wins,
            near_best_abstentions: self.near_best_abstentions + o.near_best_abstentions,
            wins: self.wins.iter().zip(&o.wins).map(|(a, b)| a + b).collect(),
        }
    }
}

/// Return the winner and payment. With no runner-up, the second-price rules charge the reserve.
pub fn settle(cfg: &Sim, rule: Rule, bids: &[Option<u64>]) -> Option<(usize, u64)> {
    let (first, second) = top_two(bids);
    let w = first?;
    let paid = match rule {
        Rule::FirstPrice => bids[w]?,
        Rule::SecondPrice | Rule::Repriced => second.and_then(|s| bids[s]).unwrap_or(cfg.reserve),
    };
    Some((w, paid))
}

pub fn run_seed(cfg: &Sim, sc: &Scenario, rule: Rule, seed: u64) -> Totals {
    let small = cfg.builders.iter().position(|b| b.name == cfg.small_builder).expect("checked by Config");
    let mut t = Totals { wins: vec![0; cfg.builders.len()], slots: cfg.slots_per_seed, ..Default::default() };
    for i in 0..cfg.slots_per_seed {
        let s = slot(cfg, sc, rule, seed, i);
        let best = s.values.iter().copied().max().unwrap_or(0);
        let near = s.values[small] * BPS >= best * cfg.near_best_bps;
        t.best_eligible_value += best;
        t.builder_slots += s.bids.len() as u64;
        t.submitted_bids += s.bids.iter().flatten().count() as u64;
        t.near_best_slots += u64::from(near);
        t.near_best_abstentions += u64::from(near && s.bids[small].is_none());
        if let Some((w, paid)) = settle(cfg, rule, &s.bids) {
            t.sold += 1;
            t.payments += paid;
            t.realized_value += s.values[w];
            t.wins[w] += 1;
            t.near_best_wins += u64::from(near && w == small);
        }
    }
    t
}

type Part = fn(&Totals) -> u64;
/// (name, numerator, denominator). Denominators do not depend on the rule.
const OUTCOMES: [(&str, Part, Part); 5] = [
    (PRIMARY, |t| t.near_best_wins, |t| t.near_best_slots),
    ("participation_rate", |t| t.submitted_bids, |t| t.builder_slots),
    ("payment_per_slot", |t| t.payments, |t| t.slots),
    ("allocation_efficiency", |t| t.realized_value, |t| t.best_eligible_value),
    ("sold_slot_rate", |t| t.sold, |t| t.slots),
];

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Paired {
    pub outcome: String,
    pub first_price: Ratio,
    pub second_price: Ratio,
    /// Second price minus first price across all seeds. A zero denominator gives `null`.
    pub difference: Option<f64>,
    /// Percentile bootstrap over seeds.
    pub interval: Option<[f64; 2]>,
    pub seeds_with_zero_denominator: u64,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct ScenarioResult {
    pub name: String,
    pub description: String,
    pub totals: BTreeMap<Rule, Totals>,
    pub comparisons: Vec<Paired>,
    pub repricing_changed_winners: u64,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct SimReport {
    pub label: String,
    pub config_sha256: String,
    pub config: serde_json::Value,
    pub scenarios: Vec<ScenarioResult>,
}

fn paired(cfg: &Sim, name: &str, num: Part, den: Part, a: &[Totals], b: &[Totals]) -> Result<Paired> {
    let rows: Vec<(i128, i128, i128)> = a.iter().zip(b).map(|(x, y)| (num(x).into(), num(y).into(), den(x).into())).collect();
    ensure!(a.iter().zip(b).all(|(x, y)| den(x) == den(y)), "{name}: denominators differ between rules, pairing is broken");
    let total = rows.iter().fold((0, 0, 0), |t, r| (t.0 + r.0, t.1 + r.1, t.2 + r.2));
    let mut draws = vec![];
    for r in 0..cfg.bootstrap_resamples {
        let (mut d, mut n) = (0i128, 0i128);
        for i in 0..rows.len() as u64 {
            let row = rows[uniform([cfg.bootstrap_seed, r, i, 0], rows.len() as u64) as usize];
            d += row.1 - row.0;
            n += row.2;
        }
        if n != 0 {
            draws.push(d as f64 / n as f64);
        }
    }
    draws.sort_by(f64::total_cmp);
    let tail = (BPS - cfg.confidence_bps) as f64 / BPS as f64 / 2.0;
    // Dropping an undefined sample could narrow the interval, so leave the interval undefined too.
    let interval = (total.2 != 0 && draws.len() as u64 == cfg.bootstrap_resamples).then(|| {
        let last = (draws.len() - 1) as f64;
        [draws[(tail * last).floor() as usize], draws[((1.0 - tail) * last).ceil() as usize]]
    });
    Ok(Paired {
        outcome: name.into(),
        first_price: Ratio::new(total.0, total.2),
        second_price: Ratio::new(total.1, total.2),
        difference: Ratio::new(total.1 - total.0, total.2).value,
        interval,
        seeds_with_zero_denominator: rows.iter().filter(|r| r.2 == 0).count() as u64,
    })
}

pub fn run(cfg: &Sim, config_sha256: &str) -> Result<SimReport> {
    let seeds: Vec<u64> = (cfg.first_seed..).take(cfg.seeds as usize).collect();
    let scenarios = cfg
        .scenarios
        .iter()
        .map(|sc| {
            let all = |rule| -> Vec<Totals> { seeds.iter().map(|s| run_seed(cfg, sc, rule, *s)).collect() };
            let (first, second, repriced) = (all(Rule::FirstPrice), all(Rule::SecondPrice), all(Rule::Repriced));
            let changed = first.iter().zip(&repriced).filter(|(a, b)| a.wins != b.wins || a.realized_value != b.realized_value).count() as u64;
            ensure!(changed == 0, "{}: repricing unchanged bids moved the allocation", sc.name);
            let pool = |v: &[Totals]| v.iter().skip(1).fold(v[0].clone(), |t, x| t.add(x));
            Ok(ScenarioResult {
                name: sc.name.clone(),
                description: sc.description.clone(),
                comparisons: OUTCOMES.iter().map(|(n, a, b)| paired(cfg, n, *a, *b, &first, &second)).collect::<Result<_>>()?,
                totals: BTreeMap::from([(Rule::FirstPrice, pool(&first)), (Rule::SecondPrice, pool(&second)), (Rule::Repriced, pool(&repriced))]),
                repricing_changed_winners: changed,
            })
        })
        .collect::<Result<_>>()?;
    Ok(SimReport {
        label: "synthetic".into(),
        config_sha256: config_sha256.into(),
        config: serde_json::to_value(cfg).context("serialise simulation config")?,
        scenarios,
    })
}
