use std::collections::HashMap;

use crate::blocks::{self, Block, Options};
use crate::focus::starts_turn;
use crate::item::Item;
use crate::wire::Event;

#[derive(Clone, Copy)]
struct Checkpoint {
    item: usize,
    block: usize,
    focus: bool,
}

#[derive(Default)]
pub struct Transcript {
    items: Vec<Item>,
    index: HashMap<String, usize>,
    pub revision: u64,
    pub turn_open: bool,
    pub error: Option<String>,
    pub seq: u64,
    dirty: Option<usize>,
    checkpoint: Option<Checkpoint>,
    expanded: HashMap<String, Expanded>,
    expansions: u64,
    folded: std::collections::HashSet<String>,
}

struct Expanded {
    version: u64,
    full: String,
    head: String,
    order: u64,
}

pub const EXPANDED_CAP: usize = 16 << 20;

fn is_prompt(item: &Item) -> bool {
    starts_turn(item) && item.agent.is_none()
}

fn unwrapped(text: &str) -> Option<&str> {
    let (label, body) = text.strip_prefix("[from ")?.split_once("] ")?;
    (!label.trim().is_empty() && !label.contains('\n') && !label.contains(']')).then_some(body)
}

const CLI_PREAMBLE: &str = "Sent with agenthail send from outside any session; no one reads replies to it.";

fn cli_presented(text: &str) -> String {
    let t = unwrapped(text).unwrap_or(text).trim();
    let t = t.strip_prefix(CLI_PREAMBLE).unwrap_or(t).trim_start();
    let (marker, t) = match t.split_once(") ") {
        Some((m, rest)) if m.starts_with("(sent ") && m.ends_with(" ago") && !m.contains('\n') => (format!("{m}) "), rest),
        _ => (String::new(), t),
    };
    let mut t = t.trim_start();
    while let Some(rest) = t.strip_prefix("[agenthail]") {
        t = rest.trim_start();
    }
    format!("{marker}{t}")
}

impl Transcript {
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn item(&self, id: &str) -> Option<&Item> {
        self.index.get(id).map(|&at| &self.items[at])
    }

    pub fn images_with(&self, id: &str) -> usize {
        let Some(&at) = self.index.get(id) else { return 0 };
        let marked = crate::blocks::strip_image_markers(&self.items[at].text).1;
        marked + self.items[at + 1..].iter().take_while(|i| matches!(i.kind.as_str(), "attachment" | "file")).count()
    }

    pub fn ids(&self) -> std::collections::HashSet<String> {
        self.index.keys().cloned().collect()
    }

    pub fn prepend(&mut self, older: Vec<Item>) -> bool {
        let mut seen = std::collections::HashSet::new();
        let fresh: Vec<Item> = older.into_iter().filter(|i| !self.index.contains_key(&i.id) && seen.insert(i.id.clone())).collect();
        if fresh.is_empty() {
            return false;
        }
        self.items.splice(0..0, fresh);
        self.index = self.items.iter().enumerate().map(|(i, item)| (item.id.clone(), i)).collect();
        self.touch(0);
        self.revision += 1;
        true
    }

    pub fn behind(&self, id: &str) -> bool {
        self.expanded.get(id).zip(self.item(id)).is_some_and(|(e, item)| e.version != item.version)
    }

    pub fn behind_ids(&self) -> impl Iterator<Item = &str> {
        self.expanded.keys().map(String::as_str).filter(|id| self.behind(id))
    }

    pub fn folded(&self, id: &str) -> bool {
        self.folded.contains(id)
    }

    pub fn expand(&mut self, id: &str, version: u64, text: String) -> bool {
        let Some(&at) = self.index.get(id) else { return false };
        let newest = self.items[at].version;
        if let Some(e) = self.expanded.get_mut(id).filter(|e| e.version != newest) {
            if version == e.version || (text.len() < e.full.len() && version != newest) || !text.starts_with(&e.head) {
                return false;
            }
            self.items[at].text = text.clone();
            e.full = text;
            e.version = version;
            self.touch(at);
            self.fold_oldest(id);
            self.revision += 1;
            return true;
        }
        let item = &mut self.items[at];
        if !item.truncated {
            return false;
        }
        let text = if text.starts_with(&item.text) {
            text
        } else {
            let incoming = item.agent.as_ref().is_some_and(|a| a.is_incoming());
            let from_cli = item.agent.as_ref().is_some_and(|a| a.is_incoming() && matches!(a.peer.as_deref(), Some("Agenthail CLI" | "the Agenthail CLI")));
            let relayed = crate::delivery::relay_words(unwrapped(&text).filter(|_| incoming).unwrap_or(&text));
            match unwrapped(&text).filter(|body| incoming && body.starts_with(&item.text)) {
                Some(body) => body.to_string(),
                None if relayed.as_deref().is_some_and(|words| words.starts_with(&item.text)) => relayed.unwrap_or_default(),
                None => match Some(cli_presented(&text)).filter(|body| from_cli && body.starts_with(&item.text)) {
                    Some(body) => body,
                    None => return false,
                },
            }
        };
        let head = std::mem::replace(&mut item.text, text.clone());
        item.truncated = false;
        self.folded.remove(id);
        self.expansions += 1;
        self.expanded.insert(id.to_string(), Expanded { version, full: text, head, order: self.expansions });
        self.touch(at);
        self.fold_oldest(id);
        self.revision += 1;
        true
    }

