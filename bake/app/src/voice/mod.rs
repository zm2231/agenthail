pub(crate) mod history;
#[cfg(any(test, target_os = "ios"))]
pub(crate) mod line;
#[cfg(target_os = "macos")]
mod peer;
#[cfg(target_os = "ios")]
mod phone;
#[cfg(not(target_os = "ios"))]
mod scenes;
mod touch;
mod view;
#[cfg(not(target_os = "ios"))]
mod window;

#[cfg(target_os = "ios")]
use phone as place;
#[cfg(not(target_os = "ios"))]
use window as place;
pub use place::*;

#[cfg(test)]
#[path = "window_tests.rs"]
mod window_tests;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use feed::catalog::Client;
use feed::derive::World;
use feed::voice::{Activity, Call, Failure, Job, Pick, State, Trail, Transcript};
use rune::{TextEdit, Tx};

thread_local! {
    static ROUTE: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
    static OPENED: RefCell<Option<String>> = const { RefCell::new(None) };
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
    if !place::is_open() {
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
    place::is_open().then(|| SHARED.with_borrow(|s| s.watched.clone())).filter(|id| !id.is_empty())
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

pub struct At {
    pub computer: String,
    pub away: bool,
}

pub struct Win {
    pub call: Call,
    pub at: Option<At>,
    pub routing: bool,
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
    pub desk: place::Desk,
    clock: f64,
    minute: time::OffsetDateTime,
    wake: agenthail_ui::wake::Wake,
}

impl Win {
    fn new(target: &str, name: &str) -> Win {
        let (mut call, desk) = place::new(target);
        for (route, label) in PICKED.with_borrow(Clone::clone) {
            call.name(&route, &label);
        }
        call.name(target, name);
        Win {
            call,
            at: None,
            routing: false,
            desk,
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
            clock: 0.0,
            minute: time::OffsetDateTime::now_utc(),
            wake: agenthail_ui::wake::Wake::default(),
        }
    }

    pub fn away(&self) -> bool {
        self.at.as_ref().is_some_and(|at| at.away)
    }

    fn blank() -> Win {
        Win::new("", "")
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
        self.act(|call| {
            call.name(target, name);
            Vec::new()
        });
        self.route_typed = target.trim().to_string();
        if self.route_edit.text.trim() != self.route_typed {
            self.route_edit = TextEdit::new(self.route_typed.as_str());
        }
        if self.call.active() {
            self.offer = (target.trim() != self.call.target).then(|| (target.trim().to_string(), name.to_string()));
            return;
        }
        self.act(|call| {
            call.target = target.trim().to_string();
            Vec::new()
        });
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

pub fn take_opened_session() -> Option<String> {
    OPENED.with(|o| o.borrow_mut().take())
}

pub fn open_timeline(id: &str) {
    OPENED.with(|o| *o.borrow_mut() = Some(id.to_string()));
    place::leave();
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

fn route_to(target: &str, name: &str) {
    ROUTE.with(|r| *r.borrow_mut() = Some((target.to_string(), name.to_string())));
}

fn keep_names(w: &Win) {
    PICKED.with_borrow_mut(|p| *p = w.call.picked().to_vec());
}

fn routes(w: &mut Win) -> bool {
    let mut changed = false;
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
    changed
}

fn sent(w: &mut Win, sent: &[(String, String)]) -> bool {
    let landed = w.typed_id.as_ref().is_some_and(|id| sent.iter().any(|(s, _)| s == id));
    if landed {
        w.typed = TextEdit::new("");
        w.typed_id = None;
    }
    landed
}

fn minute(w: &mut Win, tx: &mut Tx) -> bool {
    let now = time::OffsetDateTime::now_utc();
    w.wake.until(tx, agenthail_ui::wake::instant(feed::wake::next_minute(now)));
    let turned = now >= feed::wake::next_minute(w.minute);
    if turned {
        w.minute = now;
    }
    turned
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
