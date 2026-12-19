pub mod decision_card;
pub mod decisions;
pub mod decisions_page;
pub mod earlier;
pub mod extension_sheets;
pub mod extensions;
pub mod inbox;
pub mod jump;
pub mod lanes;
pub mod layout;
pub mod listing;
pub mod nav;
pub mod worktrees;
pub(crate) mod need_acts;
mod now;
pub mod overview;
pub mod panel;
pub(crate) mod project;
pub mod projects;
mod revisions;
pub mod rows;
pub mod search;
pub mod sessions;
pub mod ui;
pub mod work;
pub mod work_row;
pub mod worksearch;

use rune_kit::Kit;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use rune::{Cx, El, Key, KeyEvent, TextEdit, Tx};
use rune_kit::shell::{self, PaneState};

pub use feed::derive::text::{plain, preview, short_id};
pub use feed::derive::live::Overview;
pub use feed::derive::{GROUPS, Group, Happened, Line, Need, NeedKind, PHASES, Project, Target, Work, WorkKey, World};

use crate::{App, Screen};

pub struct Over {
    pub live: Overview,
    pub d: World,
    pub needs: Vec<Need>,
    pub listed: Vec<Need>,
    pub hands_on: Vec<String>,
    pub history: nav::History,
    pub walking: bool,
    pub now_brief: bool,
    pub now_side: PaneState,
    pub now_rail: PaneState,
    pub now_centre_hidden: bool,
    pub now_focus: Option<(usize, [bool; 3])>,
    pub boards: HashMap<String, bool>,
    pub lanes: Option<lanes::Lanes>,
    pub looked_now: Option<String>,
    pub looked: HashMap<String, String>,
    pub persist: bool,
    pub sidebar: PaneState,
    pub inspector: PaneState,
    pub chosen: crate::over::ui::Chosen,
    pub jump: Option<TextEdit>,
    pub jump_ix: (String, usize),
    pub need_ix: usize,
    pub open_lanes: HashSet<String>,
    pub widths: HashMap<String, f32>,
    pub notice: Option<String>,
    pub overview_timeout: Option<String>,
    pub timeout_due: bool,
    pub session_notices: HashMap<String, (u64, String)>,
    notices_said: u64,
    pub list: listing::State,
    pub sessions_project: Option<String>,
    pub sessions_project_open: bool,
    pub sessions_query: TextEdit,
    pub inbox: inbox::State,
    pub ext: extensions::State,
    pub search: search::State,
    pub projects: projects::State,
    pub work: work::State,
    pub worksearch: worksearch::State,
    digests: RefCell<Option<(Option<String>, Digests)>>,
    held: RefCell<feed::derive::digest_held::Held>,
}

pub type Digests = Rc<Vec<(Project, std::sync::Arc<Vec<Line>>)>>;

impl Over {
    pub fn new(mut live: Overview, persist: bool) -> Over {
        let d = live.world(&[]);
        let needs = d.needs();
        Over {
            hands_on: d.hands_on(&[]).iter().map(|x| x.id.clone()).collect(),
            needs,
            live,
            d,
            history: nav::History::default(),
            walking: false,
            now_brief: false,
            now_side: PaneState::new(300.0).range(200.0, 480.0),
            now_rail: PaneState::new(340.0).range(260.0, 520.0),
            now_centre_hidden: false,
            now_focus: None,
            boards: HashMap::new(),
            lanes: None,
            looked_now: None,
            listed: Vec::new(),
            looked: HashMap::new(),
            persist,
            sidebar: PaneState::new(300.0).range(200.0, 480.0),
            inspector: PaneState::new(340.0).range(260.0, 900.0),
            chosen: Default::default(),
            jump: None,
            jump_ix: (String::new(), 0),
            need_ix: 0,
            open_lanes: HashSet::new(),
            widths: HashMap::new(),
            notice: None,
            overview_timeout: None,
            timeout_due: false,
            session_notices: HashMap::new(),
            notices_said: 0,
            list: listing::State::default(),
            sessions_project: None,
            sessions_project_open: false,
            sessions_query: TextEdit::new(""),
            inbox: inbox::State::default(),
            ext: extensions::State::new(),
            search: search::State::default(),
            projects: projects::State::default(),
            work: work::State::default(),
            worksearch: worksearch::State::default(),
            digests: RefCell::new(None),
            held: RefCell::default(),
        }
    }