    fn fold_oldest(&mut self, keep: &str) {
        while self.expanded.values().map(|e| e.full.len()).sum::<usize>() > EXPANDED_CAP {
            let Some(id) = self.expanded.iter().filter(|(id, _)| id.as_str() != keep).min_by_key(|(_, e)| e.order).map(|(id, _)| id.clone()) else { return };
            let Some(e) = self.expanded.remove(&id) else { return };
            self.folded.insert(id.clone());
            if let Some(&at) = self.index.get(&id) {
                self.items[at].text = e.head;
                self.items[at].truncated = true;
                self.touch(at);
            }
        }
    }

    fn touch(&mut self, at: usize) {
        self.dirty = Some(self.dirty.map_or(at, |d| d.min(at)));
    }

    pub fn apply(&mut self, seq: u64, events: Vec<Event>) -> bool {
        self.seq = self.seq.max(seq);
        let mut changed = false;
        for event in events {
            match event {
                Event::Upsert(mut item) => {
                    match self.expanded.get_mut(&item.id) {
                        Some(e) if item.truncated && e.full.starts_with(&item.text) => {
                            if e.version != item.version {
                                e.head = item.text.clone();
                            }
                            item.text = e.full.clone();
                            item.truncated = false;
                        }
                        Some(_) => {
                            self.expanded.remove(&item.id);
                        }
                        None => {}
                    }
                    if item.role_is("user") && matches!(item.kind.as_str(), "message" | "text") || item.agent.as_ref().is_some_and(|a| a.is_incoming()) {
                        self.turn_open = true;
                    }
                    match self.index.get(&item.id) {
                        Some(&at) => {
                            if self.items[at] != item {
                                self.items[at] = item;
                                self.touch(at);
                                changed = true;
                            }
                        }
                        None => {
                            let at = self.items.len();
                            self.index.insert(item.id.clone(), at);
                            self.items.push(item);
                            self.touch(at);
                            changed = true;
                        }
                    }
                }
                Event::Remove(id) => {
                    if let Some(at) = self.index.remove(&id) {
                        self.expanded.remove(&id);
                        self.folded.remove(&id);
                        self.items.remove(at);
                        self.index = self.items.iter().enumerate().map(|(i, item)| (item.id.clone(), i)).collect();
                        self.touch(at);
                        changed = true;
                    }
                }
                Event::Done => {
                    self.turn_open = false;
                    self.touch(self.items.len().saturating_sub(1));
                    changed = true;
                }
                Event::SourceError(reason) => {
                    self.error = Some(reason);
                    changed = true;
                }
                Event::State(_) => {}
            }
        }
        if changed {
            self.revision += 1;
        }
        changed
    }

    fn options(&self, focus: bool, turn_open: bool) -> Options {
        Options { focus, fold_agents: true, turn_open }
    }

    pub fn blocks(&self, focus: bool) -> Vec<Block> {
        blocks::build(&self.items, &self.options(focus, self.turn_open))
    }

    fn last_prompt(&self, from: usize) -> usize {
        (from..self.items.len()).rev().find(|&i| is_prompt(&self.items[i])).unwrap_or(from)
    }

    pub fn tail(&mut self, focus: bool) -> Option<(usize, Vec<Block>)> {
        let dirty = self.dirty.take();
        let reusable = self.checkpoint.filter(|c| c.focus == focus && dirty.is_none_or(|d| d >= c.item));
        let Some(checkpoint) = reusable else {
            let all = self.blocks(focus);
            let cut = self.last_prompt(0);
            let block = blocks::build(&self.items[..cut], &self.options(focus, false)).len();
            self.checkpoint = Some(Checkpoint { item: cut, block, focus });
            return Some((0, all));
        };
        dirty?;
        let tail = blocks::build(&self.items[checkpoint.item..], &self.options(focus, self.turn_open));
        let cut = self.last_prompt(checkpoint.item);
        if cut > checkpoint.item {
            let between = blocks::build(&self.items[checkpoint.item..cut], &self.options(focus, false)).len();
            self.checkpoint = Some(Checkpoint { item: cut, block: checkpoint.block + between, focus });
        }
        Some((checkpoint.block, tail))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, text: &str) -> Item {
        Item { id: id.into(), kind: "message".into(), role: Some("assistant".into()), text: text.into(), ..Default::default() }
    }

