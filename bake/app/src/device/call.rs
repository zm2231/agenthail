use std::cell::RefCell;
use std::ffi::{CStr, CString, c_char};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use dispatch2::{DispatchQueue, DispatchTime};
use feed::catalog::Client;
use feed::voice::{Call, Effect, Job, Trail, carry};
use feed::wake;

use crate::voice::line::{Device, Line, Said};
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

pub fn open(client: Client, computer: &str, target: &str, name: &str) {
    if read(|line| line.call.active()) == Some(true) {
        return;
    }
    unsafe { agenthail_call_listen(listen) };
    let (said, inbox) = wake::to_thread();
    HEARD.set(Some(said.clone()));
    let line = Line::new(target, name, computer, load_trail(), Handset { client, said });
    RUNNING.set(Some(Running { line, inbox, since: Instant::now(), turn: 0 }));
    turn();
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

pub fn read<R>(look: impl FnOnce(&Line<Handset>) -> R) -> Option<R> {
    RUNNING.with_borrow(|running| running.as_ref().map(|r| look(&r.line)))
}

fn turn() {
    RUNNING.with_borrow_mut(|running| {
        let Some(running) = running else { return };
        let now = running.since.elapsed().as_secs_f64();
        running.inbox.try_iter().for_each(|said| running.line.hear(said, now));
        running.turn += 1;
        let (due, mine) = (running.line.turn(now), running.turn);
        let Some(due) = due else { return };
        let wait = Duration::try_from_secs_f64(due - now).unwrap_or_default().max(SOONEST);
        let _ = DispatchQueue::main().after(DispatchTime::try_from(wait).unwrap_or(DispatchTime::NOW), move || {
            if RUNNING.with_borrow(|r| r.as_ref().is_some_and(|r| r.turn == mine)) {
                turn();
            }
        });
    });
}
