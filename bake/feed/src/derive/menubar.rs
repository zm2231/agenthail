use std::cmp::Reverse;
use std::collections::HashSet;

use crate::catalog::Session;

use super::needs::{Need, Target};
use super::sessions::{blocked, hidden, live, working};
use super::text::{capital, short_title};
use super::world::World;

pub const SHOWN: usize = 5;
const LABEL_CHARS: usize = 48;

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub label: String,
    pub target: Target,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuBar {
    pub needs_you: Option<usize>,
    pub needs: Vec<Row>,
    pub working: Vec<Row>,
    pub working_count: usize,
    pub recent: Vec<Row>,
    pub usage: Vec<String>,
}

pub struct Section<'a> {
    pub title: String,
    pub rows: &'a [Row],
    pub more: Option<More>,
    pub waits_on_you: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum More {
    Needs(usize),
    Working(usize),
}

impl More {
    pub const NEEDS_ID: &str = "more-needs";
    pub const WORKING_ID: &str = "more-working";

    pub fn id(self) -> &'static str {
        match self {
            More::Needs(_) => More::NEEDS_ID,
            More::Working(_) => More::WORKING_ID,
        }
    }

    pub fn label(self) -> String {
        let (More::Needs(n) | More::Working(n)) = self;
        format!("{n} more…")
    }
}

impl MenuBar {
    pub fn build(w: &World, needs: &[Need]) -> MenuBar {
        let asked: HashSet<&str> = needs
            .iter()
            .filter_map(|n| match &n.target {
                Target::Session(id) => Some(id.as_str()),
                _ => None,
            })
            .collect();
        let mut listed: Vec<&Session> = w.sessions.iter().filter(|x| !x.archived && !hidden(x) && !w.helpers.contains(&x.id) && !asked.contains(x.id.as_str())).collect();
        listed.sort_by_key(|x| Reverse(x.last_active.clone()));
        let helping: HashSet<&str> = w.sessions.iter().filter(|x| w.helpers.contains(&x.id) && !x.archived && live(x, needs)).filter_map(|x| root_of(w, x)).collect();
        let (working, recent): (Vec<&Session>, Vec<&Session>) = listed.into_iter().partition(|x| working(x) || helping.contains(x.id.as_str()) && !blocked(x));
        MenuBar {
            needs_you: Some(needs.len()),
            needs: needs.iter().take(SHOWN).map(need_row).collect(),
            working_count: working.len(),
            working: working.into_iter().take(SHOWN).map(|x| row(w, x, false)).collect(),
            recent: recent.into_iter().take(SHOWN).map(|x| row(w, x, true)).collect(),
            usage: super::meter::shown(&w.usage, w.now).iter().map(usage_line).collect(),
        }
    }

    pub fn status(&self, link: Link) -> String {
        if link != Link::Connected {
            return link.label().to_string();
        }
        let mut said = vec!["Agenthail".to_string()];
        match self.needs_you {
            Some(1) => said.push("1 needs you".into()),
            Some(n) if n > 1 => said.push(format!("{n} need you")),
            _ => {}
        }
        if self.working_count > 0 {
            said.push(format!("{} working", self.working_count));
        }
        if said.len() == 1 {
            said.push(if self.needs_you.is_some() { "nothing needs you" } else { "looking for what needs you" }.into());
        }
        said.join(" · ")
    }

    pub fn sections(&self) -> Vec<Section<'_>> {
        let needs = match self.needs_you {
            None => "Needs you".to_string(),
            Some(n) => format!("Needs you ({n})"),
        };
        let more_needs = self.needs_you.unwrap_or_default().saturating_sub(self.needs.len());
        let more_working = self.working_count.saturating_sub(self.working.len());
        [
            Section { title: needs, rows: &self.needs, more: (more_needs > 0).then_some(More::Needs(more_needs)), waits_on_you: true },
            Section { title: "Working".to_string(), rows: &self.working, more: (more_working > 0).then_some(More::Working(more_working)), waits_on_you: false },
            Section { title: "Recent".to_string(), rows: &self.recent, more: None, waits_on_you: false },
        ]
        .into_iter()
        .filter(|x| !x.rows.is_empty())
        .collect()
    }
}

