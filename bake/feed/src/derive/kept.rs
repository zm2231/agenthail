use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Map, Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::live::Overview;
use super::phase::Steps;
use super::world::{Actor, Host, Meter, ProjectRecord, Recorded, Work};
use crate::catalog::{Session, parse_time};
use crate::projects::TileOrder;

const VERSION: i64 = 1;
const FILE: &str = "Library/Application Support/Agenthail/last-seen.json";
const TIMELINE_KEPT: usize = 12;
pub const MOST: usize = 8 << 20;

type Listed = (Vec<ProjectRecord>, Arc<Vec<Session>>, Vec<Meter>, Vec<Host>, Option<TileOrder>, HashMap<String, String>);

pub struct Kept {
    pub(crate) daemon: String,
    pub(crate) shown: OffsetDateTime,
    pub(crate) at: (String, String, u64),
    pub(crate) listed: Listed,
    pub(crate) ledgers: HashMap<String, Vec<Arc<Work>>>,
    pub(crate) steps: HashMap<String, Steps>,
    pub(crate) actors: HashMap<String, Actor>,
    pub(crate) said: HashMap<String, String>,
}

pub fn path(home: &Path) -> PathBuf {
    home.join(FILE)
}

fn recent(w: &Work, whole: bool) -> Work {
    let mut w = w.clone();
    let cut = w.timeline.len().saturating_sub(TIMELINE_KEPT);
    w.timeline.drain(..cut);
    if !whole {
        (w.description, w.acceptance, w.proof, w.brief) = (String::new(), String::new(), Vec::new(), None);
    }
    w
}

fn finished(w: &Work) -> bool {
    matches!(w.state.as_str(), "done" | "closed")
}

impl Kept {
    pub fn unread(&self) -> HashSet<String> {
        self.listed.1.iter().filter(|s| s.unread()).map(|s| s.id.clone()).collect()
    }

    pub fn encode(self) -> Vec<u8> {
        let (projects, sessions, usage, hosts, tile_order, rekeyed) = &self.listed;
        let (updated_at, host_epoch, catalog_seq) = &self.at;
        let mut base = json!({
            "version": VERSION,
            "daemon": self.daemon,
            "keptAt": self.shown.format(&Rfc3339).unwrap_or_default(),
            "updatedAt": updated_at,
            "hostEpoch": host_epoch,
            "catalogSeq": catalog_seq,
            "projects": projects,
            "sessions": &**sessions,
            "usage": usage,
            "hosts": hosts,
            "tileOrder": tile_order,
            "rekeyed": rekeyed,
            "phaseLabels": self.steps.iter().map(|(k, s)| (k, s.to_json())).collect::<BTreeMap<_, _>>(),
            "actors": self.actors,
            "said": self.said.iter().collect::<BTreeMap<_, _>>(),
        });
        let rows = |whole: bool| -> Value {
            let ledgers: BTreeMap<&String, Vec<Work>> = self.ledgers.iter().map(|(k, rows)| (k, rows.iter().filter(|w| whole || !finished(w)).map(|w| recent(w, whole)).collect())).collect();
            serde_json::to_value(ledgers).unwrap_or_default()
        };
        let mut last = Vec::new();
        for ledgers in [rows(true), rows(false), Value::Object(Map::new())] {
            base["ledgers"] = ledgers;
            last = serde_json::to_vec(&base).unwrap_or_default();
            if last.len() <= MOST {
                break;
            }
        }
        last
    }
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
    let at = value["keptAt"].as_str().and_then(parse_time);
    let said = serde_json::from_value(value["said"].clone()).unwrap_or_default();
    let raw: Recorded = crate::reply::parse(value).ok()?;
    if raw.projects.is_empty() && raw.sessions.is_empty() {
        return None;
    }
    Some(Overview::last_seen(raw, at, said))
}

pub fn load(path: &Path, daemon: &str) -> Option<Overview> {
    decode(&std::fs::read(path).ok()?, daemon)
}
