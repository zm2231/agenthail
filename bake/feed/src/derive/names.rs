use std::collections::{HashMap, HashSet};

use crate::catalog::Session;

use super::text::{clip_words, plain};
use crate::search::one_line;
use super::world::{Actor, Work, WorkKey, World};

pub(crate) fn build(sessions: &[Session], actors: &HashMap<String, Actor>, work: &HashMap<WorkKey, std::sync::Arc<Work>>) -> (HashMap<String, String>, HashSet<String>) {
    let mut names = HashMap::new();
    let mut named_ids = HashSet::new();
    for s in sessions {
        names.insert(s.id.clone(), title_of(s, work, SHORT_TITLE));
        named_ids.insert(s.id.clone());
    }
    for (id, a) in actors {
        let named = a.alias.as_deref().map(one_line).filter(|x| !x.is_empty()).map(|x| format!("@{x}")).or_else(|| a.name.as_deref().map(one_line).filter(|x| !x.is_empty()));
        match named {
            Some(n) => {
                named_ids.insert(id.clone());
                names.entry(id.clone()).or_insert(n);
            }
            None => {
                names.entry(id.clone()).or_insert_with(|| kind_and_id(a.surface.as_deref(), id));
            }
        }
    }
    (names, named_ids)
}

const SHORT_TITLE: usize = 44;
const LONG_TITLE: usize = 200;

fn title_of(s: &Session, work: &HashMap<WorkKey, std::sync::Arc<Work>>, max: usize) -> String {
    let t = s.title();
    if t.starts_with('@') || (t.split_whitespace().count() <= 3 && t.len() <= 32) {
        return t;
    }
    if let Some(w) = s.held_work.first().and_then(|h| work.get(&h.key())).map(|w| clip_words(&one_line(&plain(&w.text)), max)).filter(|w| !w.is_empty()) {
        return w;
    }
    Some(clip_words(&t, max)).filter(|c| !c.is_empty()).unwrap_or(t)
}

fn kind_and_id(surface: Option<&str>, id: &str) -> String {
    let short: String = id.trim_start_matches("td:").trim_start_matches("ses_").chars().take(6).collect();
    let kind = match surface {
        Some("claude") => "Claude",
        Some("codex") => "Codex",
        Some("notion") => "Notion",
        _ => "Chat",
    };
    format!("{kind} {short}")
}

impl World {
    fn want_name(&self, id: &str) {
        let looked_up = !id.is_empty() && !id.contains(' ') && !id.starts_with("td:") && !matches!(id, crate::ledger::PERSON | "agenthail-cli" | "agenthail");
        if looked_up && (self.unlisted.contains(id) || !self.names.contains_key(id)) {
            self.wanted.want(id);
        }
    }

    pub fn title(&self, s: &Session) -> String {
        self.names.get(&s.id).cloned().unwrap_or_else(|| s.title())
    }

    pub fn long_title(&self, s: &Session) -> String {
        title_of(s, &self.work, LONG_TITLE)
    }

    pub fn decision_who(&self, d: &crate::decisions::Decision) -> Option<String> {
        if d.named().is_none() {
            self.want_name(&d.session_id);
        }
        self.session(&d.session_id).map(|x| self.title(x)).or_else(|| self.named.contains(&d.session_id).then(|| self.names.get(&d.session_id).cloned()).flatten()).or_else(|| d.named())
    }

    pub fn shown_who(&self, d: &crate::decisions::Decision) -> Option<String> {
        self.named_with_host(d, self.reviewed_work(d)).0
    }

    pub fn shown_host(&self, d: &crate::decisions::Decision) -> String {
        self.named_with_host(d, self.reviewed_work(d)).1
    }

    pub fn reply_name(&self, d: &crate::decisions::Decision) -> String {
        let (who, host) = self.named_with_host(d, self.reviewed_work(d));
        let who = who.or_else(|| Some(d.work_title.clone()).filter(|t| !t.is_empty())).unwrap_or_else(|| "the chat".into());
        super::needs::on_host(&who, &host)
    }

    pub fn decision_host(&self, d: &crate::decisions::Decision) -> String {
        self.host_of_id(&d.session_id, d)
    }

    pub(crate) fn named_with_host(&self, d: &crate::decisions::Decision, w: Option<&Work>) -> (Option<String>, String) {
        if let Some(who) = self.decision_who(d) {
            return (Some(who), self.decision_host(d));
        }
        match w.and_then(|w| self.worker_named(w).map(|who| (who, worker_id(w)))) {
            Some((who, actor)) => (Some(who), self.host_of_id(&actor, d)),
            None => (None, self.decision_host(d)),
        }
    }

    fn reviewed_work(&self, d: &crate::decisions::Decision) -> Option<&Work> {
        crate::review::target(d).and_then(|t| self.work_item(&WorkKey::new(&t.ledger_key, &t.work_item)))
    }

    fn host_of_id(&self, id: &str, d: &crate::decisions::Decision) -> String {
        if let Some(x) = self.session(id) {
            return if x.local() { String::new() } else { x.host.name.clone() };
        }
        match crate::decisions::owner(id) {
            "" if id.is_empty() => d.host_name.clone(),
            "" => String::new(),
            owner if owner == d.host => d.host_name.clone(),
            owner => self.hosts.iter().find(|h| h.id == owner).map(|h| h.name.clone()).unwrap_or_default(),
        }
    }

    pub fn name_of(&self, actor: &str) -> String {
        self.want_name(actor);
        self.name_known(actor)
    }

    pub(super) fn name_known(&self, actor: &str) -> String {
        match actor {
            crate::ledger::PERSON => return "You".into(),
            "agenthail-cli" => return "Command line".into(),
            "agenthail" => return "Agenthail".into(),
            _ => {}
        }
        if let Some(n) = self.names.get(actor) {
            return n.clone();
        }
        if actor.is_empty() {
            return "Someone".into();
        }
        if actor.contains(' ') {
            return actor.trim_start_matches("td:").to_string();
        }
        kind_and_id(None, actor)
    }

    pub fn worker(&self, w: &Work) -> String {
        self.name_of(&worker_id(w))
    }

    pub fn worker_named(&self, w: &Work) -> Option<String> {
        let actor = worker_id(w);
        self.want_name(&actor);
        let known = matches!(actor.as_str(), crate::ledger::PERSON | "agenthail-cli" | "agenthail") || actor.contains(' ') || self.named.contains(&actor);
        known.then(|| self.name_of(&actor))
    }
}

fn worker_id(w: &Work) -> String {
    let holder = w.assignee.clone().unwrap_or_default();
    w.timeline.iter().rev().find(|t| t.kind == "log" && t.actor != holder).map(|t| t.actor.clone()).or(w.assignee.clone()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{Actor, build};

    #[test]
    fn an_actor_name_reads_as_one_line() {
        let actors: HashMap<String, Actor> = [("a".to_string(), Actor { alias: None, name: Some("Fix the\n\nimporter".into()), surface: None }), ("b".to_string(), Actor { alias: Some(" \n".into()), name: None, surface: Some("codex".into()) })].into();
        let (names, named) = build(&[], &actors, &HashMap::new());
        assert_eq!(names["a"], "Fix the importer");
        assert_eq!(names["b"], "Codex b");
        assert!(named.contains("a") && !named.contains("b"));
    }
}