fn usage_line(m: &super::meter::Shown) -> String {
    let percent = format!("{} {:.0}%", m.who, m.percent);
    match m.until.as_str() {
        "" => percent,
        until if until.starts_with("read ") || until == "not started" => format!("{percent} · {until}"),
        until => format!("{percent} · resets in {until}"),
    }
}

fn parent(x: &Session) -> Option<&str> {
    x.subagent.as_ref()?.get("parentId")?.as_str()
}

fn root_of<'a>(w: &'a World, helper: &'a Session) -> Option<&'a str> {
    let mut id = parent(helper)?;
    for _ in 0..w.sessions.len() {
        match w.session(id).filter(|x| w.helpers.contains(&x.id)) {
            Some(up) => id = parent(up)?,
            None => return Some(id),
        }
    }
    None
}

fn need_row(n: &Need) -> Row {
    let mut label = format!("{}  ·  {}", short_title(&n.title, LABEL_CHARS), short_title(&n.who, LABEL_CHARS / 2));
    if let Some(id) = &n.label {
        label.push_str(&format!("  ·  {} {id}", n.project));
    }
    Row { label, target: n.target.clone() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Connected,
    Connecting,
    Recording,
    Down,
}

impl Link {
    pub fn of(status: &str) -> Link {
        match status {
            "live" => Link::Connected,
            "connecting" => Link::Connecting,
            "fixture" | "fixtures" => Link::Recording,
            _ => Link::Down,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Link::Connected => "Connected",
            Link::Connecting => "Connecting…",
            Link::Recording => "Showing a recording",
            Link::Down => "Agenthail isn't running",
        }
    }

    pub fn warns(self) -> bool {
        self == Link::Down
    }
}

pub fn badge(needs_you: usize) -> (u32, String) {
    let count = u32::try_from(needs_you).unwrap_or(u32::MAX);
    let said = match count {
        0 => String::new(),
        1 => "1 thing needs you".to_string(),
        n => format!("{n} things need you"),
    };
    (count, said)
}

fn row(w: &World, x: &Session, age: bool) -> Row {
    let mut label = format!("{}  ·  {}", short_title(&w.title(x), LABEL_CHARS), surface(&x.surface));
    if age {
        let ago = w.ago(&x.last_active);
        if !ago.is_empty() {
            label.push_str(&format!("  ·  {ago}"));
        }
    }
    Row { label, target: Target::Session(x.id.clone()) }
}

fn surface(name: &str) -> String {
    if name.is_empty() { "Chat".to_string() } else { capital(name) }
}

pub fn item_id(target: &Target) -> String {
    match target {
        Target::Session(id) => format!("open-session:{id}"),
        Target::Work(k) => format!("open-work:{} {}", k.ledger, k.id),
        Target::Project(key) => format!("open-project:{key}"),
    }
}

pub fn target_of(item: &str) -> Option<Target> {
    let (kind, id) = item.split_once(':')?;
    if id.is_empty() {
        return None;
    }
    match kind {
        "open-session" => Some(Target::Session(id.to_string())),
        "open-work" => id.rsplit_once(' ').filter(|(l, i)| !l.is_empty() && !i.is_empty()).map(|(l, i)| Target::Work(super::WorkKey::new(l, i))),
        "open-project" => Some(Target::Project(id.to_string())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn session(id: &str, extra: Value) -> Value {
        let mut s = json!({"id": id, "name": id, "surface": "claude", "lastActive": "2026-11-24T11:50:00Z", "project": {"id": "p", "name": "P"}, "display": {"kind": "idle"}});
        s.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        s
    }

    fn world(sessions: Vec<Value>) -> World {
        World::from_json(&json!({"updatedAt": "2026-11-24T12:00:00Z", "projects": [{"id": "p", "displayName": "P"}], "sessions": sessions}).to_string()).unwrap()
    }

    fn ids(rows: &[Row]) -> Vec<String> {
        rows.iter().map(|r| item_id(&r.target)).collect()
    }

    #[test]
    fn sessions_that_need_you_are_listed_once_under_needs_you() {
        let w = world(vec![
            session("asking", json!({"status": "busy", "attention": {"kind": "ask", "reason": "Which branch should I use?"}, "endTurn": {"headline": "Which branch should I use?", "at": "2026-11-24T11:58:00Z"}})),
            session("busy", json!({"status": "busy", "lastActive": "2026-11-24T11:40:00Z"})),
            session("quiet", json!({"lastActive": "2026-11-24T09:00:00Z"})),
        ]);
        let needs = w.needs();
        let bar = MenuBar::build(&w, &needs);
        assert_eq!(ids(&bar.needs), ["open-session:asking"]);
        assert_eq!(ids(&bar.working), ["open-session:busy"]);
        assert_eq!(ids(&bar.recent), ["open-session:quiet"]);
        assert_eq!(bar.needs[0].label, "Which branch should I use?  ·  asking");
        assert_eq!(bar.working[0].label, "busy  ·  Claude");
        assert_eq!(bar.recent[0].label, "quiet  ·  Claude  ·  3h");
    }

    #[test]
    fn helpers_archived_and_closed_sessions_stay_out() {
        let w = world(vec![
            session("lead", json!({})),
            session("helper", json!({"subagent": {"parentId": "lead"}})),
            session("old", json!({"archived": true})),
            session("closed", json!({"display": {"kind": "idle", "label": "Closed"}})),
        ]);
        let bar = MenuBar::build(&w, &[]);
        assert_eq!(ids(&bar.recent), ["open-session:lead"]);
        assert!(bar.working.is_empty() && bar.needs.is_empty());
    }

    #[test]
    fn each_section_shows_the_newest_few_and_needs_you_counts_them_all() {
        let sessions = (0..8).map(|i| session(&format!("s{i}"), json!({"status": "busy", "lastActive": format!("2026-11-24T11:0{i}:00Z")}))).collect();
        let w = world(sessions);
        let needs: Vec<Need> = (0..7)
            .map(|i| Need { kind: super::super::NeedKind::Check, group: super::super::Group::Waiting, project: "P".into(), project_key: "p".into(), title: "Same title".into(), who: "@worker".into(), at: String::new(), target: Target::Work(super::super::WorkKey::new("p", format!("p-W{i}"))), host: String::new(), label: Some(format!("W{i}")), questions: 0, full: String::new() })
            .collect();
        let bar = MenuBar::build(&w, &needs);
        assert_eq!(ids(&bar.working), ["open-session:s7", "open-session:s6", "open-session:s5", "open-session:s4", "open-session:s3"]);
        assert_eq!(bar.needs.len(), SHOWN);
        let shown: Vec<(String, Option<More>)> = bar.sections().into_iter().map(|x| (x.title, x.more)).collect();
        assert_eq!(shown, [("Needs you (7)".to_string(), Some(More::Needs(2))), ("Working".to_string(), Some(More::Working(3)))]);
        assert_eq!(More::Working(3).label(), "3 more…");
        assert_eq!(bar.status(Link::Connected), "Agenthail · 7 need you · 8 working");
        assert_eq!(bar.needs[0].label, "Same title  ·  @worker  ·  P W0");
        assert_ne!(bar.needs[0].label, bar.needs[1].label);
        assert_eq!(badge(bar.needs_you.unwrap_or_default()), (7, "7 things need you".to_string()));
        let looking = MenuBar { needs_you: None, ..bar };
        assert_eq!(looking.sections()[0].title, "Needs you", "no count while this computer's decisions are still being read");
    }

    #[test]
    fn a_working_helper_does_not_list_a_blocked_parent_or_one_whose_helper_needs_you_as_working() {
        let w = world(vec![
            session("blocked", json!({"status": "busy", "display": {"kind": "waiting", "label": "Waiting on you"}, "attention": {"kind": "replacedRequest"}})),
            session("helper-a", json!({"status": "busy", "subagent": {"parentId": "blocked"}})),
            session("quiet", json!({})),
            session("helper-b", json!({"status": "busy", "display": {"kind": "finishing"}, "subagent": {"parentId": "quiet"}})),
        ]);
        let needs = vec![Need { kind: super::super::NeedKind::Question, group: super::super::Group::Waiting, project: "P".into(), project_key: "p".into(), title: "Pick one".into(), who: "helper-b".into(), at: String::new(), target: Target::Session("helper-b".into()), host: String::new(), label: None, questions: 0, full: String::new() }];
        let bar = MenuBar::build(&w, &needs);
        assert!(bar.working.is_empty(), "{:?}", ids(&bar.working));
    }

    #[test]
    fn a_session_working_through_its_subagents_is_listed_as_working() {
        let w = world(vec![session("parent", json!({"observedSubagents": {"count": 1, "working": 1}})), session("quiet", json!({}))]);
        let bar = MenuBar::build(&w, &[]);
        assert_eq!(ids(&bar.working), ["open-session:parent"]);
    }

    #[test]
    fn a_session_whose_helper_is_working_is_listed_as_working() {
        let w = world(vec![
            session("lead", json!({})),
            session("helper", json!({"subagent": {"parentId": "lead"}})),
            session("nested", json!({"status": "busy", "subagent": {"parentId": "helper"}})),
            session("other", json!({})),
            session("loop-a", json!({"status": "busy", "subagent": {"parentId": "loop-b"}})),
            session("loop-b", json!({"subagent": {"parentId": "loop-a"}})),
        ]);
        let bar = MenuBar::build(&w, &[]);
        assert_eq!(ids(&bar.working), ["open-session:lead"]);
        assert_eq!(ids(&bar.recent), ["open-session:other"]);
    }

    #[test]
    fn nothing_waiting_clears_the_badge() {
        let bar = MenuBar::build(&world(vec![session("quiet", json!({}))]), &[]);
        assert_eq!(badge(bar.needs_you.unwrap_or_default()), (0, String::new()));
        let titles: Vec<String> = bar.sections().into_iter().map(|x| x.title).collect();
        assert_eq!(titles, ["Recent"]);
    }

    #[test]
    fn the_status_line_counts_what_needs_you_and_what_is_working_once_connected() {
        let bar = MenuBar::build(&world(vec![session("busy", json!({"status": "busy"})), session("quiet", json!({}))]), &[]);
        assert_eq!(bar.status(Link::Connected), "Agenthail · 1 working");
        assert_eq!(MenuBar { needs_you: Some(1), working_count: 0, ..bar.clone() }.status(Link::Connected), "Agenthail · 1 needs you");
        assert_eq!(MenuBar { working_count: 0, ..bar.clone() }.status(Link::Connected), "Agenthail · nothing needs you");
        assert_eq!(MenuBar { needs_you: None, working_count: 0, ..bar.clone() }.status(Link::Connected), "Agenthail · looking for what needs you");
        assert_eq!(bar.status(Link::Down), "Agenthail isn't running");
        assert!(bar.sections().iter().all(|x| x.more.is_none()));
    }

    #[test]
    fn usage_lists_each_current_meter_with_its_reset() {
        let w = World::from_json(
            &json!({"updatedAt": "2026-11-24T12:00:00Z", "projects": [], "sessions": [], "usage": [
                {"provider": "claude", "kind": "weekly", "label": "weekly", "percent": 11.4, "resetsAt": "2026-11-27T12:00:00Z"},
                {"provider": "codex", "kind": "weekly", "label": "weekly", "percent": 76.0},
                {"provider": "claude", "kind": "weekly", "label": "weekly", "percent": 50.0, "until": "2026-11-24T11:00:00Z"},
            ]})
            .to_string(),
        )
        .unwrap();
        let bar = MenuBar::build(&w, &[]);
        assert_eq!(bar.usage, ["Claude wk 11% · resets in 3d 0h", "Codex wk 76%"]);
    }

    #[test]
    fn only_an_unreachable_daemon_shows_the_warning() {
        assert_eq!(Link::of("live").label(), "Connected");
        assert_eq!(Link::of("fixtures"), Link::Recording);
        for status in ["live", "connecting", "fixture", "fixtures"] {
            assert!(!Link::of(status).warns(), "{status}");
        }
        for status in ["daemon: connection refused", "no daemon token"] {
            assert_eq!(Link::of(status), Link::Down);
            assert!(Link::of(status).warns());
        }
    }

    #[test]
    fn a_menu_pick_names_what_to_open() {
        for target in [Target::Session("ses_1".into()), Target::Work(crate::derive::WorkKey::new("repo:github.com/o/r", "p-W2")), Target::Project("p".into())] {
            assert_eq!(target_of(&item_id(&target)), Some(target));
        }
        assert_eq!(target_of("open-session:"), None);
        assert_eq!(target_of("quit"), None);
    }
}
