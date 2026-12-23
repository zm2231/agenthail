use std::cell::{Cell, RefCell};

use feed::host::Endpoint;
use feed::voice::{Call, Effect};
use rune::{AppHandle, AppSpec, El, Tx};

use agenthail_ui::wake::{self, VOICE};

use super::line::Strip;
use super::{At, Win, reset_shared, view};
use crate::device::{self, call};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Open {
    Closed,
    Here,
    Away,
}

thread_local! {
    static OPEN: Cell<Open> = const { Cell::new(Open::Closed) };
    static HANDLE: RefCell<Option<AppHandle<Win>>> = const { RefCell::new(None) };
}

#[derive(Default)]
pub struct Desk {
    turn: Option<u64>,
}

pub(super) fn new(target: &str) -> (Call, Desk) {
    (Call::new(target), Desk::default())
}

pub(super) fn is_open() -> bool {
    OPEN.get() == Open::Here
}

impl Win {
    pub fn act(&mut self, action: impl FnOnce(&mut Call) -> Vec<Effect>) {
        call::act(action);
        self.look();
    }

    pub(super) fn audio_page(&self) -> Option<El> {
        None
    }

    fn look(&mut self) -> bool {
        let Some(seen) = call::look(self.desk.turn) else { return false };
        self.desk.turn = Some(seen.turn);
        self.call = seen.call;
        self.at = Some(At { computer: seen.computer, away: OPEN.get() == Open::Away });
        true
    }
}

pub fn spec() -> AppSpec<Win> {
    AppSpec::<Win> {
        poll: Some(poll),
        fonts: rune_theme_opencode::FONTS,
        families: rune_theme_opencode::FAMILIES,
        ..AppSpec::new("Talk to orchestrator", (390.0, 844.0), Win::blank, view::view)
    }
}

pub fn keep(handle: AppHandle<Win>) {
    wake::connect(&VOICE, handle.clone());
    HANDLE.set(Some(handle));
}

pub fn open(target: &str, name: &str) {
    let to = (target.to_string(), name.to_string());
    device::with_call(move || show(Some(to)));
}

pub fn open_running() {
    device::with_call(|| show(None));
}

pub fn leave() {
    if OPEN.replace(Open::Closed) == Open::Closed {
        return;
    }
    call::act(|call| {
        if !call.active() {
            call.dismiss();
        }
        Vec::new()
    });
    call::show(false);
    reset_shared();
    device::hide_call();
}

pub fn in_front(app: bool) {
    call::show(app && OPEN.get() != Open::Closed);
}

fn show(to: Option<(String, String)>) {
    let (id, computer) = crate::pairing::shown();
    let opened = match to {
        None => call::Opened::Elsewhere,
        Some((target, name)) => {
            let Ok(client) = Endpoint::local().and_then(|e| e.client()) else { return };
            let opened = call::open(client, &id, &computer, &target, &name);
            update(move |w| match opened {
                call::Opened::New => *w = Win::new(&target, &name),
                call::Opened::Again => super::route_to(&target, &name),
                call::Opened::Elsewhere => {}
            });
            opened
        }
    };
    let Some(on) = call::computer() else { return };
    debug_assert!(opened == call::Opened::Elsewhere || on == id);
    reset_shared();
    OPEN.set(if on == id { Open::Here } else { Open::Away });
    update(|w| w.desk.turn = None);
    call::show(true);
    device::show_call();
}

fn update(then: impl FnOnce(&mut Win) + Send + 'static) {
    HANDLE.with_borrow(|h| {
        if let Some(handle) = h {
            handle.update(move |w, _| then(w));
        }
    });
}

pub fn poll(w: &mut Win, _: f64, tx: &mut Tx) -> bool {
    VOICE.rearm();
    if OPEN.get() == Open::Closed {
        return false;
    }
    let mut changed = w.look();
    changed |= super::routes(w);
    changed |= w.take_shared();
    changed |= super::sent(w, &call::take_sent());
    changed | super::minute(w, tx)
}

pub fn strip() -> Option<super::touch::Running> {
    let (strip, computer) = call::strip()?;
    Some(match strip {
        Strip::Call(title) => super::touch::Running { title, computer, failed: false },
        Strip::Failed => super::touch::Running { title: "The call ended".into(), computer, failed: true },
    })
}
