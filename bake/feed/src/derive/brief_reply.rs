use crate::catalog::{Headline, Session, parse_time};
use crate::item::Item;

use super::needs::Need;
use super::sessions::{blocked, busy, listed_need};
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
    pub found: Option<Found>,
    pub prior: Option<String>,
    pub stamp: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Hash)]
pub struct Found {
    pub id: String,
    pub turn: String,
    pub at: String,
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

fn held_up(x: &Session, now: time::OffsetDateTime) -> Option<&'static str> {
    blocked(x).then(|| if x.state(now) == crate::catalog::State::NeedsYou { "waiting on you" } else { "waiting on an answer" })
}

fn stopped(x: &Session) -> bool {
    matches!(x.display.kind.as_str(), "offline" | "stopped" | "limited" | "unavailable")
}

fn user(i: &Item) -> bool {
    i.kind == "message" && i.role_is("user")
}

fn at_or_after(t: Option<&str>, at: &str, allow: f64) -> bool {
    t.and_then(parse_time).zip(parse_time(at)).is_some_and(|(t, at)| (t - at).as_seconds_f64() >= -allow)
}

fn in_turn(i: &Item, turn: &str) -> bool {
    turn.is_empty() || i.turn_id.as_deref().is_none_or(|t| t == turn)
}

fn after_ask<'a>(items: &'a [Item], f: &Found) -> &'a [Item] {
    match items.iter().position(|i| i.id == f.id) {
        Some(n) => &items[n + 1..],
        None => {
            let n = items.iter().position(|i| at_or_after(i.timestamp.as_deref(), &f.at, 0.0)).unwrap_or(items.len());
            &items[n..]
        }
    }
}

fn own_turn<'a>(after: &'a [Item], turn: &str) -> &'a [Item] {
    let end = after.iter().position(|i| user(i) && !in_turn(i, turn)).unwrap_or(after.len());
    &after[..end]
}

fn said<'a>(own: &'a [Item], turn: &str) -> Option<&'a Item> {
    own.iter().rev().find(|i| i.kind == "message" && i.role_is("assistant") && !i.text.trim().is_empty() && in_turn(i, turn))
}

impl World {
    pub fn find_ask(&self, a: &Asked) -> Option<Found> {
        if a.found.is_some() {
            return a.found.clone();
        }
        let items: &[Item] = self.transcripts.get(&a.session).map_or(&[], |t| t);
        let newer = |i: &Item| a.prior.as_deref().is_none_or(|p| i.timestamp.as_deref().and_then(parse_time).zip(parse_time(p)).is_some_and(|(t, p)| t > p));
        let ours = |i: &Item| a.stamp.as_deref().is_none_or(|st| i.text.contains(&format!("since {st}")));
        let ask = items.iter().filter(|i| user(i) && i.text.contains(ASK_WORDS) && ours(i) && at_or_after(i.timestamp.as_deref(), &a.at, SKEW_SECONDS) && newer(i)).last()?;
        Some(Found { id: ask.id.clone(), turn: ask.turn_id.clone().unwrap_or_default(), at: ask.timestamp.clone()? })
    }