    pub fn rebuild(&mut self, panes: &[(&str, &[feed::Item], Option<u64>)], shown: Option<time::OffsetDateTime>) -> bool {
        let mut d = self.live.world(panes);
        if let Some(shown) = shown {
            d.shown = shown;
        }
        let focused = self.needs.get(self.need_ix).map(|n| n.target.clone());
        let hands_on: Vec<String> = d.hands_on(&[]).iter().map(|x| x.id.clone()).collect();
        let mut needs = d.needs_with(self.inbox.inbox.as_ref());
        self.worksearch.keep(&mut d);
        work::settle(&mut self.work, &mut self.inbox.reviewed, &d, self.inbox.inbox.as_ref());
        needs.retain(|n| !matches!(&n.target, Target::Work(k) if d.work.get(k).is_some_and(|w| inbox::sent_for(&self.inbox, w).is_some())));
        feed::derive::needs::arrange(&mut needs, self.looked_now.as_deref());
        let moved = !(self.d.same_shown(&d) && self.needs == needs && self.hands_on == hands_on);
        self.hands_on = hands_on;
        self.listed = needs.clone();
        self.needs = needs;
        self.d = d;
        self.world_changed();
        self.refocus(focused);
        moved
    }

    pub fn world_changed(&mut self) {
        self.digests.get_mut().take();
    }

    pub fn digests(&self) -> Digests {
        let looked = self.looked_now.clone();
        let mut held = self.digests.borrow_mut();
        if let Some((_, digests)) = held.as_ref().filter(|(at, _)| *at == looked) {
            return digests.clone();
        }
        let digests: Digests = Rc::new(self.d.digests_held(&mut self.held.borrow_mut(), self.d.window(looked.as_deref())).into_iter().map(|(p, lines)| (p.clone(), lines)).collect());
        *held = Some((looked, digests.clone()));
        digests
    }

    pub fn needs_count(&self) -> Option<usize> {
        self.counted(self.needs.len())
    }

    pub fn counted(&self, n: usize) -> Option<usize> {
        if !self.inbox.reading() {
            return Some(n);
        }
        feed::decisions::needs_count(self.inbox.inbox.as_ref(), n)
    }

    pub fn arrange(&mut self) {
        let focused = self.needs.get(self.need_ix).map(|n| n.target.clone());
        feed::derive::needs::arrange(&mut self.needs, self.looked_now.as_deref());
        self.refocus(focused);
    }

    pub fn refocus(&mut self, focused: Option<Target>) {
        self.need_ix = match focused.and_then(|t| self.needs.iter().position(|n| n.target == t)) {
            Some(at) => at,
            None => self.need_ix.min(self.needs.len().saturating_sub(1)),
        };
    }

    pub fn looked_at(&self, screen: &Screen) -> Option<&str> {
        match screen {
            Screen::Now => self.looked_now.as_deref(),
            Screen::Project(key) => self.looked.get(key).map(String::as_str),
            _ => None,
        }
    }
}

pub fn decisions_project(s: &App) -> Option<String> {
    match &s.screen {
        Screen::Project(key) | Screen::Decisions(key) => Some(key.clone()),
        Screen::Work(key) => s.ov.d.work.get(key).map(|w| w.project.clone()),
        Screen::Session => s.selected.as_deref().and_then(|id| crate::session(s, id)).filter(|x| x.project.is_some()).map(feed::catalog::Session::project_key),
        _ => None,
    }
}

pub fn open_decisions(s: &mut App) -> bool {
    let Some(key) = decisions_project(s).filter(|key| s.ov.d.project(key).is_some()) else { return false };
    go(s, Screen::Decisions(key));
    true
}

pub fn back(s: &mut App) {
    if !nav::back(s) {
        go(s, Screen::Now);
    }
}

fn leave(s: &mut App) {
    if matches!(s.screen, Screen::Session | Screen::NewSession) {
        crate::ui::tabs::unmeasured(s);
    }
    let Ok(at) = crate::quiet::wall(s).format(&time::format_description::well_known::Rfc3339) else { return };
    match &s.screen {
        Screen::Now => {
            s.ov.looked_now = Some(at);
            s.ov.arrange();
        }
        Screen::Project(key) => {
            s.ov.looked.insert(key.clone(), at);
        }
        _ => {}
    }
}

