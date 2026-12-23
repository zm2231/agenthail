use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;

use feed::catalog::Client;
use feed::host::Endpoint;
#[cfg(target_os = "macos")]
use feed::voice::Peer;
#[cfg(target_os = "macos")]
use feed::voice::Setup;
use feed::voice::{Action, Call, Effect, Failure, Job, Req, State, Trail, carry};
use feed::wake::Sender;
use rune::{AppSpec, Chrome, CloseResponse, El, MicPermission, NativeView, Recorder, Tx, WindowHandle, WindowOptions, WindowSpec, el};

use agenthail_ui::wake::voice_channel;

use super::{Win, history, load_trail, reset_shared, save_trail, scenes, trace, view};

pub type Heard = (String, String, String);
type Reply = (Job, Result<State, Failure>);
type Mic = (String, bool);

const SAVE_RETRY_SECS: f64 = 5.0;

thread_local! {
    static WINDOW: RefCell<Option<WindowHandle>> = const { RefCell::new(None) };
    static UNSAVED: RefCell<Option<Trail>> = const { RefCell::new(None) };
    pub(super) static HIDDEN: Cell<bool> = const { Cell::new(false) };
    static ALONE: RefCell<Option<rune::AppHandle<Win>>> = const { RefCell::new(None) };
}

pub struct Desk {
    pub slot: NativeView,
    pub(super) client: Option<Client>,
    #[cfg(target_os = "macos")]
    peer: Result<Peer, String>,
    #[cfg(target_os = "macos")]
    web: Option<super::peer::Web>,
    replies: (Sender<Reply>, Receiver<Reply>),
    heard: (Sender<Heard>, Receiver<Heard>),
    mic: (Sender<Mic>, Receiver<Mic>),
    gone: Arc<AtomicBool>,
    save_after: f64,
    #[cfg(target_os = "macos")]
    page_spent: bool,
}

pub(super) fn new(target: &str) -> (Call, Desk) {
    let recording = crate::settings::fixtures();
    let client = if recording { None } else { Endpoint::local().and_then(|e| e.client()).ok() };
    let peer = match &client {
        Some(c) => c.voice_peer(),
        None if recording => Err("Voice needs the Agenthail daemon; this run plays a recording and has no daemon connection.".into()),
        None => Err("Voice needs the Agenthail daemon. Start it, then open this window again.".into()),
    };
    let mut call = Call::new(target);
    call.trail = UNSAVED.with(|u| u.borrow_mut().take()).unwrap_or_else(load_trail);
    if let Err(error) = &peer {
        eprintln!("voice: {error}");
        call.error = Some(error.clone());
    }
    let desk = Desk {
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
        save_after: 0.0,
        #[cfg(target_os = "macos")]
        page_spent: false,
    };
    (call, desk)
}

pub(crate) fn leave() {}

#[cfg(test)]
pub(crate) mod pretend {
    use std::cell::{Cell, RefCell};

    thread_local! {
        pub static STRIP: RefCell<Option<crate::voice::touch::Running>> = const { RefCell::new(None) };
        pub static RETURNED: Cell<usize> = const { Cell::new(0) };
    }
}

pub(crate) fn strip() -> Option<super::touch::Running> {
    #[cfg(test)]
    return pretend::STRIP.with_borrow(Clone::clone);
    #[cfg(not(test))]
    None
}

pub(crate) fn open_running() {
    #[cfg(test)]
    pretend::RETURNED.set(pretend::RETURNED.get() + 1);
}

pub(super) fn is_open() -> bool {
    WINDOW.with(|w| w.borrow().is_some())
}

impl Win {
    pub fn act(&mut self, action: impl FnOnce(&mut Call) -> Vec<Effect>) {
        let effects = action(&mut self.call);
        self.run(effects);
    }

