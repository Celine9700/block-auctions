//! Offline tests. The task ID at the start of each name links it to the study plan.
use auctions::{
    audit,
    config::{Config, Scenario},
    fetch::{self, Manifest, Status},
    hist, note,
    operator::{self, Frac, Params},
    report,
    sim::{self, Rule},
    starter,
};
use chrono::NaiveDate;
use duckdb::Connection;
use std::{
    collections::HashMap,
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}
fn config() -> Config {
    Config::load(&root().join("config/study.toml")).unwrap()
}
fn day(d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2025, 3, d).unwrap()
}
/// Remove the temporary directory when it goes out of scope.
struct Temp(PathBuf);
impl Temp {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("auctions-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Temp(p)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// ---------- P7-01 ----------

#[test]
fn p7_01_rust_port_reproduces_every_slot_tie_and_total_of_the_javascript_model() {
    let js = "const {evaluate} = require('./Auction-study/model.js'); console.log(JSON.stringify([evaluate(), evaluate(true)]))";
    let out = Command::new("node").current_dir(root()).args(["-e", js]).output().expect("node is on PATH");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let js: [starter::Totals; 2] = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(js, [starter::evaluate(false), starter::evaluate(true)]);
    // Check against the original numbers. Two models can agree and still be wrong.
    let [all, limited] = js;
    assert_eq!((all.wins, all.first, all.second, all.realized, all.best), ([3, 4, 1], 965, 866, 1067, 1070));
    assert_eq!((limited.wins, limited.first, limited.second, limited.realized, limited.best), ([7, 0, 1], 916, 816, 1015, 1070));
    let tie = &all.rounds[7];
    assert_eq!((tie.winner, tie.first, tie.second, tie.realized, tie.best), (0, 119, 119, 134, 137));
}

fn f(n: i128, d: i128) -> Frac {
    Frac::new(n, d).unwrap()
}
fn operator(n: u32, m: u32, k: u32, [reward, loss, cost, false_alarm]: [Frac; 4]) -> (operator::Decision, operator::Decision) {
    operator::compare(&Params { n, m, k, reward, loss, cost, false_alarm }).unwrap()
}

#[test]
fn p7_01_operator_port_matches_exhaustive_samples_and_the_python_suite() {
    for n in 1u32..=8 {
        for m in 0..=n {
            for k in 0..=n {
                let draws: Vec<u32> = (0u32..1 << n).filter(|s| s.count_ones() == k).collect();
                let hits = draws.iter().filter(|s| *s & ((1 << m) - 1) != 0).count();
                assert_eq!(operator::detection(n, m, k).unwrap(), f(hits as i128, draws.len() as i128));
                let flags: usize = draws.iter().map(|s| if s & ((1 << m) - 1) != 0 { 4 } else { 1 }).sum();
                let (_, d) = operator(n, m, k, [f(6, 1), f(10, 1), f(3, 1), f(1, 4)]);
                assert_eq!(d.low, f(6 * 4 * draws.len() as i128 - 10 * flags as i128, 4 * draws.len() as i128));
                assert_eq!(d.reliable, f(1, 2));
            }
        }
    }
    for k in 0..=10 {
        let (fixed, d) = operator(100, 10, k, [f(6, 1), f(10, 1), f(3, 1), f(1, 50)]);
        assert_eq!(fixed.choices, ["low"]);
        assert_eq!((d.choices.as_slice(), d.participation), (&[if k < 4 { "low" } else { "reliable" }][..], "yes"));
        let (_, costly) = operator(100, 10, k, [f(6, 1), f(10, 1), f(6, 1), f(1, 50)]);
        assert_eq!(costly.choices, [if k < 9 { "low" } else { "abstain" }], "k = {k}");
    }
    for (c, want) in [(3, vec!["reliable"]), (4, vec!["reliable", "low"]), (5, vec!["low"])] {
        assert_eq!(operator(2, 1, 1, [f(10, 1), f(10, 1), f(c, 1), f(1, 5)]).1.choices, want);
    }
    let (fixed, d) = operator(2, 1, 2, [f(1, 1), f(4, 1), f(2, 1), f(0, 1)]);
    assert_eq!((fixed.participation, d.choices, d.participation), ("yes", vec!["abstain"], "no"));
    assert_eq!(operator(2, 1, 2, [f(2, 1), f(4, 1), f(2, 1), f(0, 1)]).1.participation, "optional");
    assert_eq!(operator(1, 0, 0, [f(0, 1); 4]).1.choices, ["reliable", "low", "abstain"]);
    for (n, m, k) in [(0, 0, 0), (1, 2, 1), (1, 1, 2)] {
        assert!(operator::detection(n, m, k).is_err());
    }
    for p in [[f(-1, 1), f(1, 1), f(1, 1), f(0, 1)], [f(1, 1), f(1, 1), f(1, 1), f(11, 10)]] {
        assert!(operator::compare(&Params { n: 2, m: 1, k: 1, reward: p[0], loss: p[1], cost: p[2], false_alarm: p[3] }).is_err());
    }
}

#[test]
fn p7_01_config_rejects_unknown_fields_and_inconsistent_values() {
    let good = fs::read_to_string(root().join("config/study.toml")).unwrap();
    assert!(Config::parse(&good).is_ok());
    for (from, to) in [
        ("small_builder = \"Echo\"", "small_builder = \"Nobody\""),
        ("first_day = \"2025-03-10\"", "first_day = \"2025-03-20\""),
        ("near_best_bps = 9500", "near_best_bps = 10001"),
        ("network = \"mainnet\"", "network = \"main'net\""),
        ("seeds = 200", "seeds = 200\nextra = 1"),
        ("name = \"Bravo\"", "name = \"Zulu\""),
    ] {
        assert!(good.contains(from));
        assert!(Config::parse(&good.replacen(from, to, 1)).is_err(), "accepted {to}");
    }
}

// ---------- P7-02 ----------

#[derive(Clone)]
enum Reply {
    Ok(Vec<u8>),
    /// Promise the full file, then close the connection halfway through.
    Cut(Vec<u8>),
    Code(u16),
    /// Send half the file and wait so the test can kill the client during the download.
    Stall(Vec<u8>),
}
type Site = Arc<Mutex<HashMap<String, Vec<Reply>>>>;

/// Count GETs and serve each path's replies in order. Repeat the last reply once the queue runs out.
fn serve(site: Site) -> (String, Arc<Mutex<usize>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let hits = Arc::new(Mutex::new(0));
    let seen = hits.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let (mut req, mut b) = (Vec::new(), [0u8; 1024]);
            while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                match s.read(&mut b) {
                    Ok(n) if n > 0 => req.extend_from_slice(&b[..n]),
                    _ => break,
                }
            }
            let text = String::from_utf8_lossy(&req).into_owned();
            let mut line = text.split(' ');
            let (method, path) = (line.next().unwrap_or(""), line.next().unwrap_or(""));
            let reply = if method == "HEAD" {
                Reply::Code(404)
            } else {
                *seen.lock().unwrap() += 1;
                let mut site = site.lock().unwrap();
                match site.get_mut(path) {
                    Some(q) if q.len() > 1 => q.remove(0),
                    Some(q) => q[0].clone(),
                    None => Reply::Code(404),
                }
            };
            let (code, body, send) = match &reply {
                Reply::Ok(b) => (200, b.as_slice(), b.len()),
                Reply::Cut(b) | Reply::Stall(b) => (200, b.as_slice(), b.len() / 2),
                Reply::Code(c) => (*c, &[][..], 0),
            };
            let _ = write!(s, "HTTP/1.1 {code} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = s.write_all(&body[..send]);
            if matches!(reply, Reply::Stall(_)) {
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(60));
                    drop(s);
                });
            }
        }
    });
    (base, hits)
}

