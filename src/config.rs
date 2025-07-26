use anyhow::{bail, ensure, Context, Result};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, path::Path};

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub study: Study,
    pub licence: Licence,
    #[serde(default)]
    pub excluded_tables: Vec<ExcludedTable>,
    pub sim: Sim,
    #[serde(skip)]
    pub sha256: String,
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Study {
    pub network: String,
    pub first_day: NaiveDate,
    pub last_day: NaiveDate,
    pub genesis_time: i64,
    pub base_url: String,
    pub delivery_table: String,
    pub canonical_table: String,
    pub question: String,
    pub value_unrecorded_client_versions: Vec<String>,
}

#[derive(Deserialize, Serialize, Clone, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Licence {
    pub data: String,
    pub url: String,
    pub source: String,
    pub attribution: String,
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct ExcludedTable {
    pub table: String,
    pub reason: String,
    pub leaves_unanswered: String,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Sim {
    pub primary_scenario: String,
    pub primary_outcome: String,
    pub small_builder: String,
    pub near_best_bps: u64,
    pub first_seed: u64,
    pub seeds: u64,
    pub slots_per_seed: u64,
    pub bootstrap_seed: u64,
    pub bootstrap_resamples: u64,
    pub confidence_bps: u64,
    pub common_value_max: u64,
    pub arrival_window_ms: u64,
    pub bid_cutoff_ms: u64,
    pub reserve: u64,
    pub hypotheses: Vec<String>,
    pub builders: Vec<Builder>,
    pub scenarios: Vec<Scenario>,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Builder {
    pub name: String,
    pub private_value_max: u64,
    pub shade_bps: u64,
    pub shade_noise_bps: u64,
    pub win_belief_bps: u64,
    pub second_price_margin_bps: u64,
}

#[derive(Deserialize, Serialize, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub entry_cost: u64,
    #[serde(default)]
    pub skip_bps: u64,
    #[serde(default)]
    pub coordinated: Vec<String>,
    pub uniform_shade_bps: Option<u64>,
}

pub fn days(first: NaiveDate, last: NaiveDate) -> Vec<NaiveDate> {
    first.iter_days().take_while(|d| *d <= last).collect()
}

fn plain_name(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("invalid {}", path.display()))
    }

    pub fn parse(text: &str) -> Result<Self> {
        let mut c: Config = toml::from_str(text)?;
        c.sha256 = hex(&Sha256::digest(text));
        let s = &c.study;
        ensure!(s.first_day <= s.last_day, "first_day is after last_day");
        ensure!((s.last_day - s.first_day).num_days() < 366, "period is longer than a year");
        for name in [&s.network, &s.delivery_table, &s.canonical_table].into_iter().chain(c.excluded_tables.iter().map(|t| &t.table)) {
            ensure!(plain_name(name), "network and table names use a-z, 0-9 and _ only: {name:?}");
        }
        c.sim.validate()?;
        Ok(c)
    }

    pub fn days(&self) -> Vec<NaiveDate> {
        days(self.study.first_day, self.study.last_day)
    }
}

impl Sim {
    fn validate(&self) -> Result<()> {
        ensure!(self.seeds > 0 && self.slots_per_seed > 0 && self.bootstrap_resamples > 0, "seeds, slots and resamples must be positive");
        ensure!(self.near_best_bps <= 10_000 && self.confidence_bps < 10_000, "a share exceeds 100%");
        ensure!(self.arrival_window_ms > 0, "arrival window is empty");
        // These caps keep every sum in the simulation far below 2^63.
        ensure!(self.seeds <= 100_000 && self.slots_per_seed <= 1_000_000, "run is too large");
        ensure!(self.common_value_max <= 1_000_000 && self.reserve <= 1_000_000, "values are too large");
        ensure!(self.primary_outcome == crate::sim::PRIMARY, "unknown primary outcome {}", self.primary_outcome);
        let names: BTreeSet<_> = self.builders.iter().map(|b| &b.name).collect();
        ensure!(names.len() == self.builders.len() && names.len() >= 2, "builders need at least two unique names");
        ensure!(self.builders.windows(2).all(|w| w[0].name < w[1].name), "list builders alphabetically: ties go to the first");
        ensure!(names.contains(&self.small_builder), "small_builder is not a builder");
        for b in &self.builders {
            ensure!(b.private_value_max <= 1_000_000, "values are too large");
            ensure!(
                b.shade_bps + b.shade_noise_bps <= 10_000 && b.win_belief_bps <= 10_000 && b.second_price_margin_bps <= 10_000,
                "{}: a share exceeds 100%",
                b.name
            );
        }
        let mut seen = BTreeSet::new();
        for s in &self.scenarios {
            ensure!(seen.insert(&s.name), "duplicate scenario {}", s.name);
            ensure!(s.skip_bps <= 10_000 && s.uniform_shade_bps.unwrap_or(0) <= 10_000, "{}: a share exceeds 100%", s.name);
            ensure!(s.entry_cost <= 1_000_000, "{}: entry cost is too large", s.name);
            ensure!(s.coordinated.is_empty() || s.coordinated.len() == 2 && s.coordinated[0] != s.coordinated[1], "{}: name two builders", s.name);
            if let Some(n) = s.coordinated.iter().find(|n| !names.contains(n)) {
                bail!("{}: unknown builder {n}", s.name);
            }
        }
        ensure!(seen.contains(&self.primary_scenario), "primary_scenario is not defined");
        Ok(())
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