fn lead_of(s: &App, key: &str) -> Option<String> {
    s.ov.d.project(key).and_then(|p| p.lead.clone())
}

pub fn arrive(s: &mut App) {
    match s.screen.clone() {
        Screen::Project(key) => {
            crate::fetch_ledger(s, &key);
            if let Some(lead) = lead_of(s, &key) {
                let lead = feed::composer::current(&s.rekeyed, &lead).to_string();
                crate::load_pane(s, &lead);
                crate::fetch_requests(s, &lead);
            }
        }
        Screen::Session => {
            if let Some(id) = s.selected.clone() {
                crate::load_pane(s, &id);
            }
        }
        Screen::Extensions | Screen::Extension(_) => extensions::arrived(s),
        _ => {}
    }
}

pub fn go(s: &mut App, to: Screen) {
    go_to(s, to, None);
}

pub fn go_to(s: &mut App, to: Screen, lanes: Option<lanes::Lanes>) {
    crate::link::moved();
    let from = nav::here(s);
    if s.screen != to {
        leave(s);
        s.screen = to;
    }
    s.ov.lanes = lanes;
    left_overlays(s);
    crate::switch_composer(s);
    arrive(s);
    landed(s);
    nav::went(s, from);
}

pub fn close_palette(s: &mut App) {
    if crate::ui::window::shows(s, crate::ui::window::Kind::Jump) {
        s.ov.jump = None;
    }
}

pub fn say_on(s: &mut App, session: &str, said: String) {
    tell_window(s, session, said.clone());
    s.ov.notice = Some(said);
}

pub fn say_here(s: &mut App, said: String) {
    match s.selected.clone().filter(|_| s.windows.current() != crate::ui::window::MAIN) {
        Some(session) => tell_window(s, &session, said),
        None => s.ov.notice = Some(said),
    }
}

pub fn tell_window(s: &mut App, session: &str, said: String) {
    let id = feed::composer::current(&s.rekeyed, session).to_string();
    if s.windows.of(&id).is_none() {
        return;
    }
    dismiss_window_notice(s, &id);
    s.ov.notices_said += 1;
    s.ov.session_notices.insert(id, (s.ov.notices_said, said));
}

pub fn window_notice<'a>(s: &'a App, session: &str) -> Option<&'a str> {
    s.ov.session_notices.iter().filter(|(id, _)| feed::composer::current(&s.rekeyed, id) == session).max_by_key(|(_, (n, _))| *n).map(|(_, (_, said))| said.as_str())
}

pub fn dismiss_window_notice(s: &mut App, session: &str) {
    let rekeyed = s.rekeyed.clone();
    s.ov.session_notices.retain(|id, _| feed::composer::current(&rekeyed, id) != session);
}

fn left_overlays(s: &mut App) {
    close_palette(s);
    s.ov.inbox.menu = None;
    if s.windows.current() == crate::ui::window::MAIN {
        s.ov.notice = None;
    }
}

fn landed(s: &mut App) {
    if let Screen::Work(key) = s.screen.clone() {
        worksearch::reread(s, &key);
    }
}

pub fn composer_target(s: &App) -> Option<String> {
    match &s.screen {
        Screen::Session => s.selected.clone(),
        Screen::Project(key) => lead_of(s, key).map(|lead| feed::composer::current(&s.rekeyed, &lead).to_string()),
        _ => None,
    }
}

pub fn open_session(s: &mut App, id: &str) {
    if s.screen != Screen::Session {
        leave(s);
    }
    left_overlays(s);
    crate::select(s, id);
}

pub fn open_target(s: &mut App, t: &Target) {
    match t {
        Target::Session(id) => open_session(s, id),
        Target::Work(key) => go(s, Screen::Work(key.clone())),
        Target::Project(key) => go(s, Screen::Project(key.clone())),
    }
}

pub fn lead_answers<'a>(s: &'a App, n: &Need) -> Option<&'a feed::decisions::Decision> {
    let Target::Session(id) = &n.target else { return None };
    let lead = s.ov.d.project(&n.project_key)?.lead.as_deref()?;
    if feed::composer::current(&s.rekeyed, lead) == feed::composer::current(&s.rekeyed, id) {
        return None;
    }
    need_acts::answering(s, n)
}

