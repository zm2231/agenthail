use std::collections::HashSet;

use rune::{El, col, row};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};

use feed::derive::board::{LANES, fold};
use feed::derive::needs::Target;
use feed::derive::{Rows, WorkKey};

use agenthail_ui::theme::{self, radius, space, BODY, BODY_STRONG, META};
use super::parts;
use crate::App;
use crate::over::{Project, Work};

pub const WORK: &str = "overview-work";
const UP_NEXT_SHOWN: usize = 3;

pub(crate) fn in_your_move(s: &App, key: &str) -> HashSet<WorkKey> {
    s.ov.needs.iter().filter(|n| n.project_key == key).filter_map(|n| match &n.target {
        Target::Work(w) => Some(w.clone()),
        _ => None,
    }).collect()
}

fn lane(s: &App, key: &str, i: usize, items: &[&Work], k: &Kit) -> El {
    let title = LANES[i];
    let fold_key = format!("{key}/{title}");
    let open = s.ov.open_lanes.contains(&fold_key);
    let f = fold(items, open);
    let project = key.to_string();
    let head = row()
        .key(format!("board-lane-{i}"))
        .min_h(agenthail_ui::form::target(0.0))
        .gap(space::S8)
        .px(space::S4)
        .ml(-space::S4)
        .py(space::S2)
        .radius(radius::CONTROL)
        .items_center()
        .hover(theme::hover())
        .on_press(move |s: &mut App| crate::over::lanes::open(s, &project, Some(i)))
        .child(parts::words(title, BODY_STRONG, if i == 0 { theme::you() } else { theme::ink() }, k))
        .child(parts::words(items.len().to_string(), META, theme::ink3(), k));
    let mut c = col().key(format!("lane-{i}")).w_full().gap(space::S4).items_start().child(head);
    c = c.children(f.shown.iter().map(|w| crate::over::work_row::work_row(s, w, true, k)));
    if f.foldable {
        let label = if open { "Show fewer".to_string() } else { format!("{} more", f.hidden) };
        c = c.child(parts::text_button(&label, format!("lane-more-{i}"), k).ml(-space::S4).on_press(move |s: &mut App| super::catchup::toggle(s, &fold_key)));
    }
    c
}

fn failed(s: &App, key: &str, said: &str, k: &Kit) -> El {
    let project = key.to_string();
    let said_above = agenthail_ui::form::touch() && crate::ui::connect::unreached(s) && crate::ui::connect::bar_shown(s);
    row()
        .key("work-failed")
        .w_full()
        .gap(space::S12)
        .items_center()
        .children(match (said_above, said == LAST_HAD) {
            (false, _) => Some(parts::words(said, META, theme::fail(), k)),
            (true, false) => Some(parts::words(NOT_LOADED_QUIET, META, theme::ink3(), k)),
            (true, true) => None,
        }.map(|words| words.wrap().grow(1.0).min_w(0.0)))
        .child(Button::new("Retry").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(move |s: &mut App| crate::fetch_ledger(s, &project)).build(k).key("work-retry"))
}

fn summary(open: usize, shipped: usize) -> String {
    if shipped == 0 { format!("{open} open") } else { crate::over::lanes::summary(open, shipped) }
}

fn all_work(key: &str, label: &str, k: &Kit) -> El {
    let project = key.to_string();
    parts::text_button(label, "board-all-work".into(), k).on_press(move |s: &mut App| crate::over::lanes::open(s, &project, None))
}

fn heading(s: &App, key: &str, k: &Kit) -> El {
    let ledger = s.ov.d.ledger(key);
    parts::heading("Work", Some(summary(ledger.open(), ledger.shipped())), k).child(crate::over::ui::spacer()).child(all_work(key, "All work →", k))
}

fn unread(s: &App, p: &Project, band: Option<f32>, k: &Kit) -> Option<El> {
    let key = p.key.as_str();
    let rows = s.ov.d.rows.get(key).copied();
    if rows == Some(Rows::Loading) && !s.ov.d.has_work(key) {
        return Some(col().w_full().gap(space::S8).child(super::beside_clock(band, parts::heading("Working now", None, k))).child(parts::skeleton_rows("lane-1", 3, k)));
    }
    if s.ov.d.has_work(key) {
        return None;
    }
    Some(super::beside_clock(band, match rows {
        Some(Rows::Unavailable | Rows::Stale) => failed(s, key, NOT_LOADED, k),
        _ => nothing_yet(s, p, k),
    }))
}

const NOT_LOADED: &str = "Couldn't load this project's work.";
const LAST_HAD: &str = "Couldn't refresh the work. This is what it last had.";
const NOT_LOADED_QUIET: &str = "This project's work hasn't loaded.";

