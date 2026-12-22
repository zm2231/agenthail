use rune::Color;
pub use rune_kit::over;
use rune_kit::{Kit, legible_on_all};

use crate::text_roles::Roles;

use crate::theme::Paint;

pub type Backdrops = [Color; 3];

pub fn faint_floor(increased: bool) -> f32 {
    if increased { 4.5 } else { 3.0 }
}

#[cfg(any(test, feature = "probe"))]
pub fn contrast(a: Color, b: Color) -> f32 {
    let (a, b) = (a.luminance(), b.luminance());
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(any(test, feature = "probe"))]
pub fn reads(color: Color, surfaces: &[Color], min: f32) -> bool {
    surfaces.iter().all(|&s| contrast(over(color, s), s) >= min)
}

#[cfg(any(test, feature = "probe"))]
pub fn fits(color: Color, surfaces: &[Color], min: f32) -> bool {
    let l = color.luminance();
    let side = surfaces.iter().all(|s| l <= s.luminance()) || surfaces.iter().all(|s| l >= s.luminance());
    side && reads(color, surfaces, min)
}

pub fn held(color: Color, surfaces: &[Color], min: f32) -> Color {
    if surfaces.is_empty() {
        return color;
    }
    let lum = surfaces.iter().map(|s| s.luminance());
    let (lo, hi) = (lum.clone().fold(f32::INFINITY, f32::min), lum.fold(0.0, f32::max));
    let (under, above) = ((lo + 0.05) / 0.05, 1.05 / (hi + 0.05));
    if under.max(above) < min {
        return if under >= above { Color::BLACK } else { Color::WHITE };
    }
    legible_on_all(color, surfaces, min)
}

pub fn surfaces(paint: &Paint, floors: &[Color]) -> Vec<Color> {
    floors.iter().flat_map(|&f| [f, over(paint.ground, f), over(paint.pane, f), over(paint.raised, f), over(paint.float, f), over(paint.glass, f)]).collect()
}

pub fn hold_paint(paint: &mut Paint, roles: &mut Roles, floors: &[Color], body: f32, increased: bool) {
    let on = surfaces(paint, floors);
    for c in [&mut paint.ink, &mut paint.ink2, &mut paint.you, &mut paint.fail, &mut paint.pass] {
        *c = held(*c, &on, body);
    }
    paint.ink3 = held(paint.ink3, &on, faint_floor(increased));
    let follows = paint.working == paint.accent;
    paint.accent = held(paint.accent, &on, body);
    paint.working = if follows { paint.accent } else { held(paint.working, &on, faint_floor(increased)) };
    paint.on_accent = crate::theme::readable_on(paint.accent);
    *roles = roles.map(|c| held(c, &on, body));
}

fn kit_surfaces(k: &Kit, behind: Color) -> [Color; 3] {
    let deep = over(k.c.bg_deep, behind);
    [over(k.c.bg_base, deep), deep, over(k.c.layer_01, deep)]
}

pub fn hold_kit(mut k: Kit, increased: bool, behinds: Backdrops) -> Kit {
    let all: Vec<Color> = behinds.iter().flat_map(|&b| kit_surfaces(&k, b)).collect();
    let (body, faint) = if increased { (7.0, 4.5) } else { (4.5, 3.0) };
    let c = &mut k.c;
    for token in [&mut c.text_strong, &mut c.text_base, &mut c.text_weak, &mut c.text_muted, &mut c.text_accent] {
        *token = held(*token, &all, body);
    }
    c.text_faint = held(c.text_faint, &all, faint);
    (c.icon_accent, c.icon_muted, c.icon_faint) = (c.text_accent, c.text_muted, c.text_faint);
    let roles = Roles::of(&k).map(|c| held(c, &all, body));
    k.roles = roles.kit();
    k.c.warning.fg = roles.needs_attention;
    k.c.danger.fg = roles.error;
    k
}
