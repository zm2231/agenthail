use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::catalog::Client;

use super::live::RETRY;
use super::world::Actor;

const KNOWN_AGAIN: Duration = Duration::from_secs(600);
const AT_ONCE: usize = 8;

static RING: OnceLock<fn()> = OnceLock::new();

#[derive(Default)]
struct Names {
    asked: HashMap<String, Option<Instant>>,
    fresh: Vec<String>,
    outdated: HashSet<String>,
}

#[derive(Clone, Default)]
pub struct Wanted(Arc<Mutex<Names>>);

impl Wanted {
    pub fn on_new(ring: fn()) {
        let _ = RING.set(ring);
    }

    pub(crate) fn want(&self, id: &str) {
        self.want_at(id, Instant::now());
    }

    fn want_at(&self, id: &str, now: Instant) {
        let mut names = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if names.asked.get(id).is_some_and(|again| again.is_none_or(|at| now < at)) {
            return;
        }
        names.asked.insert(id.to_string(), None);
        names.fresh.push(id.to_string());
        drop(names);
        if let Some(ring) = RING.get() {
            ring();
        }
    }

    pub(crate) fn answered(&self, id: &str, answer: &Answer, now: Instant) {
        let again = match answer {
            Answer::Found(_) | Answer::Gone => now + KNOWN_AGAIN,
            Answer::Failed => now + RETRY,
        };
        let mut names = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if names.outdated.remove(id) {
            names.asked.remove(id);
        } else {
            names.asked.insert(id.to_string(), Some(again));
        }
    }

    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()).fresh)
    }

    #[cfg(test)]
    pub(crate) fn settled(&self, id: &str) -> bool {
        self.0.lock().unwrap().asked.get(id).is_some_and(|again| again.is_some_and(|at| at > Instant::now() + RETRY))
    }

    pub fn renamed(&self, id: &str) {
        let mut names = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if names.asked.get(id) == Some(&None) {
            names.outdated.insert(id.to_string());
        } else {
            names.asked.remove(id);
        }
    }

    pub(crate) fn forget(&self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Names::default();
    }
}

pub enum Answer {
    Found(Actor),
    Gone,
    Failed,
}

pub struct Named {
    pub id: String,
    pub answer: Answer,
    pub at: Instant,
}

fn look_up(client: &Client, id: String) -> Named {
    let at = Instant::now();
    let answer = match client.get_coded(&format!("/api/v1/session?id={}&limit=1", crate::catalog::enc(&id))) {
        Ok(v) => {
            let x = &v["session"];
            Answer::Found(Actor { alias: v["alias"].as_str().map(String::from), name: x["name"].as_str().map(String::from), surface: x["surface"].as_str().map(String::from) })
        }
        Err((404, _)) => Answer::Gone,
        Err(_) => Answer::Failed,
    };
    Named { id, answer, at }
}

pub fn watch(client: Client, asks: Receiver<String>, send: impl Fn(Named) -> bool + Clone + Send + 'static) {
    let asks = Arc::new(Mutex::new(asks));
    for _ in 0..AT_ONCE {
        let (client, asks, send) = (client.clone(), asks.clone(), send.clone());
        std::thread::spawn(move || {
            loop {
                let heard = asks.lock().unwrap_or_else(|e| e.into_inner()).recv();
                let Ok(id) = heard else { return };
                if !send(look_up(&client, id)) {
                    return;
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_name_is_asked_again_after_a_minute_any_other_after_ten_and_only_if_still_shown() {
        let wanted = Wanted::default();
        let start = Instant::now();
        let show = |at: Instant| {
            for id in ["failed", "found", "gone"] {
                wanted.want_at(id, at);
            }
            wanted.take()
        };
        assert_eq!(show(start), ["failed", "found", "gone"]);
        assert!(show(start + KNOWN_AGAIN).is_empty(), "nothing is asked twice while its answer is out");
        let done = start + Duration::from_secs(90);
        wanted.answered("failed", &Answer::Failed, done);
        wanted.answered("found", &Answer::Found(Actor::default()), done);
        wanted.answered("gone", &Answer::Gone, done);
        assert!(show(done).is_empty());
        assert!(wanted.take().is_empty(), "time alone asks for nothing; a name no longer drawn rests");
        assert_eq!(show(done + RETRY), ["failed"]);
        assert_eq!(show(done + KNOWN_AGAIN), ["found", "gone"], "a chat renamed elsewhere gets its new name");
        wanted.answered("found", &Answer::Found(Actor::default()), done);
        wanted.renamed("found");
        assert_eq!(show(done), ["found"], "a chat renamed here is asked for at once");
        wanted.renamed("found");
        wanted.answered("found", &Answer::Found(Actor::default()), done);
        assert_eq!(show(done), ["found"], "an answer on its way when the chat was renamed may hold the old name");
        wanted.answered("found", &Answer::Found(Actor::default()), done);
        assert!(show(done).is_empty(), "the answer after it settles the name");
        wanted.forget();
        assert_eq!(show(done).len(), 3, "after a reset, whatever is drawn is asked for again");
    }
}
