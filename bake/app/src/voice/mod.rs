pub(crate) mod history;
#[cfg(any(test, target_os = "ios"))]
#[cfg_attr(not(test), expect(dead_code, reason = "the phone's call screen starts it"))]
pub(crate) mod line;
#[cfg(target_os = "macos")]
mod peer;
mod scenes;
mod view;

#[cfg(test)]
#[path = "window_tests.rs"]
mod window_tests;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;

use feed::catalog::Client;
use feed::host::Endpoint;
#[cfg(target_os = "macos")]
use feed::voice::Peer;
use feed::derive::World;
use feed::voice::{Action, Activity, Call, Effect, Failure, Job, Pick, Req, State, Trail, Transcript};
#[cfg(target_os = "macos")]
use feed::voice::Setup;
use feed::wake::Sender;
use rune::{AppSpec, Chrome, CloseResponse, MicPermission, NativeView, Recorder, TextEdit, Tx, WindowHandle, WindowOptions, WindowSpec};

use agenthail_ui::wake::voice_channel;

thread_local! {
    static WINDOW: RefCell<Option<WindowHandle>> = const { RefCell::new(None) };
    static ROUTE: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
    static OPENED: RefCell<Option<String>> = const { RefCell::new(None) };
    static UNSAVED: RefCell<Option<Trail>> = const { RefCell::new(None) };
    static HIDDEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static ALONE: RefCell<Option<rune::AppHandle<Win>>> = const { RefCell::new(None) };
    static SHARED: RefCell<Shared> = RefCell::new(Shared::default());
}

#[derive(Default)]
struct Shared {
    version: u64,
    built: Option<f64>,
    watched: String,
    shared_for: String,
    picks: Vec<Pick>,
    activity: Option<Activity>,
}

pub fn share(built: f64, world: &World, needs: &[feed::derive::Need]) {
    if WINDOW.with(|w| w.borrow().is_none()) {
        return;
    }
    SHARED.with_borrow_mut(|s| {
        if s.built == Some(built) && s.shared_for == s.watched {
            return;
        }
        s.built = Some(built);
        s.shared_for = s.watched.clone();
        s.picks = world.voice_picks(needs);
        s.activity = world.voice_activity(&s.watched, needs);
        s.version += 1;
    });
    agenthail_ui::wake::VOICE.ring();
}

pub fn watched() -> Option<String> {
    WINDOW.with(|w| w.borrow().is_some()).then(|| SHARED.with_borrow(|s| s.watched.clone())).filter(|id| !id.is_empty())
}

fn reset_shared() {
    SHARED.with_borrow_mut(|s| *s = Shared { version: s.version + 1, ..Shared::default() });
}

#[derive(Clone, PartialEq, Eq)]
pub enum Ask {
    NewConversation,
    StopTarget(feed::voice::Stop),
    Interrupt,
}

pub type Heard = (String, String, String);
type Reply = (Job, Result<State, Failure>);
type Mic = (String, bool);

const SAVE_RETRY_SECS: f64 = 5.0;

pub struct Win {
    pub call: Call,
    pub name: String,
    pub offer: Option<(String, String)>,
    pub typed: TextEdit,
    pub typed_id: Option<String>,
    pub route_edit: TextEdit,
    route_typed: String,
    pub details: bool,
    pub ask: Option<Ask>,
    pub picks: Vec<Pick>,
    pub activity: Option<Activity>,
    pub picking: Option<usize>,
    pub held: Option<(Pick, Option<String>)>,
    shared_seen: u64,
    pub slot: NativeView,
    client: Option<Client>,
    #[cfg(target_os = "macos")]
    peer: Result<Peer, String>,
    #[cfg(target_os = "macos")]
    web: Option<peer::Web>,
    replies: (Sender<Reply>, Receiver<Reply>),
    heard: (Sender<Heard>, Receiver<Heard>),
    mic: (Sender<Mic>, Receiver<Mic>),
    gone: Arc<AtomicBool>,
    clock: f64,
    save_after: f64,
    minute: time::OffsetDateTime,
    wake: agenthail_ui::wake::Wake,
    #[cfg(target_os = "macos")]
    page_spent: bool,
}

