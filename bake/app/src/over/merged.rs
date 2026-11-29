use std::sync::mpsc::Receiver;

use feed::catalog::Session;
use feed::wake::Sender;

use crate::wake::channel;
use crate::{App, Screen};

type Got = (String, u64, Result<Vec<Session>, String>);

pub struct Merged {
    key: Option<String>,
    sessions: Vec<Session>,
    asked: Option<u64>,
    again: bool,
    seq: u64,
    tx: Sender<Got>,
    rx: Receiver<Got>,
}

impl Default for Merged {
    fn default() -> Self {
        let (tx, rx) = channel();
        Merged { key: None, sessions: Vec::new(), asked: None, again: false, seq: 0, tx, rx }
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
        s.merged.asked = None;
        s.merged.again = false;
        read(s);
    }
    while let Ok((key, seq, got)) = s.merged.rx.try_recv() {
        if s.merged.asked != Some(seq) || s.merged.key.as_deref() != Some(key.as_str()) {
            continue;
        }
        s.merged.asked = None;
        if let Ok(sessions) = got {
            s.merged.sessions = sessions;
            changed = true;
        }
        if s.merged.again {
            read(s);
        }
    }
    changed
}