    fn ids(t: &Transcript) -> Vec<&str> {
        t.items().iter().map(|i| i.id.as_str()).collect()
    }

    #[test]
    fn only_the_open_turn_folds_after_an_image_only_prompt_whole_or_in_pieces() {
        let call = |id: &str| Item { kind: "toolCall".into(), role: None, title: "Bash".into(), call_id: Some(id.into()), ..item(id, "{}") };
        let user = |id: &str, text: &str| Item { role: Some("user".into()), ..item(id, text) };
        let folds = |blocks: Vec<Block>| blocks.into_iter().filter_map(|b| if let blocks::Kind::Work(w) = b.kind { Some((w.items[0].id.clone(), w.folds)) } else { None }).collect::<Vec<_>>();
        let mut t = Transcript::default();
        t.apply(1, vec![Event::Upsert(user("p1", "go")), Event::Upsert(call("old")), Event::Done]);
        let (_, first) = t.tail(false).unwrap();
        assert_eq!(folds(first), [("old".to_string(), false)]);
        t.apply(2, vec![Event::Upsert(user("p2", "[Image: photo.png]")), Event::Upsert(call("new"))]);
        assert_eq!(folds(t.blocks(false)), [("old".to_string(), false), ("new".to_string(), true)], "the earlier turn keeps its own rule");
        let mut shown: Vec<Block> = Vec::new();
        let mut step = |t: &mut Transcript| {
            let (start, tail) = t.tail(false).unwrap();
            shown.truncate(start);
            shown.extend(tail);
            folds(shown.clone())
        };
        let mut fresh = Transcript::default();
        fresh.apply(1, t.items().iter().cloned().map(Event::Upsert).collect());
        assert_eq!(step(&mut fresh), [("old".to_string(), false), ("new".to_string(), true)]);
        fresh.apply(2, vec![Event::Upsert(call("newer"))]);
        assert_eq!(step(&mut fresh), [("old".to_string(), false), ("new".to_string(), true)], "a call in the running turn rebuilds only its tail");
        fresh.apply(3, vec![Event::Done]);
        let ended = step(&mut fresh);
        assert_eq!(ended, [("old".to_string(), false), ("new".to_string(), false)], "once the turn ends it reads as finished");
        assert_eq!(folds(fresh.blocks(false)), ended);
    }

    #[test]
    fn older_rows_go_in_front_once() {
        let mut t = Transcript::default();
        t.apply(1, vec![Event::Upsert(item("c", "c")), Event::Upsert(item("d", "d"))]);
        t.tail(true);
        assert!(t.prepend(vec![item("a", "a"), item("b", "b"), item("c", "stale"), item("a", "again")]));
        assert_eq!(ids(&t), vec!["a", "b", "c", "d"]);
        assert_eq!(t.item("c").unwrap().text, "c");
        assert!(!t.prepend(vec![item("b", "b")]));
        let (start, blocks) = t.tail(true).unwrap();
        assert_eq!((start, blocks.len()), (0, 4));
        t.apply(2, vec![Event::Upsert(item("b", "b2"))]);
        assert_eq!(ids(&t), vec!["a", "b", "c", "d"]);
    }

    #[test]
    fn images_sent_with_a_message_are_counted_whether_marked_or_separate() {
        let mut t = Transcript::default();
        let user = |id: &str, text: &str| Item { role: Some("user".into()), ..item(id, text) };
        let image = |id: &str| Item { kind: "attachment".into(), ..item(id, "") };
        t.apply(1, vec![Event::Upsert(user("u1", "compare these")), Event::Upsert(image("i1")), Event::Upsert(image("i2")), Event::Upsert(item("r", "ok")), Event::Upsert(image("late"))]);
        t.apply(2, vec![Event::Upsert(user("u2", "see\n[Image: shot.png]")), Event::Upsert(user("u3", "plain"))]);
        assert_eq!((t.images_with("u1"), t.images_with("u2"), t.images_with("u3"), t.images_with("r"), t.images_with("x")), (2, 1, 0, 1, 0));
    }

