use feed::catalog::Session;
use feed::derive::Target;

use crate::marks::Mark;
use crate::ui::session_menu::Marks;
use agenthail_ui::nav::{ProjectView, Route};

use crate::App;

pub const IDLE_SHOWN: usize = 3;
pub const IDLE_HOURS: f64 = 24.0;
const TITLE_CHARS: usize = 40;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Second {
    Asks(String),
    OnAgent(String),
    Error(String),
    Gist(String),
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ChatRow {
    pub id: String,
    pub title: String,
    pub surface: String,
    pub depth: u8,
    pub lead: bool,
    pub mark: Option<Mark>,
    pub second: Option<Second>,
    pub marks: Marks,
    pub selected: bool,
    pub gist: String,
    pub trailing: Option<String>,
    pub menu: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum View {
    Decisions,
    Work,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ViewRow {
    pub view: View,
    pub count: usize,
    pub selected: bool,
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Group {
    pub key: Option<String>,
    pub name: String,
    pub needs: usize,
    pub age: String,
    pub open: bool,
    pub selected: bool,
    pub views: Vec<ViewRow>,
    pub chats: Vec<ChatRow>,
    pub more: usize,
}

impl Group {
    pub fn id(&self) -> String {
        match &self.key {
            Some(key) => format!("p-{key}"),
            None => "p-other".into(),
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq, Hash)]
pub struct Projects {
    pub groups: Vec<Group>,
    pub more: Vec<String>,
}

pub fn chat_key(id: &str) -> String {
    format!("s-{id}")
}

pub fn holds_up(mark: Option<Mark>) -> bool {
    matches!(mark, Some(Mark::YourMove | Mark::Working | Mark::Queued | Mark::Failed | Mark::OnAgent))
}

pub fn mark(s: &App, x: &Session) -> Option<Mark> {
    Mark::of(x, feed::derive::sessions::live(x, &s.ov.needs))
}

fn second(s: &App, x: &Session, mark: Option<Mark>) -> Option<Second> {
    let said = crate::over::preview(&x.display.label);
    match mark? {
        Mark::YourMove => {
            let need = s.ov.needs.iter().find(|n| n.target == Target::Session(x.id.clone()));
            let asks = need.map(|n| crate::over::preview(&n.title)).filter(|t| !t.is_empty()).unwrap_or(said);
            Some(Second::Asks(asks)).filter(|_| x.waits_on_person())
        }
        Mark::OnAgent => Some(Second::OnAgent(said)),
        Mark::Failed => Some(Second::Error(if said.is_empty() { x.display.kind.clone() } else { said })),
        Mark::Working | Mark::Queued => None,
    }
}

pub fn chat_row(s: &App, x: &Session, depth: u8, lead: bool, selected: Option<&str>) -> ChatRow {
    let mark = mark(s, x);
    ChatRow {
        id: x.id.clone(),
        title: feed::derive::text::short_title(&s.ov.d.title(x), TITLE_CHARS),
        surface: x.surface.clone(),
        depth,
        lead,
        mark,
        second: second(s, x, mark),
        marks: Marks::of(x),
        selected: selected == Some(x.id.as_str()),
        gist: s.ov.d.gist(x),
        trailing: None,
        menu: true,
    }
}

pub struct Candidate<'a> {
    pub x: &'a Session,
    pub depth: u8,
    pub lead: bool,
}

pub fn capped<'a>(s: &App, rows: Vec<Candidate<'a>>, selected: Option<&str>) -> (Vec<Candidate<'a>>, usize) {
    let mut idle = 0;
    let total = rows.len();
    let kept: Vec<Candidate<'a>> = rows
        .into_iter()
        .filter(|c| {
            if c.lead || selected == Some(c.x.id.as_str()) || holds_up(mark(s, c.x)) {
                return true;
            }
            let fresh = s.ov.d.hours(&c.x.last_active) < IDLE_HOURS;
            idle += usize::from(fresh);
            fresh && idle <= IDLE_SHOWN
        })
        .collect();
    let more = total - kept.len();
    (kept, more)
}

fn candidates<'a>(s: &'a App, p: &crate::over::Project, selected: Option<&str>) -> Vec<Candidate<'a>> {
    let mut rows: Vec<Candidate<'a>> = s
        .ov
        .d
        .project_rows(p)
        .into_iter()
        .filter_map(|(id, depth)| {
            let x = s.ov.d.session(&id)?;
            (!x.archived || selected == Some(id.as_str())).then_some(Candidate { x, depth, lead: p.lead.as_deref() == Some(id.as_str()) })
        })
        .collect();
    let gone = selected.filter(|id| !rows.iter().any(|c| c.x.id == *id)).and_then(|id| crate::ui::gone::shown(s, id)).filter(|x| x.project_key() == p.key);
    rows.extend(gone.map(|x| Candidate { x, depth: 0, lead: false }));
    rows
}

pub fn open_by_default(s: &App, key: &str, current: Option<&str>) -> bool {
    current == Some(key) || s.ov.d.project(key).is_some_and(|p| candidates(s, p, None).iter().any(|c| matches!(mark(s, c.x), Some(Mark::YourMove | Mark::Working))))
}

pub fn is_open(s: &App, key: &str, current: Option<&str>) -> bool {
    s.ov.groups.get(key).copied().unwrap_or_else(|| open_by_default(s, key, current))
}

fn needs_in(s: &App, key: &str) -> usize {
    s.ov.needs_count().map_or(0, |_| s.ov.needs.iter().filter(|n| n.project_key == key).count())
}

fn decisions_in(s: &App, key: &str) -> usize {
    s.ov.inbox.inbox.as_ref().map_or(0, |found| found.decisions.iter().filter(|d| d.project_id == key && !crate::over::need_acts::stale(s, d)).count())
}

fn views(s: &App, key: &str) -> Vec<ViewRow> {
    let on = |view: ProjectView| matches!(s.route(), Some(Route::Project { key: k, view: v }) if k == key && *v == view);
    let work = on(ProjectView::Work) || matches!(s.route(), Some(Route::Work { key: w }) if s.ov.d.work.get(w).is_some_and(|w| w.project == key));
    vec![ViewRow { view: View::Decisions, count: decisions_in(s, key), selected: on(ProjectView::Decisions) }, ViewRow { view: View::Work, count: 0, selected: work }]
}

pub fn project_group(s: &App, p: &crate::over::Project, current: Option<&str>, selected: Option<&str>) -> Group {
    let open = is_open(s, &p.key, current);
    let (chats, more) = if open {
        let (kept, more) = capped(s, candidates(s, p, selected), selected);
        (kept.into_iter().map(|c| chat_row(s, c.x, c.depth, c.lead, selected)).collect(), more)
    } else {
        (Vec::new(), 0)
    };
    Group {
        key: Some(p.key.clone()),
        name: p.name.clone(),
        needs: needs_in(s, &p.key),
        age: s.ov.d.ago(&p.last_active),
        open,
        selected: matches!(s.route(), Some(Route::Project { key: k, view: ProjectView::Overview }) if *k == p.key),
        views: if open { views(s, &p.key) } else { Vec::new() },
        chats,
        more,
    }
}

pub const OTHER: &str = "";

pub fn other_group(s: &App, selected: Option<&str>) -> Option<Group> {
    let loose: Vec<Candidate<'_>> = s.ov.d.sessions.iter().filter(|x| !x.archived && s.ov.d.project(&x.project_key()).is_none()).map(|x| Candidate { x, depth: 0, lead: false }).collect();
    let shown_selected = selected.and_then(|id| s.ov.d.session(id).or_else(|| crate::ui::gone::shown(s, id))).filter(|x| s.ov.d.project(&x.project_key()).is_none() && !loose.iter().any(|c| c.x.id == x.id));
    if loose.is_empty() && shown_selected.is_none() {
        return None;
    }
    let open = s.ov.groups.get(OTHER).copied().unwrap_or(true);
    let mut chats = Vec::new();
    let mut more = 0;
    if open {
        let (kept, hidden) = capped(s, loose, selected);
        chats = kept.into_iter().map(|c| chat_row(s, c.x, 0, false, selected)).collect();
        chats.extend(shown_selected.map(|x| chat_row(s, x, 0, false, selected)));
        more = hidden;
    }
    Some(Group { key: None, name: "Other chats".into(), needs: 0, age: String::new(), open, selected: false, views: Vec::new(), chats, more })
}

pub fn projects(s: &App, current: Option<&str>, selected: Option<&str>) -> Projects {
    let wanted = |key: &str| current == Some(key) || s.ov.needs.iter().any(|n| n.project_key == key) || s.ov.groups.get(key) == Some(&true);
    let shelf = crate::over::projects::shelf(s, None, wanted);
    let groups = shelf.pinned.iter().chain(&shelf.recent).filter_map(|key| s.ov.d.project(key)).map(|p| project_group(s, p, current, selected)).chain(other_group(s, selected)).collect();
    Projects { groups, more: shelf.more }
}

pub fn order(s: &App, current: Option<&str>, selected: Option<&str>) -> Vec<String> {
    let waiting = s.ov.needs.iter().filter_map(|n| match &n.target {
        Target::Session(id) => Some(id.clone()),
        _ => None,
    });
    let shown = projects(s, current, selected).groups.into_iter().flat_map(|g| g.chats).map(|c| c.id);
    let mut seen = std::collections::HashSet::new();
    waiting.chain(shown).filter(|id| seen.insert(id.clone())).collect()
}
