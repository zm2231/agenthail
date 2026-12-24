use std::sync::mpsc::Receiver;

use feed::catalog::Session;
use feed::wake::Sender;

use agenthail_ui::wake::channel;
use crate::App;

type Got = (String, u64, Result<Vec<Session>, String>);

pub struct Worktrees {
    key: Option<String>,
    sessions: Vec<Session>,
    error: Option<String>,
    asked: Option<u64>,
    again: bool,
    seq: u64,
    tx: Sender<Got>,
    rx: Receiver<Got>,
}

impl Default for Worktrees {
    fn default() -> Self {
        let (tx, rx) = channel();
        Worktrees { key: None, sessions: Vec::new(), error: None, asked: None, again: false, seq: 0, tx, rx }
    }
}

fn wanted(s: &App) -> Option<String> {
    match s.route() {
        Some(agenthail_ui::nav::Route::Project { key, .. }) => Some(key.clone()),
        _ => None,
    }
}

fn read(s: &mut App) {
    let (Some(client), Some(key)) = (s.hosts.client().cloned(), s.worktrees.key.clone()) else { return };
    if s.worktrees.asked.is_some() {
        s.worktrees.again = true;
        return;
    }
    s.worktrees.seq += 1;
    let seq = s.worktrees.seq;
    s.worktrees.asked = Some(seq);
    s.worktrees.again = false;
    let tx = s.worktrees.tx.clone();
    std::thread::spawn(move || {
        let got = client.settled_archived(&key);
        let _ = tx.send((key, seq, got));
    });
}

pub fn changed(s: &mut App) {
    if s.worktrees.key.is_some() {
        read(s);
    }
}

pub fn error<'a>(s: &'a App, key: &str) -> Option<&'a str> {
    s.worktrees.error.as_deref().filter(|_| s.worktrees.key.as_deref() == Some(key))
}

pub fn archived<'a>(s: &'a App, key: &str) -> &'a [Session] {
    if s.worktrees.key.as_deref() == Some(key) { &s.worktrees.sessions } else { &[] }
}

pub fn poll(s: &mut App) -> bool {
    let mut changed = false;
    let want = wanted(s);
    if want != s.worktrees.key {
        changed |= !s.worktrees.sessions.is_empty();
        s.worktrees.key = want;
        s.worktrees.sessions.clear();
        s.worktrees.error = None;
        s.worktrees.asked = None;
        s.worktrees.again = false;
        read(s);
    }
    while let Ok((key, seq, got)) = s.worktrees.rx.try_recv() {
        if s.worktrees.asked != Some(seq) || s.worktrees.key.as_deref() != Some(key.as_str()) {
            continue;
        }
        s.worktrees.asked = None;
        changed |= match got {
            Ok(sessions) => crate::differs::set(&mut s.worktrees.sessions, sessions) | crate::differs::set(&mut s.worktrees.error, None),
            Err(error) => crate::differs::set(&mut s.worktrees.error, Some(error)),
        };
        if s.worktrees.again {
            read(s);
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
        while s.worktrees.asked.is_some() && std::time::Instant::now() < end {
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
        s.chat_mut().nav = agenthail_ui::nav::Nav::new(agenthail_ui::nav::Route::Home);
        poll(&mut s);
        assert!(error(&s, "p").is_none() && s.worktrees.asked.is_none());
    }
}
