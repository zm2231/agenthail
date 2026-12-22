use rune::{El, col, row};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};

use feed::derive::board::{LANES, fold};
use feed::derive::Rows;

use agenthail_ui::theme::{self, radius, space, BODY, BODY_STRONG, META};
use super::parts;
use crate::App;
use crate::over::Work;

pub const WORK: &str = "overview-work";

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
    c = c.children(f.shown.iter().map(|w| crate::over::work_row::work_row(s, w, k)));
    if f.foldable {
        let label = if open { "Show fewer".to_string() } else { format!("{} more", f.hidden) };
        c = c.child(parts::text_button(&label, format!("lane-more-{i}"), k).ml(-space::S4).on_press(move |s: &mut App| super::catchup::toggle(s, &fold_key)));
    }
    c
}

fn failed(key: &str, said: &str, k: &Kit) -> El {
    let project = key.to_string();
    row()
        .key("work-failed")
        .w_full()
        .gap(space::S12)
        .items_center()
        .child(parts::words(said, META, theme::fail(), k).wrap().grow(1.0).min_w(0.0))
        .child(Button::new("Retry").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(move |s: &mut App| crate::fetch_ledger(s, &project)).build(k).key("work-retry"))
}

fn heading(s: &App, key: &str, k: &Kit) -> El {
    let ledger = s.ov.d.ledger(key);
    let project = key.to_string();
    let all = parts::text_button("All work →", "board-all-work".into(), k).on_press(move |s: &mut App| crate::over::lanes::open(s, &project, None));
    parts::heading("Work", Some(crate::over::lanes::summary(ledger.open(), ledger.shipped())), k).child(crate::over::ui::spacer()).child(all)
}

pub fn section(s: &App, key: &str, k: &Kit) -> El {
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
            Some(Rows::Unavailable | Rows::Stale) => c.child(failed(key, "Couldn't read the ledger. Retry asks the daemon again.", k)),
            _ => c.child(parts::words(crate::over::lanes::NO_LEDGER, BODY, theme::ink2(), k).key("work-none")),
        };
    }
    c = c.child(heading(s, key, k));
    if rows == Some(Rows::Stale) {
        c = c.child(failed(key, "Couldn't refresh the ledger. Showing what it last had.", k));
    }
    let board = s.ov.d.board(key);
    if board.lanes.iter().all(|items| items.is_empty()) {
        return c.child(parts::words("Nothing open right now.", BODY, theme::ink2(), k).key("work-none"));
    }
    let mut lanes = col().w_full().gap(space::S24);
    for (i, items) in board.lanes.iter().enumerate().filter(|(_, items)| !items.is_empty()) {
        lanes = lanes.child(lane(s, key, i, items, k));
    }
    c.child(lanes)
}
