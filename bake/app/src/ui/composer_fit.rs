use agenthail_ui::form;
use rune::{El, ScrollSpec, col};
use rune_kit::Kit;

use crate::App;

const DOCKS_KEEP: f32 = 96.0;

pub(crate) fn field(input: El) -> El {
    col().key("composer-field").grow(1.0).w(1.0).min_w(0.0).max_h_full().scroll(ScrollSpec { stick_bottom: false }).child(input)
}

pub(crate) fn finger_sized(input: El, line_px: f32) -> El {
    if !form::touch() {
        return input;
    }
    input.min_h(form::TARGET).py((form::TARGET - line_px) / 2.0)
}

pub(crate) fn row(bar: El, line: f32, pad_y: f32, k: &Kit) -> El {
    bar.shrink().min_h(line.max(k.text_size(24.0)) + 2.0 * pad_y)
}

pub(crate) fn docks(s: &App, key: &'static str, content: El) -> El {
    let content = content.on_layout(|s: &mut App, r: [f32; 4]| s.cover.set_docks(r[3]));
    col().key(key).w_full().shrink_by(1000.0).min_h(s.cover.docks.unwrap_or(0.0).min(DOCKS_KEEP)).scroll(ScrollSpec { stick_bottom: false }).child(content)
}

pub(crate) fn capped(s: &App, box_el: El, below: f32, k: &Kit) -> El {
    match (s.cover.room(below), super::session::foot_most(k)) {
        (Some(room), Some(most)) => box_el.max_h(room.min(most)),
        (Some(most), None) | (None, Some(most)) => box_el.max_h(most),
        (None, None) => box_el,
    }
}