impl Win {
    fn new(target: &str, name: &str) -> Win {
        let recording = crate::settings::fixtures();
        let client = if recording { None } else { Endpoint::local().and_then(|e| e.client()).ok() };
        let peer = match &client {
            Some(c) => c.voice_peer(),
            None if recording => Err("Voice needs the Agenthail daemon; this run plays a recording and has no daemon connection.".into()),
            None => Err("Voice needs the Agenthail daemon. Start it, then open this window again.".into()),
        };
        let mut call = Call::new(target);
        for (route, label) in PICKED.with_borrow(Clone::clone) {
            call.name(&route, &label);
        }
        call.name(target, name);
        call.trail = UNSAVED.with(|u| u.borrow_mut().take()).unwrap_or_else(load_trail);
        if let Err(error) = &peer {
            eprintln!("voice: {error}");
            call.error = Some(error.clone());
        }
        Win {
            call,
            name: name.to_string(),
            offer: None,
            typed: TextEdit::new(""),
            typed_id: None,
            route_edit: TextEdit::new(target.trim()),
            route_typed: target.trim().to_string(),
            details: false,
            ask: None,
            picks: Vec::new(),
            activity: None,
            picking: None,
            held: None,
            shared_seen: 0,
            slot: NativeView::new(),
            client,
            #[cfg(target_os = "macos")]
            peer,
            #[cfg(target_os = "macos")]
            web: None,
            replies: voice_channel(),
            heard: voice_channel(),
            mic: voice_channel(),
            gone: Arc::new(AtomicBool::new(false)),
            clock: 0.0,
            save_after: 0.0,
            minute: time::OffsetDateTime::now_utc(),
            wake: agenthail_ui::wake::Wake::default(),
            #[cfg(target_os = "macos")]
            page_spent: false,
        }
    }

    fn blank() -> Win {
        Win::new("", "")
    }