fn nothing_yet(s: &App, p: &Project, k: &Kit) -> El {
    let said = match p.lead {
        Some(_) => format!("Nothing here yet. Tell {} what you want done and the work shows up here.", super::lead_name(s, p)),
        None => "Nothing here yet. Set a lead to plan the work, and it shows up here.".to_string(),
    };
    parts::words(said, BODY, theme::ink2(), k).wrap().key("work-none")
}

pub fn section(s: &App, p: &Project, k: &Kit) -> El {
    let key = p.key.as_str();
    let rows = s.ov.d.rows.get(key).copied();
    let has = s.ov.d.has_work(key);
    let mut c = col().key(WORK).w_full().gap(space::S12);
    if rows == Some(Rows::Loading) && !has {
        c = c.child(parts::heading("Work", None, k));
        for (i, title) in LANES.iter().enumerate() {
            c = c.child(col().w_full().gap(space::S4).child(parts::words(*title, BODY_STRONG, theme::ink3(), k)).child(parts::skeleton_rows(&format!("lane-{i}"), 3, k)));
        }
        return c;
    }
    if !has {
        c = c.child(parts::heading("Work", None, k));
        return match rows {
            Some(Rows::Unavailable | Rows::Stale) => c.child(failed(s, key, NOT_LOADED, k)),
            _ => c.child(nothing_yet(s, p, k)),
        };
    }
    c = c.child(heading(s, key, k));
    if rows == Some(Rows::Stale) {
        c = c.child(failed(s, key, LAST_HAD, k));
    }
    let board = s.ov.d.board(key);
    let listed = in_your_move(s, key);
    let lanes_shown: Vec<(usize, Vec<&Work>)> = board.lanes.iter().enumerate().map(|(i, items)| (i, items.iter().copied().filter(|w| i != 0 || !listed.contains(&w.key())).collect())).collect();
    if lanes_shown.iter().all(|(_, items)| items.is_empty()) {
        return c.child(parts::words("Nothing open right now.", BODY, theme::ink2(), k).key("work-none"));
    }
    let mut lanes = col().w_full().gap(space::S24);
    for (i, items) in lanes_shown.iter().filter(|(_, items)| !items.is_empty()) {
        lanes = lanes.child(lane(s, key, *i, items, k));
    }
    c.child(lanes)
}

fn group(id: &str, title: &str, count: usize, band: Option<f32>, trailing: Option<El>, k: &Kit) -> El {
    let head = parts::heading(title, Some(count.to_string()), k).children(trailing.map(|t| row().grow(1.0).justify_end().child(t.mr(-space::S4))));
    col().key(id.to_string()).w_full().gap(space::S8).child(super::beside_clock(band, head))
}

pub fn touch_sections(s: &App, p: &Project, band: Option<f32>, k: &Kit) -> Vec<El> {
    let key = p.key.as_str();
    if let Some(none) = unread(s, p, band, k) {
        return vec![none];
    }
    let mut band = band;
    let board = s.ov.d.board(key);
    let mut out = Vec::new();
    if s.ov.d.rows.get(key) == Some(&Rows::Stale) {
        out.push(super::beside_clock(band.take(), failed(s, key, LAST_HAD, k)));
    }
    let listed = in_your_move(s, key);
    let unlisted = |i: usize| board.lanes[i].iter().copied().filter(|w| !listed.contains(&w.key())).collect::<Vec<_>>();
    let (now, next) = ([unlisted(0), unlisted(1)].concat(), unlisted(2));
    if !now.is_empty() {
        let fold_key = format!("{key}/{}", LANES[1]);
        let open = s.ov.open_lanes.contains(&fold_key);
        let f = fold(&now, open);
        let more = f.foldable.then(|| {
            let label = if open { "Show fewer".to_string() } else { format!("{} more", f.hidden) };
            parts::text_button(&label, "lane-more-1".into(), k).on_press(move |s: &mut App| super::catchup::toggle(s, &fold_key))
        });
        out.push(group("lane-1", "Working now", now.len(), band.take(), None, k).children(f.shown.iter().map(|w| crate::over::work_row::work_row(s, w, false, k))).children(more.map(|m| m.ml(-space::S4))));
    }
    if !next.is_empty() {
        let open = s.ov.d.ledger(key).open();
        let all = all_work(key, &format!("All {open} open →"), k);
        out.push(group("lane-2", "Up next", next.len(), band.take(), Some(all), k).children(next.iter().take(UP_NEXT_SHOWN).map(|w| crate::over::work_row::work_row(s, w, false, k))));
    }
    if out.is_empty() && listed.is_empty() {
        out.push(super::beside_clock(band, parts::words("Nothing open right now.", BODY, theme::ink2(), k).key("work-none")));
    }
    out
}
