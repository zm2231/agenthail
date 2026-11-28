use crate::catalog::{Headline, Session, parse_time};
use crate::item::Item;

use super::sessions::busy;
use super::text::plain;
use super::world::World;

pub const NO_REPLY_MINUTES: f64 = 10.0;
const SKEW_SECONDS: f64 = 30.0;
const ASK_WORDS: &str = "Catch me up: brief the person";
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

fn user(i: &Item) -> bool {
    i.kind == "message" && i.role_is("user")
}

fn the_ask<'a>(items: &'a [Item], asked: &str) -> Option<usize> {
    let asked = parse_time(asked)?;
    let after = |t: &str| parse_time(t).is_some_and(|t| (t - asked).as_seconds_f64() >= -SKEW_SECONDS);
    items.iter().position(|i| user(i) && i.text.contains(ASK_WORDS) && i.timestamp.as_deref().is_some_and(after))
}

fn in_turn(i: &Item, turn: &str) -> bool {
    turn.is_empty() || i.turn_id.as_deref().is_none_or(|t| t == turn)
}

fn last_turn(after_ask: &[Item], turn: &str) -> bool {
    !after_ask.iter().skip(1).any(|i| user(i) && (turn.is_empty() || i.turn_id.as_deref().is_some_and(|t| t != turn)))
}

fn said<'a>(after_ask: &'a [Item], turn: &str) -> Option<&'a Item> {
    let own = after_ask.iter().skip(1).position(|i| user(i) && !in_turn(i, turn)).map_or(after_ask.len(), |n| n + 1);
    after_ask[..own].iter().rev().find(|i| i.kind == "message" && i.role_is("assistant") && !i.text.trim().is_empty() && in_turn(i, turn))
}

impl World {
    fn turn_ends<'a>(&self, x: &'a Session, after_ask: &[Item]) -> Vec<&'a Headline> {
        let ask = &after_ask[0];
        let turn = ask.turn_id.clone().unwrap_or_default();
        let at = ask.timestamp.as_deref().and_then(parse_time);
        let ours = |h: &Headline| same_turn(h, &turn) || !busy(x) && last_turn(after_ask, &turn) && h.when().and_then(parse_time).zip(at).is_some_and(|(w, at)| w >= at);
        [&x.turn_completion, &x.end_turn].into_iter().flatten().filter(|h| ours(h)).collect()
    }

    fn not_yet(&self, x: &Session, a: &Asked, late: bool) -> Reply {
        let who = &a.who;
        if busy(x) && a.queued {
            Reply::Working(format!("{who} is finishing its current turn; your catch-up is next."))
        } else if busy(x) {
            Reply::Working(format!("{who} is working on your catch-up…"))
        } else if stopped(x) {
            Reply::NoReply(format!("{who} is {} and hasn't replied.", x.display.label.to_lowercase()))
        } else if late {
            Reply::NoReply(format!("No reply from {who} {} after you asked.", self.ago(&a.at)))
        } else {
            Reply::Asked(a.notice.clone())
        }
    }

    fn unended(&self, x: &Session, a: &Asked, said: Option<&Item>, late: bool) -> Reply {
        let who = &a.who;
        match said {
            Some(i) if !busy(x) && x.display.kind != "unavailable" => Reply::Replied { who: who.clone(), text: first_lines(&i.text) },
            _ if busy(x) => Reply::Working(format!("{who} is working on your catch-up…")),
            _ if stopped(x) => Reply::NoReply(format!("{who} stopped before replying ({}).", x.display.label.to_lowercase())),
            _ if late => Reply::NoReply(format!("No reply from {who} {} after you asked.", self.ago(&a.at))),
            _ => Reply::Working(format!("{who} has your request.")),
        }
    }

    pub fn brief_reply(&self, a: &Asked) -> Reply {
        let late = parse_time(&a.at).is_some_and(|at| (self.now - at).as_seconds_f64() / 60.0 >= NO_REPLY_MINUTES);
        let who = &a.who;
        let Some(x) = self.session(&a.session) else {
            return if late { Reply::NoReply(format!("No reply from {who}, which isn't listed any more.")) } else { Reply::Asked(a.notice.clone()) };
        };
        let items: &[Item] = self.transcripts.get(&a.session).map_or(&[], |t| t);
        let Some(start) = the_ask(items, &a.at) else { return self.not_yet(x, a, late) };
        let after_ask = &items[start..];
        let turn = after_ask[0].turn_id.clone().unwrap_or_default();
        let said = said(after_ask, &turn);
        let ended = self.turn_ends(x, after_ask);
        if ended.is_empty() {
            return self.unended(x, a, said, late);
        }
        if let Some(h) = ended.iter().find(|h| !h.headline.trim().is_empty()) {
            return Reply::Replied { who: who.clone(), text: first_lines(&h.headline) };
        }
        let done = ended.iter().filter_map(|h| h.when().and_then(parse_time)).max();
        let read_after_end = done.is_some_and(|done| after_ask.iter().filter_map(|i| i.timestamp.as_deref().and_then(parse_time)).any(|t| (t - done).as_seconds_f64() >= -SKEW_SECONDS));
        match said {
            Some(i) => Reply::Replied { who: who.clone(), text: first_lines(&i.text) },
            None if read_after_end => Reply::NoReply(format!("{who} finished without writing a reply.")),
            None => Reply::Working(format!("Reading {who}'s reply…")),
        }
    }
}
