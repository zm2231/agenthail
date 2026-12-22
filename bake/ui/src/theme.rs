use std::cell::Cell;

use rune::{Anim, Color, Curve, Easing, Shadow, Spring, TextStyle, oklch};
use rune_kit::KitTheme;

use crate::page::{Metrics, TypeScale};

const DESKTOP: TypeScale = Metrics::DESKTOP.ty;

pub const CAPTION: TextStyle = DESKTOP.caption;
pub const META: TextStyle = DESKTOP.meta;
pub const BODY: TextStyle = DESKTOP.body;
pub const BODY_STRONG: TextStyle = DESKTOP.body_strong;
pub const TITLE: TextStyle = DESKTOP.title;
pub const PAGE: TextStyle = DESKTOP.page;
pub const READ: TextStyle = DESKTOP.read;

pub mod space {
    pub const S2: f32 = 2.0;
    pub const S4: f32 = 4.0;
    pub const S8: f32 = 8.0;
    pub const S12: f32 = 12.0;
    pub const S16: f32 = 16.0;
    pub const S24: f32 = 24.0;
    pub const S32: f32 = 32.0;
    pub const S48: f32 = 48.0;
}

pub mod radius {
    pub const PILL: f32 = 4.0;
    pub const CONTROL: f32 = 6.0;
    pub const CARD: f32 = 10.0;
}

pub const SPRING: Spring = Spring::new(0.32, 0.08);
pub const FADE: Anim = Anim::new(Curve::tween(0.16, Easing::EASE_OUT));
pub const PULSE_SECS: f32 = 1.5;
pub const PULSE_HZ: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paint {
    pub dark: bool,
    pub increased: bool,
    pub ground: Color,
    pub side: Color,
    pub raised: Color,
    pub float: Color,
    pub pane: Color,
    pub glass: Color,
    pub hover: Color,
    pub selected: Color,
    pub line: Color,
    pub ink: Color,
    pub ink2: Color,
    pub ink3: Color,
    pub working: Color,
    pub accent: Color,
    pub on_accent: Color,
    pub you: Color,
    pub you_fill: Color,
    pub you_wash: Color,
    pub fail: Color,
    pub pass: Color,
    pub edge: Color,
    pub blur: f32,
}

const GRAPHITE: f32 = 255.0;
const AMBER: (f32, f32, f32) = (0.80, 0.14, 70.0);

impl Paint {
    pub fn dark() -> Paint {
        let you = oklch(AMBER.0, AMBER.1, AMBER.2);
        Paint {
            dark: true,
            increased: false,
            ground: oklch(0.170, 0.004, GRAPHITE),
            side: oklch(0.150, 0.004, GRAPHITE),
            raised: oklch(0.212, 0.005, GRAPHITE),
            float: oklch(0.235, 0.006, GRAPHITE),
            pane: oklch(0.170, 0.004, GRAPHITE),
            glass: oklch(0.212, 0.005, GRAPHITE),
            hover: Color::WHITE.alpha(0.045),
            selected: Color::WHITE.alpha(0.085),
            line: Color::WHITE.alpha(0.075),
            ink: oklch(0.950, 0.003, GRAPHITE),
            ink2: oklch(0.745, 0.008, GRAPHITE),
            ink3: oklch(0.590, 0.008, GRAPHITE),
            working: oklch(0.745, 0.008, GRAPHITE),
            accent: oklch(0.820, 0.030, GRAPHITE),
            on_accent: oklch(0.170, 0.004, GRAPHITE),
            you,
            you_fill: you,
            you_wash: you.alpha(0.09),
            fail: oklch(0.700, 0.170, 25.0),
            pass: oklch(0.760, 0.120, 155.0),
            edge: Color::WHITE.alpha(0.07),
            blur: 22.0,
        }
    }

    #[cfg(any(test, feature = "probe"))]
    pub fn light() -> Paint {
        Paint::plain_light().map(crate::cream::cream)
    }

