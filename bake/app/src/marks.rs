use feed::catalog::Session;
use rune::{Cycle, DotCycle, DotCycleDot, El, Icon, TextStyle, el, icon, oklch, row, text};
use rune_kit::Kit;

use agenthail_ui::{icons, theme};

const LETTER: TextStyle = TextStyle::new(11.0, 600.0).lh(14.0);
const TILE: f32 = 18.0;
const TILE_RADIUS: f32 = 5.0;
const TILE_BLEED: f32 = 2.0;
const SLOT: f32 = 14.0;

const WORKING: f32 = 6.0;

const PULSE: Cycle = Cycle { period: theme::PULSE_SECS, phase: 0.0, stops: &[(0.0, 1.0), (0.5, 0.35), (1.0, 1.0)], still: 1.0, fps: theme::PULSE_HZ };

const WORKING_DOT: &[DotCycleDot] = &[DotCycleDot { x: 0.0, y: 0.0, size: WORKING, radius: WORKING / 2.0, still: 1.0, cycle: Some(PULSE) }];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mark {
    Working,
    YourMove,
    OnAgent,
    Queued,
    Failed,
}

impl Mark {
    pub fn of(x: &Session, busy: bool) -> Option<Mark> {
        let kind = x.display.kind.as_str();
        if x.archived {
            None
        } else if x.waits_on_person() || kind == "waiting" {
            Some(Mark::YourMove)
        } else if matches!(kind, "limited" | "stopped" | "unavailable") {
            Some(Mark::Failed)
        } else if busy || matches!(kind, "working" | "finishing") {
            Some(Mark::Working)
        } else if kind == "queued" {
            Some(Mark::Queued)
        } else if x.display.label.starts_with("Waiting on") {
            Some(Mark::OnAgent)
        } else {
            None
        }
    }
}

pub fn glyph(mark: Mark, k: &Kit) -> El {
    let dot = |d: f32| {
        let d = k.text_size(d);
        el().size(d, d).radius(d / 2.0)
    };
    let ink3 = theme::ink3();
    let shown = match mark {
        Mark::Working => {
            let side = k.text_size(WORKING);
            el().size(side, side).dot_cycle(DotCycle { view: WORKING, color: theme::working(), fps: theme::PULSE_HZ, dots: WORKING_DOT, essential: false })
        }
        Mark::YourMove => dot(7.0).fill(theme::you()),
        Mark::OnAgent => dot(7.0).border(1.5, ink3),
        Mark::Queued => row().gap(k.text_size(theme::space::S2)).child(dot(3.0).fill(ink3)).child(dot(3.0).fill(ink3)),
        Mark::Failed => icon(&icons::FAILED, k.text_size(SLOT)).color(theme::fail()),
    };
    let side = k.text_size(SLOT);
    row().key(format!("mark-{mark:?}")).size(side, side).center().child(shown).a11y_hidden()
}

pub fn kind_icon(surface: &str) -> &'static Icon {
    match surface {
        "claude" => &icons::KIND_CLAUDE,
        "codex" => &icons::KIND_CODEX,
        _ => &icons::KIND_OTHER,
    }
}

pub fn kind(surface: &str, k: &Kit) -> El {
    icon(kind_icon(surface), k.text_size(SLOT)).color(theme::ink3()).key("kind")
}

const TILE_TONE: (f32, f32) = (0.52, 0.13);

pub fn tile(k: &Kit) -> f32 {
    k.text_size(TILE - TILE_BLEED) + TILE_BLEED
}

pub fn monogram(name: &str, k: &Kit) -> El {
    let clean = name.trim_start_matches('@');
    let letter: String = clean.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
    let hue = theme::hue_for(clean);
    let side = tile(k);
    row().size(side, side).radius(side * TILE_RADIUS / TILE).center().fill(oklch(TILE_TONE.0, TILE_TONE.1, hue)).key("monogram").child(text(letter).font(k.text(LETTER)).color(rune::Color::WHITE))
}

#[cfg(test)]
#[path = "marks_tests.rs"]
mod tests;
