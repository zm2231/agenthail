use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

pub const MEDIUM_FROM: f32 = 600.0;
pub const WIDE_FROM: f32 = 900.0;
pub const TARGET: f32 = 44.0;
const EDGE: f32 = 16.0;
const TOUCH_TEXT: f32 = 1.18;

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
}

static FOLLOWS: AtomicBool = AtomicBool::new(false);

thread_local! {
    static SHAPE: Cell<Shape> = const { Cell::new(Shape { form: Form::Window, size: (0.0, 0.0), safe: [0.0; 4], keyboard: 0.0, fold: None }) };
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

pub fn set(shape: Shape) {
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

pub fn key() -> (Form, u32, bool) {
    (now(), column().to_bits(), shape().fold.is_some())
}

pub fn target(height: f32) -> f32 {
    if touch() { height.max(TARGET) } else { height }
}

pub fn foot() -> f32 {
    let shape = shape();
    if matches!(shape.form, Form::Compact | Form::Medium) && shape.keyboard == 0.0 && shape.fold.is_none() { (shape.safe[2] - 12.0).max(0.0) } else { 0.0 }
}

pub fn text_scale() -> f32 {
    if touch() { TOUCH_TEXT } else { 1.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_width_alone_picks_the_form() {
        let picked = [390.0, 402.0, 466.0, 599.0, 600.0, 669.0, 899.0, 900.0, 951.0].map(for_width);
        assert_eq!(picked, [Form::Compact, Form::Compact, Form::Compact, Form::Compact, Form::Medium, Form::Medium, Form::Medium, Form::Wide, Form::Wide]);
    }
}
