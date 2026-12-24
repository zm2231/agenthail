use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use feed::create::{self, Ask, Attempt, Host, Launch, Launcher, ModelOption, Outcome, RootPick, RootUsage, SessionOptions};
use rune::{El, Key, KeyEvent, TextEdit, Tx, col, row, text, text_input};
use agenthail_ui::{form, menu::Select};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use rune_kit::{Button, ButtonVariant, Kit, SelectAppearance, Switch};

use agenthail_ui::theme::{self, BODY, META, fail, ink3, ink2};
use crate::{App, Bg, session};

mod touch;

pub use touch::more;

const PAD: f32 = 16.0;
const MAX_W: f32 = 600.0;

pub enum Loaded {
    Hosts(u64, Result<Vec<Host>, String>),
    Options(u64, Result<SessionOptions, String>),
    Models(u64, String, Result<Vec<ModelOption>, String>),
    Pick(u64, RootPick),
    Usage(u64, RootUsage),
    Created(u64, Outcome, String),
}

fn ticket() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

enum Next {
    Stay,
    Open { session: String, notice: Option<String>, arrived: bool },
}

#[derive(Serialize, Deserialize, Clone, Default, PartialEq)]
#[serde(default)]
pub struct Prefill {
    pub host: String,
    pub folder: String,
    #[serde(skip)]
    pub from_project: bool,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Filled {
    launch: Launch,
    folder: String,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Kept {
    launch: Launch,
    filled: Filled,
    place: Prefill,
    submitted: Option<String>,
    uncertain: bool,
    running: bool,
    error: Option<String>,
    existing: Option<String>,
    attempt: Option<Attempt>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Panel {
    Options,
    Folder,
    More,
    Discard,
    StartAgain,
}

#[derive(Clone, Copy, PartialEq)]
enum Choice {
    Host,
    Surface,
    Place,
    Launcher,
    Model,
    Effort,
    Account,
    Permission,
    Mode,
    Tier,
}

impl Choice {
    fn name(self) -> &'static str {
        match self {
            Choice::Host => "Computer",
            Choice::Surface => "Agent",
            Choice::Place => "Project",
            Choice::Launcher => "Runs in",
            Choice::Model => "Model",
            Choice::Effort => "Effort",
            Choice::Account => "Account",
            Choice::Permission => "Permissions",
            Choice::Mode => "Mode",
            Choice::Tier => "Service tier",
        }
    }
}

pub struct Sheet {
    id: u64,
    launch: Launch,
    hosts: Vec<Host>,
    folder: TextEdit,
    branch: TextEdit,
    base: TextEdit,
    alias: TextEdit,
    agent: TextEdit,
    schema: TextEdit,
    message: TextEdit,
    options: Option<SessionOptions>,
    models: HashMap<String, Vec<ModelOption>>,
    pick: Option<RootPick>,
    load_error: Option<String>,
    model_error: Option<String>,
    generation: u64,
    open: Option<Choice>,
    starting: bool,
    submitted: Option<String>,
    uncertain: bool,
    running: bool,
    error: Option<String>,
    existing: Option<String>,
    attempt: Option<Attempt>,
    /// The pane it was started from, to turn into the chat.
    sent_from: Option<super::chat_pane::Id>,
    prefill: Prefill,
    filled: (Launch, String),
    held: bool,
    offline: bool,
    hosts_lost: bool,
    panel: Option<Panel>,
}

impl Sheet {
    fn new(prefill: Prefill) -> Sheet {
        let mut message = TextEdit::new("");
        message.focused = !form::touch();
        let launch = Launch { host: prefill.host.clone(), ..Default::default() };
        Sheet {
            id: ticket(),
            filled: (launch.clone(), prefill.folder.clone()),
            launch,
            hosts: Vec::new(),
            folder: TextEdit::new(prefill.folder.as_str()),
            branch: TextEdit::new(""),
            base: TextEdit::new(""),
            alias: TextEdit::new(""),
            agent: TextEdit::new(""),
            schema: TextEdit::new(""),
            message,
            options: None,
            models: HashMap::new(),
            pick: None,
            load_error: None,
            model_error: None,
            generation: 0,
            open: None,
            starting: false,
            submitted: None,
            uncertain: false,
            running: false,
            error: None,
            existing: None,
            attempt: None,
            sent_from: None,
            held: form::touch() && prefill.from_project,
            prefill,
            offline: false,
            hosts_lost: false,
            panel: None,
        }
    }

    fn kept(&self) -> Kept {
        let closed = self.starting.then(|| create::unconfirmed("Agenthail closed before it heard whether this chat started."));
        Kept {
            launch: self.request(),
            filled: Filled { launch: self.filled.0.clone(), folder: self.filled.1.clone() },
            place: self.prefill.clone(),
            uncertain: self.uncertain || closed.is_some(),
            submitted: closed.or_else(|| self.submitted.clone()),
            running: self.running && !self.starting,
            error: self.error.clone(),
            existing: self.existing.clone(),
            attempt: self.attempt.clone(),
        }
    }

    fn restored(kept: Kept) -> Sheet {
        let Kept { launch, filled, place, submitted, uncertain, running, error, existing, attempt } = kept;
        let text = |text: &str| TextEdit::new(text);
        Sheet {
            folder: text(&launch.folder),
            branch: text(&launch.branch),
            base: text(&launch.base),
            alias: text(&launch.alias),
            agent: text(&launch.agent),
            schema: text(&launch.output_schema),
            message: text(&launch.message),
            launch: Launch { folder: String::new(), branch: String::new(), base: String::new(), alias: String::new(), agent: String::new(), output_schema: String::new(), message: String::new(), ..launch },
            filled: (filled.launch, filled.folder),
            submitted,
            uncertain,
            running,
            error,
            existing,
            attempt,
            held: true,
            ..Sheet::new(place)
        }
    }

    fn answers_again(&self) -> bool {
        (self.uncertain || self.running) && self.attempt.as_ref().is_some_and(|a| a.answers(&self.request(), feed::composer::now_ms()))
    }

    fn pending(&self) -> bool {
        self.starting || self.submitted.is_some() || self.existing.is_some()
    }

    fn retarget(&mut self, place: Prefill) -> bool {
        let moved = place.host != self.launch.host;
        if !moved && place.folder == self.folder.text.trim() {
            return false;
        }
        let untouched = self.untouched();
        if moved {
            self.launch = Launch { host: place.host.clone(), surface: self.launch.surface.clone(), ..Default::default() };
            self.agent = TextEdit::new("");
        }
        self.folder = TextEdit::new(place.folder.as_str());
        self.held = form::touch();
        self.prefill = place;
        self.error = None;
        if untouched {
            self.filled();
        }
        moved
    }

    fn request(&self) -> Launch {
        Launch {
            folder: self.folder.text.clone(),
            branch: self.branch.text.clone(),
            base: self.base.text.clone(),
            alias: self.alias.text.clone(),
            agent: self.agent.text.clone(),
            output_schema: self.schema.text.clone(),
            message: self.message.text.clone(),
            ..self.launch.clone()
        }
    }

    fn filled(&mut self) {
        self.filled = (self.launch.clone(), self.folder.text.clone());
    }

    pub fn untouched(&self) -> bool {
        let typed = [&self.branch, &self.base, &self.alias, &self.agent, &self.schema, &self.message].iter().any(|e| !e.text.is_empty());
        !typed && !self.pending() && self.filled == (self.launch.clone(), self.folder.text.clone())
    }

    fn host_name(&self) -> String {
        self.hosts.iter().find(|h| h.id == self.launch.host).map(|h| h.name.clone()).unwrap_or_else(|| if self.launch.host.is_empty() { crate::pairing::here() } else { crate::pairing::named(&self.launch.host) })
    }

    fn host_ready(&self) -> bool {
        self.launch.host.is_empty() || self.hosts.iter().any(|h| h.id == self.launch.host && h.available())
    }

    fn listed_models(&self) -> &[ModelOption] {
        self.models.get(&self.launch.surface).map(Vec::as_slice).unwrap_or_default()
    }

    fn model_choices(&self) -> Vec<(String, String)> {
        let listed = self.listed_models();
        if !listed.is_empty() {
            let mut choices = Vec::new();
            if !listed.iter().any(|m| m.default) {
                choices.push(("Runtime default".to_string(), String::new()));
            }
            choices.extend(listed.iter().map(|m| (m.title().to_string(), if m.default { String::new() } else { m.id.clone() })));
            return choices;
        }
        let named = self.options.as_ref().and_then(|o| o.surface(&self.launch.surface)).map(|s| s.models.clone()).unwrap_or_default();
        if named.is_empty() {
            return Vec::new();
        }
        std::iter::once(("Runtime default".to_string(), String::new())).chain(named.into_iter().map(|m| (m.clone(), m))).collect()
    }

    fn efforts(&self) -> Vec<String> {
        if self.launch.in_terminal() || create::is_acp(&self.launch.surface) {
            return Vec::new();
        }
        let listed = self.listed_models();
        let chosen = if self.launch.model.is_empty() { listed.iter().find(|m| m.default) } else { listed.iter().find(|m| m.id == self.launch.model) };
        chosen.map(|m| m.supported_reasoning_efforts.clone()).unwrap_or_default()
    }

    fn agent_modes(&self) -> Vec<(String, String)> {
        if !create::is_acp(&self.launch.surface) || self.launch.in_terminal() {
            return Vec::new();
        }
        let modes = self.options.as_ref().and_then(|o| o.surface(&self.launch.surface)).map(|x| x.modes.clone()).unwrap_or_default();
        if modes.is_empty() {
            return Vec::new();
        }
        std::iter::once(("Agent default".to_string(), String::new())).chain(modes.into_iter().map(|m| (m.clone(), m))).collect()
    }

    fn place_choices(&self) -> Vec<(String, String, &'static str)> {
        let Some(options) = &self.options else { return Vec::new() };
        let mut choices: Vec<(String, String, &'static str)> = Vec::new();
        for p in &options.projects {
            let name = if p.display_name.is_empty() { p.root_path.clone() } else { p.display_name.clone() };
            let taken = choices.iter().any(|(label, _, _)| *label == name);
            choices.push((if taken { format!("{name} · {}", p.root_path) } else { name }, p.root_path.clone(), "Projects"));
        }
        for folder in &options.folders {
            if !choices.iter().any(|(_, path, _)| path == folder) {
                choices.push((folder.clone(), folder.clone(), "Recent folders"));
            }
        }
        choices
    }

    fn account_choices(&self) -> Vec<(String, String)> {
        let Some(options) = &self.options else { return Vec::new() };
        let roots = &options.claude_config_roots;
        if self.launch.surface != create::CLAUDE || roots.len() < 2 {
            return Vec::new();
        }
        let default = match &self.pick {
            Some(pick) => {
                let chosen = roots.iter().find(|r| if pick.root.is_empty() { r.primary } else { r.root == pick.root }).map(|r| r.title()).unwrap_or_else(|| pick.name.clone());
                let reason = pick.reason.split([',', ';']).next().unwrap_or_default().trim().to_string();
                if reason.is_empty() { format!("Default ({chosen})") } else { format!("Default ({chosen}, {reason})") }
            }
            None => "Default".to_string(),
        };
        let mut choices = vec![(default, String::new())];
        let now = time::OffsetDateTime::now_utc();
        for root in roots.iter().filter(|r| r.selectable()) {
            let title = root.title();
            let title = if roots.iter().filter(|r| r.title() == title).count() > 1 { format!("{title} · {}", root.name) } else { title };
            let label = match root.usage_line(now) {
                Some(usage) => format!("{title} · {usage}"),
                None => title,
            };
            choices.push((label, root.root.clone()));
        }
        choices
    }

    fn launchers(&self) -> Vec<Launcher> {
        self.options.as_ref().map(|o| o.launchers_for(&self.launch.surface).into_iter().cloned().collect()).unwrap_or_default()
    }

    fn can_start(&self) -> bool {
        !self.pending() && self.options.is_some() && self.host_ready() && self.request().problem().is_none()
    }

    fn restart_loads(&mut self) -> u64 {
        self.generation = ticket();
        self.options = None;
        self.models.clear();
        self.pick = None;
        self.load_error = None;
        self.model_error = None;
        self.generation
    }

    fn settle(&mut self, outcome: Outcome) -> Next {
        self.starting = false;
        (self.submitted, self.uncertain, self.running) = (None, false, false);
        if !matches!(outcome, Outcome::Running(_) | Outcome::Unknown { .. }) {
            self.attempt = None;
        }
        match outcome {
            Outcome::Started { session, note } => return Next::Open { session, notice: (!note.is_empty()).then_some(note), arrived: true },
            Outcome::MessageUnknown(session) => return Next::Open { session, notice: None, arrived: false },
            Outcome::Running(note) => (self.submitted, self.running) = (Some(note), true),
            Outcome::Submitted(note) => self.submitted = Some(note),
            Outcome::Halted { session, message } => {
                self.error = Some(format!("The chat started, but its first message failed: {message}"));
                self.existing = Some(session);
            }
            Outcome::Unknown { message, again } => {
                (self.submitted, self.uncertain) = (Some(message), true);
                if let Some(attempt) = &mut self.attempt {
                    attempt.receipt &= again;
                }
            }
            Outcome::Failed(message) => self.error = Some(message),
        }
        Next::Stay
    }

    fn again(&mut self) {
        self.submitted = None;
        self.uncertain = false;
        self.running = false;
        self.existing = None;
        self.error = None;
        self.attempt = None;
        self.message = TextEdit::new("");
        self.message.focused = !form::touch();
    }
}

pub fn prefill_for(s: &App) -> Prefill {
    let Some(at) = s.route() else { return Prefill::default() };
    if let Some(key) = at.project_key().or(at.new_chat_project()) {
        return Prefill { from_project: false, ..project_prefill(s, key) };
    }
    let here = at.session_id().and_then(|id| session(s, id));
    here.map(|x| Prefill { host: host_of(x), folder: x.checkout_path().unwrap_or_default(), from_project: false }).unwrap_or_default()
}

fn host_of(x: &feed::catalog::Session) -> String {
    if x.host.state == "local" || x.host.state.is_empty() { String::new() } else { x.host.id.clone() }
}

pub fn project_prefill(s: &App, key: &str) -> Prefill {
    let mut members: Vec<&feed::catalog::Session> = s.sessions.iter().filter(|x| x.project_key() == key && x.project.as_ref().is_some_and(|p| !p.root_path.is_empty())).collect();
    members.sort_by_key(|x| !host_of(x).is_empty());
    members
        .first()
        .map(|x| Prefill { host: host_of(x), folder: x.project.as_ref().map(|p| p.root_path.clone()).unwrap_or_default(), from_project: true })
        .or_else(|| s.ov.d.record(key)?.start_place().map(|c| Prefill { host: c.host.target().to_string(), folder: c.root_path.clone(), from_project: true }))
        .unwrap_or_default()
}

pub fn open(s: &mut App, prefill: Prefill, tx: &mut Tx) {
    use super::window::{MAIN, bring_forward, within};
    if s.windows.current() != MAIN {
        within(s, MAIN, |s| show_with(s, prefill));
        bring_forward(s, MAIN);
        return;
    }
    show_with(s, prefill);
    if !form::touch() {
        tx.focus("new-session-message", false);
    }
}

fn show_with(s: &mut App, prefill: Prefill) {
    match s.new_session.as_mut() {
        None => start_form(s, prefill),
        Some(sheet) if prefill.from_project && !prefill.folder.is_empty() && !sheet.pending() => {
            if sheet.retarget(prefill) {
                reload(s);
            }
        }
        Some(_) => {}
    }
    crate::over::nav::go(s, agenthail_ui::nav::Route::new_chat(None));
}

fn start_form(s: &mut App, prefill: Prefill) {
    s.new_session = Some(Sheet::new(prefill));
    load(s);
}

fn load(s: &mut App) {
    if let Some(sheet) = s.new_session.as_mut() {
        sheet.hosts_lost = false;
    }
    read_hosts(s);
    reload(s);
}

pub fn saved(s: &App) -> Value {
    s.new_session.as_ref().filter(|sheet| !sheet.untouched()).and_then(|sheet| serde_json::to_value(sheet.kept()).ok()).unwrap_or_default()
}

pub fn restore(s: &mut App, kept: &Value) {
    if s.new_session.is_some() || !kept.is_object() {
        return;
    }
    if let Ok(kept) = feed::reply::parse(kept.clone()) {
        s.new_session = Some(Sheet::restored(kept));
        load(s);
    }
}

pub fn connected(s: &mut App) {
    if s.new_session.as_ref().is_some_and(|sheet| sheet.offline) && s.hosts.client().is_some() {
        load(s);
    }
}

fn read_hosts(s: &App) {
    let Some(id) = s.new_session.as_ref().map(|sheet| sheet.id) else { return };
    if let Some(client) = s.hosts.client().cloned() {
        let out = s.outbox.clone();
        std::thread::spawn(move || {
            let _ = out.send(Bg::NewSession(Loaded::Hosts(id, client.hosts().map_err(|e| e.to_string()))));
        });
    }
}

pub fn carried(s: &mut App, moved: Option<&feed::moved::Move>) {
    let Some(sheet) = s.new_session.as_mut() else { return };
    if let Some(moved) = moved {
        for host in [&mut sheet.launch.host, &mut sheet.filled.0.host, &mut sheet.prefill.host] {
            *host = moved.host(host, "");
        }
        sheet.existing = sheet.existing.take().map(|id| moved.id(&id));
        sheet.held = true;
        sheet.hosts.clear();
    }
    if let Some(attempt) = &mut sheet.attempt {
        attempt.receipt = false;
    }
    if std::mem::take(&mut sheet.starting) {
        sheet.submitted = Some(feed::moved::UNCONFIRMED.into());
        sheet.uncertain = true;
    }
    load(s);
}

pub fn reached(s: &mut App) {
    if s.new_session.as_ref().is_some_and(|sheet| sheet.held && (sheet.options.is_none() || !sheet.host_ready())) {
        load(s);
    }
}

/// Opens the form for the chat or project on show.
pub fn open_here(s: &mut App, tx: &mut Tx) {
    crate::over::close_palette(s);
    let prefill = prefill_for(s);
    open(s, prefill, tx);
}

pub fn cancel(s: &mut App) {
    if form::touch() { go_back(s) } else { close(s) }
}

fn go_back(s: &mut App) {
    if !crate::over::nav::back(s) {
        crate::over::nav::send(s, agenthail_ui::nav::Event::Replace(agenthail_ui::nav::Route::home()));
    }
}

fn showing(s: &App) -> bool {
    s.route().is_some_and(|r| r.is(agenthail_ui::nav::NEW))
}

fn form_tabs(s: &App) -> Vec<agenthail_ui::nav::TabId> {
    s.chat().nav.tabs().iter().zip(s.chat().nav.ids()).filter(|(t, _)| t.route().is_some_and(|r| r.is(agenthail_ui::nav::NEW))).map(|(_, id)| *id).collect()
}

fn has_form(p: &super::chat_pane::ChatPane) -> bool {
    p.nav.tabs().iter().any(|t| t.route().is_some_and(|r| r.is(agenthail_ui::nav::NEW)))
}

/// Finishes the form in the pane it was sent from, else one showing it, whichever pane is in use by then, and closes
/// any other copy of it.
fn in_form<T>(s: &mut App, sent_from: Option<super::chat_pane::Id>, f: impl FnOnce(&mut App) -> T) -> T {
    let shows = |p: &&super::chat_pane::ChatPane| p.nav.route().is_some_and(|r| r.is(agenthail_ui::nav::NEW));
    let here = s.chat().id;
    let sent = sent_from.and_then(|id| s.chats.get(id)).filter(|p| has_form(p));
    let pane = sent.or(Some(s.chat()).filter(shows)).or(s.chats.iter().find(shows)).or(s.chats.iter().find(|p| has_form(p))).map_or(here, |p| p.id);
    let out = super::chat_pane::within(s, pane, f).expect("the pane is open");
    if s.new_session.is_none() {
        // Closing a page takes down what's said over the window, which here is about the chat that just started.
        let said = s.ov.notice.clone();
        let rest: Vec<_> = s.chats.iter().filter(|p| p.id != pane).map(|p| p.id).collect();
        for id in rest {
            super::chat_pane::within(s, id, |s| {
                for tab in form_tabs(s) {
                    super::tabs::drop_tab(s, tab);
                }
            });
        }
        s.ov.notice = said;
    }
    out
}

/// Takes the cursor out of the form, for another pane to have it.
pub fn put_down(s: &mut App) {
    if let Some(sheet) = s.new_session.as_mut() {
        for field in [&mut sheet.message, &mut sheet.folder, &mut sheet.branch, &mut sheet.base, &mut sheet.alias, &mut sheet.agent, &mut sheet.schema] {
            field.focused = false;
        }
    }
}

pub fn arrived(s: &mut App) {
    if s.new_session.is_none() {
        let prefill = prefill_for(s);
        start_form(s, prefill);
    }
}

pub fn left(s: &mut App) {
    if let Some(sheet) = s.new_session.as_mut() {
        (sheet.panel, sheet.open) = (None, None);
    }
    if s.chats.iter().any(has_form) || keep_started(s) {
        return;
    }
    if s.new_session.as_ref().is_some_and(Sheet::untouched) {
        s.new_session = None;
    }
}

fn close_hidden_forms(s: &mut App) {
    let active = s.chat().nav.ids()[s.chat().nav.active()];
    for id in form_tabs(s).into_iter().filter(|id| *id != active) {
        if let Some(i) = s.chat().nav.index_of(id) {
            crate::over::nav::close_tab(s, i);
        }
    }
}

pub fn keep_started(s: &mut App) -> bool {
    let Some((session, error, words)) = s.new_session.as_ref().and_then(|x| Some((x.existing.clone()?, x.error.clone(), x.message.text.clone()))) else { return false };
    let from = s.new_session.take().and_then(|x| x.sent_from);
    put_in_box(s, &session, &words);
    in_form(s, from, |s| {
        close_hidden_forms(s);
        if showing(s) {
            crate::over::nav::send(s, agenthail_ui::nav::Event::Replace(agenthail_ui::nav::Route::session(&session)));
        } else {
            crate::over::nav::send(s, agenthail_ui::nav::Event::OpenBehind(agenthail_ui::nav::Route::session(&session)));
        }
    });
    if error.is_some() {
        s.ov.notice = error;
    }
    true
}

fn put_in_box(s: &mut App, session: &str, words: &str) {
    if words.trim().is_empty() {
        return;
    }
    super::chat_pane::hand_back(s, session, words, false);
    crate::over::layout::save(s);
}

fn close(s: &mut App) {
    if keep_started(s) {
        return;
    }
    let from = s.new_session.take().and_then(|x| x.sent_from);
    in_form(s, from, |s| {
        close_hidden_forms(s);
        if showing(s) {
            go_back(s);
        }
    });
}

const MESSAGE_IN_DOUBT: &str = "The new chat started, but your message may not have arrived.";

fn put_back_in_doubt(s: &mut App, session: &str, words: &str) {
    put_in_box(s, session, words);
    super::notice::message_in_doubt(s, session);
}

fn opened(s: &mut App, session: &str, note: Option<String>, arrived: bool) {
    let elsewhere = !showing(s);
    s.new_session = None;
    close_hidden_forms(s);
    if elsewhere {
        crate::over::nav::send(s, agenthail_ui::nav::Event::OpenBehind(agenthail_ui::nav::Route::session(session)));
        let said = match note {
            _ if !arrived => MESSAGE_IN_DOUBT.to_string(),
            Some(note) => format!("The new chat started. {note}"),
            None => "The new chat started.".to_string(),
        };
        s.ov.notice = Some(started_words(s, &said));
    } else {
        crate::over::nav::send(s, agenthail_ui::nav::Event::Replace(agenthail_ui::nav::Route::session(session)));
        if note.is_some() {
            s.ov.notice = note;
        }
    }
}

fn reload(s: &mut App) {
    let Some(sheet) = s.new_session.as_mut() else { return };
    let generation = sheet.restart_loads();
    let client = s.hosts.client().cloned();
    sheet.offline = client.is_none();
    let Some(client) = client else {
        sheet.load_error = Some("Agenthail isn't connected, so nothing can start from here.".into());
        return;
    };
    let (out, host) = (s.outbox.clone(), sheet.launch.host.clone());
    std::thread::spawn(move || {
        let _ = out.send(Bg::NewSession(Loaded::Options(generation, client.session_options(&host).map_err(|e| e.to_string()))));
    });
}

fn load_models(s: &mut App) {
    let Some(sheet) = s.new_session.as_mut() else { return };
    let surface = sheet.launch.surface.clone();
    sheet.model_error = None;
    if surface.is_empty() || surface == create::NOTION || sheet.models.contains_key(&surface) {
        return;
    }
    let Some(client) = s.hosts.client().cloned() else { return };
    let (out, generation, host) = (s.outbox.clone(), sheet.generation, sheet.launch.host.clone());
    std::thread::spawn(move || {
        let models = client.models(&surface, &host).map_err(|e| e.to_string());
        let _ = out.send(Bg::NewSession(Loaded::Models(generation, surface, models)));
    });
}

fn load_accounts(s: &mut App) {
    let Some(sheet) = s.new_session.as_ref() else { return };
    let Some(client) = s.hosts.client().cloned() else { return };
    let roots = sheet.options.as_ref().map(|o| o.claude_config_roots.clone()).unwrap_or_default();
    let (generation, host) = (sheet.generation, sheet.launch.host.clone());
    if roots.len() > 1 {
        let (out, client, host) = (s.outbox.clone(), client.clone(), host.clone());
        std::thread::spawn(move || {
            if let Ok(pick) = client.claude_pick(&host) {
                let _ = out.send(Bg::NewSession(Loaded::Pick(generation, pick)));
            }
        });
    }
    for root in roots.into_iter().filter(|r| r.reads_usage()) {
        let (out, client, host) = (s.outbox.clone(), client.clone(), host.clone());
        std::thread::spawn(move || {
            if let Ok(usage) = client.claude_usage(&root.root, &host) {
                let _ = out.send(Bg::NewSession(Loaded::Usage(generation, usage)));
            }
        });
    }
}

pub fn take(s: &mut App, loaded: Loaded) {
    if let Loaded::Created(id, outcome, words) = loaded {
        return created(s, id, outcome, words);
    }
    let Some(sheet) = s.new_session.as_mut() else { return };
    match loaded {
        Loaded::Hosts(id, Ok(hosts)) if id == sheet.id => {
            (sheet.hosts, sheet.hosts_lost) = (hosts, false);
            if !sheet.host_ready() && !sheet.held {
                let untouched = sheet.untouched();
                sheet.launch.host.clear();
                sheet.folder = TextEdit::new("");
                if untouched {
                    sheet.filled();
                }
                reload(s);
            }
        }
        Loaded::Hosts(id, Err(error)) if id == sheet.id => {
            eprintln!("agenthail: loading New chat's computers: {error}");
            sheet.hosts_lost = true;
        }
        Loaded::Options(generation, result) if generation == sheet.generation => match result {
            Ok(options) => {
                let untouched = sheet.untouched();
                if options.surface(&sheet.launch.surface).is_none() {
                    sheet.launch = Launch { host: sheet.launch.host.clone(), surface: options.first_surface().map(|x| x.id.clone()).unwrap_or_default(), ..Default::default() };
                }
                if sheet.folder.text.trim().is_empty() {
                    let folder = if sheet.launch.host == sheet.prefill.host && !sheet.prefill.folder.is_empty() {
                        sheet.prefill.folder.clone()
                    } else {
                        options.projects.first().map(|p| p.root_path.clone()).unwrap_or_default()
                    };
                    sheet.folder = TextEdit::new(folder.as_str());
                }
                if untouched {
                    sheet.filled();
                }
                sheet.options = Some(options);
                load_models(s);
                load_accounts(s);
            }
            Err(error) => {
                eprintln!("agenthail: loading New chat's choices: {error}");
                sheet.load_error = Some(format!("Couldn't load what {} can start: {error}", sheet.host_name()));
            }
        },
        Loaded::Models(generation, surface, result) if generation == sheet.generation => match result {
            Ok(models) => {
                sheet.models.insert(surface, models);
            }
            Err(error) if surface == sheet.launch.surface => sheet.model_error = Some(format!("The model list isn't available, so the chat uses the default model. ({error})")),
            Err(_) => {}
        },
        Loaded::Pick(generation, pick) if generation == sheet.generation => sheet.pick = Some(pick),
        Loaded::Usage(generation, usage) if generation == sheet.generation => {
            if let Some(root) = sheet.options.as_mut().and_then(|o| o.claude_config_roots.iter_mut().find(|r| r.root == usage.root)) {
                root.take_usage(usage);
            }
        }
        _ => {}
    }
}

fn created(s: &mut App, id: u64, outcome: Outcome, words: String) {
    let Some(sheet) = s.new_session.as_mut().filter(|sheet| sheet.id == id) else {
        return cancelled_form_created(s, outcome, &words);
    };
    match sheet.settle(outcome) {
        Next::Open { session, notice, arrived } => {
            if !arrived {
                put_back_in_doubt(s, &session, &words);
            }
            super::window::within(s, super::window::MAIN, |s| {
                let from = s.new_session.as_ref().and_then(|x| x.sent_from);
                in_form(s, from, |s| opened(s, &session, notice, arrived))
            })
        }
        Next::Stay => {
            let said = match (&sheet.error, &sheet.existing, &sheet.submitted) {
                (Some(error), Some(_), _) => Some(error.clone()),
                (Some(error), None, _) => Some(format!("The new chat didn't start: {error}")),
                (None, _, Some(note)) => Some(note.clone()),
                _ => None,
            };
            super::window::within(s, super::window::MAIN, |s| {
                if !s.chats.iter().any(|p| p.nav.route().is_some_and(|r| r.is(agenthail_ui::nav::NEW))) {
                    let more = if super::tabs::on() { "The New Chat tab has the details." } else { "New Chat still has the details." };
                    s.ov.notice = said.map(|said| format!("{}. {more}", said.trim_end_matches('.')));
                }
            });
        }
    }
}

fn started_words(s: &App, said: &str) -> String {
    if super::tabs::on() || s.windows.current() != super::window::MAIN { said.to_string() } else { format!("{said} Go to Chat finds it.") }
}

fn cancelled_form_created(s: &mut App, outcome: Outcome, words: &str) {
    match &outcome {
        Outcome::Halted { session, .. } => put_in_box(s, session, words),
        Outcome::MessageUnknown(session) => put_back_in_doubt(s, session, words),
        _ => {}
    }
    let (session, notice) = match outcome {
        Outcome::Started { session, note } => (Some(session), if note.is_empty() { "The new chat started.".into() } else { format!("The new chat started. {note}") }),
        Outcome::MessageUnknown(session) => (Some(session), MESSAGE_IN_DOUBT.into()),
        Outcome::Unknown { message: note, .. } | Outcome::Submitted(note) | Outcome::Running(note) => (None, note),
        Outcome::Halted { session, message } => (Some(session), format!("The new chat started, but its first message failed: {message}")),
        Outcome::Failed(message) => (None, format!("The new chat didn't start: {message}")),
    };
    super::window::within(s, super::window::MAIN, |s| {
        let notice = match &session {
            Some(session) => {
                crate::over::nav::send(s, agenthail_ui::nav::Event::OpenBehind(agenthail_ui::nav::Route::session(session)));
                started_words(s, &notice)
            }
            None => notice,
        };
        s.ov.notice = Some(notice);
    });
}

fn start(s: &mut App) {
    if s.new_session.as_ref().is_some_and(Sheet::can_start) {
        send(s, Ask::First);
    }
}

fn check_again(s: &mut App) {
    if s.new_session.as_ref().is_some_and(|sheet| !sheet.starting && sheet.answers_again()) {
        send(s, Ask::Again);
    }
}

fn send(s: &mut App, ask: Ask) {
    let pane = s.chat().id;
    let (Some(client), Some(sheet)) = (s.hosts.client().cloned(), s.new_session.as_mut()) else { return };
    let (launch, id) = (sheet.request(), sheet.id);
    let before = (sheet.attempt.clone(), sheet.submitted.take(), sheet.uncertain, sheet.running);
    let attempt = match (ask, &sheet.attempt) {
        (Ask::Again, Some(attempt)) => attempt.clone(),
        _ => Attempt::new(&launch, feed::composer::now_ms()),
    };
    sheet.attempt = Some(attempt.clone());
    sheet.sent_from = Some(pane);
    (sheet.starting, sheet.uncertain, sheet.running, sheet.error, sheet.existing) = (true, false, false, None, None);
    if let Err(error) = crate::over::layout::save_now(s) {
        eprintln!("agenthail: saving a new chat before it starts: {error}");
        let sheet = sheet_mut(s);
        (sheet.attempt, sheet.submitted, sheet.uncertain, sheet.running) = before;
        sheet.starting = false;
        sheet.error = Some("Your message couldn't be saved on this device first, so nothing was sent.".into());
        return;
    }
    let out = s.outbox.clone();
    std::thread::spawn(move || {
        let outcome = client.create_session(&launch, &attempt, ask);
        let _ = out.send(Bg::NewSession(Loaded::Created(id, outcome, launch.message)));
    });
}

fn start_another(s: &mut App, tx: &mut Tx) {
    if let Some((session, error, words)) = s.new_session.as_ref().and_then(|x| Some((x.existing.clone()?, x.error.clone(), x.message.text.clone()))) {
        crate::over::nav::send(s, agenthail_ui::nav::Event::OpenBehind(agenthail_ui::nav::Route::session(&session)));
        put_in_box(s, &session, &words);
        s.ov.notice = error;
    }
    if let Some(sheet) = s.new_session.as_mut() {
        sheet.again();
        if !form::touch() {
            tx.focus("new-session-message", false);
        }
    }
}

fn start_again(s: &mut App) {
    if s.new_session.as_ref().is_some_and(Sheet::answers_again) {
        return check_again(s);
    }
    if let Some(sheet) = s.new_session.as_mut() {
        (sheet.submitted, sheet.uncertain, sheet.running) = (None, false, false);
    }
    start(s);
}

fn open_existing(s: &mut App) {
    keep_started(s);
}

fn choose(s: &mut App, which: Choice, value: String) {
    let Some(sheet) = s.new_session.as_mut() else { return };
    sheet.open = None;
    if sheet.existing.is_none() {
        sheet.error = None;
    }
    match which {
        Choice::Host => {
            if value == sheet.launch.host || !sheet.hosts.iter().any(|h| h.id == value && h.available()) {
                return;
            }
            sheet.held = false;
            sheet.launch = Launch { host: value, surface: sheet.launch.surface.clone(), ..Default::default() };
            let folder = if sheet.launch.host == sheet.prefill.host { sheet.prefill.folder.clone() } else { String::new() };
            sheet.folder = TextEdit::new(folder.as_str());
            reload(s);
        }
        Choice::Surface => {
            if value != sheet.launch.surface {
                sheet.launch = Launch { host: sheet.launch.host.clone(), surface: value, ..Default::default() };
                sheet.agent = TextEdit::new("");
                sheet.schema = TextEdit::new("");
                load_models(s);
            }
        }
        Choice::Place => sheet.folder = TextEdit::new(value.as_str()),
        Choice::Launcher => {
            let chosen = sheet.launchers().into_iter().find(|l| l.id == value);
            if chosen.as_ref().is_some_and(|l| !l.available) {
                return;
            }
            sheet.launch.launcher = chosen;
            if sheet.launch.launcher.is_some() {
                sheet.launch.worktree = false;
            }
            if sheet.launch.in_terminal() {
                sheet.launch.effort.clear();
                sheet.launch.permission.clear();
            }
        }
        Choice::Model => {
            if value != sheet.launch.model {
                sheet.launch.model = value;
                sheet.launch.effort.clear();
            }
        }
        Choice::Effort => sheet.launch.effort = value,
        Choice::Account => sheet.launch.config_root = value,
        Choice::Permission => sheet.launch.permission = value,
        Choice::Mode => sheet.launch.mode = value,
        Choice::Tier => sheet.launch.service_tier = value,
    }
}

fn toggle(s: &mut App, which: Choice) {
    if let Some(sheet) = s.new_session.as_mut() {
        sheet.open = if sheet.open == Some(which) { None } else { Some(which) };
    }
}

fn sheet_mut(s: &mut App) -> &mut Sheet {
    s.new_session.as_mut().expect("new session sheet open")
}

pub fn on_key(s: &mut App, ev: &KeyEvent) -> bool {
    if !s.route().is_some_and(|r| r.is(agenthail_ui::nav::NEW)) || s.new_session.is_none() || super::window::open_in(s, s.windows.current()) {
        return false;
    }
    match &ev.key {
        Key::Escape => {
            match s.new_session.as_mut() {
                Some(sheet) if sheet.open.is_some() => sheet.open = None,
                Some(sheet) if sheet.panel.is_some() => sheet.panel = None,
                _ => cancel(s),
            }
            true
        }
        Key::Enter if ev.mods.cmd => {
            if !form::touch() || touch::blocked(s).is_none() {
                start(s);
            }
            true
        }
        Key::Text(_) | Key::Enter | Key::Up | Key::Down => !ev.mods.cmd && !ev.mods.ctrl,
        _ => false,
    }
}

fn select(key: &'static str, which: Choice, choices: &[(String, String)], current: &str, open: Option<Choice>, popups: &mut Vec<El>, k: &Kit) -> El {
    let labels: Vec<&str> = choices.iter().map(|(label, _)| label.as_str()).collect();
    let values: Vec<(String, String)> = choices.to_vec();
    Select::new(key, &labels)
        .title(which.name())
        .appearance(SelectAppearance::Field)
        .width(FIELD_W)
        .current(choices.iter().find(|(_, value)| value == current).map(|(label, _)| label.as_str()))
        .placeholder("Choose…")
        .open(open == Some(which))
        .on_toggle(move |s: &mut App| toggle(s, which))
        .on_close(|s: &mut App| {
            if let Some(sheet) = s.new_session.as_mut() {
                sheet.open = None;
            }
        })
        .on_choose(move |s: &mut App, label: &str, _: &mut Tx| {
            if let Some((_, value)) = values.iter().find(|(l, _)| l == label) {
                choose(s, which, value.clone());
            }
        })
        .build(k, popups)
}

const FIELD_W: f32 = 268.0;

fn field(name: &str, control: El, k: &Kit) -> El {
    col().gap(5.0).child(text(name.to_string()).font(k.text(META)).color(ink3())).child(control)
}

fn line_input(edit: &TextEdit, key: &'static str, placeholder: &str, pick: fn(&mut Sheet) -> &mut TextEdit, k: &Kit) -> El {
    text_input(edit, k.text(BODY))
        .single_line()
        .key(key)
        .label(placeholder.to_string())
        .w(FIELD_W)
        .px(10.0)
        .py(6.0)
        .radius(6.0)
        .fill(theme::hover())
        .border(1.0, theme::line())
        .color(theme::ink())
        .placeholder(placeholder.to_string(), ink3())
        .on_edit(move |s: &mut App| pick(sheet_mut(s)))
}

fn note(message: &str, color: rune::Color, k: &Kit) -> El {
    text(message.to_string()).font(k.text(META)).color(color).wrap().w_full()
}

pub fn page(s: &App, layer: &mut Vec<El>, k: &Kit) -> El {
    let Some(sheet) = &s.new_session else { return col().w_full().grow(1.0) };
    if form::touch() {
        return touch::page(s, sheet, layer, k);
    }
    let mut popups = Vec::new();
    let request = sheet.request();
    let heading = text("New chat".to_string()).font(k.text(theme::BODY_STRONG)).color(theme::ink());
    let mut body = col().w_full().max_w(MAX_W).gap(14.0).px(PAD).pt(20.0).pb(24.0).child(heading);

    let mut first = row().w_full().gap(12.0).flex_wrap();
    if sheet.hosts.len() > 1 || sheet.held && !sheet.hosts.is_empty() && !sheet.host_ready() {
        let hosts: Vec<(String, String)> = sheet.hosts.iter().filter(|h| h.available()).map(|h| (h.name.clone(), h.id.clone())).collect();
        first = first.child(field("Computer", select("new-session-host", Choice::Host, &hosts, &sheet.launch.host, sheet.open, &mut popups, k), k));
    }
    if let Some(options) = &sheet.options {
        let surfaces: Vec<(String, String)> = options.surfaces.iter().map(|x| (x.title(), x.id.clone())).collect();
        first = first.child(field("Agent", select("new-session-surface", Choice::Surface, &surfaces, &sheet.launch.surface, sheet.open, &mut popups, k), k));
    }
    body = body.child(first);

    if sheet.options.is_some() && request.uses_folder() {
        let places: Vec<(String, String)> = sheet.place_choices().into_iter().map(|(label, value, _)| (label, value)).collect();
        let mut place = row().w_full().gap(12.0).flex_wrap();
        if !places.is_empty() {
            place = place.child(field("Project", select("new-session-place", Choice::Place, &places, sheet.folder.text.trim(), sheet.open, &mut popups, k), k));
        }
        place = place.child(field(&format!("Folder on {}", sheet.host_name()), line_input(&sheet.folder, "new-session-folder", "/path/to/folder", |x| &mut x.folder, k), k));
        body = body.child(place);
    }

    if sheet.options.is_some() {
        let mut tune = row().w_full().gap(12.0).flex_wrap();
        let models = sheet.model_choices();
        if !models.is_empty() {
            tune = tune.child(field("Model", select("new-session-model", Choice::Model, &models, &sheet.launch.model, sheet.open, &mut popups, k), k));
        }
        let efforts = sheet.efforts();
        if !efforts.is_empty() {
            let choices: Vec<(String, String)> = std::iter::once(("Default".to_string(), String::new())).chain(efforts.iter().map(|e| (capitalized(e), e.clone()))).collect();
            tune = tune.child(field("Effort", select("new-session-effort", Choice::Effort, &choices, &sheet.launch.effort, sheet.open, &mut popups, k), k));
        }
        let accounts = sheet.account_choices();
        if !accounts.is_empty() {
            tune = tune.child(field("Account", select("new-session-account", Choice::Account, &accounts, &sheet.launch.config_root, sheet.open, &mut popups, k), k));
        }
        let modes = create::permission_modes(&sheet.launch.surface);
        if !modes.is_empty() && !request.in_terminal() {
            let (name, default) = if sheet.launch.surface == create::CODEX { ("Approvals", "Codex default") } else { ("Permission mode", "Claude default") };
            let choices: Vec<(String, String)> = std::iter::once((default.to_string(), String::new())).chain(modes.iter().map(|(value, label)| (label.to_string(), value.to_string()))).collect();
            tune = tune.child(field(name, select("new-session-permission", Choice::Permission, &choices, &sheet.launch.permission, sheet.open, &mut popups, k), k));
        }
        let agent_modes = sheet.agent_modes();
        if !agent_modes.is_empty() {
            tune = tune.child(field("Mode", select("new-session-agent-mode", Choice::Permission, &agent_modes, &sheet.launch.permission, sheet.open, &mut popups, k), k));
        }
        if request.takes_codex_options() {
            let with_default = |default: &str, pairs: &[(&str, &str)]| -> Vec<(String, String)> {
                std::iter::once((default.to_string(), String::new())).chain(pairs.iter().map(|(value, label)| (label.to_string(), value.to_string()))).collect()
            };
            tune = tune
                .child(field("Mode", select("new-session-mode", Choice::Mode, &with_default("Chat default", &create::CODEX_MODES), &sheet.launch.mode, sheet.open, &mut popups, k), k))
                .child(field("Service tier", select("new-session-tier", Choice::Tier, &with_default("Runtime default", &create::CODEX_SERVICE_TIERS), &sheet.launch.service_tier, sheet.open, &mut popups, k), k));
        }
        if sheet.launch.surface == create::CLAUDE && !request.in_terminal() {
            tune = tune.child(field("Claude agent", line_input(&sheet.agent, "new-session-agent", "Optional", |x| &mut x.agent, k), k));
        }
        let launchers = sheet.launchers();
        if !launchers.is_empty() {
            let choices: Vec<(String, String)> = std::iter::once(("Default".to_string(), String::new()))
                .chain(launchers.iter().map(|l| (if l.available { l.title().to_string() } else { format!("{} (unavailable)", l.title()) }, l.id.clone())))
                .collect();
            let current = sheet.launch.launcher.as_ref().map(|l| l.id.clone()).unwrap_or_default();
            tune = tune.child(field("Runs in", select("new-session-launcher", Choice::Launcher, &choices, &current, sheet.open, &mut popups, k), k));
        }
        body = body.child(tune);
    }

    if sheet.options.is_some() && request.takes_codex_options() {
        let schema = text_input(&sheet.schema, k.text(BODY))
            .key("new-session-schema")
            .label("Output JSON schema")
            .w_full()
            .min_h(56.0)
            .max_h(160.0)
            .px(10.0)
            .py(8.0)
            .radius(6.0)
            .fill(theme::hover())
            .border(1.0, theme::line())
            .color(theme::ink())
            .placeholder("Optional JSON object".to_string(), ink3())
            .on_edit(|s: &mut App| &mut sheet_mut(s).schema);
        body = body.child(field("Output JSON schema", schema, k));
    }

    if sheet.options.is_some() && request.takes_worktree() {
        let toggle = Switch::new(sheet.launch.worktree)
            .label("Start in its own worktree")
            .on_toggle(|s: &mut App| {
                let sheet = sheet_mut(s);
                sheet.launch.worktree = !sheet.launch.worktree;
            })
            .build(k);
        let mut worktree = col().w_full().gap(8.0).child(toggle);
        if sheet.launch.worktree {
            worktree = worktree.child(
                row()
                    .w_full()
                    .gap(12.0)
                    .flex_wrap()
                    .child(field("Branch", line_input(&sheet.branch, "new-session-branch", "ah/<name> by default", |x| &mut x.branch, k), k))
                    .child(field("Base", line_input(&sheet.base, "new-session-base", "The folder's HEAD by default", |x| &mut x.base, k), k)),
            );
        }
        body = body.child(worktree);
    }

    body = body.child(field("Name", line_input(&sheet.alias, "new-session-alias", "Optional", |x| &mut x.alias, k), k));
    let message = text_input(&sheet.message, k.text(BODY))
        .key("new-session-message")
        .label("First message")
        .w_full()
        .min_h(96.0)
        .max_h(240.0)
        .px(10.0)
        .py(8.0)
        .radius(6.0)
        .fill(theme::hover())
        .border(1.0, theme::line())
        .color(theme::ink())
        .placeholder("What should the agent do?".to_string(), ink3())
        .on_edit(|s: &mut App| &mut sheet_mut(s).message)
        .on_submit(|s: &mut App, _: &mut Tx| start(s));
    body = body.child(field("First message", message, k));

    if sheet.options.is_none() && sheet.load_error.is_none() {
        body = body.child(note(&format!("Loading what {} can start…", sheet.host_name()), ink2(), k));
    }
    if sheet.held && (sheet.load_error.is_some() || !sheet.host_ready()) {
        body = body.child(row().child(Button::new("Try again").variant(ButtonVariant::Neutral).on_press(reached).build(k).key("new-session-retry")));
    }
    for line in [&sheet.load_error, &sheet.model_error].into_iter().flatten() {
        body = body.child(note(line, ink2(), k));
    }
    if let Some(error) = &sheet.error {
        body = body.child(note(error, fail(), k));
    }

    let mut foot = row().w_full().gap(8.0).items_center().pt(4.0);
    if let Some(submitted) = &sheet.submitted {
        foot = foot
            .child(note(submitted, ink2(), k).shrink());
        foot = if sheet.uncertain {
            foot.child(Button::new("Start again").variant(ButtonVariant::Ghost).on_press(start_again).build(k))
        } else {
            foot.child(Button::new("Start another").variant(ButtonVariant::Ghost).on_press(start_another).build(k))
        };
        foot = foot
            .child(Button::new("Done").variant(ButtonVariant::Contrast).on_press(close).build(k));
    } else {
        let hint = if sheet.starting {
            "Starting…".to_string()
        } else if !sheet.host_ready() {
            format!("{} isn't connected.", sheet.host_name())
        } else {
            request.problem().unwrap_or_default().to_string()
        };
        foot = foot.child(text(hint).font(k.text(META)).color(ink3()).grow(1.0).shrink().truncate());
        if sheet.existing.is_some() {
            foot = foot
                .child(Button::new("Start another").variant(ButtonVariant::Ghost).on_press(start_another).build(k))
                .child(Button::new("Open the chat").variant(ButtonVariant::Contrast).on_press(open_existing).build(k));
        } else {
            foot = foot
                .child(Button::new("Cancel").variant(ButtonVariant::Ghost).on_press(close).build(k))
                .child(Button::new(if sheet.starting { "Starting…" } else { "Start" }).variant(ButtonVariant::Contrast).shortcut("⌘↩").disabled(!sheet.can_start()).on_press(start).build(k));
        }
    }
    body = body.child(foot);

    layer.extend(popups);
    col().key("new-session").w_full().grow(1.0).min_h(0.0).items_center().scroll(rune::ScrollSpec { stick_bottom: false }).child(body)
}

fn capitalized(value: &str) -> String {
    let mut chars = value.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

#[cfg(test)]
pub fn folder_for_test(s: &App) -> Option<&str> {
    s.new_session.as_ref().map(|sheet| sheet.folder.text.as_str())
}

#[cfg(test)]
pub fn touch_for_test(s: &mut App) {
    if let Some(sheet) = s.new_session.as_mut() {
        sheet.message = TextEdit::new("Fix the build");
    }
}

#[cfg(test)]
pub fn place_for_test(s: &App) -> Option<(&str, &str, bool)> {
    s.new_session.as_ref().map(|sheet| (sheet.launch.host.as_str(), sheet.message.text.as_str(), sheet.can_start()))
}

#[cfg(test)]
pub fn payload_for_test(s: &App) -> Value {
    s.new_session.as_ref().map(|sheet| sheet.request().payload()).unwrap_or_default()
}

#[cfg(test)]
pub fn halt_for_test(s: &mut App, session: &str) {
    if let Some(sheet) = s.new_session.as_mut() {
        sheet.existing = Some(session.into());
    }
}

#[cfg(test)]
pub fn write_for_test(s: &mut App, words: &str) {
    sheet_mut(s).message = TextEdit::new(words);
}

#[cfg(test)]
pub fn starting_for_test(s: &mut App) {
    sheet_mut(s).starting = true;
}

#[cfg(test)]
pub fn worktree_for_test(s: &mut App) {
    sheet_mut(s).launch.worktree = true;
}

#[cfg(test)]
pub fn outcome_for_test(s: &mut App, outcome: Outcome) {
    let sheet = sheet_mut(s);
    let request = sheet.request();
    sheet.attempt.get_or_insert_with(|| Attempt::new(&request, feed::composer::now_ms()));
    let (id, words) = (sheet.id, sheet.message.text.clone());
    take(s, Loaded::Created(id, outcome, words));
}

#[cfg(test)]
mod tests {
    use super::*;
    use agenthail_ui::nav::{Event, Route};

    fn app() -> App {
        let mut s = crate::empty(feed::derive::live::Overview::default(), false);
        s.fixtures = Some(crate::Fixtures { dir: std::env::temp_dir().display().to_string(), streams: HashMap::new(), speed: 1.0 });
        crate::over::nav::go(&mut s, Route::session("a"));
        crate::over::nav::send(&mut s, Event::NewTab(Route::session("b")));
        activate(&mut s, 0);
        s
    }

    fn activate(s: &mut App, i: usize) {
        let tab = s.chat().nav.ids()[i];
        crate::ui::tabs::activate(s, tab);
    }

    fn form() -> Route {
        Route::new_chat(None)
    }

    fn routes(s: &App) -> Vec<Route> {
        s.chat().nav.tabs().iter().map(|t| t.route().cloned().unwrap()).collect()
    }

    fn started(session: &str) -> Outcome {
        Outcome::Started { session: session.into(), note: String::new() }
    }

    fn halted() -> Outcome {
        Outcome::Halted { session: "c".into(), message: "model refused".into() }
    }

    #[test]
    fn a_started_session_takes_the_new_session_tab_in_place() {
        let mut s = app();
        show_with(&mut s, Prefill::default());
        assert_eq!(routes(&s), [form(), Route::session("b")]);
        let id = s.new_session.as_ref().unwrap().id;
        take(&mut s, Loaded::Created(id, started("c"), String::new()));
        assert_eq!((routes(&s), s.chat().nav.active(), s.selected()), (vec![Route::session("c"), Route::session("b")], 0, Some("c")));
        assert!(s.new_session.is_none());
        assert!(crate::over::nav::back(&mut s) && s.selected() == Some("a"), "back skips the form");
    }

    #[test]
    fn an_untouched_form_is_dropped_when_you_move_on_and_a_filled_one_waits_behind_back() {
        let mut s = app();
        show_with(&mut s, Prefill::default());
        crate::over::nav::go(&mut s, Route::project("p1"));
        assert!(s.new_session.is_none());
        show_with(&mut s, Prefill::default());
        touch_for_test(&mut s);
        crate::over::nav::go(&mut s, Route::session("a"));
        assert!(s.new_session.is_some());
        crate::over::nav::back(&mut s);
        assert_eq!(s.new_session.as_ref().unwrap().message.text, "Fix the build", "going back finds the form as it was");
        assert_eq!(s.route(), Some(&form()));
    }

    #[test]
    fn a_new_session_whose_choices_loaded_is_still_untouched_and_is_dropped_when_you_move_on() {
        let mut s = app();
        show_with(&mut s, Prefill::default());
        let generation = s.new_session.as_ref().unwrap().generation;
        let claude = create::Surface { id: create::CLAUDE.into(), ..Default::default() };
        let options = SessionOptions { surfaces: vec![claude], projects: vec![create::LaunchProject { root_path: "/work/app".into(), ..Default::default() }], ..Default::default() };
        take(&mut s, Loaded::Options(generation, Ok(options)));
        let sheet = s.new_session.as_ref().unwrap();
        assert!(sheet.launch.surface == create::CLAUDE && sheet.folder.text == "/work/app" && sheet.untouched());
        crate::over::nav::go(&mut s, Route::project("p1"));
        assert!(s.new_session.is_none());
    }

    #[test]
    fn a_session_started_from_a_cancelled_form_leaves_the_newer_form_alone() {
        let mut s = app();
        show_with(&mut s, Prefill::default());
        let first = s.new_session.as_ref().unwrap().id;
        close(&mut s);
        assert_eq!(s.selected(), Some("a"));
        show_with(&mut s, Prefill::default());
        let second = s.new_session.as_ref().unwrap().id;
        take(&mut s, Loaded::Created(first, started("c"), String::new()));
        assert!(s.route() == Some(&form()) && s.new_session.as_ref().is_some_and(|x| x.id == second));
        assert_eq!((routes(&s), s.chat().nav.active()), (vec![form(), Route::session("c"), Route::session("b")], 0));
        assert_eq!(s.ov.notice.as_deref(), Some("The new chat started."));
        activate(&mut s, 2);
        take(&mut s, Loaded::Created(first, started("d"), String::new()));
        assert_eq!(s.selected(), Some("b"), "a cancelled form's session never pulls you away");
        assert!(routes(&s).contains(&Route::session("d")));
    }

    #[test]
    fn a_session_that_starts_while_you_are_on_another_tab_takes_its_tab_quietly() {
        let mut s = app();
        show_with(&mut s, Prefill::default());
        touch_for_test(&mut s);
        let id = s.new_session.as_ref().unwrap().id;
        activate(&mut s, 1);
        take(&mut s, Loaded::Created(id, started("c"), String::new()));
        assert_eq!((routes(&s), s.selected()), (vec![Route::session("b"), Route::session("c")], Some("b")));
        assert_eq!(s.ov.notice.as_deref(), Some("The new chat started."));
        assert!(s.new_session.is_none());
    }

    #[test]
    fn a_half_started_session_from_a_cancelled_form_gets_a_tab() {
        let mut s = app();
        show_with(&mut s, Prefill::default());
        let first = s.new_session.as_ref().unwrap().id;
        close(&mut s);
        take(&mut s, Loaded::Created(first, halted(), "Fix the build".into()));
        assert_eq!(s.drafts.get("c"), "Fix the build", "the words that didn't arrive wait in its box");
        assert!(routes(&s).contains(&Route::session("c")) && s.selected() == Some("a"));
        assert_eq!(s.ov.notice.as_deref(), Some("The new chat started, but its first message failed: model refused"));
    }

    #[test]
    fn a_message_in_doubt_from_a_cancelled_form_waits_in_its_chat_with_a_warning() {
        let mut s = app();
        show_with(&mut s, Prefill::default());
        let first = s.new_session.as_ref().unwrap().id;
        close(&mut s);
        take(&mut s, Loaded::Created(first, Outcome::MessageUnknown("c".into()), "Fix the build".into()));
        assert_eq!(s.drafts.get("c"), "Fix the build");
        assert!(routes(&s).contains(&Route::session("c")) && s.selected() == Some("a"));
        assert_eq!(s.ov.notice.as_deref(), Some(MESSAGE_IN_DOUBT));
    }

    #[test]
    fn closing_a_form_whose_session_started_keeps_the_session_in_its_tab() {
        let mut s = app();
        show_with(&mut s, Prefill::default());
        let id = s.new_session.as_ref().unwrap().id;
        take(&mut s, Loaded::Created(id, halted(), String::new()));
        assert_eq!(s.route(), Some(&form()), "the form stays to say what failed");
        open_existing(&mut s);
        assert_eq!((routes(&s), s.selected()), (vec![Route::session("c"), Route::session("b")], Some("c")));
        assert_eq!(s.ov.notice.as_deref(), Some("The chat started, but its first message failed: model refused"));
        assert!(s.new_session.is_none());
    }

    #[test]
    fn a_start_that_halts_while_you_are_on_another_tab_says_so_and_closing_the_form_keeps_the_session() {
        let mut s = app();
        show_with(&mut s, Prefill::default());
        touch_for_test(&mut s);
        let id = s.new_session.as_ref().unwrap().id;
        activate(&mut s, 1);
        take(&mut s, Loaded::Created(id, halted(), String::new()));
        assert_eq!(s.selected(), Some("b"));
        assert_eq!(s.ov.notice.as_deref(), Some("The chat started, but its first message failed: model refused. The New Chat tab has the details."));
        let tab = s.chat().nav.ids()[0];
        crate::ui::tabs::close(&mut s, tab);
        assert_eq!(routes(&s), [Route::session("b"), Route::session("c")], "closing the form keeps the started session's tab");
        assert_eq!((s.selected(), s.ov.notice.as_deref()), (Some("b"), Some("The chat started, but its first message failed: model refused")));
    }

    #[test]
    fn start_another_after_a_half_start_keeps_the_started_session_in_a_tab() {
        let mut s = app();
        show_with(&mut s, Prefill::default());
        let id = s.new_session.as_ref().unwrap().id;
        take(&mut s, Loaded::Created(id, halted(), String::new()));
        choose(&mut s, Choice::Effort, "high".into());
        let mut rt = rune::Runtime::new((), |_, _| rune::el(), (10.0, 10.0), rune::Env::new(true, 1.0));
        rt.update(|_, tx| start_another(&mut s, tx));
        assert_eq!((routes(&s), s.route()), (vec![form(), Route::session("c"), Route::session("b")], Some(&form())));
        assert_eq!(s.ov.notice.as_deref(), Some("The chat started, but its first message failed: model refused"));
        assert!(s.new_session.as_ref().is_some_and(|x| x.existing.is_none()));
    }

    #[test]
    fn cancelling_leaves_the_strip_as_it_was() {
        let mut s = app();
        let before = (routes(&s), s.chat().nav.active());
        show_with(&mut s, Prefill::default());
        close(&mut s);
        assert_eq!((routes(&s), s.chat().nav.active()), before);
        assert!(s.selected() == Some("a") && s.new_session.is_none());
    }

    #[test]
    fn a_form_filled_in_before_its_choices_load_still_counts_as_touched() {
        let mut sheet = ready();
        sheet.message = TextEdit::new("");
        sheet.filled();
        assert!(sheet.untouched());
        sheet.alias = TextEdit::new("fixer");
        assert!(!sheet.untouched());
        sheet.alias = TextEdit::new("");
        sheet.launch.model = "opus".into();
        assert!(!sheet.untouched());
    }

    fn ready() -> Sheet {
        let mut sheet = Sheet::new(Prefill { folder: "/work/app".into(), ..Default::default() });
        sheet.restart_loads();
        sheet.options = Some(SessionOptions::default());
        sheet.launch.surface = create::CLAUDE.into();
        sheet.message = TextEdit::new("Fix the build");
        sheet
    }

    #[test]
    fn a_session_whose_first_message_failed_is_not_started_twice() {
        let mut sheet = ready();
        assert!(sheet.can_start());
        assert!(matches!(sheet.settle(Outcome::Halted { session: "s1".into(), message: "model refused".into() }), Next::Stay));
        assert_eq!(sheet.existing.as_deref(), Some("s1"));
        assert!(!sheet.can_start(), "the chat exists, so Start would make a second one");
        sheet.again();
        assert!(sheet.message.text.is_empty() && sheet.existing.is_none());
    }

    #[test]
    fn an_unknown_outcome_asks_before_starting_again() {
        let mut sheet = ready();
        assert!(matches!(sheet.settle(Outcome::Unknown { message: "can't tell".into(), again: true }), Next::Stay));
        assert!(sheet.uncertain && !sheet.can_start(), "Start would make a second session if the first one started");
        assert_eq!(sheet.message.text, "Fix the build", "Start again sends the same form");
    }

    #[test]
    fn a_refusal_keeps_the_form_and_a_start_opens_the_session() {
        let mut sheet = ready();
        assert!(matches!(sheet.settle(Outcome::Failed("cwd must be an absolute path".into())), Next::Stay));
        assert_eq!(sheet.error.as_deref(), Some("cwd must be an absolute path"));
        assert_eq!(sheet.message.text, "Fix the build");
        assert!(sheet.can_start());
        assert!(matches!(sheet.settle(Outcome::Started { session: "s2".into(), note: String::new() }), Next::Open { session, notice: None, arrived: true } if session == "s2"));
    }

    #[test]
    fn an_acp_agent_offers_its_own_modes_and_no_effort() {
        let mut sheet = ready();
        let devin = create::Surface { id: "devin".into(), modes: vec!["ask".into(), "bypass".into()], ..Default::default() };
        sheet.options = Some(SessionOptions { surfaces: vec![devin], ..Default::default() });
        assert!(sheet.agent_modes().is_empty(), "Claude keeps its permission modes");
        sheet.launch.surface = "devin".into();
        sheet.models.insert("devin".into(), vec![ModelOption { id: "swe-2".into(), default: true, supported_reasoning_efforts: vec!["high".into()], ..Default::default() }]);
        let modes: Vec<String> = sheet.agent_modes().into_iter().map(|(label, _)| label).collect();
        assert_eq!(modes, ["Agent default", "ask", "bypass"]);
        assert!(sheet.efforts().is_empty());
        sheet.launch.launcher = Some(create::Launcher { id: "tmux".into(), available: true, ..Default::default() });
        assert!(sheet.agent_modes().is_empty(), "a terminal takes no mode");
    }

    #[test]
    fn a_reopened_sheet_never_shares_a_load_with_the_one_it_replaced() {
        let mut closed = ready();
        let old = closed.restart_loads();
        let mut reopened = ready();
        let current = reopened.restart_loads();
        assert_ne!(closed.id, reopened.id);
        assert_ne!(old, current);
        assert_ne!(old, reopened.generation);
    }
}

#[cfg(test)]
pub fn sent_from_for_test(s: &mut App, pane: super::chat_pane::Id) {
    sheet_mut(s).sent_from = Some(pane);
}

#[cfg(test)]
pub fn focus_for_test(s: &mut App, field: usize) {
    let sheet = sheet_mut(s);
    let fields = [&mut sheet.message, &mut sheet.alias, &mut sheet.agent, &mut sheet.schema];
    fields.into_iter().enumerate().for_each(|(i, f)| f.focused = i == field);
}

#[cfg(test)]
pub fn focused_for_test(s: &App) -> bool {
    s.new_session.as_ref().is_some_and(|x| [&x.message, &x.folder, &x.branch, &x.base, &x.alias, &x.agent, &x.schema].iter().any(|f| f.focused))
}
