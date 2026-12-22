use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use feed::catalog::RespondError;
use feed::create::Host;
use feed::extension_changes::build_blocked;
use feed::extensions::{Approval, Entry, Extension, Kind, List, Tone, WebSession, approval, capability_words, entries, pin_help, pins_host, problems, status};
use feed::wake::Sender;
use rune::{Color, Cx, El, ScrollSpec, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, KitCx, Spinner};
use rune_theme_opencode::icons;

use crate::over::extension_sheets::{self, Sheets};
use agenthail_ui::page::Page;
use crate::over::ui::{self, BODY, BODY_STRONG, TITLE, META};
use agenthail_ui::theme;
use agenthail_ui::wake::channel;
use crate::web::{Phase, Web};
use crate::App;

const PAIRED_EVERY: Duration = Duration::from_secs(30);
const FAILED_AT_LEAST: Duration = Duration::from_secs(10);

pub enum Done {
    Hosts(Result<Vec<Host>, String>),
    Listed(u64, String, Result<List, String>),
    Acted(String, Result<List, RespondError>),
    Signed(Which, Result<WebSession, String>),
    Checked(Which, String, String, Result<bool, String>),
}

#[derive(Clone, Copy)]
pub enum Which {
    Screen,
    Panel(crate::ui::window::Id),
}

pub struct Catalog {
    pub host: Host,
    pub list: Option<List>,
    pub error: Option<String>,
    pub fetched: Option<Instant>,
    failed_at: Option<Instant>,
}

impl Catalog {
    fn key(&self) -> String {
        host_key(&self.host)
    }

    fn entries(&self, origin: &str) -> Vec<Entry> {
        self.list.as_ref().map(|l| entries(l, &self.key(), &self.host.name, origin)).unwrap_or_default()
    }
}

pub struct State {
    pub catalogs: Vec<Catalog>,
    pub hosts_error: Option<String>,
    pub settings: bool,
    pub acting: Option<String>,
    pub web: Web,
    pub sheets: Sheets,
    pub pins: BTreeSet<String>,
    fetched_at: Option<Instant>,
    ages: Vec<String>,
    hosts_pending: bool,
    hosts_failed_at: Option<Instant>,
    again: bool,
    listing: HashSet<String>,
    stale: HashSet<String>,
    generation: HashMap<String, u64>,
    tx: Sender<Done>,
    rx: Receiver<Done>,
}

impl State {
    pub fn new() -> State {
        let (tx, rx) = channel();
        State { catalogs: Vec::new(), hosts_error: None, settings: false, acting: None, web: Web::new(), sheets: Sheets::new(), pins: BTreeSet::new(), fetched_at: None, ages: Vec::new(), hosts_pending: false, hosts_failed_at: None, again: false, listing: HashSet::new(), stale: HashSet::new(), generation: HashMap::new(), tx, rx }
    }
}

fn local_host() -> Host {
    Host { id: String::new(), name: "This computer".into(), state: "connected".into() }
}

fn host_key(host: &Host) -> String {
    if host.is_local() { "local".into() } else { host.id.clone() }
}

fn shown(s: &App) -> bool {
    s.panel.adding || s.route().is_some_and(|r| matches!(r, agenthail_ui::nav::Route::Apps) || r.page().is_some())
}

fn wanted(s: &App, host: &Host) -> bool {
    let key = host_key(host);
    shown(s) || pins_host(&s.ov.ext.pins, &key) || s.panel.extensions.iter().any(|id| id.starts_with(&format!("{key}/")))
}

fn kept(s: &App) -> bool {
    shown(s) || !s.ov.ext.pins.is_empty() || !s.panel.extensions.is_empty()
}

fn web(s: &mut App, which: Which) -> &mut Web {
    match which {
        Which::Screen => &mut s.ov.ext.web,
        Which::Panel(_) => &mut s.panel_web,
    }
}

fn in_web(s: &mut App, which: Which, f: impl FnOnce(&mut Web)) {
    match which {
        Which::Screen => f(&mut s.ov.ext.web),
        Which::Panel(w) if crate::ui::window::alive(s, w) => crate::ui::window::within(s, w, |s| f(&mut s.panel_web)),
        Which::Panel(_) => {}
    }
}

fn every(s: &App) -> Vec<Entry> {
    let origin = s.hosts.client().map(|c| c.origin().to_string()).unwrap_or_default();
    let mut all: Vec<Entry> = s.ov.ext.catalogs.iter().flat_map(|c| c.entries(&origin)).collect();
    let names = feed::extensions::names(&all);
    for e in &mut all {
        if let Some(name) = names.get(&e.id()) {
            e.label.clone_from(name);
        }
    }
    all
}

pub fn pages(s: &App) -> Vec<Entry> {
    every(s).into_iter().filter(|e| e.kind == Kind::Page && e.unavailable.is_none() && !e.awaits_approval).collect()
}

pub fn listing(s: &App) -> bool {
    s.ov.ext.hosts_pending || !s.ov.ext.listing.is_empty() || s.ov.ext.fetched_at.is_none()
}

pub fn label(s: &App, id: &str) -> String {
    find(s, id).map(|e| e.label).unwrap_or_else(|| "App".into())
}

