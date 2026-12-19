use rune::{Color, TextStyle, oklch};

pub const META: TextStyle = TextStyle::new(12.0, 450.0);
pub const META_STRONG: TextStyle = TextStyle::new(12.0, 600.0);
pub const BODY: TextStyle = TextStyle::new(13.5, 430.0);
pub const BODY_STRONG: TextStyle = TextStyle::new(13.5, 600.0);
pub const TITLE: TextStyle = TextStyle::new(15.0, 620.0);

pub const SIDE_WIDTH: f32 = 180.0;
pub const ROW_HEIGHT: f32 = 30.0;
pub const GUTTER: f32 = 32.0;
pub const CARD_RADIUS: f32 = 10.0;
pub const ROW_RADIUS: f32 = 6.0;

fn dark() -> bool {
    crate::theme::paint().dark
}

fn pick(dark_value: Color, light_value: Color) -> Color {
    if dark() { dark_value } else { light_value }
}

pub fn ground() -> Color {
    pick(oklch(0.170, 0.004, 255.0), oklch(0.992, 0.002, 255.0))
}

pub fn side() -> Color {
    pick(oklch(0.150, 0.004, 255.0), oklch(0.962, 0.003, 255.0))
}

pub fn raised() -> Color {
    pick(oklch(0.212, 0.005, 255.0), oklch(0.968, 0.003, 255.0))
}

pub fn hover() -> Color {
    pick(Color::WHITE.alpha(0.045), Color::BLACK.alpha(0.040))
}

pub fn selected() -> Color {
    pick(Color::WHITE.alpha(0.085), Color::BLACK.alpha(0.070))
}

pub fn line() -> Color {
    pick(Color::WHITE.alpha(0.075), Color::BLACK.alpha(0.085))
}

pub fn ink() -> Color {
    pick(oklch(0.950, 0.003, 255.0), oklch(0.215, 0.006, 255.0))
}

pub fn ink2() -> Color {
    pick(oklch(0.745, 0.008, 255.0), oklch(0.450, 0.010, 255.0))
}

pub fn ink3() -> Color {
    pick(oklch(0.590, 0.008, 255.0), oklch(0.565, 0.010, 255.0))
}

pub fn you() -> Color {
    pick(oklch(0.800, 0.140, 70.0), oklch(0.600, 0.150, 60.0))
}

pub fn fail() -> Color {
    pick(oklch(0.700, 0.170, 25.0), oklch(0.550, 0.190, 25.0))
}
