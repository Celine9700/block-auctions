use anyhow::{bail, ensure, Context, Result};
use auctions::{config::Config, fetch, note, report, sim, write_js, write_json};
use std::{collections::HashMap, path::PathBuf};

const USAGE: &str = "auctions <command> [--option value]
  fetch   --config config/study.toml --manifest data/manifest.json --raw data/raw
  report  --config .. --manifest .. --raw .. --out reports/historical [--first-day D --last-day D] [--dashboard dashboard/data/real.js --name real --label historical]
  sim     --config .. --out reports/synthetic [--dashboard dashboard/data/simulation.js]
  note    --historical reports/historical/historical.json --synthetic reports/synthetic/simulation.json --template reports/research-note.tmpl.md --out reports/research-note.md";

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let command = args.next().context(USAGE)?;
    let allowed: &[&str] = match command.as_str() {
        "fetch" => &["config", "manifest", "raw"],
        "report" => &["config", "first-day", "last-day", "manifest", "raw", "out", "dashboard", "name", "label"],
        "sim" => &["config", "out", "dashboard"],
        "note" => &["historical", "synthetic", "template", "out"],
        _ => bail!("{USAGE}"),
    };
    let mut opts = HashMap::new();
    while let Some(k) = args.next() {
        let name = k.strip_prefix("--").filter(|n| allowed.contains(n)).with_context(|| format!("unknown option {k}\n{USAGE}"))?.to_owned();
        let value = args.next().with_context(|| format!("{k} needs a value"))?;
        ensure!(opts.insert(name, value).is_none(), "{k} given twice");
    }
    let get = |k: &str, default: &str| opts.get(k).cloned().unwrap_or_else(|| default.to_owned());
    let path = |k: &str, default: &str| PathBuf::from(get(k, default));
    let config = || Config::load(&path("config", "config/study.toml"));
    let (manifest, raw) = (path("manifest", "data/manifest.json"), path("raw", "data/raw"));
    match command.as_str() {
        "fetch" => {
            for line in fetch::fetch(&config()?, &manifest, &raw)? {
                println!("{line}");
            }
        }
        "report" => {
            let js = opts.get("dashboard").map(PathBuf::from);
            let name = get("name", "real");
            let mut cfg = config()?;
            for (k, d) in [("first-day", &mut cfg.study.first_day), ("last-day", &mut cfg.study.last_day)] {
                if let Some(v) = opts.get(k) {
                    *d = v.parse().with_context(|| format!("--{k} {v} is not a date"))?;
                }
            }
            ensure!(cfg.study.first_day <= cfg.study.last_day, "--first-day is after --last-day");
            let h = report::report(
                &cfg,
                &manifest,
                &raw,
                &path("out", "reports/historical"),
                js.as_deref().map(|p| (p, name.as_str())),
                &get("label", "historical"),
            )?;
            print!("{}", report::summary(&h));
        }
        "sim" => {
            let cfg = config()?;
            let r = sim::run(&cfg.sim, &cfg.sha256)?;
            write_json(&path("out", "reports/synthetic").join("simulation.json"), &r)?;
            if let Some(p) = opts.get("dashboard") {
                write_js(&PathBuf::from(p), "simulation", &r)?;
            }
            for s in &r.scenarios {
                let p = &s.comparisons[0];
                println!(
                    "{:<18} {}: first {}/{}  second {}/{}  difference {:?} {:?}",
                    s.name, p.outcome, p.first_price.num, p.first_price.den, p.second_price.num, p.second_price.den, p.difference, p.interval
                );
            }
        }
        _ => note::render(
            &path("historical", "reports/historical/historical.json"),
            &path("synthetic", "reports/synthetic/simulation.json"),
            &path("template", "reports/research-note.tmpl.md"),
            &path("out", "reports/research-note.md"),
        )?,
    }
    Ok(())
}
