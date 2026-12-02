use std::cell::RefCell;
use std::sync::{Arc, Mutex};

use feed::voice::{Said, State, Transcript};

thread_local! {
    static TRANSCRIPT: RefCell<Arc<Mutex<Transcript>>> = RefCell::default();
}

pub fn shared() -> Arc<Mutex<Transcript>> {
    TRANSCRIPT.with_borrow(Arc::clone)
}

fn with<R>(f: impl FnOnce(&mut Transcript) -> R) -> R {
    let shared = shared();
    let mut t = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    f(&mut t)
}

pub fn calls(state: Option<&State>) -> Vec<Said> {
    with(|t| t.calls(state))
}

pub fn end_call(state: Option<&State>) {
    if let Some(state) = state {
        with(|t| t.end_call(state));
    }
}

pub fn reset() {
    TRANSCRIPT.with_borrow_mut(|t| *t = Arc::default());
}
