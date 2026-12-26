use agenthail_ui::form;
use agenthail_ui::theme::space;
use rune::{Color, El, ScrollSpec, TextEdit, TextStyle, col, row, text};
use rune_kit::Kit;

use crate::App;

const DOCKS_KEEP: f32 = 96.0;

pub(crate) fn field(input: El) -> El {
    col().key("composer-field").grow(1.0).w(1.0).min_w(0.0).max_h_full().scroll(ScrollSpec { stick_bottom: false }).child(input)
}

pub(crate) fn slot(k: &Kit) -> f32 {
    form::target(k.text_size(24.0) + space::S8)
}

pub(crate) fn finger_sized(input: El, line_px: f32, slot: f32) -> El {
    if !form::touch() {
        return input;
    }
    input.min_h(slot).py((slot - line_px) / 2.0)
}

pub(crate) fn hinted(input: El, draft: &TextEdit, hint: String, style: TextStyle, color: Color, slot: f32) -> El {
    if !form::touch() {
        return input.placeholder(hint, color);
    }
    let top = (slot - style.line_px()) / 2.0;
    let hint = (draft.text.is_empty() && draft.preedit().is_none()).then(|| text(hint).key("composer-hint").font(style).color(color).truncate().a11y_hidden().pin(Some(0.0), Some(top), Some(0.0), None));
    col().w_full().child(input).children(hint)
}

pub(crate) struct Tools {
    pub attach: Option<El>,
    pub stop: Option<El>,
    pub steer: Option<El>,
    pub send: El,
}

impl Tools {
    pub(crate) fn stacked(&self) -> bool {
        form::touch() && self.steer.is_some()
    }

    pub(crate) fn beside(self, bar: El, field: El) -> (El, Option<El>) {
        let stacked = self.stacked();
        let Tools { attach, stop, steer, send } = self;
        if !stacked {
            return (bar.children(attach).child(field).children(stop).children(steer).child(send), None);
        }
        let below = row().key("composer-tools").w_full().shrink_by(0.0).gap(space::S4).items_center().children(attach).child(agenthail_ui::parts::spacer()).children(stop).children(steer).child(send);
        (bar.child(field), Some(below))
    }
}

pub(crate) fn fit(bar: El, line: f32, pad_y: f32, k: &Kit) -> El {
    bar.shrink().min_h(line.max(k.text_size(24.0)) + 2.0 * pad_y)
}

pub(crate) fn docks(s: &App, key: &'static str, content: El) -> El {
    let content = crate::shell::swipe::measured(s, content, |s, r| s.chat_mut().cover.set_docks(r[3]));
    col().key(key).w_full().shrink_by(1000.0).min_h(s.chat().cover.docks.unwrap_or(0.0).min(DOCKS_KEEP)).scroll(ScrollSpec { stick_bottom: false }).child(content)
}

pub(crate) fn capped(s: &App, box_el: El, below: f32, k: &Kit) -> El {
    match (s.chat().cover.room(below), super::session::foot_most(k)) {
        (Some(room), Some(most)) => box_el.max_h(room.min(most)),
        (Some(most), None) | (None, Some(most)) => box_el.max_h(most),
        (None, None) => box_el,
    }
}
