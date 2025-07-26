//! Download one day at a time. A rerun can reuse each file whose size and checksum
//! match the manifest. Once recorded, the file must stay byte-for-byte identical.
use crate::config::{hex, Config, Licence};
use anyhow::{bail, ensure, Context, Result};
use chrono::{Datelike, NaiveDate, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

const MAX_PARTITION_BYTES: u64 = 256 << 20;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Present,
    Absent,
    Excluded,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub table: String,
    pub day: NaiveDate,
    pub url: String,
    pub status: Status,
    /// For excluded partitions, use the size reported by the server.
    pub bytes: Option<u64>,
    pub sha256: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub first_checked_utc: String,
    pub reason: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub network: String,
    pub licence: Licence,
    pub entries: Vec<Entry>,
}

impl Manifest {
    pub fn load(path: &Path) -> Result<Self> {
        let text = fs::read_to_string(path).with_context(|| format!("read {} (run `fetch` first)", path.display()))?;
        serde_json::from_str(&text).with_context(|| format!("invalid {}", path.display()))
    }

    pub fn find(&self, table: &str, day: NaiveDate) -> Option<&Entry> {
        self.entries.iter().find(|e| e.table == table && e.day == day)
    }
}

pub fn partition_path(raw_dir: &Path, table: &str, day: NaiveDate) -> PathBuf {
    raw_dir.join(table).join(format!("{day}.parquet"))
}

pub fn sha256_file(path: &Path) -> Result<(u64, String)> {
    let mut f = fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut h = Sha256::new();
    let n = std::io::copy(&mut f, &mut h)?;
    Ok((n, hex(&h.finalize())))
}

/// `Ok(true)` when the local file has the locked size and checksum.
pub fn matches_lock(path: &Path, e: &Entry) -> Result<bool> {
    if !path.exists() {
        return Ok(false);
    }
    let (n, sha) = sha256_file(path)?;
    Ok(Some(n) == e.bytes && Some(&sha) == e.sha256.as_ref())
}

struct Download {
    bytes: u64,
    sha256: String,
    etag: Option<String>,
    last_modified: Option<String>,
}

fn header(r: &ureq::http::Response<ureq::Body>, name: &str) -> Option<String> {
    r.headers().get(name)?.to_str().ok().map(str::to_owned)
}

/// Download to `part`. Only a 404 counts as a missing file and returns `None`.
/// Retry other failures before returning an error.
fn download(agent: &ureq::Agent, url: &str, part: &Path) -> Result<Option<Download>> {
    let mut last = None;
    for attempt in 0..4u32 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(250 << attempt));
        }
        match download_once(agent, url, part) {
            Ok(d) => return Ok(d),
            Err(e) => last = Some(e),
        }
    }
    let _ = fs::remove_file(part);
    Err(last.expect("at least one attempt")).with_context(|| format!("GET {url} failed after 4 attempts"))
}

fn download_once(agent: &ureq::Agent, url: &str, part: &Path) -> Result<Option<Download>> {
    let res = agent.get(url).call()?;
    match res.status().as_u16() {
        200 => {}
        404 => return Ok(None),
        s => bail!("HTTP {s}"),
    }
    let expected: Option<u64> = header(&res, "content-length").and_then(|v| v.parse().ok());
    let (etag, last_modified) = (header(&res, "etag"), header(&res, "last-modified"));
    // These files are about 2 MB, so restarting a download is cheap.
    // For much larger partitions, use HTTP Range requests to pick up where we stopped.
    let mut body = res.into_body().into_reader().take(MAX_PARTITION_BYTES + 1);
    let mut f = fs::File::create(part)?;
    let mut h = Sha256::new();
    let mut n = 0u64;
    let (mut head, mut tail) = (Vec::new(), Vec::new());
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let k = body.read(&mut buf)?;
        if k == 0 {
            break;
        }
        f.write_all(&buf[..k])?;
        h.update(&buf[..k]);
        n += k as u64;
        if head.len() < 4 {
            head.extend_from_slice(&buf[..k.min(4)]);
        }
        tail.extend_from_slice(&buf[k.saturating_sub(4)..k]);
        tail.drain(..tail.len().saturating_sub(4));
    }
    f.sync_all()?;
    ensure!(n <= MAX_PARTITION_BYTES, "partition is larger than {MAX_PARTITION_BYTES} bytes");
    ensure!(expected.is_none_or(|e| e == n), "got {n} bytes, server announced {expected:?}");
    ensure!(head.starts_with(b"PAR1") && tail == b"PAR1", "not a complete Parquet file");
    Ok(Some(Download { bytes: n, sha256: hex(&h.finalize()), etag, last_modified }))
}

