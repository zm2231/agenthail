use feed::catalog::State;
use rune::{Color, El, el, text};
use rune_kit::{Keybind, KeybindVariant, Kit};

use crate::theme::{TITLE, ink, ink2, ink3, you};

pub fn state_color(state: State) -> Color {
    match state {
        State::NeedsYou => you(),
        State::Working => ink2(),
        State::Done => ink3(),
        State::Idle => ink3(),
    }
}

pub fn spacer() -> El {
    el().grow(1.0)
}

pub fn label(value: &str, k: &Kit) -> El {
    text(value.to_string()).font(k.text(TITLE)).color(ink())
}

pub fn keys(keys: &[&str], k: &Kit) -> El {
    Keybind::new(keys).variant(KeybindVariant::Ghost).build(k)
}
