mod agents;
pub(crate) mod appearance;
mod claude;
pub(crate) mod devices;
mod general;
mod handoffs;
mod keyboard;
mod plugins;
mod notify;
pub(crate) mod overview;
pub(crate) mod parts;
pub mod phone;
pub mod place;
mod signin;
mod standing;
pub mod touch;
pub mod usage;

use rune_kit::Kit;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::time::Duration;

use feed::catalog::Client;
use feed::host::Endpoint;
use feed::prefs::{Base, Compaction, CompactDraft, Failure, Notify, Person, Preference, RemoteControl, Settings};
use feed::wake::Sender;
use rune::{Cx, El, Icon, KeyEvent, ScrollSpec, TextEdit, Tx, col, icon, row, text};
use rune_kit::KitCx;
use rune_theme_opencode::icons;

use agenthail_ui::theme;

use crate::ui::accounts;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Read {
    Base,
    Settings,
    Remote,
    Compaction,
    Preferences,
    Devices,
    Permissions,
    Signin,
}

pub use overview::sessions_changed;
#[cfg(test)]
pub use plugins::HIDDEN_FOR_TEST as PLUGINS_HIDDEN_FOR_TEST;
pub use place::{back, keep, leave, moved, nudge, open, open_from_menu, open_usage, redraw, visible};
use place::WINDOW;
#[cfg(test)]
pub use agents::{drafted as drafted_agent_role, show as show_agent_roles};
#[cfg(test)]
pub use keyboard::{opened as keyboard_opened, recorder as keyboard_recorder};
#[cfg(test)]
pub use keyboard::{NOTHING_ARRIVED as KEYBOARD_NOTHING_ARRIVED, timed_out as keyboard_timed_out};

const ALL: [Read; 6] = [Read::Base, Read::Settings, Read::Remote, Read::Compaction, Read::Preferences, Read::Devices];