pub fn crew_asks<'a>(s: &'a App, key: &str) -> Vec<&'a feed::decisions::Decision> {
    s.ov.needs.iter().filter(|n| n.project_key == key).filter_map(|n| lead_answers(s, n)).collect()
}

pub fn session_ask<'a>(s: &'a App, id: &str) -> Option<&'a feed::decisions::Decision> {
    s.ov.needs.iter().find(|n| n.target == Target::Session(id.to_string())).and_then(|n| need_acts::answering(s, n))
}

pub fn open_need(s: &mut App, t: &Target, tx: &mut Tx) {
    if let Some((key, ask)) = s.ov.needs.iter().find(|n| &n.target == t).and_then(|n| lead_answers(s, n).map(|d| (n.project_key.clone(), d.id()))) {
        close_palette(s);
        s.ov.boards.insert(key.clone(), false);
        go(s, Screen::Project(key));
        tx.scroll_into_view(format!("ask-card-{ask}"));
        return;
    }
    let open = match t {
        Target::Session(id) => current_session(s).map(String::from).or_else(|| lead_chat_shown(s)).filter(|open| open == feed::composer::current(&s.rekeyed, id)),
        _ => None,
    };
    let Some(id) = open else { return open_target(s, t) };
    close_palette(s);
    let answers = crate::session(s, &id).and_then(|x| crate::ui::waiting::open_request(s, x)).map(|r| (r.id.clone(), crate::ui::waiting::answer_field(s, r).unwrap_or_else(|| "waiting-card".into())));
    match answers {
        Some((request, field)) => crate::ui::waiting::focus_answer(s, &request, &field, tx),
        None => s.composer.focused = true,
    }
    tx.scroll_to_bottom(format!("transcript-{id}"));
    if let Some(n) = s.ov.needs.iter().find(|n| &n.target == t) {
        s.ov.notice = Some(format!("{} is already open. {}: {}", n.who, n.kind.ask(), n.title));
    }
}

pub fn focused_need(s: &App) -> Option<Target> {
    s.ov.needs.get(s.ov.need_ix).map(|n| n.target.clone())
}

pub fn request_led(s: &App, id: &str) -> bool {
    let host = id.split_once("::").map_or("", |(host, _)| host);
    s.requests.contains_key(id) && s.ov.inbox.decided.get(host).is_none_or(|read| s.requests_at.get(id).is_some_and(|at| at > read))
}

pub fn requested_needs(s: &mut App, focused: Option<Target>) {
    let mut needs = s.ov.listed.clone();
    for (id, requests) in &s.requests {
        if !request_led(s, id) {
            continue;
        }
        let target = Target::Session(id.clone());
        let open: Vec<&feed::catalog::OpenRequest> = requests.iter().filter(|r| !s.is_settled(&r.id)).collect();
        let held = |r: &feed::catalog::OpenRequest| open.iter().any(|o| o.id == r.id);
        let approved = match need_acts::first_for(s, id).map(|d| d.requests.iter().filter(|r| r.kind != "ask").collect::<Vec<_>>()).filter(|p| !p.is_empty()) {
            Some(permissions) => permissions.into_iter().all(held),
            None => open.iter().any(|r| r.kind != "ask"),
        };
        if !approved {
            needs.retain(|x| x.target != target || x.kind != NeedKind::Approval);
        }
        match s.ov.d.request_need(id, &open) {
            Some(n) => {
                needs.retain(|x| x.target != target || matches!(x.kind, NeedKind::Stopped | NeedKind::Approval));
                if !needs.iter().any(|x| x.target == target) {
                    needs.push(n);
                }
            }
            None => needs.retain(|x| x.target != target || x.kind != NeedKind::Question),
        }
    }
    feed::derive::needs::arrange(&mut needs, s.ov.looked_now.as_deref());
    s.ov.needs = needs;
    s.ov.refocus(focused);
}

fn lead_chat_shown(s: &App) -> Option<String> {
    match &s.screen {
        Screen::Project(key) if !layout::board_for(s, key) && lanes::shown(s).is_none() => composer_target(s),
        _ => None,
    }
}