    pub fn run(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::Fetch(job) => self.fetch(job),
                Effect::AskMic(attempt) => ask_mic(self.desk.mic.0.clone(), attempt),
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

    pub(super) fn audio_page(&self) -> Option<El> {
        Some(el().key("voice-peer").absolute(0.0, 0.0).size(1.0, 1.0).opacity(0.01).focusable(false).native_view(&self.desk.slot))
    }

    fn fetch(&self, job: Job) {
        let Some(client) = self.desk.client.clone() else { return };
        let (tx, gone, transcript) = (self.desk.replies.0.clone(), self.desk.gone.clone(), history::shared());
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
        if let Some(web) = &self.desk.web {
            web.eval(js);
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn eval(&self, _: &str) {}

    #[cfg(target_os = "macos")]
    fn end_page(&mut self) {
        let Some(web) = &self.desk.web else { return };
        web.eval("window.agenthailCall = \"\"; window.agenthailVoice && window.agenthailVoice.end()");
        self.desk.page_spent = true;
    }

    #[cfg(not(target_os = "macos"))]
    fn end_page(&mut self) {}

    #[cfg(target_os = "macos")]
    fn fresh_page(&mut self) -> bool {
        if !std::mem::take(&mut self.desk.page_spent) {
            return false;
        }
        let (Some(web), Ok(peer)) = (&self.desk.web, &self.desk.peer) else { return false };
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
        if self.desk.web.is_some() || self.call.closed() {
            return false;
        }
        let Ok(peer) = self.desk.peer.clone() else { return false };
        if !crate::hold::in_window(&self.desk.slot) {
            let effects = self.call.setup(Setup::Window, self.clock);
            let said = !effects.is_empty();
            self.run(effects);
            return said;
        }
        let effects = self.call.peer("loading", "", self.clock);
        self.run(effects);
        let effects = self.call.setup(Setup::Page, self.clock);
        self.run(effects);
        match super::peer::Web::build(&self.desk.slot, &peer, self.desk.heard.0.clone()) {
            Ok(web) => self.desk.web = Some(web),
            Err(error) => {
                let error = format!("The audio page couldn't open: {error}");
                self.desk.peer = Err(error.clone());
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
        super::route_to(target, name);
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
    super::keep_names(w);
    w.desk.gone.store(true, Ordering::SeqCst);
    let effects = w.call.close();
    w.run(effects);
    if w.call.trail.changed && !save_trail(&mut w.call.trail) {
        let trail = std::mem::take(&mut w.call.trail);
        UNSAVED.with(|u| *u.borrow_mut() = Some(trail));
    }
    #[cfg(target_os = "macos")]
    {
        w.desk.web = None;
    }
    WINDOW.with(|slot| *slot.borrow_mut() = None);
    agenthail_ui::wake::VOICE.uninstall();
    reset_shared();
}

fn poll(w: &mut Win, t: f64, tx: &mut Tx) -> bool {
    agenthail_ui::wake::VOICE.rearm();
    w.clock = t;
    let mut changed = w.fresh_page();
    changed |= w.build_peer();
    changed |= super::routes(w);
    while let Ok((job, result)) = w.desk.replies.1.try_recv() {
        let effects = w.call.reply(job, result, t);
        w.run(effects);
        changed = true;
    }
    while let Ok((call, kind, value)) = w.desk.heard.1.try_recv() {
        match kind.as_str() {
            "loaded" => {}
            "offer" => eprintln!("voice: the audio page made its offer"),
            _ if value.is_empty() => eprintln!("voice: the audio page said {kind}"),
            _ => eprintln!("voice: the audio page said {kind}: {value}"),
        }
        #[cfg(target_os = "macos")]
        if [super::peer::LOADED, super::peer::MISLOADED, super::peer::CHECKED].contains(&kind.as_str()) {
            let Some(navigation) = w.desk.web.as_ref().map(super::peer::Web::navigation) else { continue };
            if call != navigation {
                continue;
            }
            let effects = match kind.as_str() {
                super::peer::LOADED => {
                    if let Some(web) = &w.desk.web {
                        web.check(w.desk.heard.0.clone(), navigation);
                    }
                    w.call.setup(Setup::Check, t)
                }
                super::peer::MISLOADED => w.call.peer("unavailable", &value, t),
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
    while let Ok((attempt, granted)) = w.desk.mic.1.try_recv() {
        let effects = w.call.mic(&attempt, granted);
        w.run(effects);
        changed = true;
    }
    changed |= w.take_shared();
    let sent = w.call.take_sent();
    changed |= super::sent(w, &sent);
    let effects = w.call.tick(t);
    changed |= !effects.is_empty();
    w.run(effects);
    if w.call.trail.changed && t >= w.desk.save_after {
        if save_trail(&mut w.call.trail) {
            w.call.trail.changed = false;
        } else {
            w.desk.save_after = t + SAVE_RETRY_SECS;
        }
    }
    changed |= super::minute(w, tx);
    let save = w.call.trail.changed.then_some(w.desk.save_after);
    let due = [w.call.next_due(), save].into_iter().flatten().min_by(f64::total_cmp);
    if let Some(at) = due {
        w.wake.at(tx, at.max(t));
    }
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