enum Got {
    Base(Box<Result<Base, Failure>>),
    Settings(Result<Settings, Failure>),
    Remote(Result<RemoteControl, Failure>),
    Compaction(Result<Compaction, Failure>),
    Preferences(Result<Vec<Preference>, Failure>),
    Devices(Result<Vec<feed::devices::Device>, Failure>, Option<feed::devices::Device>),
    Permissions(Result<feed::health::Permissions, Failure>),
    Signin(Result<feed::signin::Signin, Failure>),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Section {
    General,
    Remote,
    Compaction,
    Notify,
    Devices,
    Relays,
    RelayRows,
    Channels,
    Queue,
    Overview,
    Signin,
    Agents,
}

enum Done {
    Read(Read, u64, Got),
    Wrote(String, Section, Result<(), Failure>, &'static [Read]),
    Devices(devices::Got),
    Look(appearance::Got),
    Agents(agents::Got),
}

pub struct Prefs {
    client: Option<Client>,
    no_client: String,
    pub draft_orphaned: bool,
    pub(crate) watcher: Arc<AtomicU64>,
    rest_pending: bool,
    external: bool,
    seen: u64,
    pub(crate) rewatch: bool,
    retry_base: Option<std::time::Instant>,
    pub wake: agenthail_ui::wake::Wake,
    stream_down: Option<String>,
    pub tab: usize,
    revealed_tab: Option<(usize, Option<u32>)>,
    pub base: Option<Result<Base, Failure>>,
    pub settings: Option<Result<Settings, Failure>>,
    pub remote: Option<Result<RemoteControl, Failure>>,
    pub compaction: Option<Result<Compaction, Failure>>,
    pub preferences: Option<Result<Vec<Preference>, Failure>>,
    pub dev: devices::Devices,
    trouble: HashMap<Read, Failure>,
    writing: Option<String>,
    settling: HashSet<Read>,
    rereading: bool,
    sent: Option<CompactDraft>,
    tick: u64,
    base_ok_at: u64,
    denied_at: u64,
    pub notes: HashMap<Section, Failure>,
    pub name: TextEdit,
    seeded: Option<Person>,
    pub draft: CompactDraft,
    pub model: TextEdit,
    pub window: TextEdit,
    pub min_tokens: TextEdit,
    pub pre_limit: TextEdit,
    pub saved_notice: bool,
    pub open_select: Option<&'static str>,
    pub holds_open: HashSet<String>,
    pub home: String,
    pub handoffs: handoffs::Form,
    pub appearance: appearance::Form,
    pub overview: overview::Overview,
    pub signin: signin::Form,
    pub agents: agents::Form,
    pub keyboard: keyboard::Form,
    pub plugins: plugins::Form,
    accounts: crate::ui::accounts::Accounts,
    touch: touch::State,
    alerts: u64,
    loaded: bool,
    in_flight: usize,
    seq: HashMap<Read, u64>,
    minute: time::OffsetDateTime,
    tx: Sender<Done>,
    rx: Receiver<Done>,
}

impl crate::shell::keep::Screen for Prefs {
    fn screen(&self) -> String {
        self.handoffs.shown.page.as_ref().map(|page| format!("{page:?}")).unwrap_or_default()
    }
}

pub fn app() -> rune::AppSpec<Prefs> {
    rune::AppSpec::<Prefs> {
        poll: Some(poll),
        on_key: Some(on_key),
        fonts: rune_theme_opencode::FONTS,
        families: rune_theme_opencode::FAMILIES,
        min_size: Some(MIN_SIZE),
        ..rune::AppSpec::new("Settings", SIZE, init, view)
    }
}

pub fn spec() -> rune::WindowSpec<Prefs> {
    rune::WindowSpec::new("settings", app()).chrome(CHROME).srgb_blend(true).map_app(|app| app.ambient_fps(crate::AMBIENT_FPS))
}

pub(crate) fn fixtures() -> bool {
    let args = rune::extra_args();
    args.iter().any(|a| a == "--fixture" || a == "--fixtures") || std::env::var("AGENTHAIL_FIXTURES").is_ok()
}

pub(crate) fn init() -> Prefs {
    let (tx, rx) = agenthail_ui::wake::settings_channel();
    let (client, no_client) = connect();
    Prefs {
        client,
        no_client,
        draft_orphaned: false,
        watcher: Arc::new(AtomicU64::new(0)),
        rest_pending: false,
        seen: 0,
        rewatch: false,
        retry_base: None,
        wake: agenthail_ui::wake::Wake::default(),
        stream_down: None,
        external: false,
        tab: if agenthail_ui::form::follows_width() { phone::ALERTS } else { overview::TAB },
        revealed_tab: None,
        base: None,
        settings: None,
        remote: None,
        compaction: None,
        preferences: None,
        dev: devices::Devices::default(),
        trouble: HashMap::new(),
        writing: None,
        settling: HashSet::new(),
        rereading: false,
        sent: None,
        tick: 0,
        base_ok_at: 0,
        denied_at: 0,
        notes: HashMap::new(),
        name: TextEdit::new(""),
        seeded: None,
        draft: CompactDraft::default(),
        model: TextEdit::new(""),
        window: TextEdit::new(""),
        min_tokens: TextEdit::new(""),
        pre_limit: TextEdit::new(""),
        saved_notice: false,
        open_select: None,
        holds_open: HashSet::new(),
        home: std::env::var("HOME").unwrap_or_default(),
        handoffs: handoffs::Form::default(),
        appearance: appearance::Form::default(),
        overview: overview::initial(),
        signin: signin::Form::default(),
        agents: agents::Form::default(),
        keyboard: keyboard::Form::default(),
        plugins: plugins::Form::default(),
        accounts: crate::ui::accounts::Accounts::new(agenthail_ui::wake::settings_channel()),
        touch: touch::State::default(),
        alerts: 0,
        loaded: false,
        in_flight: 0,
        seq: HashMap::new(),
        minute: time::OffsetDateTime::now_utc(),
        tx,
        rx,
    }
}

fn connect() -> (Option<Client>, String) {
    if fixtures() {
        return (None, "Settings are read from the daemon; this run plays a recording and has no daemon connection.".into());
    }
    match Endpoint::local().and_then(|e| e.client()) {
        Ok(client) => (Some(client), String::new()),
        Err(e) => (None, format!("Couldn't reach the daemon's sign-in: {e}")),
    }
}

fn unread(s: &Prefs) -> Failure {
    Failure::new(s.no_client.clone())
}

fn fetch(s: &mut Prefs, what: Read) {
    let Some(client) = s.client.clone() else {
        match what {
            Read::Base => s.base = Some(Err(unread(s))),
            Read::Settings => s.settings = Some(Err(unread(s))),
            Read::Remote => s.remote = Some(Err(unread(s))),
            Read::Compaction => s.compaction = Some(Err(unread(s))),
            Read::Preferences => s.preferences = Some(Err(unread(s))),
            Read::Devices => s.dev.list = Some(Err(unread(s))),
            Read::Permissions => s.overview.permissions = Some(Err(unread(s))),
            Read::Signin => s.signin.data = Some(Err(unread(s))),
        }
        return;
    };
    let seq = s.seq.entry(what).or_default();
    *seq += 1;
    let seq = *seq;
    s.in_flight += 1;
    let tx = s.tx.clone();
    let touch = agenthail_ui::form::touch();
    std::thread::spawn(move || {
        let got = match what {
            Read::Base => Got::Base(Box::new(client.base_settings().map(|mut base| {
                base.handoffs.history = Some(client.recent_history());
                base
            }))),
            Read::Settings => Got::Settings(client.settings()),
            Read::Remote => Got::Remote(client.remote_control()),
            Read::Compaction => Got::Compaction(client.compaction()),
            Read::Preferences => Got::Preferences(client.notification_preferences()),
            Read::Devices => {
                let (list, own) = if touch { client.devices_from_one() } else { (client.devices(), None) };
                Got::Devices(list, own)
            }
            Read::Permissions => Got::Permissions(client.permissions()),
            Read::Signin => Got::Signin(client.signin()),
        };
        let _ = tx.send(Done::Read(what, seq, got));
    });
}

pub fn reload(s: &mut Prefs) {
    s.loaded = true;
    let (fresh, why) = connect();
    if fresh.is_some() || s.client.is_none() {
        (s.client, s.no_client) = (fresh, why);
    }
    signin::opened(s);
    agents::reload(s);
    if s.client.is_none() {
        for what in ALL {
            fetch(s, what);
        }
        return;
    }
    for what in ALL {
        *s.seq.entry(what).or_default() += 1;
    }
    s.settling.extend(ALL);
    s.rest_pending = true;
    fetch(s, Read::Base);
}

fn read_rest(s: &mut Prefs) {
    if !std::mem::take(&mut s.rest_pending) {
        return;
    }
    for what in &ALL[1..] {
        s.settling.insert(*what);
        fetch(s, *what);
    }
}

pub fn write(s: &mut Prefs, key: impl Into<String>, section: Section, then: &'static [Read], job: impl FnOnce(&Client) -> Result<(), Failure> + Send + 'static) {
    let key = key.into();
    let Some(client) = s.client.clone() else {
        let f = unread(s);
        s.notes.insert(section, f);
        return;
    };
    if busy(s) {
        return;
    }
    s.writing = Some(key.clone());
    s.notes.remove(&section);
    if section == Section::Compaction {
        s.saved_notice = false;
    }
    for what in then {
        *s.seq.entry(*what).or_default() += 1;
    }
    s.in_flight += 1;
    let tx = s.tx.clone();
    std::thread::spawn(move || {
        let result = job(&client);
        let _ = tx.send(Done::Wrote(key, section, result, then));
    });
}

pub fn saving(s: &Prefs, key: &str) -> bool {
    s.writing.as_deref() == Some(key)
}

pub fn busy(s: &Prefs) -> bool {
    s.writing.is_some() || !s.settling.is_empty() || standing::away(s)
}

fn reread(s: &mut Prefs) -> bool {
    if busy(s) || s.rereading {
        return false;
    }
    s.rereading = true;
    fetch(s, Read::Base);
    true
}

pub fn send_compaction(s: &mut Prefs, sent: CompactDraft) {
    if busy(s) || s.client.is_none() {
        return;
    }
    let body = sent.body();
    s.sent = Some(sent);
    write(s, "compaction", Section::Compaction, &[Read::Compaction], move |c| c.save_compaction(body).map(drop));
}

pub fn token_verified(s: &Prefs) -> bool {
    matches!(&s.base, Some(Ok(_))) && s.base_ok_at > s.denied_at
}

pub fn allowance_known(s: &Prefs) -> bool {
    !agenthail_ui::form::touch()
        || match &s.settings {
            None => false,
            Some(Err(f)) if f.denied && f.scope == "settings" => matches!(&s.base, Some(Ok(_))),
            Some(_) => true,
        }
}

fn refused(s: &mut Prefs, what: Option<Read>, failed: bool) {
    if failed && what != Some(Read::Base) {
        s.denied_at = s.tick;
        fetch(s, Read::Base);
    }
}

pub fn explain(s: &Prefs, f: &Failure) -> Failure {
    if f.denied && token_verified(s) && !f.scope.is_empty() {
        let message = if agenthail_ui::form::touch() { format!("This phone isn't allowed to change that. Change it in Agenthail on {}.", crate::pairing::here()) } else { feed::prefs::scope_message(f.scope).into() };
        return Failure { message, ..f.clone() };
    }
    if f.uncertain && agenthail_ui::form::touch() {
        return Failure { message: format!("{} didn't confirm this change, so it may or may not have been made.", crate::pairing::here()), ..f.clone() };
    }
    f.clone()
}

fn seed_name(s: &mut Prefs) {
    let person = s.base.as_ref().and_then(|b| b.as_ref().ok()).and_then(|b| b.person.clone());
    if person != s.seeded {
        if let Some(p) = &person {
            s.name = TextEdit::new(feed::prefs::name_field(p));
        }
        s.seeded = person;
    }
}

fn settle_compaction(s: &mut Prefs) {
    let Some(Ok(c)) = &s.compaction else { return };
    let roots: Vec<&str> = c.roots.iter().map(|r| r.root.as_str()).collect();
    let (root, orphaned) = claude::draft(s).retarget(s.draft_orphaned, &roots);
    s.draft.root = root;
    s.draft_orphaned = orphaned;
}

fn denied<T>(r: &Result<T, Failure>) -> bool {
    r.as_ref().is_err_and(|f| f.denied)
}

fn watch(s: &Prefs, from: u64) {
    let Some(client) = s.client.clone() else { return };
    let Some(handle) = WINDOW.with(|w| w.get().map(|(h, _)| h.clone())) else { return };
    let current = s.watcher.clone();
    let mine = current.fetch_add(1, Ordering::AcqRel) + 1;
    std::thread::spawn(move || {
        let mut after = from;
        while current.load(Ordering::Acquire) == mine {
            let up = handle.clone();
            let opened = move || up.update(move |s: &mut Prefs, _| {
                if s.watcher.load(Ordering::Acquire) == mine {
                    s.stream_down = None;
                }
            });
            let result = client.follow_events(after, opened, || current.load(Ordering::Acquire) == mine, |kind, id| {
                after = after.max(id);
                if feed::prefs::rereads(kind) && handle.is_visible() {
                    let reset = kind == "stream.reset";
                    handle.update(move |s: &mut Prefs, _| changed_elsewhere(s, id, reset));
                } else if kind == "state.changed" && handle.is_visible() {
                    handle.update(|s: &mut Prefs, _| {
                        handoffs::changed(s);
                        overview::changed(s);
                    });
                } else if kind == "signin.changed" && handle.is_visible() {
                    handle.update(|s: &mut Prefs, _| signin::changed(s));
                }
                true
            });
            let pause = Duration::from_secs(if result.is_err() { 10 } else { 2 });
            if current.load(Ordering::Acquire) == mine {
                let why = match result {
                    Err(e) => e.to_string(),
                    Ok(()) => "the daemon closed the stream".into(),
                };
                handle.update(move |s: &mut Prefs, _| {
                    if s.watcher.load(Ordering::Acquire) == mine {
                        s.stream_down = Some(why);
                        if agenthail_ui::form::touch() {
                            reread(s);
                        }
                    }
                });
            }
            std::thread::sleep(pause);
            if !handle.is_visible() {
                return;
            }
        }
    });
}

fn changed_elsewhere(s: &mut Prefs, id: u64, reset: bool) {
    if !reset {
        if id <= s.seen {
            return;
        }
        s.seen = id;
    }
    if busy(s) {
        s.external = true;
    } else {
        reload(s);
    }
}

fn take(s: &mut Prefs, done: Done) {
    take_one(s, done);
    appearance::load_waiting(s);
    if s.external && !busy(s) {
        s.external = false;
        reload(s);
    }
    handoffs::flush(s);
    overview::flush(s);
}

fn take_one(s: &mut Prefs, done: Done) {
    s.in_flight = s.in_flight.saturating_sub(1);
    s.tick += 1;
    match done {
        Done::Read(what, seq, got) => {
            if s.seq.get(&what) != Some(&seq) {
                return;
            }
            s.settling.remove(&what);
            s.rereading &= what != Read::Base;
            let (refusal, failed) = match got {
                Got::Base(r) => {
                    s.retry_base = r.is_err().then(|| std::time::Instant::now() + Duration::from_secs(10));
                    if let Ok(b) = &*r {
                        s.base_ok_at = s.tick;
                        crate::pairing::answers_as(b.daemon.host.as_ref().map_or("", |h| &h.name));
                        if std::mem::take(&mut s.rewatch) {
                            watch(s, b.event_cursor.max(s.seen));
                            s.rest_pending = true;
                        }
                        if standing::away(s) || s.trouble.contains_key(&Read::Base) {
                            s.trouble.retain(|_, f| !f.unreached);
                            crate::ui::text_size::again();
                            s.rest_pending = true;
                            overview::opened(s);
                            signin::opened(s);
                            usage::opened(s);
                        }
                    }
                    let failed = standing::hold(&mut s.base, *r);
                    read_rest(s);
                    seed_name(s);
                    (false, failed)
                }
                Got::Settings(r) => {
                    let d = denied(&r);
                    let failed = standing::hold(&mut s.settings, r);
                    devices::settled(s);
                    (d, failed)
                }
                Got::Remote(r) => {
                    let d = denied(&r);
                    (d, standing::hold(&mut s.remote, r))
                }
                Got::Compaction(r) => {
                    let d = denied(&r);
                    let failed = standing::hold(&mut s.compaction, r);
                    settle_compaction(s);
                    (d, failed)
                }
                Got::Preferences(r) => {
                    let d = denied(&r);
                    (d, standing::hold(&mut s.preferences, r))
                }
                Got::Devices(r, own) => {
                    let d = denied(&r);
                    if own.is_some() || r.is_ok() {
                        s.dev.own = own;
                    }
                    (d, standing::hold(&mut s.dev.list, r))
                }
                Got::Permissions(r) => {
                    let d = denied(&r);
                    (d, standing::hold(&mut s.overview.permissions, r))
                }
                Got::Signin(r) => {
                    let d = denied(&r);
                    let failed = standing::hold(&mut s.signin.data, r);
                    signin::settled(s);
                    (d, failed)
                }
            };
            if failed.as_ref().is_some_and(|f| f.unreached) {
                s.retry_base.get_or_insert_with(|| std::time::Instant::now() + Duration::from_secs(10));
            }
            match failed {
                Some(f) => s.trouble.insert(what, f),
                None => s.trouble.remove(&what),
            };
            standing::learned(s);
            refused(s, Some(what), refusal);
        }
        Done::Devices(got) => devices::take(s, got),
        Done::Look(got) => appearance::take(s, got),
        Done::Agents(got) => agents::take(s, got),
        Done::Wrote(key, section, result, then) => {
            if s.writing.as_deref() == Some(key.as_str()) {
                s.writing = None;
            }
            let sent = if section == Section::Compaction { s.sent.take() } else { None };
            match result {
                Ok(()) if section == Section::Compaction => {
                    if sent.as_ref() == Some(&claude::draft(s)) {
                        s.draft.saved();
                        for edit in [&mut s.model, &mut s.window, &mut s.min_tokens, &mut s.pre_limit] {
                            *edit = TextEdit::new("");
                        }
                    }
                    s.saved_notice = true;
                }
                Ok(()) => handoffs::saved(s, &key),
                Err(failure) => {
                    let refusal = failure.denied;
                    s.notes.insert(section, failure);
                    refused(s, None, refusal);
                }
            }
            for what in then {
                if s.client.is_some() {
                    s.settling.insert(*what);
                }
                fetch(s, *what);
            }
        }
    }
}

pub fn notify(s: &mut Prefs, what: Notify) {
    write(s, what.action(), Section::Notify, &[Read::Settings], move |c| c.notifications(what));
}

#[cfg(test)]
pub fn quiet(s: &Prefs) -> bool {
    s.in_flight == 0 && s.settling.is_empty() && !s.rest_pending
}

#[cfg(test)]
pub fn retry_now(s: &mut Prefs) {
    s.retry_base = None;
    fetch(s, Read::Base);
}

pub(crate) fn poll(s: &mut Prefs, _: f64, tx: &mut Tx) -> bool {
    agenthail_ui::wake::SETTINGS.rearm();
    agenthail_ui::wake::begin(agenthail_ui::wake::Window::Settings);
    let mut changed = false;
    if !s.loaded && (visible() || std::env::args().any(|a| a == "--window")) {
        s.rewatch = true;
        reload(s);
        changed = true;
    }
    while let Ok(done) = s.rx.try_recv() {
        take(s, done);
        changed = true;
    }
    changed |= devices::poll(s, tx);
    changed |= keyboard::poll(s, tx);
    changed |= !agenthail_ui::form::touch() && plugins::poll(s);
    changed |= crate::ui::accounts::drain(s);
    changed |= touch::settle(s);
    crate::shell::beside::settle::<Prefs>(agenthail_ui::wake::Window::Settings, tx);
    let alerts = crate::alerts::revision();
    changed |= std::mem::replace(&mut s.alerts, alerts) != alerts;
    appearance::follow(s);
    if crate::look::poll(crate::look::Window::Settings, tx) {
        appearance::changed(s);
        changed = true;
    }
    let shown = (s.tab, crate::look::text_scale().map(f32::to_bits));
    if s.revealed_tab != Some(shown) {
        s.revealed_tab = Some(shown);
        tx.scroll_into_view_in(TAB_LIST, tab_key(s.tab));
    }
    if let Some(at) = s.retry_base
        && visible()
        && agenthail_ui::wake::due(at)
    {
        s.retry_base = None;
        fetch(s, Read::Base);
    }
    if visible() {
        changed |= minute(s);
    }
    agenthail_ui::wake::arm(agenthail_ui::wake::Window::Settings, &mut s.wake, tx);
    changed
}

fn minute(s: &mut Prefs) -> bool {
    let now = time::OffsetDateTime::now_utc();
    let turned = now >= feed::wake::next_minute(s.minute);
    if turned {
        s.minute = now;
    }
    agenthail_ui::wake::when(feed::wake::next_minute(now));
    turned
}

fn on_key(s: &mut Prefs, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.is_command('w') {
        tx.close_window();
        return true;
    }
    matches!(ev.key, rune::Key::Escape) && (s.open_select.take().is_some() || agents::escape(s))
}

pub fn toggle_select(s: &mut Prefs, key: &'static str) {
    s.open_select = if s.open_select == Some(key) { None } else { Some(key) };
}

fn unfollowed(s: &Prefs, k: &Kit) -> Option<El> {
    if agenthail_ui::form::touch() {
        return standing::line(s, k);
    }
    let note = match (&s.base, &s.stream_down) {
        (Some(Err(f)), _) => {
            let f = explain(s, f);
            Failure { message: format!("Couldn't read this computer's state, so changes made elsewhere won't show here until it can: {}", f.message), ..f }
        }
        (_, Some(why)) => Failure { uncertain: true, ..Failure::new(format!("Can't follow changes made elsewhere right now ({why}), so what shows may be out of date. Settings keeps trying.")) },
        _ => return None,
    };
    Some(col().w_full().px(parts::gutter()).pt(16.0).child(parts::failure(s, &note, k).max_w(parts::column())))
}

pub const SIZE: (f32, f32) = (820.0, 640.0);
const MIN_SIZE: (f32, f32) = (680.0, 460.0);
pub const TABS: [&str; 7] = ["Overview", "General", "Appearance", "Devices", "Delivery", "Claude", "Agents"];
const TAB_ICONS: [&Icon; 7] = [&icons::STATUS, &icons::SLIDERS, &icons::APPEARANCE, &icons::MONITOR, &icons::SHARE, &icons::BRAIN, &icons::PROVIDERS];
pub const GENERAL_TAB: usize = 1;
pub const CLAUDE_TAB: usize = 5;
const SIDE_WIDTH: f32 = 180.0;
const ROW_HEIGHT: f32 = 30.0;
const TITLE_BAND: f32 = 40.0;
pub const CHROME: rune::Chrome = rune::Chrome { full_size_content: true, traffic_lights: Some((16.0, 14.0)), drag_regions: true };
pub const TAB_LIST: &str = "settings-tabs";

pub fn tab_key(i: usize) -> String {
    format!("settings-tab-{i}")
}

fn general_pages(s: &Prefs, layer: &mut Vec<El>, k: &rune_kit::Kit) -> El {
    let general = general::page(s, layer, k);
    if agenthail_ui::form::touch() {
        return general;
    }
    col().w_full().gap(24.0).child(general).child(notify::page(s, k)).child(plugins::page(s, k)).child(keyboard::page(s, k))
}

fn open_tab(s: &mut Prefs, i: usize) {
    let was = devices::shown(s);
    s.tab = i;
    s.open_select = None;
    devices::hide_link(s);
    devices::left(s, was);
    handoffs::changed(s);
    appearance::opened(s);
    overview::opened(s);
    signin::opened(s);
    agents::opened(s);
    keyboard::opened(s);
    usage::opened(s);
}

pub fn view(s: &Prefs, cx: &mut Cx<Prefs>) -> El {
    crate::voice::touch::with_way_back(cx, |cx| {
        crate::shell::narrow::measure(cx, agenthail_ui::wake::Window::Settings);
        crate::look::frame(cx, false, false, |cx, _| window(s, cx))
    })
}

fn tab_row(i: usize, open: bool, k: &rune_kit::Kit) -> El {
    let color = if open { theme::ink() } else { theme::ink2() };
    let item = row()
        .key(tab_key(i))
        .w_full()
        .h(k.text_size(ROW_HEIGHT))
        .gap(8.0)
        .px(8.0)
        .items_center()
        .radius(theme::radius::CONTROL)
        .role("button")
        .label(TABS[i])
        .focusable(true)
        .child(icon(TAB_ICONS[i], k.text_size(14.0)).color(color))
        .child(text(TABS[i]).font(k.text(theme::BODY)).color(color).truncate().min_w(0.0))
        .on_press(move |s: &mut Prefs| open_tab(s, i));
    if open { item.fill(theme::selected()) } else { item.hover(theme::hover()) }
}

fn tab_list(s: &Prefs, titled: bool, k: &rune_kit::Kit) -> El {
    let rows = col().w_full().gap(2.0).px(8.0).pt(12.0).pb(12.0).children((0..TABS.len()).map(|i| tab_row(i, s.tab == i, k)));
    let list = col().key(TAB_LIST).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(rows);
    let side = col().key("settings-side").w(k.text_size(SIDE_WIDTH)).h_full().fill(theme::paint().side);
    if titled { side.child(rune::el().key("settings-title-band").w_full().h(TITLE_BAND).window_drag()).child(list) } else { side.child(list) }
}

fn page(s: &Prefs, layer: &mut Vec<El>, k: &rune_kit::Kit) -> El {
    match s.tab {
        overview::TAB => overview::page(s, k),
        CLAUDE_TAB => claude::page(s, layer, k),
        signin::TAB => signin::pages(s, layer, k),
        handoffs::TAB => handoffs::page(s, layer, k),
        appearance::TAB => appearance::page(s, k),
        agents::TAB => agents::page(s, layer, k),
        _ => general_pages(s, layer, k),
    }
}

fn window(s: &Prefs, cx: &mut Cx<Prefs>) -> El {
    let k = cx.kit();
    let mut layer = Vec::new();
    if agenthail_ui::form::touch() {
        let page = phone::page(s, &mut layer, &k);
        let form = phone::messages::form(s, &mut layer, &k);
        if s.tab == handoffs::TAB {
            phone::messages::sheets(s, &mut layer, &k);
        }
        return rune_kit::root(touch::frame(s, cx, page, form, &k), layer);
    }
    let page = page(s, &mut layer, &k);
    let content = col().grow(1.0).min_w(0.0).h_full().fill(theme::ground()).children(unfollowed(s, &k)).child(parts::scroll(page));
    let body = row().w_full().h_full().child(tab_list(s, cx.titlebar_inset() > 0.0, &k)).child(content);
    rune_kit::root(body, layer).on_window_focus(|s: &mut Prefs, focused, _| {
        crate::hotkey::focus(feed::hotkey::Window::Settings, focused);
        if !focused {
            devices::hide_link(s);
        } else {
            overview::focused(s);
        }
    })
}

#[cfg(test)]
#[path = "minute_tests.rs"]
mod minute_tests;
