//! Compare the first day of real data with the saved results. Run `make fetch` first.
use auctions::{config::Config, fetch::Manifest, report};
use std::{fs, path::Path};

#[test]
fn p7_06_frozen_real_day_is_reproduced() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = Config::load(&root.join("config/study.toml")).unwrap();
    cfg.study.last_day = cfg.study.first_day;
    let (manifest, raw) = (root.join("data/manifest.json"), root.join("data/raw"));
    let m = Manifest::load(&manifest).unwrap();
    let have =
        [&cfg.study.delivery_table, &cfg.study.canonical_table].iter().all(|t| raw.join(t).join(format!("{}.parquet", cfg.study.first_day)).exists());
    if !have {
        assert!(std::env::var_os("AUCTIONS_REQUIRE_REAL").is_none(), "data/raw is missing; run `make fetch`");
        eprintln!("SKIPPED: data/raw is missing; run `make fetch`, then `make test-real`");
        return;
    }
    assert_eq!(m.network, "mainnet");
    let out = std::env::temp_dir().join(format!("auctions-real-{}", std::process::id()));
    report::report(&cfg, &manifest, &raw, &out, None, "historical").unwrap();
    for file in ["concentration.csv", "slot_waterfall.csv", "row_dispositions.csv"] {
        let want = fs::read_to_string(root.join("tests/fixtures/frozen-day").join(file)).unwrap();
        assert_eq!(fs::read_to_string(out.join(file)).unwrap(), want, "{file}");
    }
    fs::remove_dir_all(&out).unwrap();
}
