use std::cell::OnceCell;

use rune::{AppHandle, Tx, WindowHandle};

use super::{Prefs, appearance, devices, keyboard, open_tab, overview, reload, touch, usage};

thread_local! {
    pub static WINDOW: OnceCell<(AppHandle<Prefs>, Box<dyn Place>)> = const { OnceCell::new() };
}

pub trait Place {
    fn show(&self);
    fn hide(&self) {}
}

impl Place for WindowHandle {
    fn show(&self) {
        self.open();
        self.focus();
    }
}

pub fn keep(handle: AppHandle<Prefs>, place: impl Place + 'static) {
    agenthail_ui::wake::connect(&agenthail_ui::wake::SETTINGS, handle.clone());
    WINDOW.with(|w| {
        let _ = w.set((handle, Box::new(place)));
    });
}

pub fn open() {
    crate::device::with_settings(|| show(None));
}

pub fn open_usage() {
    crate::device::with_settings(|| show(Some(usage::TAB)));
}

pub fn back() {
    crate::device::with_settings(|| present(|_| {}));
}

fn show(tab: Option<usize>) {
    present(move |s| touch::opened(s, tab));
}

fn present(turn: impl FnOnce(&mut Prefs) + Send + 'static) {
    WINDOW.with(|w| {
        if let Some((handle, place)) = w.get() {
            handle.update(move |s: &mut Prefs, _| {
                s.rewatch = true;
                turn(s);
                devices::opened(s);
                reload(s);
                appearance::opened(s);
                overview::opened(s);
                keyboard::opened(s);
                usage::opened(s);
            });
            place.show();
        }
    });
}

pub fn moved(shown: bool) {
    WINDOW.with(|w| {
        let Some((handle, place)) = w.get() else { return };
        let open = shown && handle.is_visible();
        handle.update(move |s: &mut Prefs, _| {
            touch::restart(s);
            if open {
                s.rewatch = true;
                reload(s);
                open_tab(s, s.tab);
            }
        });
        if !shown {
            place.hide();
        }
    });
}

pub fn nudge() {
    WINDOW.with(|w| {
        if let Some((handle, _)) = w.get() {
            handle.update(|s: &mut Prefs, tx| {
                if crate::look::poll(crate::look::Window::Settings, tx) {
                    appearance::changed(s);
                }
            });
        }
    });
}

pub fn redraw() {
    WINDOW.with(|w| {
        if let Some((handle, _)) = w.get() {
            handle.update(|_: &mut Prefs, _| {});
        }
    });
}

pub fn open_from_menu(_: &mut crate::App, _: &mut Tx) {
    open();
}

pub fn leave() {
    WINDOW.with(|w| {
        if let Some((handle, _)) = w.get().filter(|(handle, _)| handle.is_visible()) {
            handle.update(|s: &mut Prefs, _| touch::away(s));
        }
    });
}

pub fn visible() -> bool {
    WINDOW.with(|w| w.get().is_some_and(|(handle, _)| handle.is_visible()))
}
