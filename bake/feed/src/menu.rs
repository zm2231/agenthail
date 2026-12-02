use crate::action::ReadState;
use crate::catalog::Session;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Window,
    Rename,
    Terminal,
    Pr(String),
    PrWatch(String, bool),
    PrUnlink(String),
    PrLink,
    Call,
    Pin(bool),
    Read(bool),
    Archive(bool),
    Reopen,
    Adopt,
    Move,
    Snooze(crate::snooze::For),
    Wake,
    MakeLead,
    Process(crate::inspect::LifecycleAct),
    Fork,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub act: Act,
    pub label: String,
    pub note: Option<String>,
    pub enabled: bool,
    pub sub: Vec<Entry>,
}

impl Entry {
    fn on(act: Act, label: impl Into<String>) -> Entry {
        Entry { act, label: label.into(), note: None, enabled: true, sub: Vec::new() }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Patch {
    Pinned(Option<String>),
    Archived(bool),
    Snoozed(Option<crate::snooze::Snooze>),
    Read { receipt: ReadState, from: Vec<String> },
    Alias(Option<String>),
    Pr { pr: crate::catalog::Pr, linked: bool },
}

impl Patch {
    pub fn apply(&self, x: &mut Session) {
        match self {
            Patch::Pinned(at) => x.pinned_at = at.clone(),
            Patch::Archived(on) => {
                x.archived = *on;
                let label = if *on { "Archived".to_string() } else { x.turn_state.as_ref().and_then(|t| t.label()).unwrap_or_else(|| if x.open { "Ready" } else { "Closed" }.to_string()) };
                if *on || x.display.label == "Archived" {
                    x.display = crate::catalog::Display { kind: "idle".into(), label, detail: String::new() };
                }
            }
            Patch::Snoozed(snooze) => x.snooze = snooze.clone(),
            Patch::Read { receipt, .. } => x.read_state = Some(receipt.clone()),
            Patch::Alias(alias) => x.alias = alias.clone(),
            Patch::Pr { pr, linked: true } => match x.prs.iter_mut().find(|p| p.url == pr.url) {
                Some(shown) => shown.watch = pr.watch,
                None => x.prs.push(pr.clone()),
            },
            Patch::Pr { pr, linked: false } => x.prs.retain(|p| p.url != pr.url),
        }
    }

    /// A read receipt holds while the row still carries a revision it replaced.
    pub fn shown(&self, x: &Session) -> bool {
        match self {
            Patch::Pinned(at) => x.pinned_at.is_some() == at.is_some(),
            Patch::Archived(on) => x.archived == *on,
            Patch::Snoozed(snooze) => x.snooze == *snooze,
            Patch::Read { from, .. } => x.read_state.as_ref().is_none_or(|r| !from.contains(&r.revision)),
            Patch::Alias(alias) => x.alias == *alias,
            Patch::Pr { pr, linked } => match x.prs.iter().find(|p| p.url == pr.url) {
                Some(shown) => *linked && shown.watch == pr.watch,
                None => !linked,
            },
        }
    }

    pub fn same_field(&self, other: &Patch) -> bool {
        if let (Patch::Pr { pr: a, .. }, Patch::Pr { pr: b, .. }) = (self, other) {
            return a.url == b.url;
        }
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }

    pub fn inherit(&mut self, older: &Patch) {
        if let (Patch::Read { from, .. }, Patch::Read { receipt, from: before }) = (self, older) {
            for revision in before.iter().chain([&receipt.revision]) {
                if !from.contains(revision) {
                    from.push(revision.clone());
                }
            }
        }
    }

    pub fn same_target(&self, other: &Patch) -> bool {
        match (self, other) {
            (Patch::Pinned(a), Patch::Pinned(b)) => a.is_some() == b.is_some(),
            (Patch::Read { receipt: a, .. }, Patch::Read { receipt: b, .. }) => a.revision == b.revision,
            (Patch::Pr { pr: a, linked: x }, Patch::Pr { pr: b, linked: y }) => a.url == b.url && a.watch == b.watch && x == y,
            _ => self == other,
        }
    }

    pub fn restore(&self, x: &mut Session, daemon: &Session) {
        match self {
            Patch::Pinned(_) => x.pinned_at = daemon.pinned_at.clone(),
            Patch::Archived(_) => {
                x.archived = daemon.archived;
                x.display = daemon.display.clone();
            }
            Patch::Snoozed(_) => x.snooze = daemon.snooze.clone(),
            Patch::Read { .. } => x.read_state = daemon.read_state.clone(),
            Patch::Alias(_) => x.alias = daemon.alias.clone(),
            Patch::Pr { pr, .. } => {
                x.prs.retain(|p| p.url != pr.url);
                x.prs.extend(daemon.prs.iter().filter(|p| p.url == pr.url).cloned());
            }
        }
    }
}

impl Session {
    pub fn pinned(&self) -> bool {
        self.pinned_at.is_some()
    }

    pub fn unread(&self) -> bool {
        self.read_state.as_ref().is_some_and(|r| !r.first_unread.is_empty())
    }

    pub fn local(&self) -> bool {
        matches!(self.host.state.as_str(), "" | "local")
    }

    pub fn callable(&self) -> bool {
        matches!(self.surface.as_str(), "codex" | "claude")
    }

    pub fn forkable(&self) -> bool {
        self.surface == "codex" && !self.read_only
    }

    pub fn focusable(&self) -> bool {
        self.runtime.as_ref().is_some_and(|r| r.focusable)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Offer {
    pub paired_hosts: bool,
    pub moving: bool,
    pub now: Option<time::OffsetDateTime>,
    pub fork_unknown: bool,
    pub forking: bool,
}

pub const FORK_AS_NEW: &str = "Fork again as new";

pub fn entries(x: &Session) -> Vec<Vec<Entry>> {
    offered(x, Offer::default())
}

/// The daemon refuses session-focus for a session on another host.
pub fn offered(x: &Session, offer: Offer) -> Vec<Vec<Entry>> {
    let mut open = vec![Entry::on(Act::Window, "Open in New Window"), Entry::on(Act::Rename, "Rename…")];
    if x.adoptable() {
        open.push(Entry::on(Act::Adopt, "Open in Agenthail"));
    }
    if offer.paired_hosts && !offer.moving && x.movable() {
        open.push(Entry::on(Act::Move, "Move to Another Computer…"));
    }
    if x.forkable() {
        let mut fork = Entry::on(Act::Fork, if offer.forking { "Forking…" } else if offer.fork_unknown { FORK_AS_NEW } else { "Fork" });
        fork.enabled = !offer.forking;
        open.push(fork);
    }
    if x.focusable() {
        let mut terminal = Entry::on(Act::Terminal, "Open in terminal");
        if !x.local() {
            terminal.enabled = false;
            terminal.note = Some(format!("Runs on {}", x.host.name));
        }
        open.push(terminal);
    }
    if x.callable() {
        let mut call = Entry::on(Act::Call, "Call this session…");
        if !x.local() {
            call.enabled = false;
            call.note = Some(format!("Runs on {}", x.host.name));
        }
        open.push(call);
    }
    for pr in x.prs.iter().filter(|p| !p.url.is_empty()) {
        let label = if x.prs.len() == 1 { "Open pull request".to_string() } else { format!("Open pull request #{}", pr.number) };
        let mut entry = Entry::on(Act::Pr(pr.url.clone()), label);
        if !pr.title.is_empty() {
            entry.note = Some(pr.title.clone());
        }
        open.push(entry);
    }
    let mut groups = vec![open];
    if let Some(process) = process(x) {
        groups.push(vec![process]);
    }
    if !x.read_only {
        groups.push(pull_requests(x));
    }
    let mut keep = vec![Entry::on(Act::Pin(!x.pinned()), if x.pinned() { "Unpin" } else { "Pin" })];
    if x.read_state.is_some() {
        keep.push(Entry::on(Act::Read(x.unread()), if x.unread() { "Mark as read" } else { "Mark as unread" }));
    }
    if !x.archived {
        keep.push(snooze(x, offer.now.unwrap_or_else(time::OffsetDateTime::now_utc)));
    }
    keep.push(Entry::on(Act::Archive(!x.archived), if x.archived { "Unarchive" } else { "Archive" }));
    groups.push(keep);
    groups
}

fn snooze(x: &Session, now: time::OffsetDateTime) -> Entry {
    if x.snoozed(now) {
        return Entry::on(Act::Wake, "Wake");
    }
    let mut entry = Entry::on(Act::Snooze(crate::snooze::For::Hour), "Snooze");
    entry.sub = crate::snooze::choices(x).into_iter().map(|c| Entry::on(Act::Snooze(c), c.label())).collect();
    entry
}

fn process(x: &Session) -> Option<Entry> {
    let lifecycle = crate::inspect::lifecycle(x);
    let sub: Vec<Entry> = crate::inspect::LifecycleAct::ALL.into_iter().filter(|a| a.offered(lifecycle)).map(|a| Entry::on(Act::Process(a), if a == crate::inspect::LifecycleAct::Logs { "Logs…" } else { a.label() })).collect();
    let first = sub.first()?.act.clone();
    Some(Entry { sub, ..Entry::on(first, crate::inspect::lifecycle_title(x)) })
}

pub fn make_lead(x: &Session, leads_it: bool) -> Option<Entry> {
    let able = x.project.is_some() && x.subagent.is_none() && x.callable() && !leads_it && !x.read_only;
    able.then(|| Entry::on(Act::MakeLead, "Make Project Lead"))
}

fn pull_requests(x: &Session) -> Vec<Entry> {
    let linked: Vec<_> = x.prs.iter().filter(|p| !p.url.is_empty()).collect();
    let mut out = Vec::new();
    for pr in &linked {
        let which = if linked.len() == 1 { "pull request".to_string() } else { format!("#{}", pr.number) };
        let mut watch = if pr.watch {
            Entry::on(Act::PrWatch(pr.url.clone(), false), format!("Stop watching {which}"))
        } else {
            Entry::on(Act::PrWatch(pr.url.clone(), true), format!("Watch {which}"))
        };
        watch.note = Some(if !pr.problem.is_empty() {
            pr.problem.clone()
        } else if pr.watch {
            "Changes to it wake this session".into()
        } else {
            "Wakes this session when it changes, and settles its worktree on merge".into()
        });
        out.push(watch);
        out.push(Entry::on(Act::PrUnlink(pr.url.clone()), format!("Unlink {which}")));
    }
    out.push(Entry::on(Act::PrLink, "Link a pull request…"));
    out
}

fn pr_number(asked: &str) -> Option<u64> {
    let asked = asked.trim();
    asked.strip_prefix('#').unwrap_or(asked).parse::<u64>().ok().filter(|n| *n > 0 && *n <= i64::MAX as u64)
}

pub fn names_pr(asked: &str, pr: &crate::catalog::Pr) -> bool {
    if let Some(number) = pr_number(asked) {
        return pr.number == number;
    }
    pr_link(asked).is_some_and(|(repo, number)| pr.number == number && pr.repo.to_lowercase() == repo)
}

fn pr_link(asked: &str) -> Option<(String, u64)> {
    let asked = asked.trim();
    let asked = asked.strip_prefix('#').unwrap_or(asked).trim();
    let link = url::Url::parse(asked).ok()?;
    if !matches!(link.scheme(), "http" | "https") || !link.username().is_empty() || link.password().is_some() {
        return None;
    }
    let host = link.host_str()?;
    let after = asked.split_once("://")?.1;
    let end = after.find(['/', '?', '#']).unwrap_or(after.len());
    if after[..end].contains('@') {
        return None;
    }
    let raw = after[end..].strip_prefix('/').map(|_| &after[end..]).unwrap_or("");
    let path = decoded(raw.split(['?', '#']).next().unwrap_or(""));
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    let [owner, name, "pull", number] = parts[..] else { return None };
    let number = number.parse::<u64>().ok().filter(|n| *n > 0 && *n <= i64::MAX as u64)?;
    let name = name.strip_suffix(".git").unwrap_or(name);
    let segment = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    if !segment(owner) || !segment(name) || name == "." || name == ".." {
        return None;
    }
    Some((format!("{host}/{owner}/{name}").to_lowercase(), number))
}

fn decoded(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (byte, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn pr_problem(text: &str) -> Option<&'static str> {
    let text = text.trim();
    if text.is_empty() || text == "#" {
        return Some("Paste a pull request link, or its number.");
    }
    if pr_number(text).is_some() || pr_link(text).is_some() { None } else { Some("That isn't a pull request link or number.") }
}

pub fn normalized(text: &str) -> String {
    let trimmed = text.trim();
    trimmed.strip_prefix('@').unwrap_or(trimmed).to_string()
}

pub fn clears(text: &str, current: Option<&str>) -> bool {
    normalized(text).is_empty() && !current.unwrap_or_default().is_empty()
}

pub fn rename_problem(text: &str, current: Option<&str>) -> Option<&'static str> {
    if clears(text, current) {
        return None;
    }
    let handle = normalized(text);
    if handle.is_empty() {
        return Some("Enter a name.");
    }
    if handle.len() > 80 {
        return Some("That name is too long.");
    }
    if handle.chars().any(|c| c.is_whitespace() || c == '/' || c == '#') {
        return Some("Names can't contain spaces, /, or #.");
    }
    None
}

pub fn unchanged(text: &str, current: Option<&str>) -> bool {
    normalized(text) == current.unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{Named, Pr, Runtime};

    fn session() -> Session {
        Session { id: "s1".into(), host: Named { name: "mac".into(), state: "local".into(), ..Default::default() }, ..Default::default() }
    }

    fn t(ts: &str) -> time::OffsetDateTime {
        crate::catalog::parse_time(ts).unwrap()
    }

    fn labels(x: &Session) -> Vec<Vec<String>> {
        entries(x).into_iter().map(|g| g.into_iter().map(|e| e.label).collect()).collect()
    }

    #[test]
    fn a_plain_session_offers_rename_pin_and_archive() {
        assert_eq!(labels(&session()), vec![vec!["Open in New Window", "Rename…"], vec!["Link a pull request…"], vec!["Pin", "Snooze", "Archive"]]);
    }

    #[test]
    fn the_process_submenu_offers_what_the_runtime_does_and_nothing_when_closed() {
        let mut x = session();
        x.runtime_kind = Some("claude-host".into());
        x.capabilities.lifecycle = crate::catalog::Lifecycle { status: true, logs: true, stop: true, resume: true, adopt: false };
        let groups = entries(&x);
        let process = &groups[1][0];
        assert_eq!(process.label, "Process");
        assert_eq!(process.sub.iter().map(|e| e.label.as_str()).collect::<Vec<_>>(), ["Status", "Logs…", "Stop", "Resume"]);
        assert_eq!(process.sub[2].act, Act::Process(crate::inspect::LifecycleAct::Stop));
        x.runtime_kind = Some("claude-bg".into());
        x.capabilities.lifecycle = crate::catalog::Lifecycle { stop: true, ..Default::default() };
        let groups = entries(&x);
        assert_eq!((groups[1][0].label.as_str(), groups[1][0].sub.len()), ("Background session", 1));
        x.read_only = true;
        assert!(!entries(&x).concat().iter().any(|e| matches!(e.act, Act::Process(_))));
        x.read_only = false;
        x.capabilities.lifecycle = crate::catalog::Lifecycle { resume: true, adopt: true, ..Default::default() };
        assert_eq!(entries(&x)[1][0].sub.len(), 1);
    }

    #[test]
    fn each_toggle_names_what_it_will_do() {
        let mut x = session();
        x.pinned_at = Some("2026-11-26T10:00:00Z".into());
        x.archived = true;
        x.read_state = Some(ReadState { first_unread: "item-4".into(), revision: "r1".into() });
        let keep = &entries(&x)[2];
        assert_eq!(keep.iter().map(|e| (e.label.as_str(), e.act.clone())).collect::<Vec<_>>(), vec![("Unpin", Act::Pin(false)), ("Mark as read", Act::Read(true)), ("Unarchive", Act::Archive(false))]);
        x.read_state = Some(ReadState { first_unread: String::new(), revision: "r1".into() });
        assert_eq!(entries(&x)[2][1], Entry::on(Act::Read(false), "Mark as unread"));
    }

    #[test]
    fn a_codex_session_offers_fork_unless_read_only() {
        let mut x = session();
        assert!(!labels(&x)[0].contains(&"Fork".to_string()));
        x.surface = "codex".into();
        assert_eq!(entries(&x)[0][2], Entry::on(Act::Fork, "Fork"));
        assert_eq!(offered(&x, Offer { fork_unknown: true, ..Offer::default() })[0][2], Entry::on(Act::Fork, FORK_AS_NEW));
        let forking = &offered(&x, Offer { forking: true, fork_unknown: true, ..Offer::default() })[0][2];
        assert_eq!((forking.label.as_str(), forking.enabled), ("Forking…", false), "a fork on its way can't be asked for twice");
        x.read_only = true;
        assert!(!entries(&x).concat().iter().any(|e| e.act == Act::Fork));
    }

    #[test]
    fn open_in_agenthail_is_offered_where_the_daemon_can_adopt() {
        let mut x = session();
        assert!(!labels(&x)[0].contains(&"Open in Agenthail".to_string()));
        x.capabilities.lifecycle.adopt = true;
        assert_eq!(labels(&x)[0], vec!["Open in New Window", "Rename…", "Open in Agenthail"]);
        x.read_only = true;
        assert!(!labels(&x)[0].contains(&"Open in Agenthail".to_string()));
    }

    #[test]
    fn a_move_is_offered_once_another_computer_is_paired_and_none_is_on_its_way() {
        let mut x = session();
        x.surface = "claude".into();
        let first = |x: &Session, offer: Offer| offered(x, offer)[0].iter().map(|e| e.act.clone()).collect::<Vec<_>>();
        assert!(!first(&x, Offer::default()).contains(&Act::Move));
        let paired = Offer { paired_hosts: true, ..Offer::default() };
        assert!(first(&x, paired).contains(&Act::Move));
        assert!(!first(&x, Offer { moving: true, ..paired }).contains(&Act::Move));
        x.host = Named { name: "forge".into(), state: "connected".into(), ..Default::default() };
        assert!(!first(&x, paired).contains(&Act::Move));
    }

    #[test]
    fn snooze_offers_its_choices_and_a_snoozed_session_offers_wake() {
        use crate::snooze::{For, Snooze};
        let now = t("2026-11-26T10:00:00Z");
        let at = Offer { now: Some(now), ..Offer::default() };
        let mut x = session();
        let snooze = offered(&x, at)[2][1].clone();
        assert_eq!(snooze.label, "Snooze");
        assert_eq!(snooze.sub.iter().map(|e| (e.label.as_str(), e.act.clone())).collect::<Vec<_>>(), vec![("For an hour", Act::Snooze(For::Hour)), ("Until tomorrow morning", Act::Snooze(For::Morning))]);
        x.status = "busy".into();
        assert_eq!(offered(&x, at)[2][1].sub.last().map(|e| e.act.clone()), Some(Act::Snooze(For::TurnEnds)));
        x.snooze = Some(Snooze { snoozed_at: "2026-11-26T09:00:00Z".into(), until: "2026-11-26T11:00:00Z".into(), wake: "time".into() });
        let wake = offered(&x, at)[2][1].clone();
        assert_eq!((wake.label.as_str(), wake.act, wake.sub.len()), ("Wake", Act::Wake, 0));
        let later = Offer { now: Some(t("2026-11-26T11:00:00Z")), ..Offer::default() };
        assert_eq!(offered(&x, later)[2][1].label, "Snooze", "a snooze that ran out is snoozed again, not woken");
        x.archived = true;
        assert!(!offered(&x, at).concat().iter().any(|e| matches!(e.act, Act::Snooze(_) | Act::Wake)), "the daemon refuses to snooze an archived session");
    }

    #[test]
    fn a_snooze_lands_and_restores_like_the_other_toggles() {
        use crate::snooze::Snooze;
        let mut x = session();
        let snooze = Snooze { snoozed_at: "2026-11-26T09:00:00Z".into(), until: "2026-11-26T11:00:00Z".into(), wake: "time".into() };
        let patch = Patch::Snoozed(Some(snooze.clone()));
        assert!(!patch.shown(&x));
        patch.apply(&mut x);
        assert!(patch.shown(&x));
        patch.restore(&mut x, &session());
        assert_eq!(x.snooze, None);
        assert!(Patch::Snoozed(None).shown(&x));
    }

    #[test]
    fn only_a_claude_or_codex_conversation_in_a_project_can_be_made_its_lead() {
        let mut x = session();
        x.surface = "claude".into();
        assert_eq!(make_lead(&x, false), None, "a session outside any project");
        x.project = Some(Named { name: "app".into(), ..Default::default() });
        assert_eq!(make_lead(&x, false), Some(Entry::on(Act::MakeLead, "Make Project Lead")));
        assert_eq!(make_lead(&x, true), None, "it already leads the project");
        x.subagent = Some(serde_json::json!({"parentId": "s0"}));
        assert_eq!(make_lead(&x, false), None);
        x.subagent = None;
        x.surface = "notion".into();
        assert_eq!(make_lead(&x, false), None);
    }

    #[test]
    fn read_state_is_offered_only_where_the_session_keeps_one() {
        assert!(!entries(&session()).concat().iter().any(|e| matches!(e.act, Act::Read(_))));
    }

    #[test]
    fn the_terminal_opens_only_for_a_focusable_session_on_this_computer() {
        let mut x = session();
        assert!(!entries(&x).concat().iter().any(|e| e.act == Act::Terminal));
        x.runtime = Some(Runtime { focusable: true });
        let terminal = entries(&x).concat().into_iter().find(|e| e.act == Act::Terminal).unwrap();
        assert!(terminal.enabled);
        x.host = Named { name: "forge".into(), state: "connected".into(), ..Default::default() };
        let terminal = entries(&x).concat().into_iter().find(|e| e.act == Act::Terminal).unwrap();
        assert!(!terminal.enabled);
        assert_eq!(terminal.note.as_deref(), Some("Runs on forge"));
    }

    #[test]
    fn a_codex_or_claude_session_on_this_computer_can_be_called() {
        let mut x = session();
        assert!(!entries(&x).concat().iter().any(|e| e.act == Act::Call));
        x.surface = "claude".into();
        let call = entries(&x).concat().into_iter().find(|e| e.act == Act::Call).unwrap();
        assert_eq!((call.label.as_str(), call.enabled), ("Call this session…", true));
        x.host = Named { name: "forge".into(), state: "connected".into(), ..Default::default() };
        let call = entries(&x).concat().into_iter().find(|e| e.act == Act::Call).unwrap();
        assert!(!call.enabled);
        assert_eq!(call.note.as_deref(), Some("Runs on forge"));
    }

    #[test]
    fn a_session_with_no_host_reported_is_on_this_computer() {
        let mut x = session();
        x.host = Named::default();
        assert!(x.local());
    }

    #[test]
    fn each_pull_request_with_a_link_gets_an_entry() {
        let mut x = session();
        x.prs = vec![Pr { number: 12, title: "Fix it".into(), url: "https://github.com/o/r/pull/12".into(), ..Default::default() }];
        let open = &entries(&x)[0];
        assert_eq!(open[2].label, "Open pull request");
        assert_eq!(open[2].act, Act::Pr("https://github.com/o/r/pull/12".into()));
        assert_eq!(open[2].note.as_deref(), Some("Fix it"));
        x.prs.push(Pr { number: 13, title: String::new(), url: "https://github.com/o/r/pull/13".into(), watch: true, ..Default::default() });
        x.prs.push(Pr { number: 14, title: "No link".into(), url: String::new(), ..Default::default() });
        assert_eq!(labels(&x)[0], vec!["Open in New Window", "Rename…", "Open pull request #12", "Open pull request #13"]);
    }

    #[test]
    fn each_linked_pull_request_can_be_watched_or_unlinked_and_another_linked() {
        let mut x = session();
        x.prs = vec![Pr { number: 12, url: "https://github.com/o/r/pull/12".into(), ..Default::default() }];
        let group = &entries(&x)[1];
        assert_eq!(group.iter().map(|e| (e.label.as_str(), e.act.clone())).collect::<Vec<_>>(), vec![
            ("Watch pull request", Act::PrWatch("https://github.com/o/r/pull/12".into(), true)),
            ("Unlink pull request", Act::PrUnlink("https://github.com/o/r/pull/12".into())),
            ("Link a pull request…", Act::PrLink),
        ]);
        x.prs.push(Pr { number: 13, url: "https://github.com/o/r/pull/13".into(), watch: true, problem: "GitHub rate limits reads".into(), ..Default::default() });
        let group = &entries(&x)[1];
        assert_eq!(group[0].label, "Watch #12");
        assert_eq!((group[2].label.as_str(), group[2].act.clone()), ("Stop watching #13", Act::PrWatch("https://github.com/o/r/pull/13".into(), false)));
        assert_eq!(group[2].note.as_deref(), Some("GitHub rate limits reads"));
        x.read_only = true;
        assert_eq!(entries(&x).len(), 2);
    }

    #[test]
    fn the_pull_request_the_daemon_linked_is_found_from_what_was_typed() {
        let pr = Pr { repo: "github.com/Owner/Repo".into(), number: 12, url: "https://github.com/Owner/Repo/pull/12".into(), ..Default::default() };
        for asked in ["12", "#12", " https://github.com/owner/repo/pull/12 ", "https://github.com/Owner/Repo/pull/12/", "https://github.com/Owner/Repo/pull/12?w=1", "https://github.com/Owner/Repo/pull/12#discussion", "https://github.com/Owner/Repo.git/pull/12", "https://github.com//Owner/Repo/pull/12", "https://github.com/%4Fwner/Rep%6F/pull/12"] {
            assert!(names_pr(asked, &pr), "{asked}");
        }
        for asked in ["13", "https://github.com/Owner/Repo//pull/12", "https://me@github.com/Owner/Repo/pull/12", "ftp://github.com/Owner/Repo/pull/12", "https://git.example.com/Owner/Repo/pull/12", "https://github.com/Owner/Other/pull/12", "https://github.com/Owner/Repo/pull/13", "https://github.com/Owner/Repo/issues/12", "fix"] {
            assert!(!names_pr(asked, &pr), "{asked}");
        }
        let enterprise = Pr { repo: "git.example.com/team/app".into(), number: 3, ..Default::default() };
        assert!(names_pr("https://git.example.com/team/app/pull/3", &enterprise));
        assert!(names_pr("https://GIT.example.com:443/team/app/pull/3", &enterprise));
        assert!(!names_pr("https://git.example.com/other/team/app/pull/3", &enterprise));
    }

    #[test]
    fn a_pull_request_is_a_link_or_a_number() {
        assert_eq!(pr_problem(" "), Some("Paste a pull request link, or its number."));
        assert_eq!(pr_problem("#34"), None);
        assert_eq!(pr_problem("https://github.com/o/r/pull/34"), None);
        assert_eq!(pr_problem("https://github.com/o/r/%70ull/34"), None);
        assert_eq!(pr_problem("https://github.com/o/r/issues/34"), Some("That isn't a pull request link or number."));
        assert_eq!(pr_problem("https://github.com/o/r/pull/0"), Some("That isn't a pull request link or number."));
        assert_eq!(pr_problem("9223372036854775807"), None);
        assert_eq!(pr_problem("#https://github.com/o/r/pull/12"), None);
        let pr = Pr { repo: "github.com/o/r".into(), number: 12, ..Default::default() };
        assert!(names_pr("#https://github.com/o/r/pull/12", &pr));
        assert!(!names_pr("https://github.com/o/./r/pull/12", &pr));
        for refused in ["##12", "9223372036854775808", "https://github.com?x=/o/r/pull/12", "https://@github.com/o/r/pull/12", "https://github.com/o/./r/pull/12", "https://github.com/x/../o/r/pull/12", "https://github.com/o/r/pull/9223372036854775808", "https://github.com/o w/r/pull/3", "https://github.com/o/../pull/3", "https://github.com/o/r!/pull/3"] {
            assert_eq!(pr_problem(refused), Some("That isn't a pull request link or number."), "{refused}");
        }
        assert_eq!(pr_problem("0"), Some("That isn't a pull request link or number."));
        assert_eq!(pr_problem("fix it"), Some("That isn't a pull request link or number."));
    }

    #[test]
    fn rename_refuses_what_the_daemon_refuses() {
        assert_eq!(rename_problem("", None), Some("Enter a name."));
        assert_eq!(rename_problem("  ", Some("scout")), None);
        assert!(clears("@", Some("scout")));
        assert_eq!(rename_problem("two words", None), Some("Names can't contain spaces, /, or #."));
        assert_eq!(rename_problem("a/b", None), Some("Names can't contain spaces, /, or #."));
        assert_eq!(rename_problem("a#b", None), Some("Names can't contain spaces, /, or #."));
        assert_eq!(rename_problem(&"x".repeat(81), None), Some("That name is too long."));
        assert_eq!(rename_problem(&"x".repeat(80), None), None);
        assert_eq!(rename_problem(" @scout ", None), None);
        assert_eq!(normalized(" @scout "), "scout");
        assert!(unchanged("@scout", Some("scout")));
        assert!(unchanged("", None));
        assert!(!unchanged("scout2", Some("scout")));
    }

    #[test]
    fn a_landed_change_shows_on_the_session() {
        let mut x = session();
        Patch::Pinned(Some("2026-11-26T10:00:00Z".into())).apply(&mut x);
        Patch::Archived(true).apply(&mut x);
        Patch::Alias(Some("scout".into())).apply(&mut x);
        Patch::Read { receipt: ReadState { first_unread: "item-2".into(), revision: "r2".into() }, from: vec!["r1".into()] }.apply(&mut x);
        assert!(x.pinned() && x.archived && x.unread());
        assert_eq!(x.title(), "@scout");
        Patch::Pinned(None).apply(&mut x);
        Patch::Alias(None).apply(&mut x);
        assert!(!x.pinned());
        assert_eq!(x.alias, None);
    }

    #[test]
    fn a_read_receipt_holds_until_the_row_moves_past_the_revision_it_replaced() {
        let mut x = session();
        let read = Patch::Read { receipt: ReadState { first_unread: String::new(), revision: "B".into() }, from: vec!["A".into()] };
        x.read_state = Some(ReadState { first_unread: "item-1".into(), revision: "A".into() });
        assert!(!read.shown(&x), "the row is still at the revision the mark replaced");
        x.read_state = Some(ReadState { first_unread: String::new(), revision: "B".into() });
        assert!(read.shown(&x));
        x.read_state = Some(ReadState { first_unread: "item-7".into(), revision: "C".into() });
        assert!(read.shown(&x), "a later revision is the daemon's word");
    }

    #[test]
    fn a_later_read_mark_remembers_every_revision_before_it() {
        let read = Patch::Read { receipt: ReadState { first_unread: String::new(), revision: "B".into() }, from: vec!["A".into()] };
        let mut unread = Patch::Read { receipt: ReadState { first_unread: "item-1".into(), revision: "C".into() }, from: vec!["B".into()] };
        unread.inherit(&read);
        let mut x = session();
        for stale in ["A", "B"] {
            x.read_state = Some(ReadState { first_unread: String::new(), revision: stale.into() });
            assert!(!unread.shown(&x), "{stale} is older than C");
        }
        x.read_state = Some(ReadState { first_unread: "item-1".into(), revision: "C".into() });
        assert!(unread.shown(&x));
    }

    #[test]
    fn pinned_sessions_stay_in_the_sidebar() {
        let now = time::OffsetDateTime::now_utc();
        let mut x = session();
        x.last_active = "2020-01-01T00:00:00Z".into();
        assert!(!x.visible(now));
        x.pinned_at = Some("2026-11-26T10:00:00Z".into());
        assert!(x.visible(now));
        x.archived = true;
        assert!(!x.visible(now));
    }
}
