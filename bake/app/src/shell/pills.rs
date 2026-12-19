use rune::{Color, El, TextStyle, row, text};
use rune_kit::Kit;

use agenthail_ui::theme;

const HEIGHT: f32 = 16.0;
const PAD_X: f32 = 5.0;
const WORD: TextStyle = TextStyle { weight: 600.0, ..theme::CAPTION };

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Pill {
    Lead,
    Needs(usize),
    Badge(String),
}

impl Pill {
    fn words(&self) -> String {
        match self {
            Pill::Lead => "Lead".into(),
            Pill::Needs(n) => n.to_string(),
            Pill::Badge(b) => b.clone(),
        }
    }

    fn colors(&self) -> (Color, Color) {
        match self {
            Pill::Lead | Pill::Badge(_) => (theme::ink2(), theme::raised()),
            Pill::Needs(_) => (theme::on_you(), theme::paint().you_fill),
        }
    }

    fn key(&self) -> &'static str {
        match self {
            Pill::Lead => "pill-lead",
            Pill::Needs(_) => "pill-needs",
            Pill::Badge(_) => "pill-badge",
        }
    }
}

pub fn pill(p: &Pill, k: &Kit) -> El {
    let (ink, fill) = p.colors();
    row()
        .key(p.key())
        .h(k.text_size(HEIGHT))
        .min_w(k.text_size(HEIGHT))
        .px(PAD_X)
        .center()
        .radius(theme::radius::PILL)
        .fill(fill)
        .child(text(p.words()).font(k.text(WORD)).color(ink))
}
