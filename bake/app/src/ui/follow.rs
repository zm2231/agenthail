//! What pages that show a part of a chat need read about it, and when, without the chat counting as looked at. A page that's
//! covered or in a tab behind isn't followed; it's read again when it's back.
use std::collections::HashSet;

use super::window::{self, Id};
use crate::App;

/// What a page shows of its chat besides the conversation.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Follows {
    /// What it is and does: its settings, goal, work, subagents and queues.
    Facts,
    /// What it waits on.
    Questions,
}

pub const ANY: &[Follows] = &[Follows::Facts, Follows::Questions];
pub const FACTS: &[Follows] = &[Follows::Facts];
pub const QUESTIONS: &[Follows] = &[Follows::Questions];

/// The chats that pages in view follow for any of `what`.
fn by_pages(s: &App, what: &[Follows]) -> Vec<(Id, String)> {
    window::drawn_pages(s).filter_map(|(w, at)| crate::kinds::of(at).follows(s, at).filter(|(_, needs)| what.contains(needs)).map(|(id, _)| (w, id))).collect()
}

/// The chats to keep read: those on show, then those only pages follow.
pub fn chats(s: &App, what: &[Follows]) -> Vec<(Id, String)> {
    let mut out = window::shown(s);
    for (w, id) in by_pages(s, what) {
        if !out.iter().any(|(_, x)| *x == id) {
            out.push((w, id));
        }
    }
    out
}

pub fn ids(s: &App, what: &[Follows]) -> Vec<String> {
    chats(s, what).into_iter().map(|(_, id)| id).collect()
}

pub fn has(s: &App, id: &str, what: &[Follows]) -> bool {
    window::showing(s, id).is_some() || by_pages(s, what).iter().any(|(_, x)| x == id)
}

/// The projects led by chats that pages follow.
pub fn led(s: &App) -> Vec<String> {
    let mut out: Vec<String> = by_pages(s, FACTS).iter().filter_map(|(_, id)| crate::over::lead::project_led_by(s, id)).map(str::to_string).collect();
    out.sort();
    out.dedup();
    out
}

/// What's followed now, so a page is read once each time it comes into view.
#[derive(Default)]
pub struct Following(HashSet<(String, Follows)>);

/// Everything is read again, as it may have changed while the app wasn't connected.
pub fn again(s: &mut App) {
    s.following.0.clear();
}

pub fn poll(s: &mut App) {
    if s.hosts.client().is_none() && s.fixtures.is_none() {
        return;
    }
    let mut now = HashSet::new();
    for what in [Follows::Facts, Follows::Questions] {
        for (_, id) in by_pages(s, &[what]) {
            // One on show is read by being there.
            let due = !s.following.0.contains(&(id.clone(), what)) && window::showing(s, &id).is_none();
            if due && now.insert((id.clone(), what)) {
                match what {
                    Follows::Facts => crate::read_facts(s, &id),
                    Follows::Questions => crate::fetch_requests(s, &id),
                }
            }
            now.insert((id, what));
        }
    }
    s.following.0 = now;
}
