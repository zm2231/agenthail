use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use serde_json::Value;
use time::OffsetDateTime;

use super::live::NO_LEDGER;
use super::phase::Steps;
use super::world::Work;
use crate::catalog::{Client, enc, no_ledger, parse_time};

const PAGES: usize = 20;
const PAGE: usize = 100;
const DONE_KEPT: usize = 40;
const RECENT_DAYS: i64 = 4;

#[derive(Clone, Debug)]
pub struct Since {
    version: String,
    rows: Vec<Arc<Work>>,
}

impl Since {
    #[cfg(test)]
    pub fn version(&self) -> &str {
        &self.version
    }
}

pub struct Read {
    pub rows: Vec<Work>,
    pub steps: Steps,
    pub since: Option<Since>,
}

struct Pages {
    rows: Vec<Value>,
    removed: Vec<String>,
    steps: Steps,
    version: Option<String>,
    partial: bool,
}

pub fn read(client: &Client, key: &str, held: Option<&Since>, now: OffsetDateTime) -> Result<Read, String> {
    let pages = match pages(client, key, held.map(|h| h.version.as_str()))? {
        Some(Ok(pages)) => pages,
        Some(Err(Restart)) => pages(client, key, None)?.and_then(Result::ok).ok_or(NO_LEDGER)?,
        None => return Err(NO_LEDGER.into()),
    };
    let mut removed = pages.removed;
    let mut fresh = Vec::with_capacity(pages.rows.len());
    for raw in pages.rows {
        match parsed(raw)? {
            Ok(work) => fresh.push(Arc::new(work)),
            Err(Unreadable(id)) => removed.extend(id),
        }
    }
    let rows = match held.filter(|_| pages.partial) {
        Some(held) => merged(&held.rows, fresh, &removed),
        None => fresh,
    };
    let cutoff = now - time::Duration::days(RECENT_DAYS);
    Ok(Read { rows: trim(&rows, cutoff), steps: pages.steps, since: pages.version.map(|version| Since { version, rows }) })
}

struct Restart;

struct Unreadable(Option<String>);

/// A finished row that doesn't parse is left out; open work that doesn't parse fails the read rather than vanish.
fn parsed(raw: Value) -> Result<Result<Work, Unreadable>, String> {
    let finished = matches!(raw["state"].as_str(), Some("done" | "deleted"));
    let id = raw["id"].as_str().map(String::from);
    match crate::reply::parse::<Work>(raw) {
        Ok(work) => Ok(Ok(work)),
        Err(_) if finished => Ok(Err(Unreadable(id))),
        Err(e) => Err(e.to_string()),
    }
}

fn pages(client: &Client, key: &str, since: Option<&str>) -> Result<Option<Result<Pages, Restart>>, String> {
    let mut out = Pages { rows: Vec::new(), removed: Vec::new(), steps: Steps::default(), version: None, partial: false };
    let mut cursor: Option<String> = None;
    for page in 0..PAGES {
        let mut path = format!("/api/v1/ledger?projectKey={}&view=work&limit={PAGE}", enc(key));
        if let Some(v) = since {
            path.push_str(&format!("&since={}", enc(v)));
        }
        if let Some(c) = &cursor {
            path.push_str(&format!("&cursor={}", enc(c)));
        }
        let value = match client.get_reply(&path) {
            Ok(value) => value,
            Err((code, body)) if page == 0 && no_ledger(code, &body) => return Ok(None),
            Err((code, body)) => return Err(crate::search::failure("project work", code, &body)),
        };
        let partial = since.is_some() && value["partial"] == Value::Bool(true);
        if page == 0 {
            out.partial = partial;
            out.steps = Steps::from_reply(&value);
            out.version = value["version"].as_str().filter(|v| !v.is_empty()).map(String::from);
            out.removed = value["removed"].as_array().into_iter().flatten().filter_map(|id| id.as_str().map(String::from)).collect();
        } else if out.partial && !partial {
            return Ok(Some(Err(Restart)));
        }
        out.rows.extend(value["work"].as_array().cloned().unwrap_or_default());
        cursor = value["nextCursor"].as_str().filter(|c| !c.is_empty()).map(String::from);
        if cursor.is_none() {
            return Ok(Some(Ok(out)));
        }
    }
    out.version = None;
    Ok(Some(Ok(out)))
}

fn merged(held: &[Arc<Work>], fresh: Vec<Arc<Work>>, removed: &[String]) -> Vec<Arc<Work>> {
    let mut by_id: HashMap<String, Arc<Work>> = held.iter().map(|w| (w.id.clone(), Arc::clone(w))).collect();
    for w in fresh {
        by_id.insert(w.id.clone(), w);
    }
    for id in removed {
        by_id.remove(id);
    }
    let mut rows: Vec<Arc<Work>> = by_id.into_values().collect();
    rows.sort_by(|a, b| compare_ids(&a.id, &b.id));
    rows
}

pub fn compare_ids(a: &str, b: &str) -> std::cmp::Ordering {
    let split = |id: &str| {
        let head = id.trim_end_matches(|c: char| c.is_ascii_digit());
        (head.to_string(), id[head.len()..].parse::<u64>().unwrap_or(0))
    };
    let ((ha, na), (hb, nb)) = (split(a), split(b));
    ha.cmp(&hb).then(na.cmp(&nb)).then_with(|| a.cmp(b))
}

fn trim(rows: &[Arc<Work>], cutoff: OffsetDateTime) -> Vec<Work> {
    let last_at = |w: &Work| w.timeline.last().map(|e| e.at.clone()).unwrap_or_default();
    let recent = |w: &Work| parse_time(&last_at(w)).is_some_and(|t| t >= cutoff);
    let mut done: Vec<&Arc<Work>> = rows.iter().filter(|w| w.state == "done").collect();
    done.sort_by_key(|w| last_at(w));
    let kept: BTreeSet<&str> = done.iter().rev().take(DONE_KEPT).map(|w| w.id.as_str()).collect();
    rows.iter().filter(|w| !matches!(w.state.as_str(), "done" | "deleted") || kept.contains(w.id.as_str()) || recent(w)).map(|w| Work::clone(w)).collect()
}