pub fn relist(s: &mut App, host: &Host) {
    let key = host_key(host);
    if s.ov.ext.listing.contains(&key) {
        *s.ov.ext.generation.entry(key.clone()).or_default() += 1;
        s.ov.ext.stale.insert(key);
    } else {
        list(s, host);
    }
}

pub fn pinned(s: &App) -> Vec<Entry> {
    if s.ov.ext.pins.is_empty() {
        return Vec::new();
    }
    feed::extensions::pinned(every(s), &s.ov.ext.pins)
}

pub(crate) fn toggle_pin(s: &mut App, id: String) {
    if !s.ov.ext.pins.remove(&id) {
        s.ov.ext.pins.insert(id);
    }
}

pub fn refresh(s: &mut App) {
    let Some(client) = s.hosts.client().cloned() else { return };
    s.ov.ext.settings = feed::extensions::holds_settings(&client);
    s.ov.ext.fetched_at = Some(Instant::now());
    if !s.ov.ext.catalogs.iter().any(|c| c.host.is_local()) {
        s.ov.ext.catalogs.insert(0, Catalog { host: local_host(), list: None, error: None, fetched: None, failed_at: None });
    }
    list(s, &local_host());
    read_hosts(s, client);
}

fn read_hosts(s: &mut App, client: feed::catalog::Client) {
    if s.ov.ext.hosts_pending {
        return;
    }
    s.ov.ext.hosts_pending = true;
    let tx = s.ov.ext.tx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(Done::Hosts(client.hosts().map_err(|e| e.to_string())));
    });
}

fn list(s: &mut App, host: &Host) {
    let Some(client) = s.hosts.client().cloned() else { return };
    let key = host_key(host);
    if !s.ov.ext.listing.insert(key.clone()) {
        return;
    }
    let generation = s.ov.ext.generation.entry(key.clone()).or_default();
    *generation += 1;
    let (tx, generation, host) = (s.ov.ext.tx.clone(), *generation, host.clone());
    std::thread::spawn(move || {
        let result = client.extensions((!host.is_local()).then_some(host.id.as_str())).map_err(|e| e.to_string());
        let _ = tx.send(Done::Listed(generation, key, result));
    });
}

fn act(s: &mut App, what: &str, call: impl FnOnce(&feed::catalog::Client) -> Result<List, RespondError> + Send + 'static) {
    let Some(client) = s.hosts.client().cloned() else {
        s.ov.notice = Some("Fixture mode: not sent".into());
        return;
    };
    if s.ov.ext.acting.is_some() {
        return;
    }
    s.ov.ext.acting = Some(what.to_string());
    let (tx, what) = (s.ov.ext.tx.clone(), what.to_string());
    std::thread::spawn(move || {
        let _ = tx.send(Done::Acted(what, call(&client)));
    });
}

fn approve(s: &mut App, id: String, name: String) {
    act(s, &format!("Approving {name}"), move |c| c.approve_extension(&id));
}

fn reload_all(s: &mut App) {
    act(s, "Reloading extensions", |c| c.reload_extensions());
}

fn take(s: &mut App, done: Done) {
    let done = match done {
        Done::Signed(which, result) => return in_web(s, which, |web| web.signed(result, time::OffsetDateTime::now_utc())),
        Done::Checked(which, page, value, known) => return in_web(s, which, |web| web.checked(&page, &value, known)),
        other => other,
    };
    match &done {
        Done::Hosts(result) => {
            s.ov.ext.hosts_pending = false;
            let resting = |h: &Host| s.ov.ext.catalogs.iter().any(|c| c.key() == host_key(h) && c.failed_at.is_some_and(|t| t.elapsed() < FAILED_AT_LEAST));
            let hosts: Vec<Host> = result.iter().flatten().filter(|h| h.available() && !h.is_local() && wanted(s, h) && !resting(h)).cloned().collect();
            for host in &hosts {
                list(s, host);
            }
        }
        Done::Listed(_, key, _) => {
            s.ov.ext.listing.remove(key);
            if s.ov.ext.stale.remove(key)
                && let Some(host) = s.ov.ext.catalogs.iter().find(|c| c.key() == *key).map(|c| c.host.clone())
            {
                list(s, &host);
            }
        }
        _ => {}
    }
    let ext = &mut s.ov.ext;
    match done {
        Done::Listed(generation, key, _) if ext.generation.get(&key) != Some(&generation) => {}
        Done::Hosts(Ok(hosts)) => {
            ext.hosts_error = None;
            ext.hosts_failed_at = None;
            let mut old: Vec<Catalog> = std::mem::take(&mut ext.catalogs);
            for host in hosts {
                let at = old.iter().position(|c| c.host.id == host.id);
                let mut catalog = at.map(|i| old.remove(i)).unwrap_or(Catalog { host: host.clone(), list: None, error: None, fetched: None, failed_at: None });
                if !host.available() {
                    catalog.error = Some(format!("{} can't be reached right now.", host.name));
                }
                catalog.host = host;
                ext.catalogs.push(catalog);
            }
        }
        Done::Hosts(Err(error)) => {
            ext.hosts_error = Some(format!("Couldn't read the computers: {error}"));
            ext.hosts_failed_at = Some(Instant::now());
        }
        Done::Listed(_, key, result) => {
            if let Some(catalog) = ext.catalogs.iter_mut().find(|c| c.key() == key) {
                match result {
                    Ok(list) => {
                        if catalog.host.available() {
                            catalog.error = list.host_problem(&catalog.host.name);
                        }
                        catalog.list = Some(list);
                        catalog.fetched = Some(Instant::now());
                    }
                    Err(error) => catalog.error = Some(error),
                }
                catalog.failed_at = catalog.error.as_ref().map(|_| Instant::now());
            }
        }
        Done::Acted(what, result) => {
            ext.acting = None;
            match result {
                Ok(list) => {
                    *ext.generation.entry("local".into()).or_default() += 1;
                    ext.fetched_at = Some(Instant::now());
                    if let Some(local) = ext.catalogs.iter_mut().find(|c| c.host.is_local()) {
                        local.error = list.host_problem(&local.host.name);
                        local.list = Some(list);
                        local.fetched = Some(Instant::now());
                        local.failed_at = local.error.as_ref().map(|_| Instant::now());
                    }
                }
                Err(error) if error.maybe_delivered => s.ov.notice = Some(format!("{what} may not have finished: {}", error.message)),
                Err(error) => s.ov.notice = Some(format!("{what} didn't work: {}", error.message)),
            }
        }
        Done::Signed(..) | Done::Checked(..) => {}
    }
}

