use std::cell::RefCell;
use std::ffi::{CStr, CString, c_char};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use dispatch2::{DispatchQueue, DispatchTime};
use feed::catalog::Client;
use feed::voice::{Call, Effect, Job, Trail, carry};
use feed::wake;

use crate::voice::line::{Device, Line, Said, Strip, see_off};
use crate::voice::{history, load_trail, save_trail};

const SOONEST: Duration = Duration::from_millis(20);

type Listener = extern "C" fn(*const c_char, *const c_char, *const c_char);

unsafe extern "C" {
    fn agenthail_call_listen(listener: Listener);
    fn agenthail_call_ask(attempt: *const c_char);
    fn agenthail_call_start(attempt: *const c_char, name: *const c_char);
    fn agenthail_call_answer(attempt: *const c_char, sdp: *const c_char);
    fn agenthail_call_mute(attempt: *const c_char, muted: bool);
    fn agenthail_call_end();
    fn agenthail_call_finishing(finishing: bool);
}

struct Running {
    id: String,
    strip: Option<Strip>,
    line: Line<Handset>,
    inbox: Receiver<Said>,
    since: Instant,
    turn: u64,
}

thread_local! {
    static RUNNING: RefCell<Option<Running>> = const { RefCell::new(None) };
    static HEARD: RefCell<Option<Sender<Said>>> = const { RefCell::new(None) };
}

pub struct Handset {
    client: Client,
    said: Sender<Said>,
}

impl Device for Handset {
    fn send(&mut self, job: Job, within: Option<f64>) {
        let end = within.and_then(|secs| Instant::now().checked_add(Duration::try_from_secs_f64(secs).ok()?));
        let client = end.map_or_else(|| self.client.clone(), |end| self.client.until(end));
        let (said, transcript) = (self.said.clone(), history::shared());
        std::thread::spawn(move || {
            let result = carry(&client, &transcript, &job);
            if said.send(Said::Replied(job, result)).is_ok() {
                DispatchQueue::main().exec_async(turn);
            }
        });
    }

    fn ask(&mut self, attempt: &str) {
        unsafe { agenthail_call_ask(text(attempt).as_ptr()) };
    }

    fn start(&mut self, attempt: &str, name: &str) {
        unsafe { agenthail_call_start(text(attempt).as_ptr(), text(name).as_ptr()) };
    }

    fn answer(&mut self, attempt: &str, sdp: &str) {
        unsafe { agenthail_call_answer(text(attempt).as_ptr(), text(sdp).as_ptr()) };
    }

    fn mute(&mut self, attempt: &str, muted: bool) {
        unsafe { agenthail_call_mute(text(attempt).as_ptr(), muted) };
    }

    fn end(&mut self) {
        unsafe { agenthail_call_end() };
    }

    fn finishing(&mut self, finishing: bool) {
        unsafe { agenthail_call_finishing(finishing) };
    }

    fn save(&mut self, trail: &mut Trail) -> bool {
        save_trail(trail)
    }
}

fn text(value: &str) -> CString {
    CString::new(value.replace('\0', "")).unwrap_or_default()
}

extern "C" fn listen(attempt: *const c_char, kind: *const c_char, value: *const c_char) {
    let [attempt, kind, value] = [attempt, kind, value].map(|part| unsafe { CStr::from_ptr(part) }.to_string_lossy().into_owned());
    HEARD.with_borrow(|heard| heard.as_ref().map(|said| said.send(Said::Heard { attempt, kind, value })));
    DispatchQueue::main().exec_async(turn);
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Opened {
    New,
    Again,
    Elsewhere,
}

pub fn open(client: Client, id: &str, computer: &str, target: &str, name: &str) -> Opened {
    let held = RUNNING.with_borrow_mut(|running| {
        let running = running.as_mut()?;
        let talking = running.line.talking(running.since.elapsed().as_secs_f64());
        if running.id != id {
            return talking.then_some(Opened::Elsewhere);
        }
        running.line.device().client = client.clone();
        if !running.line.call.active() {
            running.line.name = name.into();
        }
        Some(Opened::Again)
    });
    if let Some(held) = held {
        return held;
    }
    unsafe { agenthail_call_listen(listen) };
    let trail = RUNNING.take().map_or_else(load_trail, replace);
    history::reset();
    let (said, inbox) = wake::to_thread();
    HEARD.set(Some(said.clone()));
    let line = Line::new(target, name, computer, trail, Handset { client, said });
    RUNNING.set(Some(Running { id: id.into(), strip: None, line, inbox, since: Instant::now(), turn: 0 }));
    turn();
    Opened::New
}

fn replace(mut before: Running) -> Trail {
    let (client, transcript, inbox) = (before.line.device().client.clone(), history::shared(), before.inbox);
    std::thread::spawn(move || {
        see_off(inbox, |job| {
            let _ = carry(&client, &transcript, job);
        });
    });
    before.line.put_down()
}

pub struct Seen {
    pub turn: u64,
    pub computer: String,
    pub call: Call,
}

pub fn look(since: Option<u64>) -> Option<Seen> {
    RUNNING.with_borrow(|running| {
        let r = running.as_ref().filter(|r| Some(r.turn) != since)?;
        Some(Seen { turn: r.turn, computer: r.line.computer.clone(), call: r.line.call.clone() })
    })
}

pub fn computer() -> Option<String> {
    RUNNING.with_borrow(|running| running.as_ref().map(|r| r.id.clone()))
}

pub fn strip() -> Option<(Strip, String)> {
    RUNNING.with_borrow(|running| running.as_ref().and_then(|r| Some((r.strip.clone()?, r.line.computer.clone()))))
}

pub fn take_sent() -> Vec<(String, String)> {
    RUNNING.with_borrow_mut(|running| running.as_mut().map(|r| r.line.call.take_sent()).unwrap_or_default())
}

pub fn act(action: impl FnOnce(&mut Call) -> Vec<Effect>) {
    RUNNING.with_borrow_mut(|running| {
        if let Some(running) = running {
            running.line.act(action, running.since.elapsed().as_secs_f64());
        }
    });
    turn();
}

pub fn show(shown: bool) {
    RUNNING.with_borrow_mut(|running| running.iter_mut().for_each(|running| running.line.show(shown)));
    turn();
}

fn turn() {
    RUNNING.with_borrow_mut(|running| {
        let Some(running) = running else { return };
        let now = running.since.elapsed().as_secs_f64();
        running.inbox.try_iter().for_each(|said| running.line.hear(said, now));
        running.turn += 1;
        let (due, mine) = (running.line.turn(now), running.turn);
        if running.line.call.visible {
            agenthail_ui::wake::VOICE.ring();
        }
        let strip = running.line.strip();
        if running.strip != strip {
            running.strip = strip;
            agenthail_ui::wake::poke();
            agenthail_ui::wake::SETTINGS.ring();
        }
        let Some(due) = due else { return };
        let wait = Duration::try_from_secs_f64(due - now).unwrap_or_default().max(SOONEST);
        let _ = DispatchQueue::main().after(DispatchTime::try_from(wait).unwrap_or(DispatchTime::NOW), move || {
            if RUNNING.with_borrow(|r| r.as_ref().is_some_and(|r| r.turn == mine)) {
                turn();
            }
        });
    });
}