pub fn project_lead_shown(s: &App) -> Option<String> {
    match &s.screen {
        Screen::Project(_) => composer_target(s),
        _ => None,
    }
}

fn current_session(s: &App) -> Option<&str> {
    match s.screen {
        Screen::Session => s.selected.as_deref(),
        _ => None,
    }
}

pub fn next_need(s: &mut App, tx: &mut Tx) {
    if s.ov.needs.is_empty() {
        return;
    }
    let current = match (&s.screen, current_session(s)) {
        (_, Some(id)) => s.ov.needs.iter().position(|n| matches!(&n.target, Target::Session(t) if feed::composer::current(&s.rekeyed, t) == id)),
        (Screen::Work(key), _) => s.ov.needs.iter().position(|n| matches!(&n.target, Target::Work(k) if k == key)),
        _ => None,
    };
    let ix = current.map(|i| (i + 1) % s.ov.needs.len()).unwrap_or(0);
    s.ov.need_ix = ix;
    let t = s.ov.needs[ix].target.clone();
    open_need(s, &t, tx);
}

pub fn advance(s: &mut App, from: &[Target], said: String) {
    let n = s.ov.needs.len();
    let at = s.ov.needs.iter().position(|x| from.contains(&x.target));
    let next = (0..n).map(|i| at.map_or(i, |a| (a + 1 + i) % n)).find(|&i| !from.contains(&s.ov.needs[i].target));
    match next {
        Some(i) => {
            s.ov.need_ix = i;
            let t = s.ov.needs[i].target.clone();
            open_target(s, &t);
            s.ov.notice = Some(format!("{said}."));
        }
        None => s.ov.notice = Some(format!("{said}. Nothing else needs you.")),
    }
}

pub fn open_jump(s: &mut App, tx: &mut Tx) {
    if s.ov.jump.is_some() && s.windows.current() != crate::ui::window::MAIN {
        crate::ui::window::bring_forward(s, crate::ui::window::MAIN);
        return;
    }
    let mut edit = TextEdit::new("");
    edit.focused = true;
    s.ov.jump = Some(edit);
    s.ov.jump_ix = (String::new(), 0);
    search::forget_codex(s);
    worksearch::forget(s);
    crate::ui::window::give(s, crate::ui::window::Kind::Jump, crate::ui::window::MAIN);
    if s.windows.current() == crate::ui::window::MAIN {
        tx.focus("jump-input", false);
    } else {
        crate::ui::window::bring_forward(s, crate::ui::window::MAIN);
    }
}

thread_local! {
    static OVERLAID: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn set_overlaid(overlaid: bool) {
    OVERLAID.with(|o| o.set(overlaid));
}

pub fn pages_covered(s: &App) -> bool {
    let menus = &s.menus;
    OVERLAID.with(|o| o.get())
        || crate::ui::window::open_in(s, s.windows.current())
        || s.ov.notice.is_some()
        || menus.open.is_some()
        || menus.chip.is_some()
        || menus.confirm.is_some()
        || menus.renaming.is_some()
        || s.attach.menu.is_some()
        || s.holder_menu.is_some()
        || s.accounts.open
        || s.accounts.planning.is_some()
        || !s.limits.warnings.is_empty()
        || s.limits.picking.is_some()
        || (s.screen == crate::Screen::Sessions && (s.ov.list.status_open || s.ov.list.surface_open || s.ov.sessions_project_open))
}

pub fn note_open(s: &App) -> bool {
    s.ov.inbox.note.is_some() || decision_card::menu_open(s) || s.ov.work.words.is_some() || s.asks.enlarged.is_some()
}

pub fn work_review(s: &App, key: &WorkKey) -> Option<feed::decisions::Decision> {
    listed_review(s, key).cloned()
}

pub fn listed_review<'a>(s: &'a App, key: &WorkKey) -> Option<&'a feed::decisions::Decision> {
    feed::review::find_of_key(&s.ov.inbox.inbox.as_ref()?.decisions, key)
}

fn review_key(s: &mut App, key: &WorkKey, verdict: feed::review::Verdict) {
    let Some(d) = work_review(s, key) else { return };
    match verdict {
        feed::review::Verdict::Approve => inbox::review(s, &d, verdict, ""),
        feed::review::Verdict::Reject => inbox::ask_changes(s, &d),
    }
}