pub fn slots(s: &App) -> Option<std::collections::HashSet<agenthail_ui::nav::SlotId>> {
    if !shown(s) || s.ov.ext.fetched_at.is_none() || !s.ov.ext.listing.is_empty() || s.ov.ext.hosts_pending || s.ov.ext.hosts_error.is_some() {
        return None;
    }
    let origin = s.hosts.client().map(|c| c.origin().to_string()).unwrap_or_default();
    Some(s.ov.ext.catalogs.iter().flat_map(|c| c.entries(&origin)).filter_map(|e| crate::over::nav::slot_of(&e.id())).collect())
}

pub fn current_entry(s: &App) -> Option<Entry> {
    let id = &crate::over::nav::entry_of(s.route().and_then(agenthail_ui::nav::Route::page)?);
    find(s, id)
}

fn find(s: &App, id: &str) -> Option<Entry> {
    every(s).into_iter().find(|e| e.id() == id)
}

pub fn drain(s: &mut App) -> bool {
    let mut changed = extension_sheets::drain(s);
    while let Ok(done) = s.ov.ext.rx.try_recv() {
        take(s, done);
        changed = true;
    }
    if !kept(s) {
        return changed;
    }
    if s.ov.ext.again && s.ov.ext.listing.is_empty() && !s.ov.ext.hosts_pending {
        s.ov.ext.again = false;
        refresh(s);
    }
    match s.ov.ext.fetched_at {
        None => refresh(s),
        Some(at) => {
            let retry = |since: Option<Instant>, after: Duration| since.is_some_and(|t| agenthail_ui::wake::due_after(t, after));
            if retry(s.ov.ext.hosts_failed_at, PAIRED_EVERY)
                && let Some(client) = s.hosts.client().cloned()
            {
                read_hosts(s, client);
            }
            let poll = s.ov.ext.catalogs.iter().any(|c| !c.host.is_local() && wanted(s, &c.host)) && agenthail_ui::wake::due_after(at, PAIRED_EVERY);
            if poll {
                s.ov.ext.fetched_at = Some(Instant::now());
            }
            let due = |c: &Catalog| {
                wanted(s, &c.host) && (c.host.is_local() || c.host.available()) && (retry(c.failed_at, PAIRED_EVERY) || (poll && !c.host.is_local() && (c.failed_at.is_none() || retry(c.failed_at, FAILED_AT_LEAST))))
            };
            let hosts: Vec<Host> = s.ov.ext.catalogs.iter().filter(|c| due(c)).map(|c| c.host.clone()).collect();
            for host in hosts {
                list(s, &host);
            }
        }
    }
    let ages: Vec<String> = s
        .ov
        .ext
        .catalogs
        .iter()
        .filter_map(|c| {
            let fetched = c.fetched?;
            let secs = fetched.elapsed().as_secs();
            agenthail_ui::wake::by(fetched + Duration::from_secs(feed::extensions::age_moves_at(secs)));
            Some(feed::extensions::age(secs, s.ov.ext.listing.contains(&c.key())))
        })
        .collect();
    if ages != s.ov.ext.ages {
        s.ov.ext.ages = ages;
        changed = true;
    }
    let want = current_entry(s).and_then(|e| e.url);
    changed |= drive(s, Which::Screen, want);
    for w in crate::ui::window::extension_panels(s) {
        crate::ui::window::within(s, w, |s| {
            let want = crate::ui::panel::extension_tab(s).and_then(|id| find(s, id)).and_then(|e| e.url);
            changed |= drive(s, Which::Panel(w), want);
        });
    }
    changed
}

