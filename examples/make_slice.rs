//! Rebuild `tests/fixtures/slice` from the files in the manifest. Keep the study columns for
//! 400 slots across March 10–11, 2025, and leave out March 12 deliveries to test a missing day.
use anyhow::Result;
use auctions::{config::Config, fetch::*, write_json};
use chrono::NaiveDate;
use duckdb::Connection;
use std::path::Path;

fn main() -> Result<()> {
    let cfg = Config::load(Path::new("config/study.toml"))?;
    let real = Manifest::load(Path::new("data/manifest.json"))?;
    let out = Path::new("tests/fixtures/slice");
    let c = Connection::open_in_memory()?;
    c.execute_batch("SET TimeZone = 'UTC'")?;
    let mut m = Manifest { entries: vec![], ..real.clone() };
    for table in [&cfg.study.canonical_table, &cfg.study.delivery_table] {
        let cols = if *table == cfg.study.canonical_table {
            "slot, slot_start_date_time, block_root, execution_payload_block_hash, meta_network_name"
        } else {
            "slot, relay_name, block_hash, builder_pubkey, value, meta_network_name, meta_client_version, event_date_time"
        };
        for day in [10, 11].map(|d| NaiveDate::from_ymd_opt(2025, 3, d).expect("valid date")) {
            let e = real.find(table, day).expect("run `make fetch` first");
            let from = partition_path(Path::new("data/raw"), table, day);
            assert!(matches_lock(&from, e)?, "{} differs from the manifest", from.display());
            let to = partition_path(out, table, day);
            std::fs::create_dir_all(to.parent().expect("has parent"))?;
            c.execute_batch(&format!(
                "COPY (SELECT {cols} FROM read_parquet('{}') WHERE slot BETWEEN 11235400 AND 11235799 ORDER BY ALL) TO '{}' (FORMAT parquet, COMPRESSION zstd)",
                from.display(), to.display()))?;
            let (bytes, sha256) = sha256_file(&to)?;
            m.entries.push(Entry {
                bytes: Some(bytes),
                sha256: Some(sha256),
                etag: None,
                last_modified: None,
                reason: Some("slice of the real partition: slots 11235400 to 11235799".into()),
                ..e.clone()
            });
        }
        let day = NaiveDate::from_ymd_opt(2025, 3, 12).expect("valid date");
        let mut gap = real.find(table, day).expect("run `make fetch` first").clone();
        gap.reason = Some("left out of the fixture on purpose".into());
        if *table == cfg.study.delivery_table {
            gap = Entry { status: Status::Absent, bytes: None, sha256: None, etag: None, last_modified: None, ..gap };
        } else {
            let to = partition_path(out, table, day);
            c.execute_batch(&format!(
                "COPY (SELECT {cols} FROM read_parquet('{}') ORDER BY slot LIMIT 100) TO '{}' (FORMAT parquet, COMPRESSION zstd)",
                partition_path(Path::new("data/raw"), table, day).display(),
                to.display()
            ))?;
            let (bytes, sha256) = sha256_file(&to)?;
            gap = Entry { bytes: Some(bytes), sha256: Some(sha256), etag: None, last_modified: None, ..gap };
        }
        m.entries.push(gap);
    }
    write_json(&out.join("manifest.json"), &m)
}
