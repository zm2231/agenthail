use std::collections::HashMap;
use std::sync::mpsc::Receiver;

use feed::catalog::Session;
use feed::wake::Sender;

use agenthail_ui::wake::channel;
use crate::App;

type Got = (String, u64, Result<Vec<Session>, String>);

/// Each project on show, by its key.
pub struct Worktrees {
    projects: HashMap<String, Archived>,
    seq: u64,
    tx: Sender<Got>,
    rx: Receiver<Got>,
}

#[derive(Default)]
struct Archived {
    sessions: Vec<Session>,
    error: Option<String>,
    asked: Option<u64>,
    again: bool,
}

impl Default for Worktrees {
    fn default() -> Self {
        let (tx, rx) = channel();
        Worktrees { projects: HashMap::new(), seq: 0, tx, rx }
    }
}

fn wanted(s: &App) -> Vec<String> {
    let mut all: Vec<String> = s.route().and_then(|at| at.project_key()).map(str::to_string).into_iter().collect();
    all.extend(crate::ui::follow::led(s).into_iter().filter(|key| !all.contains(key)).collect::<Vec<_>>());
    all
}

fn read(s: &mut App, key: &str) {
    let Some(client) = s.hosts.client().cloned() else { return };
    let Some(project) = s.worktrees.projects.get_mut(key) else { return };
    if project.asked.is_some() {
        project.again = true;
        return;
    }
    s.worktrees.seq += 1;
    let seq = s.worktrees.seq;
    project.asked = Some(seq);
    project.again = false;
    let (key, tx) = (key.to_string(), s.worktrees.tx.clone());
    std::thread::spawn(move || {
        let got = client.settled_archived(&key);
        let _ = tx.send((key, seq, got));
    });
}

pub fn changed(s: &mut App) {
    for key in s.worktrees.projects.keys().cloned().collect::<Vec<_>>() {
        read(s, &key);
    }
}

pub fn error<'a>(s: &'a App, key: &str) -> Option<&'a str> {
    s.worktrees.projects.get(key)?.error.as_deref()
}

pub fn archived<'a>(s: &'a App, key: &str) -> &'a [Session] {
    s.worktrees.projects.get(key).map_or(&[], |p| &p.sessions)
}

pub fn poll(s: &mut App) -> bool {
    let mut changed = false;
    let want = wanted(s);
    s.worktrees.projects.retain(|key, p| {
        let kept = want.contains(key);
        changed |= !kept && !p.sessions.is_empty();
        kept
    });
    for key in want {
        if !s.worktrees.projects.contains_key(&key) {
            s.worktrees.projects.insert(key.clone(), Archived::default());
            read(s, &key);
        }
    }
    while let Ok((key, seq, got)) = s.worktrees.rx.try_recv() {
        let Some(project) = s.worktrees.projects.get_mut(&key).filter(|p| p.asked == Some(seq)) else { continue };
        project.asked = None;
        changed |= match got {
            Ok(sessions) => crate::differs::set(&mut project.sessions, sessions) | crate::differs::set(&mut project.error, None),
            Err(error) => crate::differs::set(&mut project.error, Some(error)),
        };
        if project.again {
            read(s, &key);
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use feed::derive::live::Overview;

    fn settle(s: &mut App) {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while s.worktrees.projects.values().any(|p| p.asked.is_some()) && std::time::Instant::now() < end {
            poll(s);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    #[test]
    fn a_failed_read_is_shown_for_its_project_and_dropped_on_leaving_it() {
        let mut s = crate::empty(Overview::default(), false);
        s.hosts.connected(feed::catalog::Client::new("http://127.0.0.1:9", "t"));
        s.chat_mut().nav = agenthail_ui::nav::Nav::new(agenthail_ui::nav::Route::project("p"));
        poll(&mut s);
        assert_eq!(s.worktrees.seq, 1, "opening the project sends one read");
        settle(&mut s);
        assert!(error(&s, "p").is_some_and(|e| !e.is_empty()));
        assert!(error(&s, "q").is_none());
        s.chat_mut().nav = agenthail_ui::nav::Nav::new(agenthail_ui::nav::Route::home());
        poll(&mut s);
        assert!(error(&s, "p").is_none() && s.worktrees.projects.is_empty());
    }
}