fn drive(s: &mut App, which: Which, want: Option<String>) -> bool {
    if let Some(client) = s.hosts.client().cloned()
        && want.is_some()
        && web(s, which).sign_in_due(time::OffsetDateTime::now_utc())
    {
        let tx = s.ov.ext.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Done::Signed(which, client.web_session().map_err(|e| e.message)));
        });
    }
    if let Some((page, cookie)) = web(s, which).check_due(want.as_deref()) {
        let tx = s.ov.ext.tx.clone();
        std::thread::spawn(move || {
            let known = feed::extensions::session_known(&page, &cookie);
            let _ = tx.send(Done::Checked(which, page, cookie.value, known));
        });
    }
    web(s, which).pump(want.as_deref())
}

pub fn changed(s: &mut App) {
    if kept(s) {
        s.ov.ext.again = !s.ov.ext.listing.is_empty() || s.ov.ext.hosts_pending;
        refresh(s);
    } else {
        s.ov.ext.fetched_at = None;
    }
}

pub fn reopened(s: &mut App) {
    s.ov.ext.web.recheck();
    for w in crate::ui::window::extension_panels(s) {
        crate::ui::window::within(s, w, |s| s.panel_web.recheck());
    }
    changed(s);
}

pub fn arrived(s: &mut App) {
    if s.ov.ext.fetched_at.is_none_or(|at| at.elapsed() >= Duration::from_secs(2)) {
        refresh(s);
    }
}

pub fn open(s: &mut App, entry: &Entry) {
    match &entry.approval_session {
        Some(session) => crate::over::nav::go(s, agenthail_ui::nav::Route::session(session)),
        None => {
            if let Some(url) = &entry.url {
                s.ov.ext.web.retry(url);
            }
            crate::over::nav::open_page(s, &entry.id());
        }
    }
}

fn tone_color(tone: Tone) -> Color {
    match tone {
        Tone::Good => theme::ink3(),
        Tone::Waiting => theme::you(),
        Tone::Failed => theme::fail(),
        Tone::Quiet => theme::ink3(),
    }
}

const OFFERED: [(&str, &rune::Icon); 16] = [
    ("terminal", &icons::CONSOLE),
    ("server", &icons::SERVER),
    ("globe", &icons::GLOBE),
    ("network", &icons::GLOBE),
    ("chart", &icons::WINDOW_ANALYTICS),
    ("gauge", &icons::WINDOW_ANALYTICS),
    ("checklist", &icons::CHECKLIST),
    ("list", &icons::BULLET_LIST),
    ("grid", &icons::DOT_GRID),
    ("doc", &icons::FILE_DOCUMENT),
    ("note", &icons::FILE_DOCUMENT),
    ("folder", &icons::FOLDER),
    ("gear", &icons::SETTINGS_GEAR),
    ("lock", &icons::LOCK),
    ("bubble", &icons::SPEECH_BUBBLE),
    ("photo", &icons::PHOTO),
];

fn offered_icon(name: &str) -> Option<&'static rune::Icon> {
    let words: Vec<&str> = name.split('.').collect();
    OFFERED.iter().find(|(word, _)| words.iter().any(|w| w.contains(word))).map(|(_, icon)| *icon)
}

pub(crate) fn entry_icon(entry: &Entry) -> &'static rune::Icon {
    offered_icon(&entry.icon).unwrap_or(match entry.kind {
        Kind::Mount(_) => &icons::GLOBE,
        Kind::Page => &icons::WINDOW_CURSOR,
    })
}

fn pin_button(entry: &Entry, pinned: bool, k: &Kit) -> El {
    let id = entry.id();
    let label = if pinned { format!("Unpin {}", entry.label) } else { format!("Pin {}", entry.label) };
    rune_kit::IconButton::new(&agenthail_ui::icons::PIN)
        .label(label)
        .help(pin_help(pinned, entry.offered))
        .control_size(ControlSize::Small)
        .on_press(move |s: &mut App| toggle_pin(s, id.clone()))
        .build(k)
        .opacity(if pinned { 1.0 } else if entry.offered { 0.85 } else { 0.5 })
        .key(format!("ext-pin-{}", entry.id()))
}

fn app_icon(glyph: &'static rune::Icon, side: f32, k: &Kit) -> El {
    let side = k.text_size(side);
    row().size(side, side).radius(theme::radius::CONTROL).center().fill(theme::selected()).child(icon(glyph, side * 0.6).color(theme::ink()))
}

fn entry_row(entry: &Entry, pinned: bool, k: &Kit) -> El {
    let mut words = col().grow(1.0).shrink().min_w(0.0).gap(theme::space::S2).child(row().gap(theme::space::S8).items_center().child(text(entry.label.clone()).font(k.text(BODY)).color(theme::ink()).truncate().shrink()).children(entry.badge.clone().map(|b| text(b).font(k.text(META)).color(theme::ink2()))));
    words = words.child(text(entry.subtitle()).font(k.text(META)).color(if entry.awaits_approval { theme::you() } else { theme::ink2() }).truncate());
    let e = entry.clone();
    row()
        .key(format!("ext-entry-{}", entry.id()))
        .w_full()
        .gap(theme::space::S12)
        .items_center()
        .px(theme::space::S8)
        .py(theme::space::S4)
        .radius(theme::radius::CONTROL)
        .hover(theme::hover())
        .child(app_icon(entry_icon(entry), 20.0, k))
        .child(words)
        .child(pin_button(entry, pinned, k))
        .child(icon(&icons::CHEVRON_RIGHT, k.text_size(12.0)).color(theme::ink3()))
        .on_press(move |s: &mut App| open(s, &e))
}

