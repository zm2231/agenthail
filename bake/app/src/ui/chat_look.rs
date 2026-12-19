use feed::catalog::Tone;
use rune::{Color, El, TextStyle, col, el, oklch, row, text};
use rune_kit::Kit;

pub(crate) const CAPTION: TextStyle = TextStyle::new(11.0, 500.0).lh(14.0);
pub(crate) const CAPTION_STRONG: TextStyle = TextStyle::new(11.0, 600.0).lh(14.0);
pub(crate) const META: TextStyle = TextStyle::new(12.0, 450.0).lh(16.0);
pub(crate) const BODY_STRONG: TextStyle = TextStyle::new(13.5, 600.0).lh(19.0);
pub(crate) const TITLE: TextStyle = TextStyle::new(15.0, 620.0).lh(20.0);
pub(crate) const READ: TextStyle = TextStyle::new(14.5, 420.0).lh(22.0);
pub(crate) const CODE: TextStyle = TextStyle::new(12.5, 400.0).mono();

pub(crate) const COLUMN: f32 = 720.0;
pub(crate) const COLUMN_PAD: f32 = 20.0;

fn dark() -> bool {
    crate::theme::paint().dark
}

fn tone(dark_value: Color, light_value: Color) -> Color {
    if dark() { dark_value } else { crate::cream::cream(light_value) }
}

pub(crate) fn ground() -> Color {
    tone(oklch(0.170, 0.004, 255.0), oklch(0.992, 0.002, 255.0))
}

pub(crate) fn side() -> Color {
    tone(oklch(0.150, 0.004, 255.0), oklch(0.962, 0.003, 255.0))
}

pub(crate) fn raised() -> Color {
    tone(oklch(0.212, 0.005, 255.0), oklch(0.968, 0.003, 255.0))
}

pub(crate) fn float() -> Color {
    tone(oklch(0.235, 0.006, 255.0), oklch(1.0, 0.0, 0.0))
}

pub(crate) fn hover() -> Color {
    if dark() { Color::WHITE.alpha(0.045) } else { Color::BLACK.alpha(0.040) }
}

pub(crate) fn selected() -> Color {
    if dark() { Color::WHITE.alpha(0.085) } else { Color::BLACK.alpha(0.070) }
}

pub(crate) fn line() -> Color {
    if dark() { Color::WHITE.alpha(0.075) } else { Color::BLACK.alpha(0.085) }
}

pub(crate) fn ink() -> Color {
    tone(oklch(0.950, 0.003, 255.0), oklch(0.215, 0.006, 255.0))
}

pub(crate) fn ink2() -> Color {
    tone(oklch(0.745, 0.008, 255.0), oklch(0.450, 0.010, 255.0))
}

pub(crate) fn ink3() -> Color {
    tone(oklch(0.590, 0.008, 255.0), oklch(0.565, 0.010, 255.0))
}

pub(crate) fn you() -> Color {
    tone(oklch(0.800, 0.140, 70.0), oklch(0.600, 0.150, 60.0))
}

pub(crate) fn fail() -> Color {
    tone(oklch(0.700, 0.170, 25.0), oklch(0.550, 0.190, 25.0))
}

pub(crate) fn focus() -> Color {
    tone(oklch(0.820, 0.030, 255.0), oklch(0.400, 0.030, 255.0))
}

pub(crate) fn float_shadow() -> Color {
    Color::BLACK.alpha(if dark() { 0.35 } else { 0.12 })
}

pub(crate) fn pill(words: impl Into<String>, color: Color, k: &Kit) -> El {
    row().h(k.text_size(16.0)).px(5.0).radius(4.0).items_center().fill(raised()).child(text(words.into()).font(k.text(CAPTION_STRONG)).color(color))
}

pub(crate) fn lead_pill(k: &Kit) -> El {
    pill("Lead", ink2(), k).key("lead-pill")
}

pub(crate) fn state_glyph(state: Tone) -> El {
    let dot = |size: f32, color: Color| el().size(size, size).radius(size / 2.0).fill(color);
    let mark = match state {
        Tone::Working => Some(dot(6.0, ink2())),
        Tone::NeedsYou => Some(dot(7.0, you())),
        Tone::Trouble => Some(rune::icon(&crate::icons::CLOSE, 10.0).color(fail())),
        Tone::Done | Tone::Quiet => None,
    };
    col().size(14.0, 14.0).items_center().justify_center().children(mark)
}

pub(crate) fn segment(key: impl Into<String>, words: impl Into<String>, chosen: bool, k: &Kit) -> El {
    let words = words.into();
    let seg = row().key(key.into()).px(8.0).py(4.0).radius(6.0).items_center().gap(4.0).role("tab").label(words.clone()).child(text(words).font(k.text(META)).color(if chosen { ink() } else { ink2() }));
    if chosen { seg.fill(selected()) } else { seg.hover(hover()) }
}

pub(crate) fn skeleton(lines: usize, k: &Kit) -> El {
    let widths = [0.92, 0.84, 0.97, 0.6, 0.88, 0.72];
    col().w_full().gap(10.0).children((0..lines).map(|i| {
        let w = widths[i % widths.len()];
        row().w_full().child(el().w(COLUMN * w).max_w(COLUMN).shrink().h(k.text_size(12.0)).radius(4.0).fill(raised()))
    }))
}
