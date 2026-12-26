use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use feed::catalog::{Client, RespondError};
use feed::menu::{self, Act, Patch};
use feed::settings::{self, Chip, Choice, ContextUsage, ModelOption, Pick, SessionSettings};
use feed::wake::Sender;
use rune::{PointerPress, TextEdit};

use crate::{App, open_link, session};
use agenthail_ui::wake::channel;

pub use super::session_dialogs::{Marks, button, overlays};

const RETRY: Duration = Duration::from_secs(30);

pub enum Done {
    Settings(String, u64, Result<SessionSettings, String>),
    Models(String, u64, Result<Vec<ModelOption>, String>),
    Context(String, u64, Result<Option<ContextUsage>, String>, u64, Result<feed::inspect::Metadata, String>),
    Acted(String, Act, Result<Option<Patch>, RespondError>),
    Reopened(String, Act, Result<Option<String>, RespondError>),
    Renamed(String, u64, Result<String, RespondError>),
    Set(String, &'static str, String, Result<(), RespondError>),
    Compacted(String, Result<(), RespondError>),
}

pub struct Open {
    pub session: String,
    pub at: Option<PointerPress>,
    pub sub: bool,
}

pub struct Confirm {
    pub session: String,
    pub key: &'static str,
    pub choice: Choice,
}

pub struct Menus {
    pub open: Option<Open>,
    pub chip: Option<(String, &'static str)>,
    /// Where the menu that's open was pressed: this one, or a role's, a queued input's or a decision's.
    pub at: super::spot::Spot,
    pub confirm: Option<Confirm>,
    pub renaming: Option<String>,
    pub rename_text: TextEdit,
    pub rename_error: Option<String>,
    pub rename_saving: bool,
    pub settings: HashMap<String, SessionSettings>,
    pub models: HashMap<String, Vec<ModelOption>>,
    pub context: HashMap<String, ContextUsage>,
    pub busy: HashSet<(String, &'static str)>,
    pub note: HashMap<String, String>,
    pub context_error: HashMap<String, String>,
    leaving: HashMap<String, Vec<String>>,
    seq: u64,
    newest: HashMap<(String, &'static str), u64>,
    rename_seq: u64,
    refreshed: HashMap<String, Instant>,
    models_asked: HashMap<String, Instant>,
    models_loading: HashSet<String>,
    settings_asked: HashMap<String, Instant>,
    pub models_error: HashMap<String, String>,
    pub ops: super::session_ops::Ops,
    tx: Sender<Done>,
    rx: Receiver<Done>,
}

impl Menus {
    pub fn new() -> Menus {
        let (tx, rx) = channel();
        Menus {
            open: None,
            chip: None, at: super::spot::Spot::Panel,
            confirm: None,
            renaming: None,
            rename_text: TextEdit::new(""),
            rename_error: None,
            rename_saving: false,
            settings: HashMap::new(),
            models: HashMap::new(),
            context: HashMap::new(),
            busy: HashSet::new(),
            note: HashMap::new(),
            context_error: HashMap::new(),
            leaving: HashMap::new(),
            seq: 0,
            newest: HashMap::new(),
            rename_seq: 0,
            refreshed: HashMap::new(),
            models_asked: HashMap::new(),
            models_loading: HashSet::new(),
            settings_asked: HashMap::new(),
            models_error: HashMap::new(),
            ops: super::session_ops::Ops::new(),
            tx,
            rx,
        }
    }

    fn next(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    fn fresh(&mut self, id: &str, what: &'static str, seq: u64) -> bool {
        let newest = self.newest.entry((id.to_string(), what)).or_default();
        if seq <= *newest {
            return false;
        }
        *newest = seq;
        true
    }

    fn supersede(&mut self, id: &str, what: &'static str) {
        let seq = self.next();
        self.newest.insert((id.to_string(), what), seq);
    }
}

pub fn chips_for(s: &App, id: &str) -> Vec<Chip> {
    let (Some(set), Some(x)) = (s.menus.settings.get(id), session(s, id)) else { return Vec::new() };
    let models = s.menus.models.get(id).map(Vec::as_slice).unwrap_or(&[]);
    settings::chips(set, models, x)
}

fn spawn(s: &App, after: Duration, job: impl FnOnce(&Client) -> Option<Done> + Send + 'static) {
    let Some(client) = s.hosts.client().cloned() else { return };
    let tx = s.menus.tx.clone();
    std::thread::spawn(move || {
        std::thread::sleep(after);
        if let Some(done) = job(&client) {
            let _ = tx.send(done);
        }
    });
}

fn fetch_settings(s: &mut App, id: &str, after: Duration) {
    let (id, seq) = (id.to_string(), s.menus.next());
    let row = session(s, &id).cloned().unwrap_or_else(|| feed::catalog::Session { id: id.clone(), ..Default::default() });
    spawn(s, after, move |c| Some(Done::Settings(id.clone(), seq, c.settings_for(&row).map_err(|e| e.to_string()))));
}

fn fetch_context(s: &mut App, id: &str, after: Duration) -> u64 {
    let (id, seq) = (id.to_string(), s.menus.next());
    let ticket = super::inspect::ticket(s);
    spawn(s, after, move |c| {
        let read = c.context_read(&id);
        Some(Done::Context(id.clone(), seq, read.context, ticket, read.metadata))
    });
    ticket
}

pub(crate) fn reread(s: &mut App, id: &str) -> u64 {
    fetch_context(s, id, Duration::ZERO)
}

fn load_fixture(s: &mut App, id: &str) {
    let Some(f) = &s.fixtures else { return };
    let Ok(raw) = std::fs::read_to_string(format!("{}/settings/{id}.json", f.dir)) else { return };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) else { return };
    if let Ok(set) = feed::reply::parse(value["settings"].clone()) {
        s.menus.settings.insert(id.to_string(), set);
    }
    if let Ok(models) = feed::reply::parse(value["models"].clone()) {
        s.menus.models.insert(id.to_string(), models);
    }
    if let Ok(usage) = feed::reply::parse(value["context"].clone()) {
        s.menus.context.insert(id.to_string(), usage);
    }
}

pub fn load(s: &mut App, id: &str) {
    if s.fixtures.is_some() {
        load_fixture(s, id);
        return;
    }
    s.menus.refreshed.insert(id.to_string(), Instant::now());
    fetch_settings(s, id, Duration::ZERO);
    fetch_context(s, id, Duration::ZERO);
    fetch_models(s, id);
}

pub(crate) fn changed(s: &mut App, id: &str) {
    if s.hosts.client().is_none() || !super::follow::has(s, id, super::follow::FACTS) {
        return;
    }
    s.menus.refreshed.insert(id.to_string(), Instant::now());
    fetch_settings(s, id, Duration::ZERO);
    fetch_context(s, id, Duration::ZERO);
}

pub(crate) fn agent_mode_changed(s: &mut App, id: &str) {
    if s.hosts.client().is_some() && session(s, id).is_some_and(|x| feed::create::is_acp(&x.surface)) {
        fetch_settings(s, id, Duration::ZERO);
    }
}

pub(crate) fn rekey_context(s: &mut App, old: &str, new: &str, collided: bool) {
    super::inspect::carry(&mut s.menus.context, old, new, collided);
    super::inspect::carry(&mut s.menus.context_error, old, new, collided);
    if let Some(seq) = s.menus.newest.remove(&(old.to_string(), "context")) {
        let kept = s.menus.newest.entry((new.to_string(), "context")).or_insert(seq);
        *kept = (*kept).max(seq);
    }
}

pub(crate) fn streamed_context(s: &mut App, id: &str, usage: Option<ContextUsage>) {
    s.menus.context_error.remove(id);
    match usage {
        Some(usage) => s.menus.context.insert(id.to_string(), usage),
        None => s.menus.context.remove(id),
    };
}

pub fn ensure_models(s: &mut App, id: &str) {
    if s.hosts.client().is_none() || session(s, id).is_none() {
        return;
    }
    if !s.menus.settings.contains_key(id) && s.menus.settings_asked.get(id).is_none_or(|at| agenthail_ui::wake::due_after(*at, RETRY)) {
        s.menus.settings_asked.insert(id.to_string(), Instant::now());
        fetch_settings(s, id, Duration::ZERO);
    }
    let retry = match s.menus.models_asked.get(id) {
        None => true,
        Some(at) => s.menus.models_error.contains_key(id) && agenthail_ui::wake::due_after(*at, RETRY),
    };
    if retry {
        fetch_models(s, id);
    }
}

fn fetch_models(s: &mut App, id: &str) {
    let surface = session(s, id).map(|x| x.surface.clone()).unwrap_or_default();
    if surface.is_empty() || s.hosts.client().is_none() || !s.menus.models_loading.insert(id.to_string()) {
        return;
    }
    s.menus.models_asked.insert(id.to_string(), Instant::now());
    let (id, seq) = (id.to_string(), s.menus.next());
    s.menus.newest.insert((id.clone(), "models"), seq);
    spawn(s, Duration::ZERO, move |c| Some(Done::Models(id.clone(), seq, c.session_models(&surface, &id).map_err(|e| e.to_string()))));
}

#[cfg(test)]
/// Another page is coming in this pane, of the same chat or another: the menus opened on the one that was go with it.
pub fn left_page(s: &mut App) {
    s.chat_mut().holder_menu = None;
    if s.menus.at == super::spot::Spot::here(s) {
        close_at(s);
    }
}

/// Closes the menus that were opened on a page. Whether any were.
fn close_at(s: &mut App) -> bool {
    s.menus.at = super::spot::Spot::Panel;
    let open = s.menus.chip.take().is_some() | super::role::menu_open(s) | super::native_queue::menu_open(s) | s.ov.inbox.menu.take().is_some();
    super::role::close_menu(s);
    super::native_queue::close_menu(s);
    open
}

pub fn refreshed_a_while_ago(s: &mut App, id: &str) {
    s.menus.refreshed.insert(id.to_string(), Instant::now().checked_sub(RETRY).unwrap());
}

fn failed_now(s: &mut App, id: &str) {
    if super::window::shown_sessions(s).iter().any(|x| x == id) {
        s.menus.refreshed.insert(id.to_string(), Instant::now());
    }
}

fn refresh_shown(s: &mut App) {
    if s.hosts.client().is_none() {
        return;
    }
    let shown = super::follow::ids(s, super::follow::FACTS);
    s.menus.refreshed.retain(|id, _| shown.contains(id));
    for id in shown {
        refresh_one(s, &id);
    }
}

fn refresh_one(s: &mut App, id: &str) {
    if !s.menus.models_asked.contains_key(id) {
        fetch_models(s, id);
    }
    let unread = s.menus.settings.get(id).is_some_and(|x| x.agent_mode_unread);
    let failed = unread || s.menus.note.contains_key(id) || s.menus.context_error.contains_key(id) || s.menus.models_error.contains_key(id);
    let due = s.menus.refreshed.get(id).is_none_or(|at| agenthail_ui::wake::due_after(*at, RETRY));
    if !failed || !due {
        return;
    }
    s.menus.refreshed.insert(id.to_string(), Instant::now());
    if unread || s.menus.note.contains_key(id) {
        fetch_settings(s, id, Duration::ZERO);
    }
    if s.menus.context_error.contains_key(id) {
        fetch_context(s, id, Duration::ZERO);
    }
    if s.menus.models_error.contains_key(id) {
        fetch_models(s, id);
    }
}

pub(super) fn not_sent(s: &mut App) -> bool {
    if s.hosts.client().is_none() {
        s.ov.notice = Some("Fixture mode: not sent".into());
        return true;
    }
    false
}

fn verb(act: &Act) -> &'static str {
    match act {
        Act::Window | Act::Rename => "Renaming",
        Act::Terminal => "Opening the terminal",
        Act::Call => "Calling",
        Act::Pr(_) => "Opening the pull request",
        Act::PrWatch(..) | Act::PrUnlink(_) | Act::PrLink => "Changing the pull request",
        Act::Pin(true) => "Pinning",
        Act::Pin(false) => "Unpinning",
        Act::Read(true) => "Marking as read",
        Act::Read(false) => "Marking as unread",
        Act::Archive(true) => "Archiving",
        Act::Archive(false) => "Unarchiving",
        Act::Reopen => "Reopening",
        Act::Adopt => "Opening it in Agenthail",
        Act::Move => "Moving",
        Act::Snooze(_) => "Snoozing",
        Act::Wake => "Waking",
        Act::MakeLead => "Making it the project's lead",
        Act::Process(_) => "Running it",
        Act::Fork => "Forking",
    }
}

pub(super) fn failure(what: &str, error: &RespondError) -> String {
    if error.maybe_delivered { format!("{what} may not have gone through: {}", error.message) } else { format!("{what} didn't work: {}", error.message) }
}

pub fn run(s: &mut App, id: &str, act: Act) {
    s.menus.open = None;
    match act {
        Act::Window => {
            super::window::show(s, id);
        }
        Act::Rename => start_rename(s, id),
        Act::Pr(url) => open_link(&url),
        Act::PrLink => super::pr_link::start(s, id),
        Act::PrWatch(url, on) => super::pr_link::change(s, id, if on { feed::action::PrOp::Watch } else { feed::action::PrOp::Unwatch }, &url),
        Act::PrUnlink(url) => super::pr_link::change(s, id, feed::action::PrOp::Unlink, &url),
        Act::Adopt => super::session_ops::open_adopt(s, id),
        Act::Move => super::session_ops::open_move(s, id),
        Act::MakeLead => crate::over::projects::make_lead(s, id),
        Act::Process(act) => super::inspect::run(s, id, act, true),
        Act::Fork => super::complete::fork_session(s, id),
        Act::Call => {
            let name = super::gone::shown(s, id).map(|x| x.title()).unwrap_or_default();
            crate::voice::open(id, &name);
        }
        act => {
            if not_sent(s) || changing(s, id) || !super::gone::settled(s, id) || !s.menus.busy.insert((id.to_string(), "menu")) {
                return;
            }
            super::gone::recheck(s, id);
            if act == Act::Archive(true) {
                let project = super::gone::shown(s, id).and_then(|x| crate::over::ui::project_for(s, x));
                let order = crate::shell::rows::order(s, project.as_deref(), Some(id));
                s.menus.leaving.insert(id.to_string(), order);
            }
            let revision = super::gone::shown(s, id).and_then(|x| x.read_state.as_ref()).map(|r| r.revision.clone()).unwrap_or_default();
            let until = match act {
                Act::Snooze(choice) => feed::snooze::until(choice, time::OffsetDateTime::now_utc(), super::session_ops::offset),
                _ => None,
            };
            let id = id.to_string();
            spawn(s, Duration::ZERO, move |c| {
                let result = match &act {
                    Act::Terminal => c.session_focus(&id).map(|_| None),
                    Act::Pin(on) => c.session_pin(&id, *on).map(|_| Some(Patch::Pinned(on.then(stamp)))),
                    Act::Read(read) => c.session_read(&id, &revision, *read).map(|r| r.map(|receipt| Patch::Read { receipt, from: vec![revision.clone()] })),
                    Act::Reopen | Act::Archive(false) => return Some(Done::Reopened(id.clone(), act.clone(), c.reopen(&id))),
                    Act::Archive(_) => c.session_archive(&id, true).map(|_| Some(Patch::Archived(true))),
                    Act::Snooze(_) => c.session_snooze(&id, until).map(|snooze| Some(Patch::Snoozed(snooze))),
                    Act::Wake => c.session_wake(&id).map(|_| Some(Patch::Snoozed(None))),
                    Act::Window | Act::Rename | Act::Pr(_) | Act::PrWatch(..) | Act::PrUnlink(_) | Act::PrLink | Act::Call | Act::Adopt | Act::Move | Act::MakeLead | Act::Process(_) | Act::Fork => Ok(None),
                };
                Some(Done::Acted(id, act, result))
            });
        }
    }
}

pub fn close(s: &mut App) {
    s.menus.open = None;
    s.menus.chip = None;
    s.menus.confirm = None;
}

pub(crate) fn rekey(s: &mut App, old: &str, new: &str) {
    let m = &mut s.menus;
    let ids = m.open.iter_mut().map(|o| &mut o.session).chain(m.chip.iter_mut().map(|(id, _)| id)).chain(m.confirm.iter_mut().map(|c| &mut c.session)).chain(m.renaming.iter_mut());
    for id in ids.filter(|id| *id == old) {
        *id = new.to_string();
    }
    crate::move_key(&mut m.settings, old, new);
    crate::move_key(&mut m.models, old, new);
    crate::move_key(&mut m.models_error, old, new);
}

pub fn changing(s: &App, id: &str) -> bool {
    let now = feed::composer::current(&s.rekeyed, id);
    s.menus.busy.iter().any(|(k, what)| *what == "menu" && feed::composer::current(&s.rekeyed, k) == now)
}

impl Menus {
    pub fn renaming_with(&self, id: &str, seq: u64) -> bool {
        self.renaming.as_deref() == Some(id) && self.rename_seq == seq
    }

    pub fn swap_rename_seq(&mut self, seq: &mut u64) {
        std::mem::swap(&mut self.rename_seq, seq);
    }
}

pub fn open_at(s: &mut App, id: &str, at: PointerPress) {
    s.menus.chip = None;
    s.menus.open = Some(Open { session: id.to_string(), at: Some(at), sub: false });
}

fn start_rename(s: &mut App, id: &str) {
    let current = current_alias(s, id).unwrap_or_default();
    s.menus.rename_seq += 1;
    s.menus.renaming = Some(id.to_string());
    s.menus.rename_text = TextEdit::new(current.as_str());
    s.menus.rename_text.focused = true;
    s.chat_mut().composer.focused = false;
    s.menus.rename_error = None;
    s.menus.rename_saving = false;
}

pub fn rename_to(s: &mut App, id: &str, name: &str) {
    if menu::unchanged(name, current_alias(s, id).as_deref()) {
        return;
    }
    start_rename(s, id);
    s.menus.rename_text = TextEdit::new(name);
    s.menus.rename_text.focused = true;
    save_rename(s);
}

pub fn close_rename(s: &mut App) {
    s.menus.rename_seq += 1;
    s.menus.renaming = None;
    s.menus.rename_error = None;
    s.menus.rename_saving = false;
}

pub fn current_alias(s: &App, id: &str) -> Option<String> {
    super::gone::shown(s, id).and_then(|x| x.alias.clone()).filter(|a| !a.is_empty())
}

pub fn save_rename(s: &mut App) {
    let Some(id) = s.menus.renaming.clone() else { return };
    let current = current_alias(s, &id);
    let text = s.menus.rename_text.text.clone();
    if s.menus.rename_saving || menu::rename_problem(&text, current.as_deref()).is_some() || menu::unchanged(&text, current.as_deref()) {
        return;
    }
    if not_sent(s) {
        close_rename(s);
        return;
    }
    if changing(s, &id) || !super::gone::settled(s, &id) || !s.menus.busy.insert((id.clone(), "menu")) {
        s.menus.rename_error = Some("Another change to this chat is still on its way.".into());
        return;
    }
    super::gone::recheck(s, &id);
    s.menus.rename_saving = true;
    s.menus.rename_error = None;
    let (name, seq) = (menu::normalized(&text), s.menus.rename_seq);
    spawn(s, Duration::ZERO, move |c| Some(Done::Renamed(id.clone(), seq, c.alias(&id, &name))));
}

pub fn choose(s: &mut App, id: &str, chip: &Chip, choice: &Choice) {
    s.menus.chip = None;
    match chip.pick(&choice.id) {
        Pick::Unchanged => {}
        Pick::Confirm => s.menus.confirm = Some(Confirm { session: id.to_string(), key: chip.key, choice: choice.clone() }),
        Pick::Apply => set(s, id, chip.key, &choice.id),
    }
}

pub fn set(s: &mut App, id: &str, key: &'static str, value: &str) {
    s.menus.confirm = None;
    if not_sent(s) || s.menus.busy.contains(&(id.to_string(), key)) {
        return;
    }
    s.menus.busy.insert((id.to_string(), key));
    let surface = session(s, id).map(|x| x.surface.clone()).unwrap_or_default();
    let (id, value) = (id.to_string(), value.to_string());
    spawn(s, Duration::ZERO, move |c| {
        let result = c.session_setting(&id, &surface, key, &value);
        Some(Done::Set(id, key, value, result))
    });
}

pub fn compact(s: &mut App, id: &str) {
    if not_sent(s) || s.menus.busy.contains(&(id.to_string(), "compact")) {
        return;
    }
    s.menus.busy.insert((id.to_string(), "compact"));
    let id = id.to_string();
    spawn(s, Duration::ZERO, move |c| Some(Done::Compacted(id.clone(), c.compact(&id))));
}

fn stamp() -> String {
    time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339).unwrap_or_default()
}

fn leave_archived(s: &mut App, id: &str) {
    let Some(order) = s.menus.leaving.remove(id) else { return };
    let now = feed::composer::current(&s.rekeyed, id).to_string();
    let order: Vec<String> = order.iter().map(|x| feed::composer::current(&s.rekeyed, x).to_string()).collect();
    let shown = super::window::shown_sessions(s);
    let next = feed::gone::next_after(&order, &now, |x| !shown.iter().any(|id| id == x) && session(s, x).is_some_and(|x| !x.archived));
    let to = next.map_or(agenthail_ui::nav::Route::home(), agenthail_ui::nav::Route::session);
    super::chat_pane::each_showing(s, &now, |s| crate::over::nav::go_here(s, to.clone()));
}

pub(super) fn land(s: &mut App, id: &str, patch: Patch) {
    crate::over::search::patch_pinned(s, id, &patch);
    if s.ov.live.patch(id, patch, Instant::now()) {
        s.sessions = s.ov.live.shared_sessions();
        crate::kept::save(s);
    }
}

fn settled(s: &mut App, done: Done) -> bool {
    match done {
        Done::Settings(id, seq, result) => {
            if !s.menus.fresh(&id, "settings", seq) {
                return false;
            }
            match result {
                Ok(set) => {
                    let note = s.menus.note.remove(&id).is_some();
                    if set.agent_mode_unread {
                        failed_now(s, &id);
                    }
                    note | crate::differs::put(&mut s.menus.settings, id, set)
                }
                Err(error) => {
                    failed_now(s, &id);
                    crate::differs::put(&mut s.menus.note, id, format!("Couldn't read the settings: {error}"))
                }
            }
        }
        Done::Models(id, seq, _) if s.menus.newest.get(&(id.clone(), "models")) != Some(&seq) => false,
        Done::Models(id, _, Ok(models)) => {
            let loading = s.menus.models_loading.remove(&id);
            let error = s.menus.models_error.remove(&id).is_some();
            loading | error | crate::differs::put(&mut s.menus.models, id, models)
        }
        Done::Models(id, _, Err(error)) => {
            let loading = s.menus.models_loading.remove(&id);
            loading | crate::differs::put(&mut s.menus.models_error, id, error)
        }
        Done::Context(asked, seq, result, ticket, metadata) => {
            let metadata = super::inspect::read(s, &asked, ticket, metadata);
            let id = feed::composer::current(&s.rekeyed, &asked).to_string();
            if super::inspect::asked_before_merge(s, &asked, ticket) || !s.menus.fresh(&id, "context", seq) || super::inspect::streamed_since(s, &id, "context", ticket) {
                return metadata;
            }
            let caught = result.is_ok() && super::inspect::caught_up(s, &id, "context", ticket);
            let shown = match result {
                Ok(Some(usage)) => {
                    let error = s.menus.context_error.remove(&id).is_some();
                    error | crate::differs::put(&mut s.menus.context, id, usage)
                }
                Ok(None) => {
                    let error = s.menus.context_error.remove(&id).is_some();
                    error | s.menus.context.remove(&id).is_some()
                }
                Err(error) => {
                    let usage = s.menus.context.remove(&id).is_some();
                    usage | crate::differs::put(&mut s.menus.context_error, id, error)
                }
            };
            metadata | caught | shown
        }
        Done::Acted(id, act, Ok(patch)) => {
            s.menus.busy.remove(&(id.clone(), "menu"));
            super::gone::recheck(s, &id);
            if let Some(patch) = patch {
                land(s, &id, patch);
            }
            if act == Act::Archive(true) {
                leave_archived(s, &id);
            }
            true
        }
        Done::Reopened(id, act, Ok(unstarted)) => {
            let doing = verb(&act);
            settled(s, Done::Acted(id.clone(), act, Ok(Some(Patch::Archived(false)))));
            if let Some(why) = unstarted {
                crate::over::say_on(s, &id, format!("{doing} didn't finish: {why}"));
            }
            true
        }
        Done::Reopened(id, act, Err(error)) => settled(s, Done::Acted(id, act, Err(error))),
        Done::Acted(id, act, Err(error)) => {
            s.menus.busy.remove(&(id.clone(), "menu"));
            super::gone::recheck(s, &id);
            s.menus.leaving.remove(&id);
            crate::over::say_on(s, &id, failure(verb(&act), &error));
            true
        }
        Done::Renamed(id, seq, result) => {
            if !s.menus.renaming_with(&id, seq)
                && let Some(w) = super::window::holder(s, |l| l.renaming() == Some(id.as_str()) && l.rename_seq() == seq)
            {
                super::window::within(s, w, |s| {
                    settled(s, Done::Renamed(id, seq, result));
                });
                return true;
            }
            s.menus.busy.remove(&(id.clone(), "menu"));
            super::gone::recheck(s, &id);
            let current = s.menus.renaming.as_deref() == Some(id.as_str()) && s.menus.rename_seq == seq;
            match result {
                Ok(alias) => {
                    s.ov.live.wanted().renamed(&id);
                    land(s, &id, Patch::Alias((!alias.is_empty()).then_some(alias)));
                    if current {
                        close_rename(s);
                        s.chat_mut().composer.focused = true;
                    }
                }
                Err(error) if current => {
                    s.menus.rename_saving = false;
                    s.menus.rename_error = Some(error.message);
                }
                Err(error) => crate::over::say_on(s, &id, failure("Renaming", &error)),
            }
            true
        }
        Done::Set(id, key, value, result) => {
            s.menus.busy.remove(&(id.clone(), key));
            if key == "model" {
                super::complete::model_settled(s, &id, result.is_err());
            }
            match result {
                Ok(()) => {
                    s.menus.supersede(&id, "settings");
                    if let Some(set) = s.menus.settings.get_mut(&id) {
                        settings::apply(set, key, &value);
                    }
                    fetch_settings(s, &id, Duration::from_millis(1500));
                    fetch_context(s, &id, Duration::from_millis(1500));
                }
                Err(error) => crate::over::say_on(s, &id, failure("Changing the setting", &error)),
            }
            true
        }
        Done::Compacted(id, result) => {
            s.menus.busy.remove(&(id.clone(), "compact"));
            match result {
                Ok(()) => {
                    s.menus.supersede(&id, "context");
                    if let Some(usage) = s.menus.context.get_mut(&id) {
                        usage.compacting = true;
                    }
                    fetch_context(s, &id, Duration::from_secs(8));
                }
                Err(error) => crate::over::say_on(s, &id, failure("Compacting", &error)),
            }
            true
        }
    }
}

#[cfg(test)]
pub fn settle(s: &mut App, done: Done) {
    settled(s, done);
}

#[cfg(test)]
pub fn context_fresh(s: &mut App, id: &str, seq: u64) -> bool {
    s.menus.fresh(id, "context", seq)
}

#[cfg(test)]
pub fn failed_a_while_ago(s: &mut App, id: &str) {
    s.menus.note.insert(id.to_string(), "unread".into());
    s.menus.refreshed.insert(id.to_string(), Instant::now() - RETRY);
}

#[cfg(test)]
pub fn asked(s: &App, id: &str) -> bool {
    s.menus.refreshed.get(id).is_some_and(|at| at.elapsed() < RETRY)
}

pub fn drain(s: &mut App) -> bool {
    let mut changed = super::session_ops::drain(s);
    while let Ok(done) = s.menus.rx.try_recv() {
        changed |= settled(s, done);
    }
    if s.ov.live.expire() {
        s.sessions = s.ov.live.shared_sessions();
        changed = true;
    }
    if let Some(at) = s.ov.live.next_expiry() {
        agenthail_ui::wake::by(at);
    }
    super::chat_pane::each(s, |s| changed |= super::holders::let_go(s));
    // A page's menu goes with the page.
    if s.menus.at != super::spot::Spot::Panel && s.menus.at.chat(s).is_none() {
        changed |= close_at(s);
    }
    if let Some((id, key)) = s.menus.chip.clone()
        && !chips_for(s, &id).iter().any(|c| c.key == key && c.changeable)
    {
        s.menus.chip = None;
        changed = true;
    }
    refresh_shown(s);
    changed
}

#[cfg(test)]
pub fn archived_for_test(s: &mut App, id: &str, order: &[&str]) {
    s.menus.leaving.insert(id.to_string(), order.iter().map(|x| x.to_string()).collect());
    leave_archived(s, id);
}
