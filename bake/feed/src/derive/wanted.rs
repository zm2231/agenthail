use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::catalog::Client;

use super::live::RETRY;
use super::world::Actor;

const GONE_AGAIN: Duration = Duration::from_secs(600);
const AT_ONCE: usize = 8;

static RING: OnceLock<fn()> = OnceLock::new();

#[derive(Default)]
struct Names {
    seen: HashSet<String>,
    fresh: Vec<String>,
}

#[derive(Clone, Default)]
pub struct Wanted(Arc<Mutex<Names>>);

impl Wanted {
    pub fn on_new(ring: fn()) {
        let _ = RING.set(ring);
    }

    pub(crate) fn want(&self, id: &str) {
        let mut names = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if names.seen.contains(id) {
            return;
        }
        names.seen.insert(id.to_string());
        names.fresh.push(id.to_string());
        drop(names);
        if let Some(ring) = RING.get() {
            ring();
        }
    }

    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()).fresh)
    }

    pub fn again(&self) {
        let mut names = self.0.lock().unwrap_or_else(|e| e.into_inner());
        names.fresh = names.seen.iter().cloned().collect();
    }
}

pub struct Named {
    pub actors: HashMap<String, Actor>,
    pub gone: HashSet<String>,
    pub asked: Vec<String>,
    pub at: Instant,
}

fn look_up(client: &Client, asked: Vec<String>) -> Named {
    let mut named = Named { actors: HashMap::new(), gone: HashSet::new(), asked, at: Instant::now() };
    let read: Vec<_> = std::thread::scope(|scope| {
        let jobs: Vec<_> = named.asked.iter().map(|id| (id, scope.spawn(move || client.get_coded(&format!("/api/v1/session?id={}&limit=1", crate::catalog::enc(id)))))).collect();
        jobs.into_iter().filter_map(|(id, h)| Some((id.clone(), h.join().ok()?))).collect()
    });
    for (id, reply) in read {
        match reply {
            Ok(v) => {
                let x = &v["session"];
                named.actors.insert(id, Actor { alias: v["alias"].as_str().map(String::from), name: x["name"].as_str().map(String::from), surface: x["surface"].as_str().map(String::from) });
            }
            Err((404, _)) => {
                named.gone.insert(id);
            }
            Err(_) => {}
        }
    }
    named
}

#[derive(Default)]
struct Due(BTreeMap<String, Instant>);

impl Due {
    fn ask(&mut self, ids: Vec<String>, now: Instant) {
        self.0.extend(ids.into_iter().map(|id| (id, now)));
    }

    fn next(&self) -> Option<Instant> {
        self.0.values().min().copied()
    }

    fn some(&self, now: Instant) -> Vec<String> {
        self.0.iter().filter(|(_, at)| **at <= now).map(|(id, _)| id.clone()).take(AT_ONCE).collect()
    }

    fn answered(&mut self, named: &Named, now: Instant) {
        for id in &named.asked {
            if named.actors.contains_key(id) {
                self.0.remove(id);
            } else {
                self.0.insert(id.clone(), now + if named.gone.contains(id) { GONE_AGAIN } else { RETRY });
            }
        }
    }
}

pub fn watch(client: Client, asks: Receiver<Vec<String>>, send: impl Fn(Named) -> bool + Send + 'static) {
    std::thread::spawn(move || {
        let mut due = Due::default();
        loop {
            let heard = match due.next() {
                Some(at) => asks.recv_timeout(at.saturating_duration_since(Instant::now())),
                None => asks.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match heard {
                Ok(ids) => due.ask(ids, Instant::now()),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            while let Ok(ids) = asks.try_recv() {
                due.ask(ids, Instant::now());
            }
            let some = due.some(Instant::now());
            if some.is_empty() {
                continue;
            }
            let named = look_up(&client, some);
            due.answered(&named, Instant::now());
            if !send(named) {
                return;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_lookup_waits_a_minute_a_gone_chat_ten_and_a_found_one_rests() {
        let start = Instant::now();
        let mut due = Due::default();
        due.ask(vec!["failed".into(), "found".into(), "gone".into()], start);
        assert_eq!(due.some(start), ["failed", "found", "gone"]);
        let named = Named { actors: [("found".to_string(), Actor::default())].into(), gone: ["gone".to_string()].into(), asked: due.some(start), at: start };
        let done = start + Duration::from_secs(90);
        due.answered(&named, done);
        assert!(due.some(done).is_empty(), "a slow lookup's wait counts from when it ended");
        assert_eq!(due.next(), Some(done + RETRY));
        assert_eq!(due.some(done + RETRY), ["failed"]);
        assert_eq!(due.some(done + GONE_AGAIN), ["failed", "gone"]);
        due.ask(vec!["found".into()], done);
        assert_eq!(due.some(done), ["found"], "asking again looks it up again");
    }

    #[test]
    fn no_more_than_eight_lookups_run_at_once() {
        let now = Instant::now();
        let mut due = Due::default();
        due.ask((0..20).map(|i| format!("a{i:02}")).collect(), now);
        assert_eq!(due.some(now).len(), AT_ONCE);
    }
}