fn parquet_like(tag: &str) -> Vec<u8> {
    format!("PAR1{}PAR1", tag.repeat(5000)).into_bytes()
}

#[test]
fn p7_02_fetch_resumes_verifies_checksums_and_records_absent_partitions() {
    let t = Temp::new("fetch");
    let mut cfg = config();
    (cfg.study.first_day, cfg.study.last_day) = (day(10), day(11));
    let at = |table: &str, d: u32| format!("/{table}/2025/3/{d}.parquet");
    let (del, can) = (cfg.study.delivery_table.clone(), cfg.study.canonical_table.clone());
    let site: Site = Arc::new(Mutex::new(HashMap::from([
        (at(&del, 10), vec![Reply::Cut(parquet_like("a")), Reply::Ok(parquet_like("a"))]),
        (at(&can, 10), vec![Reply::Ok(parquet_like("b"))]),
        // On March 11 the delivery file is missing, but the canonical file just has a server error.
        (at(&can, 11), vec![Reply::Code(503)]),
    ])));
    let (base, hits) = serve(site.clone());
    cfg.study.base_url = base;
    let (manifest, raw) = (t.0.join("manifest.json"), t.0.join("raw"));
    let run = || fetch::fetch(&cfg, &manifest, &raw);

    // A 503 stops this run. Only the 404 belongs in the manifest as missing.
    let e = format!("{:#}", run().unwrap_err());
    assert!(e.contains("503"), "{e}");
    let m = Manifest::load(&manifest).unwrap();
    assert_eq!(m.find(&del, day(10)).unwrap().status, Status::Present, "the truncated first reply was retried");
    assert_eq!(m.find(&del, day(11)).unwrap().status, Status::Absent);
    assert!(m.find(&can, day(11)).is_none());

    // Try the failed and missing files again. Keep the two downloads that finished.
    site.lock().unwrap().insert(at(&can, 11), vec![Reply::Ok(parquet_like("d"))]);
    let before = *hits.lock().unwrap();
    let log = run().unwrap();
    assert_eq!(log.iter().filter(|l| l.contains("verified local copy")).count(), 2, "{log:?}");
    assert_eq!(*hits.lock().unwrap() - before, 2, "only the failed and the absent partition are requested");
    let locked = fs::read(&manifest).unwrap();
    run().unwrap();
    assert_eq!(locked, fs::read(&manifest).unwrap(), "a repeated fetch does not change the manifest");

    // Replace a damaged local copy with one that matches the manifest.
    let file = fetch::partition_path(&raw, &can, day(10));
    fs::write(&file, b"PAR1 damaged PAR1").unwrap();
    run().unwrap();
    assert_eq!(fs::read(&file).unwrap(), parquet_like("b"));

    // If the server sends different bytes, discard the download.
    fs::remove_file(&file).unwrap();
    site.lock().unwrap().insert(at(&can, 10), vec![Reply::Ok(parquet_like("X"))]);
    assert!(run().unwrap_err().to_string().contains("differ from the manifest"));
    assert!(!file.exists() && !file.with_extension("parquet.part").exists());
    site.lock().unwrap().insert(at(&can, 10), vec![Reply::Ok(parquet_like("b"))]);

    // Flag a file that turns up after we recorded it as missing.
    site.lock().unwrap().insert(at(&del, 11), vec![Reply::Ok(parquet_like("c"))]);
    assert!(run().unwrap_err().to_string().contains("now exists"));
    assert!(!fetch::partition_path(&raw, &del, day(11)).exists());
    assert_eq!(locked, fs::read(&manifest).unwrap());

    // Record why we skipped the table without downloading it.
    let x = m.find("mev_relay_bid_trace", day(10)).unwrap();
    assert_eq!(x.status, Status::Excluded);
    assert!(x.reason.as_ref().unwrap().contains("losing bids are unobserved"));
}

