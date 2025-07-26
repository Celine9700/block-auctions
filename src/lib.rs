//! Fetch Ethereum auction data, run the historical study and simulation, and write the research note.
pub mod audit;
pub mod config;
pub mod fetch;
pub mod hist;
pub mod note;
pub mod operator;
pub mod report;
pub mod sim;
pub mod starter;

use anyhow::{Context, Result};
use serde::Serialize;
use std::{fs, io::Write, path::Path};

/// Flush the temporary file to disk before renaming it so readers only see complete files.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().context("output path has no parent")?;
    fs::create_dir_all(dir)?;
    let tmp = path.with_extension("part");
    let mut f = fs::File::create(&tmp).with_context(|| format!("create {}", tmp.display()))?;
    f.write_all(bytes)?;
    f.sync_all()?;
    fs::rename(&tmp, path).with_context(|| format!("rename to {}", path.display()))?;
    fs::File::open(dir)?.sync_all()?;
    Ok(())
}

pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let mut text = serde_json::to_string_pretty(value)?;
    text.push('\n');
    write_atomic(path, text.as_bytes())
}

/// Wrap the JSON in a script so the dashboard can open from `file://` without a server.
pub fn write_js<T: Serialize>(path: &Path, name: &str, value: &T) -> Result<()> {
    // Escape `<` so a string cannot end the script if we ever inline it in HTML.
    let json = serde_json::to_string(value)?.replace('<', "\\u003c");
    write_atomic(path, format!("globalThis.STUDY = globalThis.STUDY || {{}};\nSTUDY[{name:?}] = {json};\n").as_bytes())
}

/// An exact ratio. `value` is for display only and is null when the denominator is zero.
#[derive(Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
pub struct Ratio {
    pub num: String,
    pub den: String,
    pub value: Option<f64>,
}

impl Ratio {
    pub fn new(num: i128, den: i128) -> Self {
        let value = (den != 0).then(|| num as f64 / den as f64);
        Ratio { num: num.to_string(), den: den.to_string(), value }
    }
}