    #[test]
    fn a_peer_message_loads_its_whole_body_from_the_original_with_its_sender() {
        let mut t = Transcript::default();
        let peer = crate::item::AgentMessage { direction: "in".into(), kind: "peer".into(), peer: Some("reviewer".into()), ..Default::default() };
        let head = Item { truncated: true, body_ref: Some("r".into()), version: 3, agent: Some(peer), ..item("p", "Round one") };
        t.apply(1, vec![Event::Upsert(head.clone())]);
        assert!(!t.expand("p", 3, "[from reviewer] Something else".into()));
        assert!(t.expand("p", 3, "[from reviewer via #team] Round one found two things".into()));
        assert_eq!(t.item("p").unwrap().text, "Round one found two things");
        let mut plain = Transcript::default();
        plain.apply(1, vec![Event::Upsert(Item { agent: None, ..head })]);
        assert!(!plain.expand("p", 3, "[from reviewer] Round one found two things".into()), "only a message from an agent drops a sender label");
    }

    #[test]
    fn a_long_relay_loads_its_whole_reply_without_the_relay_tag_or_the_goal_command() {
        let peer = crate::item::AgentMessage { direction: "in".into(), kind: "peer".into(), peer: Some("@sa".into()), ..Default::default() };
        let head = Item { truncated: true, body_ref: Some("r".into()), version: 2, agent: Some(peer), ..item("r1", "Finished the") };
        let mut t = Transcript::default();
        t.apply(1, vec![Event::Upsert(head.clone())]);
        assert!(t.expand("r1", 2, "[from @sa] [agenthail relay hops=1 id=4 turn=t source=@sa] Finished the check.\nAll green.".into()));
        assert_eq!(t.item("r1").unwrap().text, "Finished the check.\nAll green.");
        let mut bare = Transcript::default();
        bare.apply(1, vec![Event::Upsert(head.clone())]);
        assert!(bare.expand("r1", 2, "[agenthail relay hops=1 id=4 turn=t source=@sa] Finished the check.".into()));
        let mut goal = Transcript::default();
        goal.apply(1, vec![Event::Upsert(Item { text: "The goal \"x\" is blocked: token\nand approval.\n\nStuck".into(), ..head.clone() })]);
        assert!(goal.expand("r1", 2, "[agenthail relay hops=1 id=4 turn=t goal=stopped source=@sa] Resume it with: agenthail goal @sa resume.\nThe goal \"x\" is blocked: token\nand approval.\n\nStuck on the token.".into()));
        assert_eq!(goal.item("r1").unwrap().text, "The goal \"x\" is blocked: token\nand approval.\n\nStuck on the token.");
        let mut late = Transcript::default();
        late.apply(1, vec![Event::Upsert(Item { text: "(sent 12 min ago) The goal".into(), ..head.clone() })]);
        assert!(late.expand("r1", 2, "[from @sa] [agenthail relay hops=1 id=4 turn=t goal=stopped source=@sa] (sent 12 min ago) Resume it with: agenthail goal @sa resume.\nThe goal \"x\" is blocked.\n\nStuck.".into()));
        assert_eq!(late.item("r1").unwrap().text, "(sent 12 min ago) The goal \"x\" is blocked.\n\nStuck.");
        let mut named = Transcript::default();
        named.apply(1, vec![Event::Upsert(Item { text: "First".into(), ..head.clone() })]);
        assert!(named.expand("r1", 2, "[agenthail relay hops=1 id=4 turn=t source=x goal=stopped] First line.\nSecond line.".into()));
        assert_eq!(named.item("r1").unwrap().text, "First line.\nSecond line.");
        let mut said = Transcript::default();
        said.apply(1, vec![Event::Upsert(Item { text: "The goal \"x\" is blocked.\nResume it with".into(), ..head.clone() })]);
        assert!(said.expand("r1", 2, "[agenthail relay hops=1 id=4 turn=t source=@sa] The goal \"x\" is blocked.\nResume it with: agenthail goal @sa resume.".into()));
        assert_eq!(said.item("r1").unwrap().text, "The goal \"x\" is blocked.\nResume it with: agenthail goal @sa resume.");
        let mut other = Transcript::default();
        other.apply(1, vec![Event::Upsert(head)]);
        assert!(!other.expand("r1", 2, "[agenthail relay hops=1 id=4 turn=t source=@sa] Something else".into()));
    }

