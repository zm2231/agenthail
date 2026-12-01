use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::de::{DeserializeOwned, Visitor};
use serde_json::{Map, Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::live::Overview;
use super::phase::Steps;
use super::world::{Actor, ProjectRecord, Recorded, Work};
use crate::catalog::{Session, parse_time};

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

struct Names<'a>(&'a mut &'static [&'static str]);

impl<'de> serde::Deserializer<'de> for Names<'_> {
    type Error = serde::de::value::Error;

    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Self::Error> {
        Err(serde::de::Error::custom("names only"))
    }

    fn deserialize_struct<V: Visitor<'de>>(self, _: &'static str, fields: &'static [&'static str], _: V) -> Result<V::Value, Self::Error> {
        *self.0 = fields;
        Err(serde::de::Error::custom("names only"))
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option unit unit_struct
        newtype_struct seq tuple tuple_struct map enum identifier ignored_any
    }
}

fn names<T: DeserializeOwned>() -> &'static [&'static str] {
    let mut fields: &'static [&'static str] = &[];
    let _ = T::deserialize(Names(&mut fields));
    fields
}

fn only<T: DeserializeOwned>(value: &Value) -> Value {
    let keep = names::<T>();
    match value.as_object() {
        Some(fields) => Value::Object(fields.iter().filter(|(k, _)| keep.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect()),
        None => Value::Null,
    }
}

fn each<T: DeserializeOwned>(list: &Value) -> Value {
    Value::Array(list.as_array().into_iter().flatten().map(only::<T>).collect())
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
    pub fn encode(self) -> Vec<u8> {
        self.encode_at(OffsetDateTime::now_utc())
    }

    pub(crate) fn encode_at(self, at: OffsetDateTime) -> Vec<u8> {
        let base = only::<Recorded>(&self.listed);
        let mut base = if base.is_object() { base } else { json!({}) };
        base["projects"] = each::<ProjectRecord>(&self.listed["projects"]);
        base["sessions"] = each::<Session>(&self.listed["sessions"]);
        base["version"] = json!(VERSION);
        base["daemon"] = json!(self.daemon);
        base["keptAt"] = json!(at.format(&Rfc3339).unwrap_or_default());
        base["phaseLabels"] = serde_json::to_value(self.steps.iter().map(|(k, s)| (k, s.labels())).collect::<BTreeMap<_, _>>()).unwrap_or_default();
        base["actors"] = serde_json::to_value(&self.actors).unwrap_or_default();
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
    let raw: Recorded = crate::reply::parse(value).ok()?;
    if raw.projects.is_empty() && raw.sessions.is_empty() {
        return None;
    }
    Some(Overview::last_seen(raw, at))
}

pub fn load(path: &Path, daemon: &str) -> Option<Overview> {
    decode(&std::fs::read(path).ok()?, daemon)
}
