use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};

use super::live::Overview;
use super::phase::Steps;
use super::world::{Actor, Recorded, Work};

const VERSION: i64 = 1;
const FILE: &str = "Library/Application Support/Agenthail/last-seen.json";
const TIMELINE_KEPT: usize = 12;
pub const MOST: usize = 8 << 20;

pub struct Kept {
    pub(crate) daemon: String,
    pub(crate) listed: Value,
    pub(crate) ledgers: HashMap<String, Vec<Arc<Work>>>,
    pub(crate) steps: HashMap<String, Steps>,
    pub(crate) actors: HashMap<String, Actor>,
}

pub fn path(home: &Path) -> PathBuf {
    home.join(FILE)
}

impl Kept {
    pub fn encode(self) -> Vec<u8> {
        let mut out = if self.listed.is_object() { self.listed } else { json!({}) };
        let ledgers: BTreeMap<&String, Vec<Work>> = self.ledgers.iter().map(|(k, rows)| (k, rows.iter().map(|w| recent(w)).collect())).collect();
        let labels: BTreeMap<&String, Option<HashMap<String, String>>> = self.steps.iter().map(|(k, s)| (k, s.labels())).collect();
        out["version"] = json!(VERSION);
        out["daemon"] = json!(self.daemon);
        out["ledgers"] = serde_json::to_value(ledgers).unwrap_or_default();
        out["phaseLabels"] = serde_json::to_value(labels).unwrap_or_default();
        out["actors"] = serde_json::to_value(&self.actors).unwrap_or_default();
        serde_json::to_vec(&out).unwrap_or_default()
    }
}

fn recent(w: &Work) -> Work {
    let mut w = w.clone();
    let cut = w.timeline.len().saturating_sub(TIMELINE_KEPT);
    w.timeline.drain(..cut);
    w
}

pub fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if bytes.len() > MOST {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let part = path.with_extension("json.part");
    let _ = std::fs::remove_file(&part);
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&part)?;
    file.write_all(bytes)?;
    std::fs::rename(&part, path)
}

pub fn decode(bytes: &[u8], daemon: &str) -> Option<Overview> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    if value["version"].as_i64() != Some(VERSION) || value["daemon"].as_str() != Some(daemon) {
        return None;
    }
    let raw: Recorded = crate::reply::parse(value).ok()?;
    if raw.projects.is_empty() && raw.sessions.is_empty() {
        return None;
    }
    Some(Overview::last_seen(raw))
}

pub fn load(path: &Path, daemon: &str) -> Option<Overview> {
    decode(&std::fs::read(path).ok()?, daemon)
}