fn approval_line(s: &App, ext: &Extension, host_local: bool, host_name: &str, k: &Kit) -> Option<El> {
    let busy = s.ov.ext.acting.is_some();
    match approval(ext) {
        Approval::Nothing => None,
        Approval::Ask(session) => Some(
            Button::new("Open the request")
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .icon(&icons::ARROW_RIGHT)
                .help(format!("A chat asked you to approve {}; answer it there.", ext.name()))
                .on_press(move |s: &mut App| crate::over::nav::go(s, agenthail_ui::nav::Route::session(&session)))
                .build(k)
                .key(format!("ext-ask-{}", ext.id)),
        ),
        Approval::Direct if host_local && s.ov.ext.settings => {
            let (id, name) = (ext.id.clone(), ext.name());
            Some(
                Button::new(if busy { "Working…" } else { "Approve" })
                    .variant(ButtonVariant::Contrast)
                    .control_size(ControlSize::Small)
                    .disabled(busy)
                    .help(format!("Grant what {} asks for now", ext.name()))
                    .on_press(move |s: &mut App| approve(s, id.clone(), name.clone()))
                    .build(k)
                    .key(format!("ext-approve-{}", ext.id)),
            )
        }
        Approval::Direct => Some(text(format!("Nothing has asked for it yet. {}, approve it with agenthail extensions approve {}.", if host_local { "On this computer".to_string() } else { format!("On {host_name}") }, ext.id)).font(k.text(META)).color(theme::ink2()).wrap().w_full()),
    }
}

fn capability_line(title: &str, caps: &[String], asked: bool, k: &Kit) -> Option<El> {
    if caps.is_empty() {
        return None;
    }
    let words: Vec<String> = caps.iter().map(|c| capability_words(c)).collect();
    let color = if asked { theme::you() } else { theme::ink2() };
    Some(text(format!("{title} {}", words.join(" · "))).font(k.text(META)).color(color).wrap().w_full())
}

fn scope_words(own: &[&Entry]) -> String {
    let mut words: Vec<&str> = own.iter().map(|e| match e.kind { Kind::Mount(_) => "Web app", Kind::Page => "Page" }).collect();
    words.dedup();
    words.join(" · ")
}

fn extension_row(s: &App, ext: &Extension, own: &[&Entry], host: &Host, k: &Kit) -> El {
    let host_local = host.is_local();
    let glyph = own.first().map_or(&icons::EXTENSIONS, |e| entry_icon(e));
    let mut name = row().gap(theme::space::S8).items_center().child(text(ext.name()).font(k.text(BODY_STRONG)).color(theme::ink()).truncate().shrink());
    if !ext.badge.is_empty() && !own.iter().any(|e| e.badge.is_some()) {
        name = name.child(text(ext.badge.clone()).font(k.text(META)).color(theme::ink2()));
    }
    let mut words = col().grow(1.0).shrink().min_w(0.0).gap(theme::space::S2).child(name);
    if !ext.description.is_empty() {
        words = words.child(text(ext.description.clone()).font(k.text(META)).color(theme::ink2()).truncate());
    }
    let mut facts = vec![];
    let scope = scope_words(own);
    if !scope.is_empty() {
        facts.push(text(scope).font(k.text(META)).color(theme::ink3()));
    }
    if let Some((state, tone)) = status(ext) {
        facts.push(text(state).font(k.text(META)).color(tone_color(tone)));
    }
    let head = row()
        .key(format!("ext-row-{}", ext.id))
        .w_full()
        .h(k.text_size(52.0))
        .gap(theme::space::S12)
        .items_center()
        .px(theme::space::S16)
        .child(app_icon(glyph, 24.0, k))
        .child(words)
        .children(facts);
    let indent = theme::space::S16 + k.text_size(24.0) + theme::space::S12;
    let mut more = col().w_full().gap(theme::space::S4).pl(indent).pr(theme::space::S16);
    for line in capability_line("Allowed to", &ext.capabilities, false, k).into_iter().chain(capability_line("Asks to", &ext.pending_capabilities, true, k)) {
        more = more.child(line);
    }
    for p in problems(ext) {
        let line = text(p.text).font(k.text(META)).color(if p.failed { theme::fail() } else { theme::you() }).wrap().w_full();
        more = more.child(match p.detail {
            Some(detail) => line.help(detail),
            None => line,
        });
    }
    if let Some(line) = approval_line(s, ext, host_local, &host.name, k) {
        more = more.child(row().w_full().child(line));
    }
    if own.is_empty() {
        more = more.child(text("No page. Its jobs and actions run in the background.".to_string()).font(k.text(META)).color(theme::ink3()));
    } else {
        more = more.child(col().w_full().gap(theme::space::S2).ml(-theme::space::S8).children(own.iter().map(|e| entry_row(e, s.ov.ext.pins.contains(&e.id()), k))));
    }
    col().key(format!("ext-card-{}", ext.id)).w_full().child(head).child(more.pb(theme::space::S12))
}

