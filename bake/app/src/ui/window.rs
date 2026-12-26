use std::collections::HashMap;
use std::mem::swap;

use feed::windows::{Frame, Saved};
use rune::{Chrome, SharedWindowSpec, TextEdit, Tx, WindowOptions, WindowPlacement};
use rune_kit::diff::DiffState;

use agenthail_ui::nav::{Event, Nav, Route};

use crate::over::nav::session_of;

use crate::{App, Tab};

pub const CHROME: Chrome = Chrome { full_size_content: true, traffic_lights: Some((20.0, 20.0)), drag_regions: true };

pub type Id = u64;
pub const MAIN: Id = 0;

pub struct Local {
    tab: Tab,
    diff: DiffState,
    diff_shown: crate::ui::session::Shown,
    revealed: Option<String>,
    wake: agenthail_ui::wake::Wake,
    menu: Option<super::session_menu::Open>,
    chip: Option<(String, &'static str)>,
    menu_at: super::spot::Spot,
    confirm: Option<super::session_menu::Confirm>,
    renaming: Option<String>,
    rename_text: TextEdit,
    rename_error: Option<String>,
    rename_saving: bool,
    rename_seq: u64,
    chats: super::chat_pane::Chats,
    inspector: rune_kit::shell::PaneState,
    inspector_chosen: crate::shell::panes::Fit,
    panel_web: crate::web::Webs,
    look: u64,
}

impl Local {
    fn blank(id: Id, nav: Nav) -> Local {
        Local {
            tab: crate::ui::panel::OVERVIEW.to_string(),
            diff: DiffState::new(Vec::new()),
            diff_shown: Default::default(),
            revealed: None,
            wake: agenthail_ui::wake::Wake::default(),
            menu: None,
            chip: None,
            menu_at: super::spot::Spot::Panel,
            confirm: None,
            renaming: None,
            rename_text: TextEdit::new(""),
            rename_error: None,
            rename_saving: false,
            rename_seq: id << 32,
            chats: super::chat_pane::Chats::new(nav),
            inspector: {
                let mut p = rune_kit::shell::PaneState::new(284.0).range(260.0, 520.0);
                p.set_open(false);
                p
            },
            inspector_chosen: Default::default(),
            panel_web: crate::web::Webs::new(),
            look: u64::MAX,
        }
    }
}

impl Local {
    pub fn renaming(&self) -> Option<&str> {
        self.renaming.as_deref()
    }

    pub fn rename_seq(&self) -> u64 {
        self.rename_seq
    }

    pub fn popups(&self) -> impl Iterator<Item = &super::complete::Popup> {
        self.chats.iter().map(|p| &p.popup)
    }
}

pub struct Opened {
    pub id: Id,
    pub session: String,
    pub frame: Option<Frame>,
    title: String,
    handle: Option<rune::WindowHandle>,
}

impl Opened {
    fn frame_or_saved(&self) -> Option<Frame> {
        self.handle.as_ref().and_then(rune::WindowHandle::placement).map(|now| saved_frame(self.frame, now)).or(self.frame)
    }

    fn note_normal(&mut self) {
        if let Some(now) = self.handle.as_ref().and_then(rune::WindowHandle::placement)
            && !now.maximized
            && !now.full_screen
        {
            let frame = Some(placement_frame(now));
            if self.frame != frame {
                self.frame = frame;
                crate::over::layout::touched();
            }
        }
    }
}

fn saved_frame(normal: Option<Frame>, now: WindowPlacement) -> Frame {
    let mut f = placement_frame(now);
    if (now.maximized || now.full_screen) && now.restore.is_none() && let Some(n) = normal {
        (f.x, f.y, f.width, f.height) = (n.x, n.y, n.width, n.height);
    }
    f
}

fn placement_frame(p: WindowPlacement) -> Frame {
    let ((x, y), (width, height)) = p.restore.filter(|_| p.maximized || p.full_screen).unwrap_or((p.position, p.content_size));
    Frame { x, y, width, height, scale: p.scale, maximized: p.maximized, full_screen: p.full_screen }
}

#[derive(Default)]
pub struct Windows {
    current: Id,
    stash: HashMap<Id, Local>,
    pub open: Vec<Opened>,
    next: Id,
    to_show: Vec<(Id, bool)>,
    look: u64,
    owners: [Option<Id>; KINDS.len()],
    focused: Id,
    acts: Vec<(Id, &'static str)>,
    unasked: bool,
}

impl Windows {
    pub fn current(&self) -> Id {
        self.current
    }

