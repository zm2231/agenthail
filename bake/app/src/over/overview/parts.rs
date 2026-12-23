use rune::{Color, El, TextStyle, col, el, row, text};
use rune_kit::Kit;

use agenthail_ui::theme::{CAPTION, META, TITLE, hover, ink, ink2, ink3, radius, raised, space};

pub const MAIN_MAX: f32 = 720.0;
pub const SIDE: f32 = 280.0;
pub const NARROW: f32 = 1000.0;
const LARGE_TEXT: f32 = 1.3;

pub fn title_lines(k: &Kit) -> usize {
    if k.text_size(1.0) >= LARGE_TEXT * agenthail_ui::form::text_scale() { 4 } else { 2 }
}

pub fn words(t: impl Into<String>, style: TextStyle, color: Color, k: &Kit) -> El {
    text(t.into()).font(k.text(style)).color(color)
}

pub fn heading(title: &str, meta: Option<String>, k: &Kit) -> El {
    let mut r = row().w_full().gap(space::S8).items_center().child(words(title, TITLE, ink(), k));
    if let Some(m) = meta {
        r = r.child(words(m, META, ink3(), k).truncate().shrink().min_w(0.0));
    }
    r
}

pub fn dot(size: f32, color: Color) -> El {
    el().size(size, size).radius(size / 2.0).fill(color)
}

pub fn skeleton_rows(tag: &str, n: usize, k: &Kit) -> El {
    col().w_full().children((0..n).map(|i| row().key(format!("{tag}-skeleton-{i}")).w_full().py(space::S12).items_center().child(el().h(k.text_size(space::S12)).w([0.6, 0.45, 0.55, 0.4][i % 4] * 420.0).radius(radius::PILL).fill(raised()))))
}

pub fn text_button(label: &str, key: String, k: &Kit) -> El {
    row().key(key).min_h(agenthail_ui::form::target(0.0)).items_center().px(space::S4).py(space::S2).radius(radius::CONTROL).hover(hover()).child(words(label, META, ink2(), k))
}

pub fn pill(label: &str, k: &Kit) -> El {
    row().px(space::S4).py(space::S2).radius(radius::PILL).fill(raised()).child(words(label, CAPTION, ink2(), k))
}