    #[test]
    fn a_long_message_from_the_command_line_loads_its_whole_body_without_the_routing_note() {
        let cli = crate::item::AgentMessage { direction: "in".into(), kind: "peer".into(), peer: Some("Agenthail CLI".into()), ..Default::default() };
        let head = Item { truncated: true, body_ref: Some("r".into()), version: 1, agent: Some(cli), ..item("c", "Checks failed") };
        let mut t = Transcript::default();
        t.apply(1, vec![Event::Upsert(head.clone())]);
        assert!(t.expand("c", 1, "Sent with agenthail send from outside any session; no one reads replies to it.\n\n[agenthail] Checks failed on 7d73b5d: verify.".into()));
        assert_eq!(t.item("c").unwrap().text, "Checks failed on 7d73b5d: verify.");
        let mut late = Transcript::default();
        late.apply(1, vec![Event::Upsert(Item { text: "(sent 12 min ago) Late".into(), ..head.clone() })]);
        assert!(late.expand("c", 1, "[from Agenthail CLI, no reply route] (sent 12 min ago) [agenthail] Late and long".into()));
        assert_eq!(late.item("c").unwrap().text, "(sent 12 min ago) Late and long");
        let peer = crate::item::AgentMessage { direction: "in".into(), kind: "peer".into(), peer: Some("@builder".into()), ..Default::default() };
        let mut other = Transcript::default();
        other.apply(1, vec![Event::Upsert(Item { agent: Some(peer), ..head })]);
        assert!(!other.expand("c", 1, "[agenthail] Checks failed on 7d73b5d".into()), "only the command line's routing is dropped");
    }

    #[test]
    fn loaded_bodies_past_the_chats_cap_fold_back_oldest_first() {
        let mut t = Transcript::default();
        let heads: Vec<Item> = ["a", "b", "c"].iter().map(|id| Item { truncated: true, body_ref: Some("r".into()), version: 1, ..item(id, "head") }).collect();
        t.apply(1, heads.into_iter().map(Event::Upsert).collect());
        let full = |n: usize| format!("head{}", "x".repeat(n));
        assert!(t.expand("a", 1, full(EXPANDED_CAP / 2)));
        assert!(t.expand("b", 1, full(EXPANDED_CAP / 3)));
        assert!(!t.item("a").unwrap().truncated && !t.item("b").unwrap().truncated, "both fit");
        assert!(t.expand("c", 1, full(EXPANDED_CAP / 3)));
        assert_eq!((t.item("a").unwrap().text.as_str(), t.item("a").unwrap().truncated), ("head", true), "the oldest goes back to its head");
        assert!(!t.item("b").unwrap().truncated && !t.item("c").unwrap().truncated);
        assert!(t.expand("a", 1, full(EXPANDED_CAP / 2)), "and loads again when asked");
        assert!(t.item("b").unwrap().truncated && !t.item("c").unwrap().truncated);
        t.apply(2, vec![Event::Remove("a".into())]);
        assert!(t.expand("b", 1, full(EXPANDED_CAP / 3)));
        assert!(!t.item("b").unwrap().truncated && !t.item("c").unwrap().truncated, "a removed item's body no longer counts");
    }

    #[test]
    fn an_expanded_body_survives_the_stream_resending_its_head() {
        let mut t = Transcript::default();
        let head = Item { truncated: true, body_ref: Some("r".into()), version: 40, ..item("a", "head") };
        t.apply(1, vec![Event::Upsert(head.clone())]);
        assert!(!t.expand("missing", 40, "x".into()));
        assert!(!t.expand("a", 39, "older read".into()));
        assert!(!t.expand("a", 40, "a different body".into()));
        assert!(t.expand("a", 40, "head and the rest".into()));
        assert!(!t.expand("a", 40, "again".into()));
        t.apply(2, vec![Event::Upsert(head.clone())]);
        assert_eq!((t.item("a").unwrap().text.as_str(), t.item("a").unwrap().truncated), ("head and the rest", false));
        t.apply(3, vec![Event::Upsert(Item { text: "HEAD".into(), ..head.clone() })]);
        assert_eq!((t.item("a").unwrap().text.as_str(), t.item("a").unwrap().truncated), ("HEAD", true));
        assert!(!t.expand("a", 40, "head and the rest".into()));
        assert!(t.expand("a", 40, "HEAD and the rest".into()));
        t.apply(3, vec![Event::Upsert(Item { version: 55, ..head.clone() })]);
        assert_eq!((t.item("a").unwrap().text.as_str(), t.item("a").unwrap().truncated), ("head", true));
        assert!(t.expand("a", 55, "head and more of the rest".into()));
        t.apply(3, vec![Event::Upsert(item("a", "edited"))]);
        assert_eq!(t.item("a").unwrap().text, "edited");
        t.apply(4, vec![Event::Upsert(Item { truncated: true, ..item("a", "new head") })]);
        assert_eq!(t.item("a").unwrap().text, "new head");
    }
}