    pub fn is_unasked(&self) -> bool {
        self.unasked
    }

    pub fn focused(&self) -> Id {
        self.focused
    }

    pub fn holds(&self, session: &str) -> bool {
        self.open.iter().any(|w| w.session == session)
    }

    pub fn of(&self, session: &str) -> Option<Id> {
        self.open.iter().find(|w| w.session == session).map(|w| w.id)
    }

    pub fn session(&self, id: Id) -> Option<&str> {
        self.open.iter().find(|w| w.id == id).map(|w| w.session.as_str())
    }

}

pub fn saved(s: &App) -> Vec<Saved> {
    let panel = |id| inspector(s, id).and_then(|(p, fit)| crate::shell::panes::dragged(p, fit));
    s.windows.open.iter().map(|w| Saved { session: w.session.clone(), frame: w.frame_or_saved(), panel: panel(w.id) }).collect()
}

pub fn inspector(s: &App, w: Id) -> Option<(&rune_kit::shell::PaneState, &crate::shell::panes::Fit)> {
    if w == s.windows.current { Some((&s.ov.inspector, &s.ov.chosen.inspector)) } else { s.windows.stash.get(&w).map(|l| (&l.inspector, &l.inspector_chosen)) }
}

pub fn main_inspector(s: &App) -> (&rune_kit::shell::PaneState, &crate::shell::panes::Fit) {
    inspector(s, MAIN).unwrap_or((&s.ov.inspector, &s.ov.chosen.inspector))
}

fn swap_in(s: &mut App, l: &mut Local) {
    swap(&mut s.tab, &mut l.tab);
    swap(&mut s.diff, &mut l.diff);
    swap(&mut s.diff_shown, &mut l.diff_shown);
    swap(&mut s.revealed, &mut l.revealed);
    swap(&mut s.wake, &mut l.wake);
    swap(&mut s.menus.open, &mut l.menu);
    swap(&mut s.menus.chip, &mut l.chip);
    swap(&mut s.menus.at, &mut l.menu_at);
    swap(&mut s.menus.confirm, &mut l.confirm);
    swap(&mut s.menus.renaming, &mut l.renaming);
    swap(&mut s.menus.rename_text, &mut l.rename_text);
    swap(&mut s.menus.rename_error, &mut l.rename_error);
    swap(&mut s.menus.rename_saving, &mut l.rename_saving);
    s.menus.swap_rename_seq(&mut l.rename_seq);
    swap(&mut s.chats, &mut l.chats);
    swap(&mut s.ov.inspector, &mut l.inspector);
    swap(&mut s.ov.chosen.inspector, &mut l.inspector_chosen);
    swap(&mut s.panel_web, &mut l.panel_web);
    swap(&mut s.windows.look, &mut l.look);
}

/// Brings every message box of this window and the saved drafts into line. A box someone wrote in wins over the
/// saved draft, which wins over an untouched box.
pub fn keep_drafts(s: &mut App) {
    let panes = s.chats.active_first();
    let mut written: Vec<String> = Vec::new();
    for pane in &panes {
        super::chat_pane::within(s, *pane, |s| {
            let Some(id) = s.chat().composer_for.clone() else { return };
            if !super::paste::recalling(s)
                && let Some(r) = &mut s.chat_mut().recall
            {
                r.edited = true;
            }
            let draft = super::paste::unsent(s);
            if draft != s.chat().agreed && !written.contains(&id) {
                s.drafts.set(&id, &draft);
                s.chat_mut().agreed = draft;
                written.push(id);
            }
        });
    }
    for pane in panes {
        super::chat_pane::within(s, pane, |s| {
            let Some(id) = s.chat().composer_for.clone() else { return };
            let (saved, draft) = (s.drafts.get(&id).to_string(), super::paste::unsent(s));
            if saved != draft && !(saved.is_empty() && draft.trim().is_empty()) {
                super::paste::set_composer(s, &saved);
            }
        });
    }
}

pub fn enter(s: &mut App, w: Id) {
    if s.windows.current == w || (w != MAIN && !s.windows.open.iter().any(|o| o.id == w)) {
        return;
    }
    keep_drafts(s);
    let mut next = s.windows.stash.remove(&w).unwrap_or_else(|| Local::blank(w, Nav::new(Route::home())));
    swap_in(s, &mut next);
    let left = s.windows.current;
    s.windows.stash.insert(left, next);
    s.windows.current = w;
    keep_drafts(s);
}

/// The main window's panes, whichever window is current.
pub fn main_panes(s: &App) -> &super::chat_pane::Chats {
    panes_of(s, MAIN).unwrap_or(&s.chats)
}

pub fn panes_of(s: &App, w: Id) -> Option<&super::chat_pane::Chats> {
    if w == s.windows.current { Some(&s.chats) } else { s.windows.stash.get(&w).map(|l| &l.chats) }
}

pub fn ids(s: &App) -> Vec<Id> {
    let mut ids = vec![s.windows.current];
    ids.extend(std::iter::once(MAIN).chain(s.windows.open.iter().map(|o| o.id)).filter(|w| *w != s.windows.current));
    ids
}

pub fn held_anywhere(s: &App) -> Vec<String> {
    let mut out = shown_sessions(s);
    for id in on_screen(s).flat_map(|(_, panes)| panes.iter()).flat_map(|p| crate::over::nav::open_sessions(&p.nav)) {
        if !out.iter().any(|x| x == id) {
            out.push(id.to_string());
        }
    }
    for id in super::follow::ids(s, super::follow::FACTS) {
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

pub fn shown(s: &App) -> Vec<(Id, String)> {
    let mut out: Vec<(Id, String)> = shown_sessions(s).into_iter().filter_map(|id| showing(s, &id).map(|w| (w, id))).collect();
    if let Some(id) = s.selected().map(str::to_string).filter(|id| !out.iter().any(|(_, x)| x == id)) {
        out.push((s.windows.current, id));
    }
    out
}

/// The other windows a chat in `shown` is open in too.
pub fn shown_again(s: &App) -> Vec<(Id, String)> {
    let first = shown(s);
    let all = on_screen(s).flat_map(|(w, panes)| chats_in(panes).map(move |id| (w, id.to_string())));
    all.filter(|at| !first.contains(at)).collect()
}

pub fn diff_due(s: &App, w: Id, changed: bool) -> bool {
    let due = |tab: &Tab, shown: &crate::ui::session::Shown, selected: Option<&str>| crate::ui::panel::changes_shown(tab) && (changed || shown.chat != selected.unwrap_or_default());
    if w == s.windows.current { due(&s.tab, &s.diff_shown, s.selected()) } else { s.windows.stash.get(&w).is_some_and(|l| due(&l.tab, &l.diff_shown, session_of(&l.chats.current().nav))) }
}

pub fn open(s: &mut App, session: &str) -> Id {
    let session = feed::composer::current(&s.rekeyed, session).to_string();
    if let Some(id) = s.windows.of(&session) {
        return id;
    }
    s.windows.next += 1;
    let id = s.windows.next;
    s.windows.open.push(Opened { id, session: session.clone(), frame: None, title: String::new(), handle: None });
    crate::over::layout::touched();
    s.windows.stash.insert(id, Local::blank(id, Nav::new(Route::session(session.clone()))));
    let back = s.windows.current;
    enter(s, id);
    crate::select(s, &session);
    enter(s, back);
    id
}

pub fn show(s: &mut App, session: &str) -> Id {
    if agenthail_ui::form::follows_width() {
        within(s, MAIN, |s| crate::over::nav::go(s, Route::session(session.to_string())));
        return MAIN;
    }
    let id = open(s, session);
    if let Some(handle) = s.windows.open.iter().find(|o| o.id == id).and_then(|o| o.handle.as_ref()) {
        handle.show();
        handle.focus();
    }
    queue(s, id, false);
    id
}

fn queue(s: &mut App, id: Id, restored: bool) {
    let shown = s.windows.open.iter().any(|o| o.id == id && o.handle.is_some());
    if !shown && !s.windows.to_show.iter().any(|(w, _)| *w == id) {
        s.windows.to_show.push((id, restored));
    }
}

pub fn take_to_show(s: &mut App) -> Vec<(Id, bool)> {
    std::mem::take(&mut s.windows.to_show)
}

pub fn restore(s: &mut App, saved: &[Saved]) -> Vec<Id> {
    let mut ids = Vec::new();
    for w in saved.iter().filter(|_| !agenthail_ui::form::follows_width()) {
        let id = open(s, &w.session);
        if let Some(o) = s.windows.open.iter_mut().find(|o| o.id == id) {
            o.frame = w.frame;
        }
        if let Some(width) = w.panel {
            within(s, id, |s| s.ov.inspector.set_width(width));
        }
        ids.push(id);
        queue(s, id, true);
    }
    ids
}

pub fn close(s: &mut App, id: Id) {
    if id == MAIN || !s.windows.open.iter().any(|o| o.id == id) {
        return;
    }
    let back = if s.windows.current == id { MAIN } else { s.windows.current };
    enter(s, id);
    super::chat_pane::each(s, super::paste::finish);
    keep_drafts(s);
    enter(s, back);
    if let Some(session) = s.windows.session(id).map(|x| feed::composer::current(&s.rekeyed, x).to_string())
        && !s.windows.open.iter().any(|o| o.id != id && feed::composer::current(&s.rekeyed, &o.session) == session)
    {
        crate::over::dismiss_window_notice(s, &session);
    }
    s.windows.stash.remove(&id);
    s.windows.open.retain(|o| o.id != id);
    crate::transcript::forget_window(s, id);
    crate::over::layout::touched();
    let held: Vec<Kind> = KINDS.into_iter().filter(|k| owner(s, *k) == Some(id)).collect();
    for kind in held {
        // It hangs from a button in the closed window.
        if kind == Kind::RoleMenu {
            drop_dialog(s, kind);
        }
        let elsewhere = dialog_session(s, kind).map(|session| showing_other(s, &session));
        if let Some(None) = elsewhere {
            drop_dialog(s, kind);
        }
        s.windows.owners[kind as usize] = if is_open(s, kind) { elsewhere.flatten().or(Some(MAIN)) } else { None };
    }
    s.windows.to_show.retain(|(o, _)| *o != id);
    s.windows.acts.retain(|(o, _)| *o != id);
    if s.windows.focused == id {
        s.windows.focused = MAIN;
    }
    super::inspect::keep_shown(s);
}

fn closed(s: &mut App, tx: &mut Tx) {
    if rune::quitting() {
        return;
    }
    if let Some(id) = tx.window_key().map(id_of).filter(|id| *id != MAIN) {
        crate::hotkey::closed(feed::hotkey::Window::Session(id));
        close(s, id);
    }
}

fn focused(s: &mut App, focused: bool, tx: &mut Tx) {
    if let Some(id) = tx.window_key().map(id_of).filter(|id| *id != MAIN) {
        crate::hotkey::focus(feed::hotkey::Window::Session(id), focused);
        note_focus(s, id, focused);
    }
}

pub fn note_focus(s: &mut App, id: Id, focused: bool) {
    if focused {
        s.windows.focused = id;
    }
}

pub fn menu_act(s: &mut App, act: &'static str, tx: &mut Tx) {
    crate::over::layout::touched();
    let w = s.windows.focused;
    if w == s.windows.current || !exists(s, w) {
        crate::commands::run(s, act, tx);
    } else {
        s.windows.acts.push((w, act));
    }
}

fn run_acts(s: &mut App, tx: &mut Tx) -> bool {
    let w = s.windows.current;
    if !s.windows.acts.iter().any(|(o, _)| *o == w) {
        return false;
    }
    let (mine, rest) = std::mem::take(&mut s.windows.acts).into_iter().partition(|(o, _)| *o == w);
    s.windows.acts = rest;
    for (_, act) in mine {
        crate::commands::run(s, act, tx);
    }
    true
}

pub fn note_frames(s: &mut App) {
    for o in &mut s.windows.open {
        o.note_normal();
    }
}

pub fn open_shown(s: &mut App, tx: &mut Tx) {
    for (id, restored) in take_to_show(s) {
        let Some(o) = s.windows.open.iter().find(|o| o.id == id) else { continue };
        let mut spec = SharedWindowSpec::new(key(id), "Chat", (900.0, 820.0), super::session_window)
            .min_size((620.0, 480.0))
            .options(WindowOptions::default().transparent(true).resizable(true).visible(true))
            .chrome(CHROME)
            .srgb_blend(true)
            .poll(poll)
            .on_key(crate::on_key)
            .on_close(closed)
            .on_focus(focused);
        if let Some(f) = o.frame {
            spec = spec.window_placement(frame_placement(f));
        }
        if restored {
            spec = spec.open_inactive();
        }
        let handle = tx.open_shared_window(spec);
        if let Some(o) = s.windows.open.iter_mut().find(|o| o.id == id) {
            o.handle = Some(handle);
        }
    }
}

fn frame_placement(f: Frame) -> WindowPlacement {
    WindowPlacement { position: (f.x, f.y), content_size: (f.width, f.height), scale: f.scale, maximized: f.maximized, full_screen: f.full_screen, ..Default::default() }
}

fn retitle(s: &mut App, tx: &mut Tx) {
    let id = s.windows.current;
    let Some(session) = s.windows.session(id) else { return };
    let title = crate::session(s, session).map(|x| x.title()).unwrap_or_else(|| "Chat".into());
    if let Some(o) = s.windows.open.iter_mut().find(|o| o.id == id && o.title != title) {
        o.title = title.clone();
        tx.set_title(title);
    }
}

pub fn rekeyed(s: &mut App, old: &str, new: &str) {
    for o in s.windows.open.iter_mut().filter(|o| o.session == old) {
        o.session = new.to_string();
        crate::over::layout::touched();
    }
    let facts = crate::over::nav::facts(s);
    for l in s.windows.stash.values_mut() {
        for p in l.chats.iter_mut() {
            let _ = agenthail_ui::nav::step(&mut p.nav, &facts, Event::Rekeyed { from: old.to_string(), to: new.to_string() });
        }
        l.chats.rekeyed(old, new);
    }
}

pub fn holder(s: &App, holds: impl Fn(&Local) -> bool) -> Option<Id> {
    s.windows.stash.iter().find(|(id, l)| **id != s.windows.current && holds(l)).map(|(id, _)| *id)
}

/// Runs work that arrived by itself, such as a reply from the daemon. It may open a chat but never takes the cursor
/// from the pane in use. Everything the main window's poll does counts, except what [`asked`] lets through.
pub fn unasked<T>(s: &mut App, f: impl FnOnce(&mut App) -> T) -> T {
    as_asked(s, false, f)
}

/// Runs something a person just did that reaches the app through its poll, such as a click on a notification.
pub fn asked<T>(s: &mut App, f: impl FnOnce(&mut App) -> T) -> T {
    as_asked(s, true, f)
}

fn as_asked<T>(s: &mut App, asked: bool, f: impl FnOnce(&mut App) -> T) -> T {
    let was = std::mem::replace(&mut s.windows.unasked, !asked);
    let out = f(s);
    s.windows.unasked = was;
    out
}

pub fn within(s: &mut App, w: Id, f: impl FnOnce(&mut App)) {
    let back = s.windows.current;
    enter(s, w);
    f(s);
    enter(s, back);
}

pub fn key(id: Id) -> String {
    if id == MAIN { "main".into() } else { format!("session-{id}") }
}

fn id_of(key: &str) -> Id {
    key.strip_prefix("session-").and_then(|n| n.parse().ok()).unwrap_or(MAIN)
}

pub fn on_enter(s: &mut App, key: Option<&str>) {
    enter(s, key.map_or(MAIN, id_of));
}

pub fn on_leave(s: &mut App, _: Option<&str>) {
    claim(s);
    enter(s, MAIN);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Jump,
    Note,
    Sheets,
    Projects,
    Queue,
    Adopting,
    Moving,
    Notices,
    PrLink,
    Editor,
    Logs,
    LimitPick,
    Activity,
    Accounts,
    AccountPlan,
    RoleMenu,
}

const KINDS: [Kind; 16] = [
    Kind::Jump,
    Kind::Note,
    Kind::Sheets,
    Kind::Projects,
    Kind::Queue,
    Kind::Adopting,
    Kind::Moving,
    Kind::Notices,
    Kind::PrLink,
    Kind::Editor,
    Kind::Logs,
    Kind::LimitPick,
    Kind::Activity,
    Kind::Accounts,
    Kind::AccountPlan,
    Kind::RoleMenu,
];

pub fn is_open(s: &App, kind: Kind) -> bool {
    let ops = &s.menus.ops;
    match kind {
        Kind::Jump => s.ov.jump.is_some(),
        Kind::Note => crate::over::note_open(s),
        Kind::Sheets => s.ov.ext.sheets.is_open(),
        Kind::Projects => crate::over::projects::covering(s),
        Kind::Queue => super::native_queue::covering(s),
        Kind::Adopting => ops.adopting.is_some(),
        Kind::Moving => ops.moving.is_some(),
        Kind::Notices => !ops.notices.is_empty(),
        Kind::PrLink => s.prs.linking.is_some(),
        Kind::Editor => s.inspect.editing.is_some(),
        Kind::Logs => s.inspect.logs.is_some(),
        Kind::LimitPick => s.limits.picking.is_some(),
        Kind::Activity => crate::over::search::activity_open(s),
        Kind::Accounts => s.accounts.open,
        Kind::AccountPlan => s.accounts.planning.is_some(),
        Kind::RoleMenu => super::role::menu_open(s),
    }
}

fn dialog_session(s: &App, kind: Kind) -> Option<String> {
    match kind {
        Kind::Adopting => s.menus.ops.adopting.as_ref().map(|a| a.session.clone()),
        Kind::Moving => s.menus.ops.moving.as_ref().map(|m| m.session.clone()),
        Kind::PrLink => s.prs.linking.clone(),
        Kind::Editor => s.inspect.editing.as_ref().map(|e| e.session.clone()),
        Kind::Logs => s.inspect.logs.as_ref().map(|l| l.0.clone()),
        Kind::LimitPick => s.limits.picking.as_ref().map(|p| p.0.clone()),
        Kind::Queue => super::native_queue::dialog_session(s),
        Kind::RoleMenu => super::role::menu_session(s),
        _ => None,
    }
}

fn drop_dialog(s: &mut App, kind: Kind) {
    match kind {
        Kind::Adopting => super::session_ops::close_adopt(s),
        Kind::Moving => s.menus.ops.moving = None,
        Kind::PrLink => super::pr_link::close(s),
        Kind::Editor => s.inspect.editing = None,
        Kind::Logs => s.inspect.logs = None,
        Kind::LimitPick => s.limits.picking = None,
        Kind::Queue => super::native_queue::dismiss(s),
        Kind::RoleMenu => super::role::close_menu(s),
        _ => {}
    }
}

fn showing_other(s: &App, session: &str) -> Option<Id> {
    let session = feed::composer::current(&s.rekeyed, session);
    if chats_in(&s.chats).any(|id| id == session) {
        return Some(s.windows.current);
    }
    std::iter::once(MAIN).chain(s.windows.open.iter().map(|o| o.id)).filter(|w| *w != s.windows.current).find(|w| s.windows.stash.get(w).is_some_and(|l| chats_in(&l.chats).any(|id| id == session)))
}

pub fn owner(s: &App, kind: Kind) -> Option<Id> {
    s.windows.owners[kind as usize]
}

pub fn shows(s: &App, kind: Kind) -> bool {
    owner(s, kind).is_none_or(|w| w == s.windows.current)
}

pub fn open_in(s: &App, w: Id) -> bool {
    KINDS.iter().any(|k| is_open(s, *k) && owner(s, *k).is_none_or(|o| o == w))
}

fn claim(s: &mut App) {
    for kind in KINDS {
        let open = is_open(s, kind);
        let slot = &mut s.windows.owners[kind as usize];
        if !open {
            *slot = None;
        } else if slot.is_none() {
            *slot = Some(s.windows.current);
        }
    }
}

fn exists(s: &App, w: Id) -> bool {
    w == MAIN || s.windows.open.iter().any(|o| o.id == w)
}

pub fn give(s: &mut App, kind: Kind, w: Id) {
    if is_open(s, kind) && exists(s, w) {
        s.windows.owners[kind as usize] = Some(w);
    }
}

pub fn bring_forward(s: &App, w: Id) {
    if w == MAIN {
        crate::menubar::front(s);
    } else if let Some(handle) = s.windows.open.iter().find(|o| o.id == w).and_then(|o| o.handle.as_ref()) {
        handle.show();
        handle.focus();
    }
}

pub fn may_open(s: &App, kind: Kind) -> bool {
    match owner(s, kind).filter(|w| *w != s.windows.current && is_open(s, kind)) {
        Some(w) => {
            bring_forward(s, w);
            false
        }
        None => true,
    }
}

pub fn asker_or_showing(s: &App, asker: Id, session: &str) -> Option<Id> {
    Some(asker).filter(|w| exists(s, *w)).or_else(|| showing(s, session))
}


/// The chats a window's panes show.
fn chats_in(panes: &super::chat_pane::Chats) -> impl Iterator<Item = &str> {
    panes.iter().filter_map(|p| session_of(&p.nav))
}

/// Every window's panes, the current window first.
fn on_screen(s: &App) -> impl Iterator<Item = (Id, &super::chat_pane::Chats)> {
    std::iter::once((s.windows.current, &s.chats)).chain(s.windows.stash.iter().filter(|(id, _)| **id != s.windows.current).map(|(id, l)| (*id, &l.chats)))
}

/// The chats in view, in any window.
pub fn drawn_sessions(s: &App) -> Vec<String> {
    on_screen(s).flat_map(|(_, panes)| crate::shell::splits::drawn(panes)).filter_map(|p| session_of(&p.nav)).map(str::to_string).collect()
}

pub fn shown_sessions(s: &App) -> Vec<String> {
    let mut out: Vec<String> = s.selected().map(str::to_string).into_iter().collect();
    for id in on_screen(s).flat_map(|(_, panes)| chats_in(panes)) {
        if !out.iter().any(|x| x == id) {
            out.push(id.to_string());
        }
    }
    out
}

/// The chats that pages show a part of, without being those chats. With `drawn`, only those a zoomed pane doesn't cover.
pub fn read_sessions(s: &App, drawn: bool) -> Vec<String> {
    let panes = on_screen(s).flat_map(|(_, panes)| panes.iter().filter(move |p| !drawn || crate::shell::splits::drawn(panes).any(|d| d.id == p.id)));
    panes.filter_map(|p| crate::kinds::drawn(&p.nav)).filter_map(|at| crate::kinds::of(at).reads(s, at)).collect()
}

/// The pages in view, in any window.
pub fn drawn_pages(s: &App) -> impl Iterator<Item = (Id, &Route)> {
    on_screen(s).flat_map(|(w, panes)| crate::shell::splits::drawn(panes).filter_map(move |p| Some((w, crate::kinds::drawn(&p.nav)?))))
}

/// Whether this one pane still shows `session`.
pub fn spot_shows(s: &App, (window, pane): crate::transcript::Spot, session: &str) -> bool {
    alive(s, window) && on_screen(s).any(|(w, panes)| w == window && panes.get(pane).is_some_and(|p| session_of(&p.nav) == Some(session)))
}

pub fn alive(s: &App, w: Id) -> bool {
    w == s.windows.current || w == MAIN || s.windows.open.iter().any(|o| o.id == w)
}

pub fn extension_panels(s: &App) -> Vec<Id> {
    let shows = |session: Option<&str>, tab: &Tab, inspector: &rune_kit::shell::PaneState| session.is_some() && inspector.is_open() && crate::ui::panel::is_extension(tab);
    let mut out: Vec<Id> = shows(s.selected(), &s.tab, &s.ov.inspector).then_some(s.windows.current).into_iter().collect();
    out.extend(s.windows.stash.iter().filter(|(id, l)| **id != s.windows.current && shows(session_of(&l.chats.current().nav), &l.tab, &l.inspector)).map(|(id, _)| *id));
    out
}

/// The chat and tab each window's open panel is on.
pub fn panels(s: &App) -> Vec<(Id, String, String)> {
    let open = |w, session: Option<&str>, tab: &Tab, inspector: &rune_kit::shell::PaneState| session.filter(|_| inspector.is_open()).map(|id| (w, id.to_string(), tab.clone()));
    let mut out: Vec<(Id, String, String)> = open(s.windows.current, s.selected(), &s.tab, &s.ov.inspector).into_iter().collect();
    for (id, l) in s.windows.stash.iter().filter(|(id, _)| **id != s.windows.current) {
        out.extend(open(*id, session_of(&l.chats.current().nav), &l.tab, &l.inspector));
    }
    out
}

pub fn showing(s: &App, session: &str) -> Option<Id> {
    on_screen(s).find(|(_, panes)| chats_in(panes).any(|id| id == session)).map(|(w, _)| w)
}

pub fn poll(s: &mut App, _: f64, tx: &mut rune::Tx) -> bool {
    let mut changed = false;
    if let Some(session) = s.windows.session(s.windows.current).map(str::to_string)
        && session_of(&s.chat().nav) != Some(session.as_str())
    {
        unasked(s, |s| crate::over::nav::go(s, Route::session(session)));
        changed = true;
    }
    changed |= crate::look::poll_seen(&mut s.windows.look, tx);
    retitle(s, tx);
    changed |= run_acts(s, tx);
    crate::menubar::sync_keys(s);
    let id = s.windows.current;
    if let Some(o) = s.windows.open.iter_mut().find(|o| o.id == id) {
        o.note_normal();
    }
    super::chat_pane::each(s, |s| {
        crate::switch_composer(s);
        changed |= super::complete::pump(s);
    });
    keep_drafts(s);
    super::chat_pane::each(s, super::paste::settle);
    if changed {
        crate::over::layout::touched();
    }
    changed
}

#[cfg(test)]
#[path = "window_tests.rs"]
mod tests;
