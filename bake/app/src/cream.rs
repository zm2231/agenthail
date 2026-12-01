use rune::{Color, oklch};
use rune_kit::{Kit, StateColors, TextRole, TextRoles};

const PAPER: (f32, f32, f32) = (0.984, 0.003, 80.0);
const GREY: f32 = 0.4;
const PANE: [u8; 3] = [0xff, 0xfe, 0xfc];
const SIDEBAR: ([u8; 3], [u8; 3]) = ([0xfa, 0xfa, 0xfa], [0xf6, 0xf5, 0xf3]);

fn paper() -> Color {
    oklch(PAPER.0, PAPER.1, PAPER.2)
}

fn luminance(c: Color) -> f32 {
    0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b
}

fn hex(c: [u8; 3]) -> f32 {
    let lin = |v: u8| {
        let x = v as f32 / 255.0;
        if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

fn ink_scale() -> f32 {
    (hex(SIDEBAR.1) + 0.05) / (hex(SIDEBAR.0) + 0.05)
}

fn lift(y: f32) -> f32 {
    let (from, to, top) = (hex(SIDEBAR.0), hex(SIDEBAR.1), hex(PANE));
    if y <= from { (ink_scale() * (y + 0.05) - 0.05).max(0.0) } else { to + (y - from) * (top - to) / (1.0 - from) }
}

pub fn cream(c: Color) -> Color {
    let p = paper();
    let (r, g, b) = if c.a < 1.0 {
        let lower = |x: f32| (ink_scale() * (x + 0.05) - 0.05).max(0.0);
        (lower(c.r), lower(c.g), lower(c.b))
    } else {
        let y = luminance(c);
        let s = if y > 0.0 { lift(y) / y } else { 0.0 };
        (c.r * s, c.g * s, c.b * s)
    };
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let shown = |x: f32| x.max(0.0).powf(1.0 / 2.2);
    let (sr, sg, sb) = (shown(r), shown(g), shown(b));
    let (hi, lo) = (sr.max(sg).max(sb), sr.min(sg).min(sb));
    let grey = if hi <= 0.0 { 1.0 } else { (1.0 - (hi - lo) / hi / GREY).clamp(0.0, 1.0) };
    if y <= 0.0 || grey <= 0.0 {
        return Color { r, g, b, a: c.a };
    }
    let w = luminance(p);
    let blend = |x: f32, t: f32| x + grey * (y * t / w - x);
    Color { r: blend(r, p.r).min(1.0), g: blend(g, p.g).min(1.0), b: blend(b, p.b).min(1.0), a: c.a }
}

pub fn inset() -> Color {
    let y = (hex(SIDEBAR.0) + 1.0) / 2.0;
    cream(Color { r: y, g: y, b: y, a: 1.0 })
}

pub fn roles(mut r: TextRoles) -> TextRoles {
    for role in TextRole::ALL {
        r.set(role, cream(r.get(role)));
    }
    r
}

fn state(s: &mut StateColors) {
    for c in [&mut s.bg, &mut s.fg, &mut s.border, &mut s.icon] {
        *c = cream(*c);
    }
}

pub fn kit(k: &mut Kit) {
    let c = &mut k.c;
    for token in [
        &mut c.page, &mut c.bg_base, &mut c.bg_deep, &mut c.layer_01, &mut c.layer_02, &mut c.layer_03, &mut c.layer_04,
        &mut c.bg_inverse, &mut c.bg_contrast, &mut c.bg_button_neutral, &mut c.bg_icon_button_contrast, &mut c.bg_accent,
        &mut c.text_base, &mut c.text_muted, &mut c.text_faint, &mut c.text_accent,
        &mut c.icon_base, &mut c.icon_muted, &mut c.icon_faint, &mut c.icon_accent,
        &mut c.border_muted, &mut c.border_base, &mut c.border_strong, &mut c.border_focus,
        &mut c.hover, &mut c.pressed, &mut c.scrim,
        &mut c.surface_base, &mut c.surface_weak, &mut c.surface_hover, &mut c.surface_raised, &mut c.surface_raised_base,
        &mut c.surface_raised_hover, &mut c.surface_float, &mut c.surface_disabled,
        &mut c.border_weak, &mut c.border_hover, &mut c.border_active, &mut c.border_disabled,
        &mut c.text_strong, &mut c.text_weak, &mut c.icon_weaker, &mut c.std_border, &mut c.std_icon, &mut c.std_icon_strong, &mut c.std_text,
    ] {
        *token = cream(*token);
    }
    for s in [&mut c.success, &mut c.warning, &mut c.danger, &mut c.info] {
        state(s);
    }
}

#[cfg(test)]
#[path = "cream_paint_tests.rs"]
mod tests;
