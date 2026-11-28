use crate::catalog::{Headline, Session, parse_time};
use crate::item::Item;

use super::sessions::busy;
use super::text::plain;
use super::world::World;

pub const NO_REPLY_MINUTES: f64 = 10.0;
const SKEW_SECONDS: f64 = 5.0;
const LINES: usize = 3;
const CHARS: usize = 320;

#[derive(Clone, Debug, PartialEq, Hash)]
pub struct Asked {
    pub session: String,
    pub who: String,
    pub at: String,
    pub notice: String,
    pub queued: bool,
}

#[derive(Clone, Debug, PartialEq, Hash)]
pub enum Reply {
    Asked(String),
    Working(String),
    Replied { who: String, text: String },
    NoReply(String),
}

impl Reply {
    pub fn text(&self) -> String {
        match self {
            Reply::Asked(t) | Reply::Working(t) | Reply::NoReply(t) => t.clone(),
            Reply::Replied { who, text } => format!("{who} replied: {text}"),
        }
    }
}

fn first_lines(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).take(LINES).collect();
    let joined = plain(&lines.join("\n"));
    if joined.chars().count() > CHARS { format!("{}…", joined.chars().take(CHARS).collect::<String>().trim_end()) } else { joined }
}

fn same_turn(h: &Headline, turn: &str) -> bool {
    !turn.is_empty() && (h.turn_id == turn || h.turn_id.ends_with(&format!("-{turn}")))
}

fn stopped(x: &Session) -> bool {
    matches!(x.display.kind.as_str(), "offline" | "stopped" | "limited" | "unavailable")
}

impl World {
    pub fn brief_reply(&self, a: &Asked) -> Reply {
        let asked = parse_time(&a.at);
        let after = |t: &str| parse_time(t).zip(asked).is_some_and(|(t, at)| (t - at).as_seconds_f64() >= -SKEW_SECONDS);
        let minutes = asked.map_or(0.0, |at| (self.now - at).as_seconds_f64() / 60.0);
        let late = minutes >= NO_REPLY_MINUTES;
        let since = || format!("{} after you asked", self.ago(&a.at));
        let who = &a.who;
        let Some(x) = self.session(&a.session) else {
            return if late { Reply::NoReply(format!("No reply from {who}, which isn't listed any more.")) } else { Reply::Asked(a.notice.clone()) };
        };
        let items: &[Item] = self.transcripts.get(&a.session).map_or(&[], |t| t);
        let Some(ask) = items.iter().find(|i| i.kind == "message" && i.role_is("user") && i.timestamp.as_deref().is_some_and(after)) else {
            return if busy(x) && a.queued {
                Reply::Working(format!("{who} is finishing its current turn; your catch-up is next."))
            } else if busy(x) {
                Reply::Working(format!("{who} is working on your catch-up…"))
            } else if stopped(x) {
                Reply::NoReply(format!("{who} is {} and hasn't replied.", x.display.label.to_lowercase()))
            } else if late {
                Reply::NoReply(format!("No reply from {who} {}.", since()))
            } else {
                Reply::Asked(a.notice.clone())
            };
        };
        let turn = ask.turn_id.clone().unwrap_or_default();
        let at = ask.timestamp.clone().unwrap_or_default();
        let ended: Vec<&Headline> = [&x.turn_completion, &x.end_turn]
            .into_iter()
            .flatten()
            .filter(|h| same_turn(h, &turn) || !busy(x) && h.when().is_some_and(|w| parse_time(w).zip(parse_time(&at)).is_some_and(|(w, at)| w >= at)))
            .collect();
        let start = items.iter().position(|i| std::ptr::eq(i, ask)).unwrap_or(0);
        let said = items[start..]
            .iter()
            .rev()
            .find(|i| i.kind == "message" && i.role_is("assistant") && !i.text.trim().is_empty() && (turn.is_empty() || i.turn_id.as_deref().is_none_or(|t| t == turn)));
        if ended.is_empty() {
            if let Some(i) = said.filter(|_| !busy(x) && x.display.kind != "unavailable") {
                return Reply::Replied { who: who.clone(), text: first_lines(&i.text) };
            }
            return if busy(x) {
                Reply::Working(format!("{who} is working on your catch-up…"))
            } else if stopped(x) {
                Reply::NoReply(format!("{who} stopped before replying ({}).", x.display.label.to_lowercase()))
            } else if late {
                Reply::NoReply(format!("No reply from {who} {}.", since()))
            } else {
                Reply::Working(format!("{who} has your request."))
            };
        }
        if let Some(h) = ended.iter().find(|h| !h.headline.trim().is_empty()) {
            return Reply::Replied { who: who.clone(), text: first_lines(&h.headline) };
        }
        let done = ended.iter().filter_map(|h| h.when().and_then(parse_time)).max();
        let read_after_end = done.is_some_and(|done| items[start..].iter().filter_map(|i| i.timestamp.as_deref().and_then(parse_time)).any(|t| (t - done).as_seconds_f64() >= -SKEW_SECONDS));
        match said {
            Some(i) => Reply::Replied { who: who.clone(), text: first_lines(&i.text) },
            None if read_after_end => Reply::NoReply(format!("{who} finished without writing a reply.")),
            None => Reply::Working(format!("Reading {who}'s reply…")),
        }
    }
}