#[test]
fn p7_02_a_fetch_killed_mid_download_leaves_no_partial_partition_and_resumes() {
    let t = Temp::new("kill");
    let cfg = config();
    let (del, can) = (&cfg.study.delivery_table, &cfg.study.canonical_table);
    let (first, second) = (format!("/{del}/2025/3/10.parquet"), format!("/{can}/2025/3/10.parquet"));
    let site: Site = Arc::new(Mutex::new(HashMap::from([
        (first, vec![Reply::Ok(parquet_like("a"))]),
        (second, vec![Reply::Stall(parquet_like("b")), Reply::Ok(parquet_like("b"))]),
    ])));
    let (base, hits) = serve(site);
    let text = fs::read_to_string(root().join("config/study.toml")).unwrap();
    let config_path = t.0.join("study.toml");
    fs::write(&config_path, text.replace(&cfg.study.base_url, &base).replace("last_day = \"2025-03-16\"", "last_day = \"2025-03-10\"")).unwrap();
    let (manifest, raw) = (t.0.join("manifest.json"), t.0.join("raw"));
    let fetch = || {
        let mut c = Command::new(env!("CARGO_BIN_EXE_auctions"));
        c.arg("fetch").arg("--config").arg(&config_path).arg("--manifest").arg(&manifest).arg("--raw").arg(&raw);
        c
    };
    let file = fetch::partition_path(&raw, can, day(10));
    let part = file.with_extension("parquet.part");
    let mut child = fetch().spawn().unwrap();
    let started = std::time::Instant::now();
    while !fs::metadata(&part).is_ok_and(|m| m.len() > 0) {
        assert!(started.elapsed().as_secs() < 30 && child.try_wait().unwrap().is_none(), "the download never started");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    child.kill().unwrap(); // SIGKILL
    child.wait().unwrap();
    assert!(!file.exists(), "a partial file must not look finished");
    let m = Manifest::load(&manifest).unwrap();
    assert!(m.find(del, day(10)).is_some() && m.find(can, day(10)).is_none());
    assert!(fetch().status().unwrap().success());
    assert_eq!(fs::read(&file).unwrap(), parquet_like("b"));
    assert!(!part.exists());
    assert_eq!(*hits.lock().unwrap(), 3, "the finished partition is not downloaded again");
}

#[test]
fn p7_02_report_refuses_a_file_that_differs_from_the_manifest() {
    let t = Temp::new("tamper");
    let slice = root().join("tests/fixtures/slice");
    let (cfg, manifest) = (slice_config(), slice.join("manifest.json"));
    for e in Manifest::load(&manifest).unwrap().entries.iter().filter(|e| e.status == Status::Present) {
        let to = fetch::partition_path(&t.0, &e.table, e.day);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(fetch::partition_path(&slice, &e.table, e.day), &to).unwrap();
    }
    let m = Manifest::load(&manifest).unwrap();
    assert!(hist::resolve(&cfg, &m, &t.0).is_ok());
    let victim = fetch::partition_path(&t.0, &cfg.study.canonical_table, day(10));
    let mut bytes = fs::read(&victim).unwrap();
    bytes[100] ^= 1;
    fs::write(&victim, bytes).unwrap();
    assert!(hist::resolve(&cfg, &m, &t.0).unwrap_err().to_string().contains("differs from the manifest"));
}

// ---------- P7-03 ----------

const FIRST: i64 = 11_228_399; // first slot of 2025-03-10

struct Delivery {
    slot: i64,
    relay: &'static str,
    block: u8,
    key: u8,
    value: String, // SQL blob literal body, 32 little-endian bytes
    network: &'static str,
    version: &'static str,
}
fn wei(v: u128) -> String {
    let mut b = v.to_le_bytes().to_vec();
    b.resize(32, 0);
    b.iter().map(|x| format!("\\x{x:02X}")).collect()
}
fn d(offset: i64, relay: &'static str, block: u8, key: u8, value: u128) -> Delivery {
    Delivery { slot: FIRST + offset, relay, block, key, value: wei(value), network: "mainnet", version: "v1.7.2" }
}
fn hash(b: u8) -> String {
    format!("0x{}", format!("{b:02x}").repeat(32))
}
fn key(k: u8) -> String {
    format!("0x{}", format!("{k:02x}").repeat(48))
}

/// Write a synthetic day with the real Parquet types. Canonical rows use (offset, block, root).
fn synthetic_day(dir: &Path, deliveries: &[Delivery], canonical: &[(i64, Option<u8>, u8)]) -> hist::Day {
    let c = Connection::open_in_memory().unwrap();
    let mut sql = "CREATE TABLE d(slot UINTEGER, relay_name BLOB, block_hash BLOB, builder_pubkey BLOB, value BLOB, meta_network_name BLOB, meta_client_version BLOB, event_date_time TIMESTAMPTZ);
        CREATE TABLE c(slot UINTEGER, slot_start_date_time UINTEGER, block_root BLOB, execution_payload_block_hash BLOB, meta_network_name BLOB);".to_owned();
    for x in deliveries {
        sql += &format!(
            "INSERT INTO d VALUES ({}, '{}', '{}', '{}', '{}'::BLOB, '{}', '{}', '2025-03-10 00:00:00+00');",
            x.slot,
            x.relay,
            hash(x.block),
            key(x.key),
            x.value,
            x.network,
            x.version
        );
    }
    for (off, block, root) in canonical {
        let h = block.map_or("NULL".into(), |b| format!("'{}'", hash(b)));
        sql += &format!("INSERT INTO c VALUES ({0}, 1606824023 + 12 * {0}, '{1}', {h}, 'mainnet');", FIRST + off, hash(*root));
    }
    let (dp, cp) = (dir.join("d.parquet"), dir.join("c.parquet"));
    sql += &format!("COPY d TO '{}' (FORMAT parquet); COPY c TO '{}' (FORMAT parquet);", dp.display(), cp.display());
    c.execute_batch(&sql).unwrap();
    hist::Day { day: "2025-03-10".into(), first_slot: FIRST, last_slot: FIRST + 7199, delivery: Some(dp), canonical: Some(cp) }
}

fn rows(r: &hist::Results, reason: &str) -> i64 {
    r.dispositions.iter().filter(|((_, x), _)| x == reason).map(|(_, n)| n).sum()
}
fn slots(r: &hist::Results, withheld: &str, status: &str) -> i64 {
    r.slots.iter().filter(|((w, _, s), _)| w == withheld && s == status).map(|(_, n)| n).sum()
}

#[test]
fn p7_03_four_slot_fixture_gives_two_wins_half_coverage_and_a_reason_for_every_row() {
    let t = Temp::new("four");
    let big = 25_000_000_000_000_000_001u128; // above 2^64
    let day = synthetic_day(
        &t.0,
        &[d(0, "R1", 1, 1, big), d(0, "R2", 1, 1, big), d(1, "R1", 2, 2, 7), d(2, "R1", 3, 1, 5), d(2, "R2", 3, 2, 5)],
        &[(0, Some(1), 1), (1, Some(2), 2), (2, Some(3), 3), (3, Some(4), 4)],
    );
    let (_, r) = hist::analyse(&config(), &[day]).unwrap();
    let c = r.concentration[&(String::new(), "ALL".to_owned())];
    assert_eq!((c.wins, c.usable), (2, 4), "50% coverage");
    assert_eq!((c.sum_squares, c.top1, c.top3), (2, 1, 2), "sum of squared shares is 2/4 = 0.5");
    assert_eq!(c.value_wei, big as i128 + 7, "exact above 2^64");
    assert_eq!((slots(&r, "", "conflicting_builder_key"), slots(&r, "", "no_delivery_observed"), slots(&r, "", "no_canonical_row")), (1, 1, 7196));
    assert_eq!((rows(&r, "win"), rows(&r, "agreeing_relay"), rows(&r, "conflicting_builder_key")), (2, 1, 2));
    assert_eq!(r.dispositions.values().sum::<i64>(), 5);
    assert_eq!(r.key_pairs[&(key(1), key(2))], 1);
    // Without R2 the remaining relays agree, so we can count the win again.
    assert_eq!((slots(&r, "R2", "win"), slots(&r, "R1", "win")), (3, 2));
}

#[test]
fn p7_03_every_trap_in_real_data_has_its_own_reason_code() {
    let t = Temp::new("traps");
    let mut v = vec![
        d(0, "R1", 1, 1, 5),
        d(0, "R1", 1, 1, 5), // repeated by a second collector
        d(1, "R1", 2, 1, 5),
        d(1, "R2", 2, 1, 6), // same block, different amounts
        d(2, "R1", 9, 1, 5), // hash is not the canonical one
        d(3, "R1", 4, 1, 5), // no canonical row
        d(4, "R1", 5, 1, 5), // canonical block without payload
        d(5, "R1", 6, 1, 5), // two canonical versions of a slot
        d(6, "R1", 7, 1, 0), // placeholder zero, another collector has the value
        d(6, "R1", 7, 1, 8),
        d(7, "R1", 8, 3, 0),    // placeholder zero, no recorded value
        d(8, "R1", 10, 4, 0),   // a genuine zero from another collector
        d(9000, "R1", 1, 1, 5), // belongs to the next day
        d(9, "R1", 1, 1, 5),
        d(9, "R1", 1, 1, 5),
        d(9, "R1", 1, 1, 5),
    ];
    let unrecorded = "v1.0.24-5f6adb7";
    v[8].version = unrecorded;
    v[10].version = unrecorded;
    v[13].network = "holesky";
    v[14].value = wei(1u128 << 127);
    v[15].relay = "";
    let n = v.len() as i64;
    let canonical = [
        (0, Some(1), 1),
        (1, Some(2), 2),
        (2, Some(3), 3),
        (4, None, 5),
        (5, Some(6), 6),
        (5, Some(7), 7),
        (6, Some(7), 8),
        (6, Some(7), 8),
        (7, Some(8), 9),
        (8, Some(10), 10),
    ];
    let day = synthetic_day(&t.0, &v, &canonical);
    let (_, r) = hist::analyse(&config(), &[day]).unwrap();
    for (reason, want) in [
        ("win", 4),
        ("repeated_observation", 1),
        ("conflicting_value", 2),
        ("delivery_hash_mismatch", 1),
        ("no_canonical_row", 1),
        ("no_execution_payload_hash", 1),
        ("conflicting_canonical_rows", 1),
        ("unrecorded_value_superseded", 1),
        ("outside_partition_day", 1),
        ("wrong_network", 1),
        ("value_out_of_range", 1),
        ("malformed_field", 1),
    ] {
        assert_eq!(rows(&r, reason), want, "{reason}");
    }
    assert_eq!(r.dispositions.values().sum::<i64>(), n);
    let c = r.concentration[&(String::new(), "ALL".to_owned())];
    assert_eq!((c.wins, c.usable), (4, 6), "slots without a usable payload leave the denominator");
    assert_eq!((c.valued_wins, c.value_wei), (3, 13), "the unrecorded value is absent, not zero; the genuine zero counts");
}

#[test]
fn p7_03_the_unrecorded_zero_rule_stops_when_contradicted_and_bad_canonical_rows_stop_the_run() {
    let t = Temp::new("rule");
    let mut x = d(0, "R1", 1, 1, 5);
    x.version = "v1.0.24-5f6adb7";
    let day = synthetic_day(&t.0, &[x], &[(0, Some(1), 1)]);
    assert!(hist::run_sql(&config(), &[day]).unwrap_err().to_string().contains("no longer holds"));
    let day = synthetic_day(&t.0, &[], &[(8000, Some(1), 1)]);
    assert!(hist::run_sql(&config(), &[day]).unwrap_err().to_string().contains("fail validation"));
}

// ---------- P7-04 ----------

fn slice_config() -> Config {
    let mut c = config();
    (c.study.first_day, c.study.last_day) = (day(10), day(12));
    c
}

#[test]
fn p7_04_rust_recount_equals_sql_on_real_rows_and_shares_sum_to_one() {
    let slice = root().join("tests/fixtures/slice");
    let cfg = slice_config();
    let days = hist::resolve(&cfg, &Manifest::load(&slice.join("manifest.json")).unwrap(), &slice).unwrap();
    let c = hist::run_sql(&cfg, &days).unwrap();
    let mut sql = hist::read_results(&c).unwrap();
    let rust = audit::recompute(&cfg, &days).unwrap();
    audit::compare(&sql, &rust).unwrap();
    assert_eq!(sql, rust);
    let relays: Vec<_> = sql.concentration.keys().map(|k| &k.0).collect();
    assert!(relays.len() > 9, "several relays and periods are compared");
    for ((withheld, period), c) in &sql.concentration {
        let total: i64 = sql.builders.iter().filter(|((w, d, _), _)| w == withheld && (period == "ALL" || d == period)).map(|(_, w)| w.wins).sum();
        assert_eq!(total, c.wins, "shares of {withheld:?} {period} sum to one");
        assert!(c.wins > 0 && c.top1 <= c.top3 && c.top3 <= c.wins && c.wins <= c.usable);
        assert!(c.sum_squares <= i128::from(c.wins).pow(2));
    }
    // Change one count to make sure the comparison catches it.
    sql.builders.values_mut().next().unwrap().value_wei += 1;
    assert!(audit::compare(&sql, &rust).unwrap_err().to_string().contains("disagree on builders"));
}

#[test]
fn p7_04_wei_decoding_is_exact_and_bounded() {
    let mut raw = [0u8; 32];
    // The Ultra Sound relay's value for slot 11228399, as saved in Parquet.
    raw[..8].copy_from_slice(&[0x56, 0x1B, 0x86, 0x31, 0x28, 0x26, 0x38, 0x03]);
    assert_eq!(audit::decode_wei(&raw), Some(231_977_334_881_000_278));
    raw[..16].copy_from_slice(&i128::MAX.to_le_bytes());
    assert_eq!(audit::decode_wei(&raw), Some(i128::MAX));
    raw[15] = 0x80;
    assert_eq!(audit::decode_wei(&raw), None);
    raw[..16].fill(0);
    raw[16] = 1;
    assert_eq!(audit::decode_wei(&raw), None);
    assert_eq!(audit::decode_wei(&[0; 31]), None);
}

// ---------- P7-05 ----------

#[test]
fn p7_05_repricing_unchanged_bids_leaves_every_allocation_fixed() {
    let cfg = config().sim;
    let mut cheaper = 0;
    for sc in &cfg.scenarios {
        for i in 0..2000 {
            let (a, b) = (sim::slot(&cfg, sc, Rule::FirstPrice, 7, i), sim::slot(&cfg, sc, Rule::Repriced, 7, i));
            assert_eq!(a.bids, b.bids);
            match (sim::settle(&cfg, Rule::FirstPrice, &a.bids), sim::settle(&cfg, Rule::Repriced, &b.bids)) {
                (Some((w1, p1)), Some((w2, p2))) => {
                    assert_eq!(w1, w2);
                    assert!(p2 <= p1);
                    cheaper += u32::from(p2 < p1);
                }
                (None, None) => {}
                other => panic!("one rule sold and the other did not: {other:?}"),
            }
        }
    }
    assert!(cheaper > 1000, "the payment rule itself does differ");
}

#[test]
fn p7_05_paired_seeds_share_draws_and_reproduce() {
    let mut cfg = config().sim;
    (cfg.seeds, cfg.slots_per_seed, cfg.bootstrap_resamples) = (12, 200, 200);
    let run = |c: &_| serde_json::to_string(&sim::run(c, "x").unwrap().scenarios).unwrap();
    let first = run(&cfg);
    assert_eq!(first, run(&cfg), "same seeds, same bytes");
    let mut other = cfg.clone();
    other.first_seed = 1000;
    assert_ne!(first, run(&other));
    // Switching rules or scenarios should leave the private values alone.
    for i in 0..500 {
        let base = sim::slot(&cfg, &cfg.scenarios[0], Rule::FirstPrice, 3, i).values;
        for sc in &cfg.scenarios {
            for rule in [Rule::FirstPrice, Rule::SecondPrice, Rule::Repriced] {
                assert_eq!(base, sim::slot(&cfg, sc, rule, 3, i).values);
            }
        }
    }
}

#[test]
fn p7_05_scenarios_do_what_they_say_and_abstentions_stay_in_the_denominator() {
    let cfg = config().sim;
    let sc = |n: &str| cfg.scenarios.iter().find(|s| s.name == n).unwrap();
    let (base, cost) = (sim::run_seed(&cfg, sc("baseline"), Rule::SecondPrice, 1), sim::run_seed(&cfg, sc("entry_cost"), Rule::SecondPrice, 1));
    assert_eq!(base.near_best_slots, cost.near_best_slots, "entry cost cannot change who was near best");
    assert!(cost.near_best_abstentions > base.near_best_abstentions && cost.near_best_wins < base.near_best_wins);
    assert!(sim::run_seed(&cfg, sc("nonparticipation"), Rule::FirstPrice, 1).submitted_bids < base.submitted_bids);
    for i in 0..500 {
        let s = sim::slot(&cfg, sc("coordinated_pair"), Rule::FirstPrice, 1, i);
        assert!(s.bids[0].is_none() || s.bids[1].is_none(), "Alpha and Bravo met in slot {i}");
        // When everyone bids truthfully, a builder with the highest value wins.
        let t = sim::slot(&cfg, sc("baseline"), Rule::SecondPrice, 1, i);
        assert!(t.bids.iter().zip(&t.values).all(|(b, v)| b.is_none_or(|b| b == *v)));
    }
    // Nobody bids, nobody wins. The per-slot rates are still defined and equal to zero.
    let nobody = Scenario { name: "x".into(), skip_bps: 10_000, ..Default::default() };
    let t = sim::run_seed(&cfg, &nobody, Rule::FirstPrice, 1);
    assert_eq!((t.sold, t.payments, t.submitted_bids), (0, 0, 0));
    assert!(t.near_best_slots > 0 && t.near_best_abstentions == t.near_best_slots);
}

#[test]
fn p7_05_zero_denominators_are_undefined_not_zero() {
    let mut cfg = config().sim;
    (cfg.seeds, cfg.slots_per_seed, cfg.bootstrap_resamples, cfg.near_best_bps) = (3, 5, 50, 10_000);
    cfg.builders[4].private_value_max = 0; // Echo is never the best here
    cfg.common_value_max = 0;
    let r = sim::run(&cfg, "x").unwrap();
    let p = &r.scenarios[0].comparisons[0];
    assert_eq!(p.outcome, sim::PRIMARY);
    assert_eq!((p.first_price.value, p.difference, p.interval), (None, None, None));
    assert_eq!(p.seeds_with_zero_denominator, 3);
    assert_eq!(serde_json::to_value(p).unwrap()["difference"], serde_json::Value::Null);
}

// ---------- P7-06 ----------

#[test]
fn p7_06_offline_report_reproduces_the_frozen_slice_and_shows_the_missing_day() {
    let t = Temp::new("report");
    let slice = root().join("tests/fixtures/slice");
    let js = t.0.join("slice.js");
    let run = |out: &Path| report::report(&slice_config(), &slice.join("manifest.json"), &slice, out, Some((&js, "slice")), "fixture").unwrap();
    let h = run(&t.0.join("a"));
    run(&t.0.join("b"));
    for file in
        ["historical.json", "concentration.csv", "builders.csv", "slot_waterfall.csv", "row_dispositions.csv", "slots.parquet", "exclusions.parquet"]
    {
        assert_eq!(fs::read(t.0.join("a").join(file)).unwrap(), fs::read(t.0.join("b").join(file)).unwrap(), "{file} is reproducible");
    }
    let frozen = fs::read_to_string(root().join("tests/fixtures/slice/expected-concentration.csv")).unwrap();
    assert_eq!(fs::read_to_string(t.0.join("a/concentration.csv")).unwrap(), frozen);
    assert!(frozen.contains("(none),2025-03-12,missing,missing"), "the gap is written as missing, never as zero");
    let gap = h.days.iter().find(|d| d.day == "2025-03-12").unwrap();
    assert!(!gap.complete && gap.missing_tables == ["mev_relay_proposer_payload_delivered"]);
    assert!(report::find(&h, "", "2025-03-12").is_none());
    assert!(h.builders.iter().all(|b| b.day != "2025-03-12" && b.value_wei.parse::<i128>().is_ok()));
    // Check the dashboard's saved copy against the report we just built.
    assert_eq!(fs::read_to_string(&js).unwrap(), fs::read_to_string(root().join("dashboard/data/slice.js")).unwrap());
}

#[test]
fn p7_06_research_note_is_generated_and_has_no_hand_typed_results() {
    let t = Temp::new("note");
    let r = root();
    let out = t.0.join("note.md");
    let template = r.join("reports/research-note.tmpl.md");
    note::render(&r.join("reports/historical/historical.json"), &r.join("reports/synthetic/simulation.json"), &template, &out).unwrap();
    assert_eq!(fs::read_to_string(&out).unwrap(), fs::read_to_string(r.join("reports/research-note.md")).unwrap(), "run `make note`");
    let text = fs::read_to_string(&template).unwrap();
    for line in text.split("## Prior work").next().unwrap().lines() {
        let mut rest = line.trim_start_matches(|c: char| c.is_ascii_digit()).to_owned(); // list numbers
        while let (Some(a), Some(b)) = (rest.find("{{"), rest.find("}}")) {
            rest.replace_range(a..b + 2, "");
        }
        for name in ["P7-", "ERC-", "SHA-256", "Top-1", "Top-3", "top-1", "top-3", "256-bit"] {
            rest = rest.replace(name, "");
        }
        assert!(!rest.contains(|c: char| c.is_ascii_digit()), "hand-typed number in the template: {line}");
    }
    fs::write(t.0.join("bad.md"), "{{no.such.key}}").unwrap();
    assert!(
        note::render(&r.join("reports/historical/historical.json"), &r.join("reports/synthetic/simulation.json"), &t.0.join("bad.md"), &out).is_err()
    );
}