fn sections(s: &App) -> Vec<&Catalog> {
    s.ov.ext.catalogs.iter().collect()
}

fn host_tools(s: &App, catalog: &Catalog, k: &Kit) -> Option<El> {
    s.hosts.client()?;
    let key = catalog.key();
    let blocked = build_blocked(catalog.list.is_some(), catalog.error.as_deref(), &catalog.host.name);
    let (history_host, build_host) = (catalog.host.clone(), catalog.host.clone());
    let history = Button::new("History")
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .icon(&agenthail_ui::icons::CLOCK)
        .help(if catalog.host.is_local() { "Every change to the extensions on this computer, with Undo".to_string() } else { format!("Every change to the extensions on {}, with Undo", catalog.host.name) })
        .on_press(move |s: &mut App| extension_sheets::open_history(s, history_host.clone()))
        .build(k)
        .key(format!("ext-history-{key}"));
    let build = Button::new("New app…")
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .icon(&icons::PLUS)
        .disabled(blocked.is_some())
        .help(blocked.unwrap_or_else(|| "Describe an app and a builder chat makes it".into()))
        .on_press(move |s: &mut App| extension_sheets::open_build(s, build_host.clone()))
        .build(k)
        .key(format!("ext-new-{key}"));
    Some(row().gap(6.0).items_center().child(history).child(build))
}

fn catalog_block(s: &App, catalog: &Catalog, titled: bool, k: &Kit) -> El {
    let mut block = col().w_full().gap(10.0);
    let mut head = row().w_full().gap(8.0).items_center().pt(6.0);
    if titled {
        let title = if catalog.host.is_local() { "On this computer".to_string() } else { format!("On {}", catalog.host.name) };
        head = head.child(text(title).font(k.text(TITLE)).color(theme::ink()));
    }
    head = head.child(ui::spacer());
    if let Some(at) = catalog.fetched {
        let refreshing = s.ov.ext.listing.contains(&catalog.key());
        head = head.child(text(feed::extensions::age(at.elapsed().as_secs(), refreshing)).font(k.text(META)).color(theme::ink3()).key(format!("ext-age-{}", catalog.key())));
    }
    block = block.child(head.children(host_tools(s, catalog, k)));
    if let Some(error) = &catalog.error {
        block = block.child(text(error.clone()).font(k.text(META)).color(theme::fail()).wrap().w_full());
    }
    let Some(list) = &catalog.list else {
        if catalog.error.is_none() {
            block = block.child(row().gap(8.0).items_center().child(Spinner::new().size(k.text_size(12.0)).build(k)).child(text("Looking for apps…".to_string()).font(k.text(META)).color(theme::ink3())));
        }
        return block;
    };
    if list.extensions.is_empty() && catalog.error.is_none() {
        let empty = if catalog.host.is_local() { "No apps installed. Apps add pages, panel tabs and Home cards. Use New app to describe one.".to_string() } else { format!("No apps on {}.", catalog.host.name) };
        return block.child(text(empty).font(k.text(BODY)).color(theme::ink2()));
    }
    let all: Vec<Entry> = every(s).into_iter().filter(|e| e.host_id == catalog.key()).collect();
    let mut card = col().w_full().radius(theme::radius::CARD).fill(theme::raised()).py(theme::space::S4);
    for (i, ext) in list.extensions.iter().enumerate() {
        if i > 0 {
            card = card.child(row().w_full().pl(theme::space::S16).child(el().w_full().h(1.0).fill(theme::line())));
        }
        let own: Vec<&Entry> = all.iter().filter(|e| e.extension_id == ext.id).collect();
        card = card.child(extension_row(s, ext, &own, &catalog.host, k));
    }
    block.child(card)
}

fn reload_button(s: &App, k: &Kit) -> Option<El> {
    let has_local = s.ov.ext.catalogs.iter().any(|c| c.host.is_local() && c.list.is_some());
    if !s.ov.ext.settings {
        return has_local.then(|| text("Reload them with agenthail extensions reload".to_string()).font(k.text(META)).color(theme::ink3()));
    }
    has_local.then(|| {
        let busy = s.ov.ext.acting.is_some();
        Button::new(if busy { "Working…" } else { "Reload apps" })
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Small)
            .icon(&icons::REFRESH)
            .disabled(busy)
            .help("Read every extension folder on this computer again")
            .on_press(reload_all)
            .build(k)
            .key("ext-reload-all")
    })
}