pub fn view(s: &App, cx: &mut Cx<App>, layer: &mut Vec<El>, main_kit: &Kit) -> El {
    if let Some(l) = lanes::shown(s) {
        return lanes::view(s, cx, l, main_kit);
    }
    match &s.screen {
        Screen::Now if s.ov.now_brief => now::brief(s, cx, layer, main_kit),
        Screen::Now => now::panes(s, cx, layer, main_kit),
        Screen::Project(key) if layout::board_for(s, key) => overview::page(s, cx, key, main_kit),
        Screen::Project(key) => project::lead(s, cx, key, layer, main_kit),
        Screen::Decisions(key) => decisions_page::view(s, cx, key, main_kit),
        Screen::Work(key) => work::view(s, cx, key, layer, main_kit),
        Screen::Sessions => sessions::view(s, cx, layer, main_kit),
        Screen::Extensions => extensions::hub(s, cx, main_kit),
        Screen::Extension(id) => extensions::page(s, cx, id, main_kit),
        Screen::Session | Screen::NewSession => rune::col(),
    }
}

pub fn overlays(s: &App, layer: &mut Vec<El>, k: &Kit) {
    use crate::ui::window::{Kind, shows};
    if s.ov.jump.is_some() && shows(s, Kind::Jump) {
        jump::view(s, layer, k);
    }
    if shows(s, Kind::Activity) {
        search::activity_view(s, layer, k);
    }
    if shows(s, Kind::Note) {
        decisions::note_dialog(s, layer, k);
        decision_card::menu(s, layer, k);
        work::words_dialog(s, layer, k);
        crate::ui::basis::enlarged_dialog(s, layer, k);
    }
    if shows(s, Kind::Projects) {
        projects::overlays(s, layer, k);
    }
    if shows(s, Kind::Sheets) {
        extension_sheets::overlays(s, layer, k);
    }
}

pub fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    use crate::ui::window::{Kind, shows};
    if s.ov.ext.sheets.is_open() && shows(s, Kind::Sheets) {
        return matches!(ev.key, Key::Escape) && extension_sheets::escape(s);
    }
    if projects::open(s) && shows(s, Kind::Projects) {
        if matches!(ev.key, Key::Escape) {
            projects::close_top(s);
            return true;
        }
        return false;
    }
    if decision_card::menu_open(s) && shows(s, Kind::Note) {
        if matches!(ev.key, Key::Escape) {
            s.ov.inbox.menu = None;
            return true;
        }
        return false;
    }
    if s.ov.inbox.note.is_some() && shows(s, Kind::Note) {
        if matches!(ev.key, Key::Escape) {
            s.ov.inbox.note = None;
            return true;
        }
        return false;
    }
    if s.asks.enlarged.is_some() && shows(s, Kind::Note) {
        if matches!(ev.key, Key::Escape) {
            s.asks.enlarged = None;
            return true;
        }
        return false;
    }
    if s.ov.work.words.is_some() && shows(s, Kind::Note) {
        if matches!(ev.key, Key::Escape) {
            s.ov.work.words = None;
            return true;
        }
        return false;
    }
    if shows(s, Kind::Activity)
        && let Some(done) = search::activity_key(s, ev)
    {
        return done;
    }
    if crate::ui::keys::is(crate::ui::keys::Act::GoToSession, ev, tx) {
        if s.ov.jump.is_some() && shows(s, Kind::Jump) {
            s.ov.jump = None;
        } else {
            open_jump(s, tx);
        }
        return true;
    }
    if s.ov.jump.is_some() && shows(s, Kind::Jump) {
        if !ev.mods.cmd {
            return jump::key(s, ev, tx);
        }
        s.ov.jump = None;
    }
    ordinary(s, ev, tx)
}

pub fn project_slot(ev: &KeyEvent) -> Option<u8> {
    let Key::Command(c @ '1'..='9') = ev.key else { return None };
    (ev.mods.ctrl && !ev.mods.cmd && !ev.mods.alt && !ev.mods.shift).then(|| c as u8 - b'0')
}