    pub fn run(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::Fetch(job) => self.fetch(job),
                Effect::AskMic(attempt) => ask_mic(self.mic.0.clone(), attempt),
                Effect::PeerStart(attempt) => {
                    let quoted = serde_json::to_string(&attempt).unwrap_or_default();
                    self.eval(&format!("window.agenthailCall = {quoted}; void window.agenthailVoice.start()"));
                }
                Effect::PeerEnd => self.end_page(),
                Effect::PeerAnswer(sdp) => {
                    let quoted = serde_json::to_string(&sdp).unwrap_or_default();
                    self.eval(&format!("void window.agenthailVoice.answer({quoted})"));
                }
                Effect::PeerMute(muted) => self.eval(&format!("window.agenthailVoice && window.agenthailVoice.mute({muted})")),
                Effect::Note(note) => eprintln!("voice: {note}"),
            }
        }
    }

    fn fetch(&self, job: Job) {
        let Some(client) = self.client.clone() else { return };
        let (tx, gone, transcript) = (self.replies.0.clone(), self.gone.clone(), history::shared());
        std::thread::spawn(move || {
            let result = carry(&client, &transcript, &job);
            if let Req::Start(attempt) = &job.req
                && gone.load(Ordering::SeqCst)
            {
                let _ = client.voice(&Action { attempt_id: Some(attempt.clone()), ..Action::new("stop") });
                return;
            }
            let _ = tx.send((job, result));
        });
    }

    #[cfg(target_os = "macos")]
    fn eval(&self, js: &str) {
        if let Some(web) = &self.web {
            web.eval(js);
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn eval(&self, _: &str) {}

    #[cfg(target_os = "macos")]
    fn end_page(&mut self) {
        let Some(web) = &self.web else { return };
        web.eval("window.agenthailCall = \"\"; window.agenthailVoice && window.agenthailVoice.end()");
        self.page_spent = true;
    }

    #[cfg(not(target_os = "macos"))]
    fn end_page(&mut self) {}

    #[cfg(target_os = "macos")]
    fn fresh_page(&mut self) -> bool {
        if !std::mem::take(&mut self.page_spent) {
            return false;
        }
        let (Some(web), Ok(peer)) = (&self.web, &self.peer) else { return false };
        web.reload(peer);
        let mut effects = self.call.peer("loading", "", self.clock);
        effects.extend(self.call.setup(Setup::Page, self.clock));
        self.run(effects);
        true
    }

    #[cfg(not(target_os = "macos"))]
    fn fresh_page(&mut self) -> bool {
        false
    }

    #[cfg(target_os = "macos")]
    fn build_peer(&mut self) -> bool {
        if self.web.is_some() || self.call.closed() {
            return false;
        }
        let Ok(peer) = self.peer.clone() else { return false };
        if !crate::hold::in_window(&self.slot) {
            let effects = self.call.setup(Setup::Window, self.clock);
            let said = !effects.is_empty();
            self.run(effects);
            return said;
        }
        let effects = self.call.peer("loading", "", self.clock);
        self.run(effects);
        let effects = self.call.setup(Setup::Page, self.clock);
        self.run(effects);
        match peer::Web::build(&self.slot, &peer, self.heard.0.clone()) {
            Ok(web) => self.web = Some(web),
            Err(error) => {
                let error = format!("The audio page couldn't open: {error}");
                self.peer = Err(error.clone());
                let effects = self.call.peer("unavailable", &error, self.clock);
                self.run(effects);
            }
        }
        true
    }

    #[cfg(not(target_os = "macos"))]
    fn build_peer(&mut self) -> bool {
        false
    }

    fn take_shared(&mut self) -> bool {
        let watched = self.call.state.as_ref().and_then(|s| s.current().map(|t| t.id).or_else(|| s.session.as_ref().map(|p| p.id.clone()))).unwrap_or_default();
        SHARED.with_borrow_mut(|s| {
            let moved = s.watched != watched;
            s.watched = watched;
            if moved {
                agenthail_ui::wake::poke();
                if matches!(self.ask, Some(Ask::StopTarget(..) | Ask::Interrupt)) {
                    self.ask = None;
                }
            }
            let cleared = moved && self.activity.take().is_some();
            if s.version == self.shared_seen {
                return cleared;
            }
            self.shared_seen = s.version;
            self.picks = s.picks.clone();
            if self.held.as_ref().is_some_and(|(held, _)| !self.picks.iter().any(|p| same_pick(p, held))) {
                self.held = None;
            }
            self.activity = s.activity.clone().filter(|_| s.shared_for == s.watched);
            true
        })
    }

    pub fn pick(&mut self, pick: &Pick) {
        self.picking = None;
        self.route(&pick.id, &pick.label());
    }

    pub fn sync_route(&mut self) -> bool {
        let typed = self.route_edit.text.trim().to_string();
        if typed == self.route_typed {
            return false;
        }
        self.set_route(&typed, "");
        true
    }

    pub fn route(&mut self, target: &str, name: &str) {
        self.held = None;
        self.set_route(target, name);
    }

    fn set_route(&mut self, target: &str, name: &str) {
        self.call.name(target, name);
        self.route_typed = target.trim().to_string();
        if self.route_edit.text.trim() != self.route_typed {
            self.route_edit = TextEdit::new(self.route_typed.as_str());
        }
        if self.call.active() {
            self.offer = (target.trim() != self.call.target).then(|| (target.trim().to_string(), name.to_string()));
            return;
        }
        self.call.target = target.trim().to_string();
        self.name = name.to_string();
        self.offer = None;
    }
}

pub(super) fn same_pick(a: &Pick, b: &Pick) -> bool {
    a.id == b.id && a.group == b.group && a.label() == b.label()
}

pub(crate) fn carry(client: &Client, transcript: &Mutex<Transcript>, job: &Job) -> Result<State, Failure> {
    let mut result = match &job.action {
        Some(action) => client.voice(action),
        None => client.voice_state().map_err(Failure::from),
    };
    if let Some(state) = match &mut result {
        Ok(state) => Some(state),
        Err(failure) => failure.host.as_mut(),
    } {
        Transcript::read(transcript, client, state);
    }
    result
}

fn ask_mic(tx: Sender<Mic>, attempt: String) {
    match Recorder::permission() {
        MicPermission::Granted => {
            let _ = tx.send((attempt, true));
        }
        MicPermission::Undetermined => Recorder::request_permission(move |answer| {
            let _ = tx.send((attempt, answer == MicPermission::Granted));
        }),
        _ => {
            let _ = tx.send((attempt, false));
        }
    }
}

pub fn open(target: &str, name: &str) {
    let open = WINDOW.with(|w| w.borrow().clone());
    if let Some(handle) = open {
        ROUTE.with(|r| *r.borrow_mut() = Some((target.to_string(), name.to_string())));
        agenthail_ui::wake::VOICE.ring();
        if HIDDEN.replace(false) {
            handle.show();
        }
        handle.focus();
        return;
    }
    let window = WindowSpec::new("voice", spec())
        .state(Win::new(target, name))
        .chrome(CHROME)
        .options(WindowOptions::default().transparent(true).resizable(true).visible(true))
        .srgb_blend(true)
        .map_app(|app| app.on_close_request(close_request).on_close(closed).on_visibility(seen).on_focus(focused).ambient_fps(crate::AMBIENT_FPS));
    reset_shared();
    agenthail_ui::wake::connect(&agenthail_ui::wake::VOICE, window.app.handle());
    let handle = rune::open_window(window);
    WINDOW.with(|w| *w.borrow_mut() = Some(handle));
}

pub(crate) fn spec() -> AppSpec<Win> {
    AppSpec::<Win> {
        poll: Some(poll),
        fonts: rune_theme_opencode::FONTS,
        families: rune_theme_opencode::FAMILIES,
        min_size: Some((420.0, 480.0)),
        scenes: scenes::SCENES,
        ..AppSpec::new("Talk to orchestrator", (460.0, 620.0), Win::blank, view::view)
    }
}

pub fn run_alone(quiet: bool) {
    let mut app = rune::App::new(spec()).ambient_fps(crate::AMBIENT_FPS);
    if quiet {
        app = app.open_inactive();
    }
    agenthail_ui::wake::connect(&agenthail_ui::wake::VOICE, app.handle());
    ALONE.with(|slot| *slot.borrow_mut() = Some(app.handle()));
    app.chrome(CHROME)
        .window_options(WindowOptions::default().transparent(true).resizable(true).visible(true))
        .srgb_blend(true)
        .on_close_request(close_request)
        .on_close(closed)
        .on_visibility(seen)
        .on_focus(focused)
        .run();
}

pub(crate) const CHROME: Chrome = Chrome { full_size_content: true, traffic_lights: Some((16.0, 18.0)), drag_regions: true };

fn shown(visible: bool) -> bool {
    if let Some(handle) = WINDOW.with(|slot| slot.borrow().clone()) {
        if visible {
            handle.show();
            handle.focus();
        } else {
            handle.hide();
        }
        return true;
    }
    ALONE.with(|slot| {
        let Some(handle) = slot.borrow().clone() else { return false };
        if visible {
            handle.show();
            handle.focus();
        } else {
            handle.hide();
        }
        true
    })
}

fn can_hide() -> bool {
    WINDOW.with(|slot| slot.borrow().is_some()) || ALONE.with(|slot| slot.borrow().is_some())
}

fn close_request(w: &mut Win, _: &mut Tx) -> CloseResponse {
    answer_close(w, can_hide().then_some(|| {
        shown(false);
    }))
}

pub(super) fn answer_close(w: &Win, hide: Option<impl FnOnce()>) -> CloseResponse {
    match hide {
        Some(hide) if holds(w) => {
            HIDDEN.set(true);
            hide();
            CloseResponse::Defer
        }
        _ => CloseResponse::Close,
    }
}

fn holds(w: &Win) -> bool {
    w.call.keeps_on_close() || w.call.hangup_pending || w.call.working()
}

#[derive(Debug, PartialEq)]
pub(super) enum Hidden {
    Keep,
    Reveal,
    Close,
}

pub(super) fn while_hidden(w: &Win) -> Option<Hidden> {
    if !HIDDEN.get() {
        return None;
    }
    Some(if holds(w) {
        Hidden::Keep
    } else if w.call.hangup_unconfirmed {
        Hidden::Reveal
    } else {
        Hidden::Close
    })
}

pub(super) fn seen(_: &mut Win, visible: bool, _: &mut Tx) {
    if visible {
        HIDDEN.set(false);
    }
}

fn focused(_: &mut Win, focused: bool, _: &mut Tx) {
    crate::hotkey::focus(feed::hotkey::Window::Voice, focused);
}

fn closed(w: &mut Win, _: &mut Tx) {
    crate::hotkey::closed(feed::hotkey::Window::Voice);
    HIDDEN.set(false);
    PICKED.with_borrow_mut(|p| *p = w.call.picked().to_vec());
    w.gone.store(true, Ordering::SeqCst);
    let effects = w.call.close();
    w.run(effects);
    if w.call.trail.changed && !save_trail(&mut w.call.trail) {
        let trail = std::mem::take(&mut w.call.trail);
        UNSAVED.with(|u| *u.borrow_mut() = Some(trail));
    }
    #[cfg(target_os = "macos")]
    {
        w.web = None;
    }
    WINDOW.with(|slot| *slot.borrow_mut() = None);
    agenthail_ui::wake::VOICE.uninstall();
    reset_shared();
}

pub fn take_opened_session() -> Option<String> {
    OPENED.with(|o| o.borrow_mut().take())
}

pub fn open_timeline(id: &str) {
    OPENED.with(|o| *o.borrow_mut() = Some(id.to_string()));
    agenthail_ui::wake::poke();
}

thread_local! {
    static PICKED: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
    static TRACED: RefCell<Vec<(&'static str, String)>> = const { RefCell::new(Vec::new()) };
}

pub fn trace(from: &'static str, w: &Win) {
    let words = match &w.activity {
        Some(a) if a.latest.is_some() => "operator words shown",
        Some(_) => "operator without words",
        None => "no operator activity",
    };
    let seen = format!("state {:p}: {} / {} / {words}", w, w.call.title(), w.call.unavailable().unwrap_or_else(|| "can call".into()));
    let fresh = TRACED.with_borrow_mut(|t| match t.iter_mut().find(|(f, _)| *f == from) {
        Some((_, last)) if *last == seen => false,
        Some((_, last)) => {
            *last = seen.clone();
            true
        }
        None => {
            t.push((from, seen.clone()));
            true
        }
    });
    if fresh {
        eprintln!("voice: {from} sees {seen}");
    }
}

fn poll(w: &mut Win, t: f64, tx: &mut Tx) -> bool {
    agenthail_ui::wake::VOICE.rearm();
    w.clock = t;
    let mut changed = w.fresh_page();
    changed |= w.build_peer();
    if let Some((target, name)) = ROUTE.with(|r| r.borrow_mut().take()) {
        w.route(&target, &name);
        changed = true;
    }
    changed |= w.sync_route();
    if !w.call.active()
        && let Some((target, name)) = w.offer.take()
    {
        w.route(&target, &name);
        changed = true;
    }
    if !w.call.working() && w.offer.as_ref().is_some_and(|(target, _)| *target == w.call.target) {
        if let Some((_, name)) = w.offer.take() {
            w.name = name;
        }
        changed = true;
    }
    while let Ok((job, result)) = w.replies.1.try_recv() {
        let effects = w.call.reply(job, result, t);
        w.run(effects);
        changed = true;
    }
    while let Ok((call, kind, value)) = w.heard.1.try_recv() {
        match kind.as_str() {
            "loaded" => {}
            "offer" => eprintln!("voice: the audio page made its offer"),
            _ if value.is_empty() => eprintln!("voice: the audio page said {kind}"),
            _ => eprintln!("voice: the audio page said {kind}: {value}"),
        }
        #[cfg(target_os = "macos")]
        if [peer::LOADED, peer::MISLOADED, peer::CHECKED].contains(&kind.as_str()) {
            let Some(navigation) = w.web.as_ref().map(peer::Web::navigation) else { continue };
            if call != navigation {
                continue;
            }
            let effects = match kind.as_str() {
                peer::LOADED => {
                    if let Some(web) = &w.web {
                        web.check(w.heard.0.clone(), navigation);
                    }
                    w.call.setup(Setup::Check, t)
                }
                peer::MISLOADED => w.call.peer("unavailable", &value, t),
                _ => w.call.checked(value == "true", t),
            };
            w.run(effects);
            changed = true;
            continue;
        }
        let effects = w.call.heard(&call, &kind, &value, t);
        w.run(effects);
        changed = true;
    }
    while let Ok((attempt, granted)) = w.mic.1.try_recv() {
        let effects = w.call.mic(&attempt, granted);
        w.run(effects);
        changed = true;
    }
    changed |= w.take_shared();
    let sent = w.call.take_sent();
    if w.typed_id.as_ref().is_some_and(|id| sent.iter().any(|(s, _)| s == id)) {
        w.typed = TextEdit::new("");
        w.typed_id = None;
        changed = true;
    }
    let effects = w.call.tick(t);
    changed |= !effects.is_empty();
    w.run(effects);
    if w.call.trail.changed && t >= w.save_after {
        if save_trail(&mut w.call.trail) {
            w.call.trail.changed = false;
        } else {
            w.save_after = t + SAVE_RETRY_SECS;
        }
    }
    let now = time::OffsetDateTime::now_utc();
    if now >= feed::wake::next_minute(w.minute) {
        w.minute = now;
        changed = true;
    }
    let save = w.call.trail.changed.then_some(w.save_after);
    let due = [w.call.next_due(), save].into_iter().flatten().min_by(f64::total_cmp);
    if let Some(at) = due {
        w.wake.at(tx, at.max(t));
    }
    w.wake.until(tx, agenthail_ui::wake::instant(feed::wake::next_minute(now)));
    match while_hidden(w) {
        Some(Hidden::Close) => tx.close_window(),
        Some(Hidden::Reveal) => {
            HIDDEN.set(false);
            shown(true);
        }
        _ => {}
    }
    trace("poll", w);
    changed
}


fn trail_file() -> Option<PathBuf> {
    if rune::is_headless() || cfg!(test) {
        return None;
    }
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Application Support/Agenthail/voice-calls.json"))
}

pub(crate) fn load_trail() -> Trail {
    let pid = std::process::id();
    let saved = trail_file().map(std::fs::read_to_string);
    match saved {
        Some(Ok(saved)) => Trail::load(&saved, pid, running).unwrap_or_else(|_| Trail::owned_by(pid)),
        Some(Err(error)) if error.kind() != std::io::ErrorKind::NotFound => {
            eprintln!("voice: the call log couldn't be read: {error}");
            Trail::owned_by(pid)
        }
        _ => Trail::owned_by(pid),
    }
}

#[cfg(target_os = "ios")]
fn running(pid: u32) -> bool {
    pid == std::process::id()
}

#[cfg(all(unix, not(target_os = "ios")))]
fn running(pid: u32) -> bool {
    let Ok(pid) = i32::try_from(pid) else { return false };
    let answered = unsafe { libc::kill(pid, 0) };
    answered == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(not(unix))]
fn running(_: u32) -> bool {
    true
}

fn unused_aside(path: &Path) -> PathBuf {
    let stamp = time::OffsetDateTime::now_utc().unix_timestamp();
    (0..)
        .map(|n| path.with_extension(if n == 0 { format!("unreadable-{stamp}.json") } else { format!("unreadable-{stamp}-{n}.json") }))
        .find(|aside| !aside.exists())
        .unwrap_or_else(|| path.with_extension("unreadable.json"))
}

fn saved_trail(path: &Path) -> Result<Trail, String> {
    match std::fs::read_to_string(path) {
        Ok(saved) => Trail::parse(&saved).or_else(|error| {
            let aside = unused_aside(path);
            std::fs::rename(path, &aside).map_err(|moved| format!("it couldn't be read ({error}) or moved aside ({moved})"))?;
            eprintln!("voice: the call log couldn't be read ({error}); it was moved to {}", aside.display());
            Ok(Trail::default())
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Trail::default()),
        Err(error) => Err(format!("it couldn't be read: {error}")),
    }
}

pub(crate) fn save_trail(trail: &mut Trail) -> bool {
    let Some(path) = trail_file() else { return true };
    let written = (|| -> Result<(), String> {
        let dir = path.parent().ok_or("it has no folder")?;
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let lock = std::fs::File::options().create(true).truncate(false).write(true).open(dir.join("voice-calls.lock")).map_err(|e| e.to_string())?;
        lock.lock().map_err(|e| e.to_string())?;
        trail.combine(saved_trail(&path)?, running);
        let part = path.with_extension(format!("{}.part", std::process::id()));
        std::fs::write(&part, trail.save()).and_then(|()| std::fs::rename(&part, &path)).map_err(|e| e.to_string())
    })();
    if let Err(error) = &written {
        eprintln!("voice: the call log couldn't be saved: {error}");
    }
    written.is_ok()
}
