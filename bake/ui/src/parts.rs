use feed::catalog::{State, Tone};
use rune::{Color, El, Icon, el, icon, row, text};
use rune_kit::{Keybind, KeybindVariant, Kit};

use crate::icons;
use crate::theme::{self, LABEL, META, META_BOLD, accent, attention, done, failed, faint, muted, wash};

pub fn state_color(state: State) -> Color {
    match state {
        State::NeedsYou => attention(),
        State::Working => accent(),
        State::Done => done(),
        State::Idle => faint(),
    }
}

pub fn tone_color(tone: Tone) -> Color {
    match tone {
        Tone::NeedsYou => attention(),
        Tone::Working => accent(),
        Tone::Done => done(),
        Tone::Trouble => failed(),
        Tone::Quiet => faint(),
    }
}

pub fn tone_icon(tone: Tone) -> &'static Icon {
    match tone {
        Tone::NeedsYou => &icons::HAND,
        Tone::Working => &icons::BOLT,
        Tone::Done => &icons::CHECK_CIRCLE,
        Tone::Trouble => &rune_theme_opencode::icons::WARNING,
        Tone::Quiet => &icons::CLOCK,
    }
}

pub fn spacer() -> El {
    el().grow(1.0)
}

pub fn label(value: &str, k: &Kit) -> El {
    text(value.to_uppercase()).font(k.text(LABEL)).color(faint())
}

pub fn chip(glyph: &'static Icon, value: impl Into<String>, k: &Kit) -> El {
    row()
        .gap(5.0)
        .items_center()
        .px(8.0)
        .py(3.0)
        .radius(7.0)
        .fill(wash())
        .border(1.0, theme::outline())
        .child(icon(glyph, k.text_size(12.0)).color(faint()))
        .child(text(value.into()).font(k.text(META)).color(muted()).truncate().max_w(220.0))
}

pub fn pill(glyph: &'static Icon, value: impl Into<String>, color: Color, k: &Kit) -> El {
    row()
        .gap(5.0)
        .items_center()
        .px(10.0)
        .py(5.0)
        .radius(20.0)
        .fill(color.alpha(0.14))
        .border(1.0, color.alpha(0.30))
        .child(icon(glyph, k.text_size(12.0)).color(color))
        .child(text(value.into()).font(k.text(META_BOLD)).color(color).truncate().max_w(240.0))
}

pub fn keys(keys: &[&str], k: &Kit) -> El {
    Keybind::new(keys).variant(KeybindVariant::Ghost).build(k)
}

pub fn status_mark(tone: Tone) -> El {
    let color = tone_color(tone);
    let dot = el().size(10.0, 10.0).radius(5.0).fill(color).border(2.0, theme::card_deep());
    if tone == Tone::NeedsYou { dot.shadow(0.0, 8.0, color.alpha(0.8)) } else { dot }
}
