use std::sync::mpsc::Receiver;

use feed::catalog::Session;
use feed::wake::Sender;

use crate::wake::channel;
use crate::{App, Screen};

type Got = (String, u64, Result<Vec<Session>, String>);

pub struct Merged {
    key: Option<String>,
    sessions: Vec<Session>,
    error: Option<String>,
    asked: Option<u64>,
    again: bool,
    seq: u64,
    tx: Sender<Got>,
    rx: Receiver<Got>,
}

impl Default for Merged {
    fn default() -> Self {
        let (tx, rx) = channel();
        Merged { key: None, sessions: Vec::new(), error: None, asked: None, again: false, seq: 0, tx, rx }
    }
}

fn wanted(s: &App) -> Option<String> {
    match &s.screen {
        Screen::Project(key) => Some(key.clone()),
        _ => None,
    }
}

fn read(s: &mut App) {
    let (Some(client), Some(key)) = (s.client.clone(), s.merged.key.clone()) else { return };
    if s.merged.asked.is_some() {
        s.merged.again = true;
        return;
    }
    s.merged.seq += 1;
    let seq = s.merged.seq;
    s.merged.asked = Some(seq);
    s.merged.again = false;
    let tx = s.merged.tx.clone();
    std::thread::spawn(move || {
        let got = client.merged_archived(&key);
        let _ = tx.send((key, seq, got));
    });
}

pub fn changed(s: &mut App) {
    if s.merged.key.is_some() {
        read(s);
    }
}

pub fn error<'a>(s: &'a App, key: &str) -> Option<&'a str> {
    s.merged.error.as_deref().filter(|_| s.merged.key.as_deref() == Some(key))
}

pub fn archived<'a>(s: &'a App, key: &str) -> &'a [Session] {
    if s.merged.key.as_deref() == Some(key) { &s.merged.sessions } else { &[] }
}

pub fn poll(s: &mut App) -> bool {
    let mut changed = false;
    let want = wanted(s);
    if want != s.merged.key {
        changed |= !s.merged.sessions.is_empty();
        s.merged.key = want;
        s.merged.sessions.clear();
        s.merged.error = None;
        s.merged.asked = None;
        s.merged.again = false;
        read(s);
    }
    while let Ok((key, seq, got)) = s.merged.rx.try_recv() {
        if s.merged.asked != Some(seq) || s.merged.key.as_deref() != Some(key.as_str()) {
            continue;
        }
        s.merged.asked = None;
        match got {
            Ok(sessions) => {
                s.merged.sessions = sessions;
                s.merged.error = None;
            }
            Err(error) => s.merged.error = Some(error),
        }
        changed = true;
        if s.merged.again {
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
        while s.merged.asked.is_some() && std::time::Instant::now() < end {
            poll(s);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    #[test]
    fn a_failed_read_is_shown_for_its_project_and_dropped_on_leaving_it() {
        let mut s = crate::empty(Overview::default(), false);
        s.client = Some(feed::catalog::Client::new("http://127.0.0.1:9", "t"));
        s.screen = Screen::Project("p".into());
        poll(&mut s);
        assert!(s.merged.asked.is_some());
        settle(&mut s);
        assert!(error(&s, "p").is_some_and(|e| !e.is_empty()));
        assert!(error(&s, "q").is_none());
        s.screen = Screen::Now;
        poll(&mut s);
        assert!(error(&s, "p").is_none() && s.merged.asked.is_none());
    }
}
