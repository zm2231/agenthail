use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use agenthail_ui::form;
use agenthail_ui::theme::{self, META};
use feed::prefs::Failure;
use rune::{El, col, text};
use rune_kit::{ControlSize, Kit};

use super::{Prefs, Read, parts, phone};

thread_local! {
    static ALLOWED: RefCell<HashMap<String, bool>> = RefCell::default();
}

fn computer() -> String {
    feed::computers::current().map(|c| c.host_id).unwrap_or_default()
}

fn answered(s: &Prefs) -> Option<bool> {
    match &s.settings {
        Some(Ok(_)) => Some(true),
        Some(Err(f)) if f.denied && f.scope == "settings" && matches!(&s.base, Some(Ok(_))) => Some(false),
        _ => None,
    }
}

pub fn learned(s: &Prefs) {
    if let Some(allowed) = answered(s).filter(|_| form::touch()) {
        ALLOWED.with_borrow_mut(|known| known.insert(computer(), allowed));
    }
}

pub fn known(s: &Prefs) -> bool {
    answered(s).is_some() || ALLOWED.with_borrow(|known| known.contains_key(&computer()))
}

pub fn paired(s: &Prefs) -> bool {
    form::touch() && !answered(s).or_else(|| ALLOWED.with_borrow(|known| known.get(&computer()).copied())).unwrap_or(false)
}

pub fn hold<T>(slot: &mut Option<Result<T, Failure>>, got: Result<T, Failure>) -> Option<Failure> {
    match got {
        Err(f) if form::touch() && !f.denied => {
            if !matches!(slot, Some(Ok(_))) {
                *slot = Some(Err(f.clone()));
            }
            Some(f)
        }
        got => {
            *slot = Some(got);
            None
        }
    }
}

pub fn away(s: &Prefs) -> bool {
    form::touch() && s.trouble.values().any(|f| f.unreached)
}

pub fn faded(s: &Prefs, controls: El) -> El {
    if away(s) { controls.inert().layer_opacity(0.45) } else { controls }
}

fn shows(tab: usize, what: Read) -> bool {
    match what {
        Read::Base => !matches!(tab, phone::ALERTS | phone::TEXT_SIZE | super::usage::TAB),
        Read::Preferences => tab == phone::ALERTS,
        Read::Permissions => tab == super::overview::TAB,
        Read::Settings => phone::ALLOWED.contains(&tab),
        Read::Remote | Read::Compaction => tab == super::CLAUDE_TAB,
        Read::Devices => tab == super::signin::TAB || tab == phone::COMPUTERS,
        Read::Signin => tab == super::signin::TAB,
    }
}

fn causes(s: &Prefs) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut all: Vec<_> = s.trouble.iter().filter(|(what, f)| !f.unreached && shows(s.tab, **what)).map(|(_, f)| f.message.clone()).filter(|m| seen.insert(m.clone())).collect();
    all.sort();
    all
}

pub fn unreached(s: &Prefs, k: &Kit) -> Option<El> {
    let has_read = matches!(&s.base, Some(Ok(_)));
    let words = if away(s) {
        format!("Can't reach {}. {}", crate::pairing::here(), if has_read { "This may be out of date." } else { "Trying again." })
    } else if s.stream_down.is_some() && has_read && s.trouble.is_empty() {
        "This may be out of date. Trying again.".to_string()
    } else {
        return None;
    };
    Some(parts::wrapped(text(words).key("settings-away").font(k.text(META)).color(theme::ink2())))
}

pub fn told(s: &Prefs, k: &Kit) -> Option<El> {
    unreached(s, k).or_else(|| {
        let causes = causes(s);
        if causes.is_empty() {
            return None;
        }
        let said = parts::wrapped(text(format!("Couldn't read this from {}.", crate::pairing::here())).key("settings-unread").font(k.text(META)).color(theme::fail()));
        let shown = s.overview.shows("unread");
        let why = parts::button(if shown { "Hide why" } else { "Why" }).control_size(ControlSize::Small).on_press(|s: &mut Prefs| s.overview.flip("unread")).build(k).key("settings-unread-why");
        let list = shown.then(|| causes.into_iter().map(|c| parts::wrapped(text(c).font(k.text(META)).color(theme::ink2())))).into_iter().flatten();
        Some(col().w_full().gap(8.0).child(said).child(rune::row().child(why)).children(list))
    })
}

pub fn line(s: &Prefs, k: &Kit) -> Option<El> {
    Some(col().w_full().px(parts::gutter()).pt(16.0).child(told(s, k)?))
}

pub fn unread(s: &Prefs) -> bool {
    form::touch() && phone::ALLOWED.contains(&s.tab) && !matches!(&s.settings, Some(Ok(_)))
}