pub fn hub(s: &App, cx: &mut Cx<App>, main_kit: &Kit) -> El {
    let k = cx.kit();
    let mut list = col().w_full().max_w(880.0).gap(theme::space::S24).px(theme::space::S32).pt(theme::space::S24).pb(theme::space::S32);
    list = list.child(row().w_full().items_center().child(text("Apps".to_string()).font(k.text(ui::PAGE)).color(theme::ink())).child(ui::spacer()).children(reload_button(s, &k)));
    if s.hosts.client().is_none() {
        list = list.child(text("Fixture mode: no daemon to list apps from.".to_string()).font(k.text(BODY)).color(theme::ink2()));
    }
    if let Some(error) = &s.ov.ext.hosts_error {
        list = list.child(text(error.clone()).font(k.text(META)).color(theme::fail()).wrap().w_full());
    }
    let shown = sections(s);
    let titled = shown.len() > 1 || shown.iter().any(|c| !c.host.is_local());
    for catalog in shown {
        list = list.child(catalog_block(s, catalog, titled, &k));
    }
    let main = col().key("extensions").w_full().h_full().items_center().scroll(ScrollSpec { stick_bottom: false }).child(list);
    let page = Page::new(main).title(crate::over::nav::title(s, &k, ui::crumb(&[("Apps", true)], &k))).actions(ui::needs_button(s, &k));
    ui::frame(cx, s, Some(crate::shell::sidebar::sidebar(s, None, None, &k)), page, main_kit)
}

fn closed(title: &str, detail: String, session: Option<String>, k: &Kit) -> El {
    let mut actions = row().gap(8.0).child(Button::new("All apps").variant(ButtonVariant::Neutral).control_size(ControlSize::Small).on_press(|s: &mut App| crate::over::nav::go(s, agenthail_ui::nav::Route::Apps)).build(k).key("ext-all"));
    if let Some(session) = session {
        actions = actions.child(Button::new("Open the request").variant(ButtonVariant::Contrast).control_size(ControlSize::Small).on_press(move |s: &mut App| crate::over::nav::go(s, agenthail_ui::nav::Route::session(&session))).build(k).key("ext-open-ask"));
    }
    col()
        .w_full()
        .h_full()
        .items_center()
        .justify_center()
        .gap(10.0)
        .padding(32.0)
        .child(icon(&icons::EXTENSIONS, 28.0).color(theme::ink3()))
        .child(text(title.to_string()).font(k.text(TITLE)).color(theme::ink()))
        .child(text(detail).font(k.text(BODY)).color(theme::ink2()).wrap().max_w(520.0))
        .child(actions)
}

fn slow_words(host: &str) -> String {
    format!("Still loading. If it doesn't open, check that {host} is serving it, then Reload.")
}

fn phase_note(web: &Web, host: &str, k: &Kit) -> Option<El> {
    let label = match web.phase() {
        _ if web.slow() => slow_words(host),
        Phase::SigningIn => "Signing in…".into(),
        Phase::Loading => "Loading…".into(),
        _ => return None,
    };
    Some(row().gap(6.0).items_center().child(Spinner::new().size(k.text_size(11.0)).build(k)).child(text(label).font(k.text(META)).color(theme::ink2()).truncate().max_w(420.0)))
}

fn page_tools(s: &App, id: &str, k: &Kit) -> El {
    let fill = !s.ov.sidebar.is_open();
    let tabbed = crate::ui::panel::extension_pinned(s, id);
    let pin = id.to_string();
    row()
        .gap(4.0)
        .items_center()
        .child(
            rune_kit::IconButton::new(&agenthail_ui::icons::PANEL_RIGHT)
                .label(if tabbed { "In the chat panel" } else { "Add to the chat panel" })
                .help(if tabbed { "Shown as a tab in the chat panel" } else { "Add as a tab in the chat panel" })
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut App| crate::ui::panel::pin_extension(s, &pin))
                .build(k)
                .key("ext-page-panel"),
        )
        .child(rune_kit::IconButton::new(&icons::REFRESH).label("Reload").help("Reload").control_size(ControlSize::Small).on_press(|s: &mut App| s.ov.ext.web.reload()).build(k).key("ext-page-reload"))
        .child(
            rune_kit::IconButton::new(if fill { &icons::COLLAPSE } else { &icons::EXPAND })
                .label(if fill { "Show the sidebar" } else { "Fill the window" })
                .help(if fill { "Show the sidebar" } else { "Fill the window" })
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| s.ov.sidebar.toggle())
                .build(k)
                .key("ext-page-fill"),
        )
}

