use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use time::Date;

pub const RECENT: usize = 8;
pub const SLOTS: std::ops::RangeInclusive<u8> = 1..=9;

#[derive(Clone, Copy, Debug)]
pub struct Shelved<'a> {
    pub key: &'a str,
    pub last_active: &'a str,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Recent {
    day: Option<Date>,
    order: Vec<String>,
}

impl Recent {
    pub fn keep_up(&mut self, day: Date, projects: &[Shelved], looking: bool) {
        if self.day != Some(day) && (!looking || self.order.is_empty()) {
            self.day = Some(day);
            self.order.clear();
        }
        let mut fresh: Vec<&Shelved> = projects.iter().filter(|p| !self.order.iter().any(|o| o == p.key)).collect();
        fresh.sort_by(|a, b| newest(a, b));
        self.order.extend(fresh.into_iter().map(|p| p.key.to_string()));
    }

    fn rank(&self, key: &str) -> usize {
        self.order.iter().position(|o| o == key).unwrap_or(usize::MAX)
    }
}

fn newest(a: &Shelved, b: &Shelved) -> std::cmp::Ordering {
    b.last_active.cmp(a.last_active).then(a.key.cmp(b.key))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shelf {
    pub pinned: Vec<String>,
    pub recent: Vec<String>,
    pub more: Vec<String>,
}

pub fn shelf(listed: &[Shelved], pinned: &BTreeSet<String>, recent: &Recent, always: impl Fn(&str) -> bool) -> Shelf {
    let mut out = Shelf { pinned: listed.iter().filter(|p| pinned.contains(p.key)).map(|p| p.key.to_string()).collect(), ..Shelf::default() };
    let mut rest: Vec<&Shelved> = listed.iter().filter(|p| !pinned.contains(p.key)).collect();
    rest.sort_by(|a, b| recent.rank(a.key).cmp(&recent.rank(b.key)).then_with(|| newest(a, b)));
    let mut more = Vec::new();
    for (i, p) in rest.into_iter().enumerate() {
        if i < RECENT || always(p.key) {
            out.recent.push(p.key.to_string());
        } else {
            more.push(p);
        }
    }
    more.sort_by(|a, b| newest(a, b));
    out.more = more.into_iter().map(|p| p.key.to_string()).collect();
    out
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keys {
    by_project: BTreeMap<String, u8>,
}

impl Keys {
    pub fn of(&self, project: &str) -> Option<u8> {
        self.by_project.get(project).copied()
    }

    pub fn project(&self, slot: u8) -> Option<&str> {
        self.by_project.iter().find(|(_, n)| **n == slot).map(|(k, _)| k.as_str())
    }

    pub fn free(&self, listed: impl Fn(&str) -> bool) -> Vec<u8> {
        SLOTS.filter(|n| self.project(*n).is_none_or(|p| !listed(p))).collect()
    }

    pub fn set(&mut self, project: &str, slot: u8, listed: impl Fn(&str) -> bool) -> bool {
        if !SLOTS.contains(&slot) {
            return false;
        }
        match self.project(slot).map(str::to_string) {
            Some(p) if p == project => {}
            Some(p) if listed(&p) => return false,
            Some(p) => {
                self.by_project.remove(&p);
            }
            None => {}
        }
        self.by_project.insert(project.to_string(), slot);
        true
    }

    pub fn remove(&mut self, project: &str) -> bool {
        self.by_project.remove(project).is_some()
    }

    pub fn to_json(&self) -> Value {
        Value::Object(self.by_project.iter().map(|(k, n)| (k.clone(), Value::from(*n))).collect())
    }

    pub fn from_json(v: &Value) -> Keys {
        let mut keys = Keys::default();
        for (project, n) in v.as_object().into_iter().flatten() {
            if let Some(n) = n.as_u64().and_then(|n| u8::try_from(n).ok()) {
                keys.set(project, n, |_| true);
            }
        }
        keys
    }
}

#[cfg(test)]
#[path = "shelf_tests.rs"]
mod tests;
