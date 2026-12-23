use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

pub const MEDIUM_FROM: f32 = 600.0;
pub const WIDE_FROM: f32 = 900.0;
pub const SHORT: f32 = 700.0;
pub const TARGET: f32 = 44.0;
const EDGE: f32 = 16.0;
const TOUCH_TEXT: f32 = 1.18;
const HOLES: usize = 4;
const NEAR: f32 = 64.0;
const FOOT_LEAST: f32 = 150.0;
const CENTRE_MIN: f32 = 560.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Form {
    #[default]
    Window,
    Compact,
    Medium,
    Wide,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fold {
    pub across: bool,
    pub from: f32,
    pub to: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shape {
    pub form: Form,
    pub size: (f32, f32),
    pub safe: [f32; 4],
    pub keyboard: f32,
    pub fold: Option<Fold>,
    pub holes: Holes,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Holes([[f32; 4]; HOLES]);

impl Holes {
    pub const NONE: Self = Self([[0.0; 4]; HOLES]);

    pub fn new(found: impl Iterator<Item = [f32; 4]>) -> Self {
        let mut holes = Self::NONE;
        for (place, hole) in holes.0.iter_mut().zip(found.filter(|h| h[2] > 0.0 && h[3] > 0.0)) {
            *place = hole;
        }
        holes
    }

    fn at_the_edges(self, width: f32) -> impl Iterator<Item = ([f32; 4], bool)> {
        self.0.into_iter().filter(|h| h[2] > 0.0).filter_map(move |h| match (h[0] <= NEAR, width - h[0] - h[2] <= NEAR) {
            (_, true) => Some((h, true)),
            (true, false) => Some((h, false)),
            _ => None,
        })
    }
}

static FOLLOWS: AtomicBool = AtomicBool::new(false);

thread_local! {
    static BANNER: Cell<f32> = const { Cell::new(0.0) };
    static SHAPE: Cell<Shape> = const { Cell::new(Shape { form: Form::Window, size: (0.0, 0.0), safe: [0.0; 4], keyboard: 0.0, fold: None, holes: Holes::NONE }) };
}

pub fn follow_width() {
    FOLLOWS.store(true, Ordering::Relaxed);
}

pub fn follows_width() -> bool {
    FOLLOWS.load(Ordering::Relaxed)
}

pub fn for_width(width: f32) -> Form {
    if width < MEDIUM_FROM {
        Form::Compact
    } else if width < WIDE_FROM {
        Form::Medium
    } else {
        Form::Wide
    }
}

pub fn banner(height: f32) {
    BANNER.set(height);
}

pub fn set(mut shape: Shape) {
    shape.safe[0] += BANNER.get();
    SHAPE.set(shape);
}

pub fn shape() -> Shape {
    SHAPE.get()
}

pub fn now() -> Form {
    shape().form
}

pub fn touch() -> bool {
    now() != Form::Window
}

pub fn short() -> bool {
    touch() && shape().size.1 < SHORT
}

pub fn one_page() -> bool {
    matches!(now(), Form::Compact | Form::Medium) || shape().fold.is_some()
}

pub fn compact() -> bool {
    now() == Form::Compact || shape().fold.is_some()
}

pub fn gutter(window: f32) -> f32 {
    if compact() { EDGE } else { window }
}

pub fn column() -> f32 {
    let Shape { form, size, safe, fold, .. } = shape();
    match (form, fold) {
        (Form::Window, _) => f32::INFINITY,
        (_, Some(Fold { across: false, from, to })) => (from - safe[3]).min(size.0 - to - safe[1]),
        _ => size.0 - safe[1] - safe[3],
    }
}

pub fn key() -> (Form, u32, u32, bool) {
    (now(), column().to_bits(), beside_clock().to_bits(), shape().fold.is_some())
}

pub fn target(height: f32) -> f32 {
    if touch() { height.max(TARGET) } else { height }
}

pub fn centre_min() -> f32 {
    if touch() { CENTRE_MIN } else { crate::page::metrics().centre_min }
}

pub fn foot() -> f32 {
    let shape = shape();
    if matches!(shape.form, Form::Compact | Form::Medium) && shape.keyboard == 0.0 && shape.fold.is_none() { (shape.safe[2] - 12.0).max(0.0) } else { 0.0 }
}

pub fn beside_holes(from: f32, to: f32) -> (f32, f32) {
    let shape = shape();
    let width = shape.size.0;
    let (start, end) = shape.holes.at_the_edges(width).filter(|(h, _)| h[1] < to && h[1] + h[3] > from).fold((0.0, 0.0), |(start, end), (h, trailing)| {
        if trailing { (start, f32::max(end, width - h[0])) } else { (f32::max(start, h[0] + h[2]), end) }
    });
    (f32::max(start - shape.safe[3], 0.0), f32::max(end - shape.safe[1], 0.0))
}

pub fn clock_column() -> f32 {
    let shape = shape();
    if shape.form != Form::Window && shape.holes.at_the_edges(shape.size.0).any(|(_, trailing)| trailing) { shape.safe[1] } else { 0.0 }
}

pub fn beside_clock() -> f32 {
    let shape = shape();
    if shape.form == Form::Compact && shape.fold.is_none() { clock_column() } else { 0.0 }
}

pub fn clock_bottom() -> f32 {
    let shape = shape();
    if beside_clock() <= 0.0 {
        return 0.0;
    }
    shape.holes.at_the_edges(shape.size.0).filter(|(_, trailing)| *trailing).map(|(h, _)| h[1] + h[3]).fold(0.0, f32::max)
}

pub fn foot_room() -> Option<f32> {
    let shape = shape();
    if beside_clock() <= 0.0 {
        return None;
    }
    let under = shape.holes.at_the_edges(shape.size.0).map(|(h, _)| h[1] + h[3]).reduce(f32::max)?;
    Some(shape.size.1 - shape.keyboard - under).filter(|room| *room >= FOOT_LEAST)
}

pub fn foot_width() -> Option<f32> {
    foot_room().map(|_| column() + beside_clock())
}

pub fn text_scale() -> f32 {
    if touch() { TOUCH_TEXT } else { 1.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLOCK: [f32; 4] = [382.0, 0.0, 84.0, 174.0];
    const CAMERA: [f32; 4] = [400.0, 29.0, 37.0, 37.0];

    fn cover(keyboard: f32) -> Shape {
        Shape { form: Form::Compact, size: (466.0, 678.0), safe: [0.0, 84.0, 34.0, 0.0], keyboard, fold: None, holes: Holes::new([CAMERA, CLOCK].into_iter()) }
    }

    #[test]
    fn the_foot_of_a_page_uses_the_width_below_the_clock() {
        set(cover(0.0));
        assert_eq!((column(), foot_width(), foot_room()), (382.0, Some(466.0), Some(504.0)));
        set(cover(340.0));
        assert_eq!((foot_width(), foot_room()), (Some(466.0), Some(164.0)));
        assert_eq!(beside_clock(), 84.0);
        set(cover(400.0));
        assert_eq!(foot_width(), None, "too little is left between the clock and the keyboard");
        assert_eq!(beside_clock(), 84.0, "a page still scrolls from beside the clock");
        set(Shape { form: Form::Wide, size: (951.0, 669.0), holes: Holes::new([[867.0, 0.0, 84.0, 174.0]].into_iter()), ..cover(0.0) });
        assert_eq!(foot_width(), None, "a page beside the sidebar ends where its panel ends");
        assert_eq!(beside_clock(), 0.0);
        assert_eq!(clock_column(), 84.0, "an open phone keeps the column clear beside its page");
        set(Shape { holes: Holes::NONE, ..cover(0.0) });
        assert_eq!(foot_width(), None, "a side kept clear for a reason nobody names stays clear");
        assert_eq!(beside_clock(), 0.0);
        set(Shape { fold: Some(Fold { across: true, from: 330.0, to: 350.0 }), ..cover(0.0) });
        assert_eq!(foot_width(), None);
    }

    #[test]
    fn a_bar_stops_short_of_a_camera_at_either_end_and_ignores_one_it_does_not_meet() {
        let wide = |hole| Shape { form: Form::Wide, size: (951.0, 669.0), safe: [20.0, 0.0, 20.0, 0.0], holes: Holes::new([hole].into_iter()), ..Shape::default() };
        set(wide([884.0, 29.0, 37.0, 37.0]));
        assert_eq!(beside_holes(20.0, 72.0), (0.0, 67.0));
        assert_eq!(beside_holes(72.0, 120.0), (0.0, 0.0));
        set(wide([30.0, 29.0, 37.0, 37.0]));
        assert_eq!(beside_holes(20.0, 72.0), (67.0, 0.0));
        set(wide([266.0, 0.0, 200.0, 82.0]));
        assert_eq!(beside_holes(20.0, 72.0), (0.0, 0.0));
    }

    #[test]
    fn the_width_alone_picks_the_form() {
        let picked = [390.0, 402.0, 466.0, 599.0, 600.0, 669.0, 899.0, 900.0, 951.0].map(for_width);
        assert_eq!(picked, [Form::Compact, Form::Compact, Form::Compact, Form::Compact, Form::Medium, Form::Medium, Form::Medium, Form::Wide, Form::Wide]);
    }
}