/// Fetch the study partitions and return one log line for each.
pub fn fetch(cfg: &Config, manifest_path: &Path, raw_dir: &Path) -> Result<Vec<String>> {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(120))).build().into();
    let mut manifest = if manifest_path.exists() {
        Manifest::load(manifest_path)?
    } else {
        Manifest { network: cfg.study.network.clone(), licence: cfg.licence.clone(), entries: vec![] }
    };
    ensure!(manifest.network == cfg.study.network, "manifest is for network {}", manifest.network);
    manifest.licence = cfg.licence.clone();
    let mut log = vec![];
    let wanted = [&cfg.study.delivery_table, &cfg.study.canonical_table];
    for day in cfg.days() {
        for table in wanted {
            let line = fetch_one(&agent, cfg, &mut manifest, manifest_path, raw_dir, table, day)?;
            log.push(format!("{table} {day}: {line}"));
        }
        for x in &cfg.excluded_tables {
            if manifest.find(&x.table, day).is_none() {
                let entry = excluded(&agent, cfg, x, day)?;
                record(&mut manifest, manifest_path, entry)?;
            }
            log.push(format!("{} {day}: excluded, not downloaded", x.table));
        }
    }
    Ok(log)
}

fn url(cfg: &Config, table: &str, day: NaiveDate) -> String {
    format!("{}/{table}/{}/{}/{}.parquet", cfg.study.base_url, day.year(), day.month(), day.day())
}

fn record(m: &mut Manifest, path: &Path, e: Entry) -> Result<()> {
    m.entries.push(e);
    m.entries.sort_by(|a, b| (&a.table, a.day).cmp(&(&b.table, b.day)));
    crate::write_json(path, m)
}

fn excluded(agent: &ureq::Agent, cfg: &Config, x: &crate::config::ExcludedTable, day: NaiveDate) -> Result<Entry> {
    let url = url(cfg, &x.table, day);
    let res = agent.head(&url).call()?;
    let found = res.status().as_u16() == 200;
    Ok(Entry {
        table: x.table.clone(),
        day,
        status: Status::Excluded,
        bytes: if found { header(&res, "content-length").and_then(|v| v.parse().ok()) } else { None },
        sha256: None,
        etag: if found { header(&res, "etag") } else { None },
        last_modified: if found { header(&res, "last-modified") } else { None },
        first_checked_utc: now(),
        reason: Some(format!("{}; {}", x.reason, x.leaves_unanswered)),
        url,
    })
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn fetch_one(
    agent: &ureq::Agent,
    cfg: &Config,
    m: &mut Manifest,
    manifest_path: &Path,
    raw_dir: &Path,
    table: &str,
    day: NaiveDate,
) -> Result<String> {
    let path = partition_path(raw_dir, table, day);
    let url = url(cfg, table, day);
    let known = m.find(table, day).cloned();
    if let Some(e) = &known {
        ensure!(e.url == url, "{table} {day}: manifest was locked from another URL: {}", e.url);
        if e.status == Status::Present && matches_lock(&path, e)? {
            return Ok("verified local copy".into());
        }
    }
    fs::create_dir_all(path.parent().expect("partition path has a parent"))?;
    let part = path.with_extension("parquet.part");
    let got = download(agent, &url, &part)?;
    match (known, got) {
        (Some(e), Some(d)) if e.status == Status::Present => {
            if Some(d.bytes) != e.bytes || Some(&d.sha256) != e.sha256.as_ref() {
                fs::remove_file(&part)?;
                bail!(
                    "{table} {day}: upstream bytes differ from the manifest (locked {:?}, got {}). Remove the entry to accept a new version.",
                    e.sha256,
                    d.sha256
                );
            }
            fs::rename(&part, &path)?;
            Ok("downloaded, matches manifest".into())
        }
        (Some(e), Some(_)) => {
            fs::remove_file(&part)?;
            bail!("{table} {day}: recorded as {:?} but the partition now exists. Remove the entry to accept it.", e.status);
        }
        (Some(e), None) if e.status == Status::Absent => Ok("still absent".into()),
        (Some(_), None) => bail!("{table} {day}: locked in the manifest but no longer served, and the local copy is missing or corrupt"),
        (None, Some(d)) => {
            // Rename the file before adding it to the manifest. If we crash between those
            // steps, the next run downloads it again. The manifest never points to a partial file.
            fs::rename(&part, &path)?;
            record(
                m,
                manifest_path,
                Entry {
                    table: table.into(),
                    day,
                    url,
                    status: Status::Present,
                    bytes: Some(d.bytes),
                    sha256: Some(d.sha256),
                    etag: d.etag,
                    last_modified: d.last_modified,
                    first_checked_utc: now(),
                    reason: None,
                },
            )?;
            Ok("downloaded and locked".into())
        }
        (None, None) => {
            record(
                m,
                manifest_path,
                Entry {
                    table: table.into(),
                    day,
                    url,
                    status: Status::Absent,
                    bytes: None,
                    sha256: None,
                    etag: None,
                    last_modified: None,
                    first_checked_utc: now(),
                    reason: Some("server returned 404".into()),
                },
            )?;
            Ok("absent upstream, recorded".into())
        }
    }
}