pub fn panel_page(s: &App, id: &str, k: &Kit) -> El {
    let Some(entry) = find(s, id) else {
        return col().w_full().h_full().items_center().justify_center().padding(24.0).child(text("This app isn't on any computer this app can reach.".to_string()).font(k.text(META)).color(theme::ink2()).wrap().max_w(260.0));
    };
    let web = &s.panel_web;
    let slot = entry.url.as_deref().filter(|url| web.shows(url)).and_then(|url| web.slot_for(url));
    let body = match (&entry.url, web.phase(), slot) {
        (Some(_), Phase::Failed(message), _) => col()
            .w_full()
            .h_full()
            .items_center()
            .justify_center()
            .gap(8.0)
            .padding(24.0)
            .child(text(message).font(k.text(META)).color(theme::ink2()).wrap().max_w(260.0))
            .child(Button::new("Reload").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(|s: &mut App| s.panel_web.reload()).build(k).key("panel-ext-retry")),
        (Some(_), _, Some(_)) if crate::over::pages_covered(s) => el().w_full().h_full(),
        (Some(_), _, Some(slot)) => el().key("panel-ext-page").w_full().h_full().radius(10.0).native_view(slot),
        (Some(_), _, _) if web.slow() => col()
            .key("panel-ext-slow")
            .w_full()
            .h_full()
            .items_center()
            .justify_center()
            .gap(8.0)
            .padding(24.0)
            .child(Spinner::new().size(k.text_size(14.0)).build(k))
            .child(text(slow_words(&entry.host_name)).font(k.text(META)).color(theme::ink2()).wrap().max_w(260.0))
            .child(Button::new("Reload").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(|s: &mut App| s.panel_web.reload()).build(k).key("panel-ext-reload")),
        (Some(_), _, _) => col().w_full().h_full().items_center().justify_center().child(Spinner::new().size(k.text_size(14.0)).build(k)),
        (None, _, _) => closed(&entry.label, entry.closed_reason(), entry.approval_session.clone(), k),
    };
    col().w_full().h_full().px(crate::ui::panel::INSET).pb(crate::ui::panel::INSET).child(col().key("panel-ext-body").w_full().h_full().child(body))
}

pub fn page(s: &App, cx: &mut Cx<App>, id: &str, main_kit: &Kit) -> El {
    let k = cx.kit();
    let entry = find(s, id);
    let label = entry.as_ref().map(|e| e.label.clone()).unwrap_or_else(|| "App".into());
    let main = match &entry {
        Some(entry) => match (&entry.url, &s.ov.ext.web.phase(), s.ov.ext.web.slot()) {
            (Some(_), Phase::Failed(message), _) => {
                col()
                    .w_full()
                    .h_full()
                    .items_center()
                    .justify_center()
                    .gap(10.0)
                    .padding(32.0)
                    .child(icon(&icons::WARNING, 28.0).color(theme::fail()))
                    .child(text(entry.label.clone()).font(k.text(TITLE)).color(theme::ink()))
                    .child(text(message.clone()).font(k.text(BODY)).color(theme::ink2()).wrap().max_w(520.0))
                    .child(Button::new("Reload").variant(ButtonVariant::Neutral).control_size(ControlSize::Small).on_press(|s: &mut App| s.ov.ext.web.reload()).build(&k).key("ext-retry"))
            }
            (Some(url), _, Some(_)) if crate::over::pages_covered(s) || !s.ov.ext.web.shows(url) => el().w_full().h_full(),
            (Some(_), _, Some(slot)) => el().key("ext-page").w_full().h_full().radius(10.0).native_view(slot),
            (Some(_), _, None) => el().w_full().h_full(),
            (None, _, _) => closed(&entry.label, entry.closed_reason(), entry.approval_session.clone(), &k),
        },
        None if s.ov.ext.catalogs.iter().all(|c| c.list.is_none()) => col().w_full().h_full().items_center().justify_center().child(Spinner::new().size(k.text_size(16.0)).build(&k)),
        None => closed("This extension was removed", "It is no longer on any computer this app can reach.".into(), None, &k),
    };
    let host = entry.as_ref().map(|e| format!("on {}", e.host_name)).unwrap_or_default();
    let crumb = row()
        .gap(theme::space::S8)
        .items_center()
        .child(row().on_press(|s: &mut App| crate::over::nav::go(s, agenthail_ui::nav::Route::Apps)).child(ui::crumb(&[("Apps", false)], &k)))
        .child(icon(&icons::CHEVRON_RIGHT, k.text_size(10.0)).color(theme::ink3()))
        .children(entry.as_ref().map(|e| app_icon(entry_icon(e), 18.0, &k)))
        .child(text(label).font(k.text(BODY_STRONG)).color(theme::ink()).truncate().max_w(380.0))
        .child(text(host).font(k.text(META)).color(theme::ink3()));
    let mut trailing = row().gap(theme::space::S8).items_center();
    if entry.as_ref().is_some_and(|e| e.url.is_some()) {
        trailing = trailing.children(phase_note(&s.ov.ext.web, entry.as_ref().map_or("the computer", |e| e.host_name.as_str()), &k)).child(page_tools(s, id, &k));
    }
    let page = Page::new(col().w_full().h_full().padding(6.0).child(main)).title(crate::over::nav::title(s, &k, crumb)).actions(trailing.children(ui::needs_button(s, &k)));
    ui::frame(cx, s, Some(crate::shell::sidebar::sidebar(s, None, None, &k)), page, main_kit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_offered_symbol_name_picks_the_nearest_icon() {
        assert!(std::ptr::eq(offered_icon("server.rack").unwrap(), &icons::SERVER));
        assert!(std::ptr::eq(offered_icon("rectangle.grid.2x2").unwrap(), &icons::DOT_GRID));
        assert!(std::ptr::eq(offered_icon("chart.bar.xaxis").unwrap(), &icons::WINDOW_ANALYTICS));
        assert!(std::ptr::eq(offered_icon("checklist").unwrap(), &icons::CHECKLIST));
        assert!(offered_icon("").is_none());
        assert!(offered_icon("puzzlepiece.extension").is_none());
    }
}
