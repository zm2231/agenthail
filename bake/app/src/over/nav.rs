use rune::{El, row};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit};

use super::WorkKey;
use crate::ui::{bindings, window};
use crate::{App, Screen};

#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    Now,
    Session(String),
    Project(String, bool),
    Decisions(String),
    Lanes(String, Option<usize>),
    Work(WorkKey),
    Sessions,
    Apps,
    App(String),
}

pub type History = feed::nav::History<Place>;

pub fn here(s: &App) -> Option<Place> {
    Some(match &s.screen {
        Screen::Now => Place::Now,
        Screen::Session => Place::Session(s.selected.clone()?),
        Screen::NewSession => return None,
        Screen::Project(key) => match super::lanes::shown(s) {
            Some(l) => Place::Lanes(key.clone(), l.lane),
            None => Place::Project(key.clone(), super::layout::board_for(s, key)),
        },
        Screen::Decisions(key) => Place::Decisions(key.clone()),
        Screen::Work(key) => Place::Work(key.clone()),
        Screen::Sessions => Place::Sessions,
        Screen::Extensions => Place::Apps,
        Screen::Extension(id) => Place::App(id.clone()),
    })
}

fn main(s: &App) -> bool {
    s.windows.current() == window::MAIN
}

pub fn went(s: &mut App, from: Option<Place>) {
    if !main(s) || s.ov.walking {
        return;
    }
    match here(s) {
        Some(to) => s.ov.history.visit(from.as_ref(), &to),
        None => s.ov.history.leave(from.as_ref()),
    }
}

fn open(d: &super::World, place: &Place) -> bool {
    match place {
        Place::Project(key, _) | Place::Decisions(key) | Place::Lanes(key, _) => d.project(key).is_some(),
        _ => true,
    }
}

pub fn can_back(s: &App) -> bool {
    main(s) && s.ov.history.can_back(here(s).as_ref(), |p| open(&s.ov.d, p))
}

pub fn can_forward(s: &App) -> bool {
    main(s) && s.ov.history.can_forward(|p| open(&s.ov.d, p))
}

pub fn back(s: &mut App) -> bool {
    if !main(s) {
        return false;
    }
    let here = here(s);
    let ov = &mut s.ov;
    let Some(to) = ov.history.back(here.as_ref(), |p| open(&ov.d, p)) else { return false };
    show(s, to);
    true
}

pub fn forward(s: &mut App) -> bool {
    if !main(s) {
        return false;
    }
    let here = here(s);
    let ov = &mut s.ov;
    let Some(to) = ov.history.forward(here.as_ref(), |p| open(&ov.d, p)) else { return false };
    show(s, to);
    true
}

pub fn redirect(s: &mut App, to: impl FnOnce(&mut App)) {
    s.ov.walking = true;
    to(s);
    s.ov.walking = false;
    if main(s) {
        let here = here(s);
        s.ov.history.settle(here.as_ref());
    }
}

fn show(s: &mut App, to: Place) {
    s.ov.walking = true;
    land(s, to);
    s.ov.walking = false;
}

fn land(s: &mut App, to: Place) {
    match to {
        Place::Now => super::go(s, Screen::Now),
        Place::Session(id) => super::open_session(s, &id),
        Place::Project(key, board) => {
            s.ov.boards.insert(key.clone(), board);
            super::go(s, Screen::Project(key));
        }
        Place::Decisions(key) => super::go(s, Screen::Decisions(key)),
        Place::Lanes(key, lane) => super::lanes::open(s, &key, lane),
        Place::Work(key) => super::go(s, Screen::Work(key)),
        Place::Sessions => super::go(s, Screen::Sessions),
        Place::Apps => super::go(s, Screen::Extensions),
        Place::App(id) => super::go(s, Screen::Extension(id)),
    }
}

pub fn set_board(s: &mut App, key: &str, on: bool) {
    let from = here(s);
    s.ov.lanes = None;
    s.ov.boards.insert(key.to_string(), on);
    went(s, from);
}

pub fn rekey_sessions(s: &mut App) {
    let rekeyed = s.rekeyed.clone();
    s.ov.history.map(|p| match p {
        Place::Session(id) => Some(Place::Session(feed::composer::current(&rekeyed, id).to_string())).filter(|moved| moved != p),
        _ => None,
    });
}

fn arrow(icon: &'static rune::Icon, label: &str, command: &str, enabled: bool) -> IconButton {
    let keys = bindings::shortcut(command).map(|c| crate::hotkey::keycaps(&c));
    IconButton::new(icon)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Large)
        .label(label.to_string())
        .help(match keys {
            Some(keys) => format!("{label} ({keys})"),
            None => label.to_string(),
        })
        .disabled(!enabled)
}

const ARROW_GAP: f32 = 2.0;
pub const GAP: f32 = 12.0;

pub fn shown(s: &App) -> (bool, bool, u64) {
    (can_back(s), can_forward(s), bindings::generation())
}

const MEASURED: &str = "nav-arrows-width";

pub fn width(s: &App) -> f32 {
    if !main(s) {
        return 0.0;
    }
    super::ui::fit_width(s, MEASURED).map_or(0.0, |w| w + GAP)
}

pub fn arrows(s: &App, k: &Kit) -> Option<El> {
    if !main(s) {
        return None;
    }
    let back = arrow(&crate::icons::CHEVRON_LEFT, "Back", "goBack", can_back(s)).on_press(|s: &mut App| {
        back(s);
    });
    let forward = arrow(&crate::icons::CHEVRON_RIGHT, "Forward", "goForward", can_forward(s)).on_press(|s: &mut App| {
        forward(s);
    });
    Some(row().key("nav-arrows").gap(ARROW_GAP).items_center().child(back.build(k).key("nav-back")).child(forward.build(k).key("nav-forward")).on_layout(|s: &mut App, r: [f32; 4]| super::ui::keep_width(s, MEASURED, r[2])))
}

pub fn lead(s: &App, k: &Kit, content: El) -> El {
    match arrows(s, k) {
        Some(arrows) => row().gap(GAP).items_center().shrink().min_w(0.0).child(arrows).child(content),
        None => content,
    }
}

pub fn lead_wide(s: &App, k: &Kit, content: El) -> El {
    match arrows(s, k) {
        Some(arrows) => row().w_full().gap(GAP).items_center().child(arrows).child(row().grow(1.0).shrink().min_w(0.0).child(content)),
        None => content,
    }
}

pub fn toolbar(s: &App, k: &Kit) -> rune_kit::shell::Toolbar {
    let t = rune_kit::shell::Toolbar::new();
    match arrows(s, k) {
        Some(arrows) => t.leading(arrows),
        None => t,
    }
}

pub fn on_button(s: &mut App, button: rune::PointerButton) -> bool {
    match button {
        rune::PointerButton::Back => back(s),
        rune::PointerButton::Forward => forward(s),
        _ => false,
    }
}