    fn turn_ends<'a>(&self, x: &'a Session, f: &Found, own_is_last: bool) -> Vec<&'a Headline> {
        let ours = |h: &Headline| same_turn(h, &f.turn) || !busy(x) && own_is_last && at_or_after(h.when(), &f.at, 0.0);
        [&x.turn_completion, &x.end_turn].into_iter().flatten().filter(|h| ours(h)).collect()
    }

    fn read_current(&self, x: &Session) -> bool {
        self.tail_read.get(&x.id).is_none_or(|r| at_or_after(Some(r), &x.last_active, 0.0))
    }

    fn not_yet(&self, x: &Session, a: &Asked, needs: &[Need], late: bool) -> Reply {
        let who = &a.who;
        if let Some(held) = held_up(x, self.now) {
            Reply::NoReply(format!("{who} is {held} and can't reply yet."))
        } else if listed_need(x, needs) {
            Reply::Asked(a.notice.clone())
        } else if busy(x) && a.queued {
            Reply::Working(format!("{who} is finishing its current turn; your catch-up is next."))
        } else if busy(x) {
            Reply::Working(format!("{who} is working on your catch-up…"))
        } else if (stopped(x) || late) && !self.read_current(x) {
            Reply::Working(format!("Reading {who}'s conversation…"))
        } else if stopped(x) {
            Reply::NoReply(format!("{who} is {} and hasn't replied.", x.display.label.to_lowercase()))
        } else if late {
            Reply::NoReply(format!("No reply from {who} {} after you asked.", self.ago(&a.at)))
        } else {
            Reply::Asked(a.notice.clone())
        }
    }

    fn unended(&self, x: &Session, a: &Asked, needs: &[Need], said: Option<&Item>, late: bool) -> (Reply, bool) {
        let who = &a.who;
        let current = self.read_current(x);
        let settled = |i: &Item| !busy(x) && x.display.kind != "unavailable" && at_or_after(Some(&x.last_active), i.timestamp.as_deref().unwrap_or(""), 0.0);
        let held = held_up(x, self.now);
        let reply = match said {
            Some(i) if settled(i) => return (Reply::Replied { who: who.clone(), text: first_lines(&i.text) }, current),
            _ if held.is_some() => Reply::NoReply(format!("{who} is {} and can't reply yet.", held.unwrap_or_default())),
            _ if listed_need(x, needs) => Reply::Working(format!("{who} has your request.")),
            _ if busy(x) => Reply::Working(format!("{who} is working on your catch-up…")),
            _ if (stopped(x) || late) && !current => Reply::Working(format!("Reading {who}'s reply…")),
            _ if stopped(x) => Reply::NoReply(format!("{who} stopped before replying ({}).", x.display.label.to_lowercase())),
            _ if late => Reply::NoReply(format!("No reply from {who} {} after you asked.", self.ago(&a.at))),
            _ => Reply::Working(format!("{who} has your request.")),
        };
        (reply, false)
    }

    pub fn brief_reply(&self, a: &Asked) -> Reply {
        self.brief_reply_with(a, &[])
    }

    pub fn brief_reply_with(&self, a: &Asked, needs: &[Need]) -> Reply {
        self.brief(a, needs).0
    }

    pub fn brief_said(&self, a: &Asked) -> Option<(String, String)> {
        let f = self.find_ask(a)?;
        let items: &[Item] = self.transcripts.get(&a.session).map_or(&[], |t| t);
        let i = said(own_turn(after_ask(items, &f), &f.turn), &f.turn)?;
        Some((i.text.trim().to_string(), i.timestamp.clone().unwrap_or_else(|| f.at.clone())))
    }

    pub fn brief_final(&self, a: &Asked) -> Option<Reply> {
        let (reply, last) = self.brief(a, &[]);
        last.then_some(reply)
    }

    fn brief(&self, a: &Asked, needs: &[Need]) -> (Reply, bool) {
        let late = parse_time(&a.at).is_some_and(|at| (self.now - at).as_seconds_f64() / 60.0 >= NO_REPLY_MINUTES);
        let who = &a.who;
        let Some(x) = self.session(&a.session) else {
            return (if late { Reply::NoReply(format!("No reply from {who}, which isn't listed any more.")) } else { Reply::Asked(a.notice.clone()) }, false);
        };
        let Some(f) = self.find_ask(a) else { return (self.not_yet(x, a, needs, late), false) };
        let items: &[Item] = self.transcripts.get(&a.session).map_or(&[], |t| t);
        let after = after_ask(items, &f);
        let own = own_turn(after, &f.turn);
        let said = said(own, &f.turn);
        let ended = self.turn_ends(x, &f, own.len() == after.len());
        if ended.is_empty() {
            return self.unended(x, a, needs, said, late);
        }
        if let Some(h) = ended.iter().find(|h| !h.headline.trim().is_empty()) {
            return (Reply::Replied { who: who.clone(), text: first_lines(&h.headline) }, true);
        }
        let ended_at = ended.iter().filter_map(|h| h.when()).max_by_key(|w| parse_time(w)).unwrap_or_default();
        let read = self.tail_read.get(&a.session).is_none_or(|r| at_or_after(Some(r), ended_at, 0.0));
        match said {
            Some(i) if read => (Reply::Replied { who: who.clone(), text: first_lines(&i.text) }, true),
            None if read => (Reply::NoReply(format!("{who} finished without writing a reply.")), false),
            _ => (Reply::Working(format!("Reading {who}'s reply…")), false),
        }
    }
}
