use rune::{Color, El, TextStyle, col, el, row, text};
use rune_kit::Kit;

use agenthail_ui::theme::{self, CAPTION, META, radius, space};

pub(crate) const CAPTION_STRONG: TextStyle = TextStyle { weight: 600.0, ..CAPTION };
pub(crate) const CODE: TextStyle = TextStyle::new(12.5, 400.0).mono();

pub(crate) const COLUMN: f32 = 720.0;
pub(crate) const COLUMN_PAD: f32 = 20.0;

pub(crate) fn side() -> Color {
    theme::paint().side
}

pub(crate) fn float() -> Color {
    theme::paint().float
}

pub(crate) fn float_shadow() -> Color {
    theme::float_shadow(theme::paint().dark).color
}

pub(crate) fn pill(words: impl Into<String>, color: Color, k: &Kit) -> El {
    row().h(k.text_size(16.0)).px(5.0).radius(radius::PILL).items_center().fill(theme::raised()).child(text(words.into()).font(k.text(CAPTION_STRONG)).color(color))
}

pub(crate) fn lead_pill(k: &Kit) -> El {
    pill("Lead", theme::ink2(), k).key("lead-pill")
}

pub(crate) fn segment(key: impl Into<String>, words: impl Into<String>, chosen: bool, k: &Kit) -> El {
    let words = words.into();
    let seg = row()
        .key(key.into())
        .px(space::S8)
        .py(space::S4)
        .radius(radius::CONTROL)
        .items_center()
        .gap(space::S4)
        .role("tab")
        .label(words.clone())
        .child(text(words).font(k.text(META)).color(if chosen { theme::ink() } else { theme::ink2() }));
    if chosen { seg.fill(theme::selected()) } else { seg.hover(theme::hover()) }
}

pub(crate) fn skeleton(lines: usize, k: &Kit) -> El {
    let widths = [0.92, 0.84, 0.97, 0.6, 0.88, 0.72];
    col().w_full().gap(space::S12).children((0..lines).map(|i| {
        let w = widths[i % widths.len()];
        row().w_full().child(el().w(COLUMN * w).max_w(COLUMN).shrink().h(k.text_size(12.0)).radius(radius::PILL).fill(theme::raised()))
    }))
}