    pub fn plain_light() -> Paint {
        let you = oklch(0.550, 0.150, 60.0);
        Paint {
            dark: false,
            increased: false,
            ground: oklch(0.992, 0.002, GRAPHITE),
            side: oklch(0.962, 0.003, GRAPHITE),
            raised: oklch(0.968, 0.003, GRAPHITE),
            float: oklch(1.0, 0.0, 0.0),
            pane: oklch(0.992, 0.002, GRAPHITE),
            glass: oklch(0.968, 0.003, GRAPHITE),
            hover: Color::BLACK.alpha(0.040),
            selected: Color::BLACK.alpha(0.070),
            line: Color::BLACK.alpha(0.085),
            ink: oklch(0.215, 0.006, GRAPHITE),
            ink2: oklch(0.450, 0.010, GRAPHITE),
            ink3: oklch(0.540, 0.010, GRAPHITE),
            working: oklch(0.450, 0.010, GRAPHITE),
            accent: oklch(0.400, 0.030, GRAPHITE),
            on_accent: oklch(1.0, 0.0, 0.0),
            you,
            you_fill: oklch(AMBER.0, AMBER.1, AMBER.2),
            you_wash: you.alpha(0.06),
            fail: oklch(0.550, 0.190, 25.0),
            pass: oklch(0.520, 0.130, 155.0),
            edge: Color::BLACK.alpha(0.09),
            blur: 0.0,
        }
    }

    pub fn map(self, f: impl Fn(Color) -> Color) -> Paint {
        Paint {
            ground: f(self.ground),
            side: f(self.side),
            raised: f(self.raised),
            float: f(self.float),
            pane: f(self.pane),
            glass: f(self.glass),
            hover: f(self.hover),
            selected: f(self.selected),
            line: f(self.line),
            ink: f(self.ink),
            ink2: f(self.ink2),
            ink3: f(self.ink3),
            working: f(self.working),
            accent: f(self.accent),
            on_accent: f(self.on_accent),
            you: f(self.you),
            you_fill: f(self.you_fill),
            you_wash: f(self.you_wash),
            fail: f(self.fail),
            pass: f(self.pass),
            edge: f(self.edge),
            ..self
        }
    }
}

#[derive(Clone)]
pub struct Themes {
    pub main: KitTheme,
    pub chrome: KitTheme,
}

thread_local! {
    static PAINT: Cell<Paint> = Cell::new(Paint::dark());
    static PAINT_KEY: Cell<u64> = Cell::new(key_of(&Paint::dark()));
}

pub fn set(paint: Paint) {
    PAINT_KEY.set(key_of(&paint));
    PAINT.set(paint);
}

pub fn paint() -> Paint {
    PAINT.get()
}

pub fn ground() -> Color {
    paint().ground
}

pub fn glass() -> Color {
    paint().glass
}

pub fn glass_edge() -> Option<Color> {
    let p = paint();
    (p.glass.a < 1.0).then_some(p.edge)
}

pub fn raised() -> Color {
    paint().raised
}

pub fn hover() -> Color {
    paint().hover
}

pub fn selected() -> Color {
    paint().selected
}

pub fn line() -> Color {
    paint().line
}

pub fn ink() -> Color {
    paint().ink
}

pub fn ink2() -> Color {
    paint().ink2
}

pub fn ink3() -> Color {
    paint().ink3
}

pub fn you() -> Color {
    paint().you
}

pub fn working() -> Color {
    paint().working
}

pub fn accent() -> Color {
    paint().accent
}

pub fn on_accent() -> Color {
    paint().on_accent
}

fn ratio(a: f32, b: f32) -> f32 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

pub fn readable_on(fill: Color) -> Color {
    let l = fill.luminance();
    if ratio(l, 1.0) >= ratio(l, 0.0) { Color::WHITE } else { Color::BLACK }
}

pub fn mark_on(fill: Color) -> Color {
    if ratio(fill.luminance(), 1.0) >= 3.0 { Color::WHITE } else { Color::BLACK }
}

pub fn you_wash() -> Color {
    paint().you_wash
}

pub fn fail() -> Color {
    paint().fail
}

pub fn pass() -> Color {
    paint().pass
}

pub fn on_you() -> Color {
    oklch(0.170, 0.004, GRAPHITE)
}

pub fn float_shadow(dark: bool) -> Shadow {
    Shadow { x: 0.0, y: 8.0, blur: 24.0, spread: 0.0, color: Color::BLACK.alpha(if dark { 0.35 } else { 0.12 }), inset: false }
}

pub fn hue_for(name: &str) -> f32 {
    let h = name.bytes().fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
    (h % 360) as f32
}

pub fn tone(alpha: f32) -> Color {
    if paint().dark { Color::WHITE.alpha(alpha) } else { Color::BLACK.alpha(alpha * 0.9) }
}

pub fn paint_key() -> u64 {
    PAINT_KEY.get()
}

fn key_of(p: &Paint) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (p.dark, p.increased, p.ground, p.side, p.raised, p.float, p.hover, p.selected, p.line, p.ink, p.ink2, p.ink3).hash(&mut h);
    (p.working, p.accent, p.on_accent, p.you, p.you_fill, p.you_wash, p.fail, p.pass, p.edge, p.blur.to_bits(), p.pane, p.glass).hash(&mut h);
    h.finish()
}