fn ordinary(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if crate::ui::keys::on_key(s, ev, tx) {
        return true;
    }
    if ev.mods.cmd && ev.mods.alt {
        let base = tx.key_base().map(|c| c.to_ascii_lowercase());
        match (&s.screen, base) {
            (Screen::Now, Some(c @ ('1' | '2' | '3'))) => {
                let i = c as usize - '1' as usize;
                if ev.mods.shift { layout::focus_pane(s, i) } else { layout::toggle_pane(s, i) }
                return true;
            }
            (Screen::Now, Some('b')) => {
                s.ov.now_brief = !s.ov.now_brief;
                return true;
            }
            (Screen::Project(key), Some('b')) => {
                let key = key.clone();
                layout::toggle_board(s, &key);
                return true;
            }
            _ => {}
        }
    }
    if ev.is_command('s') && ev.mods.shift {
        go(s, Screen::Sessions);
        return true;
    }
    if ev.is_command('d') && ev.mods.shift && !ev.mods.alt && !ev.mods.ctrl {
        return open_decisions(s);
    }
    if ev.is_command('j') {
        next_need(s, tx);
        return true;
    }
    if ev.is_command('n') && ev.mods.shift && !ev.mods.alt && !ev.mods.ctrl {
        go(s, Screen::Now);
        return true;
    }
    if let Some(slot) = project_slot(ev) {
        projects::go_to_shortcut(s, slot);
        return true;
    }
    for (i, c) in ['1', '2', '3', '4', '5'].iter().enumerate() {
        if ev.is_command(*c) && !ev.mods.alt {
            if let Some(id) = s.ov.hands_on.get(i).cloned() {
                open_session(s, &id);
            }
            return true;
        }
    }
    if ev.mods.ctrl && matches!(ev.key, Key::Tab) {
        if !s.ov.hands_on.is_empty() {
            let at = current_session(s).and_then(|id| s.ov.hands_on.iter().position(|x| x == id));
            let n = s.ov.hands_on.len();
            let ix = match at {
                Some(i) if ev.mods.shift => (i + n - 1) % n,
                Some(i) => (i + 1) % n,
                None => 0,
            };
            let id = s.ov.hands_on[ix].clone();
            open_session(s, &id);
        }
        return true;
    }
    if shell::is_sidebar_toggle(ev) {
        if s.screen == Screen::Now && !s.ov.now_brief {
            layout::toggle_pane(s, 0);
        } else {
            s.ov.sidebar.toggle();
        }
        return true;
    }
    if s.composer.focused {
        return false;
    }
    match &ev.key {
        Key::Escape => {
            if s.screen == Screen::Now && !s.ov.now_brief && layout::restore(s) {
                return true;
            }
            nav::back(s);
            true
        }
        Key::Text(t) if !ev.mods.cmd && !ev.mods.ctrl => match t.to_lowercase().as_str() {
            "l" if matches!(s.screen, Screen::Project(_)) => {
                if let Screen::Project(key) = &s.screen
                    && let Some(lead) = lead_of(s, key)
                {
                    open_session(s, &lead);
                }
                true
            }
            "v" => match s.screen.clone() {
                Screen::Now => {
                    s.ov.now_brief = !s.ov.now_brief;
                    true
                }
                Screen::Project(key) => {
                    layout::toggle_board(s, &key);
                    true
                }
                _ => false,
            },
            "a" | "c" if matches!(s.screen, Screen::Work(_)) => {
                if let Screen::Work(key) = s.screen.clone()
                    && s.ov.d.work.get(&key).is_some_and(|w| feed::derive::phase(w) == feed::derive::phase::CHECK)
                {
                    let verdict = if t.eq_ignore_ascii_case("a") { feed::review::Verdict::Approve } else { feed::review::Verdict::Reject };
                    review_key(s, &key, verdict);
                }
                true
            }
            _ => false,
        },
        Key::Enter if s.screen == Screen::Now && ev.mods.shift => inbox::accept_first(s),
        Key::Enter if s.screen == Screen::Now => {
            if let Some(t) = s.ov.needs.get(s.ov.need_ix).map(|n| n.target.clone()) {
                open_target(s, &t);
            }
            true
        }
        Key::Down if s.screen == Screen::Now => {
            s.ov.need_ix = (s.ov.need_ix + 1).min(s.ov.needs.len().saturating_sub(1));
            true
        }
        Key::Up if s.screen == Screen::Now => {
            s.ov.need_ix = s.ov.need_ix.saturating_sub(1);
            true
        }
        _ => false,
    }
}
