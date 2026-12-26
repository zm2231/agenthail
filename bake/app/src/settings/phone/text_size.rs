use rune::{El, col, row, text};
use rune_kit::{Kit, Slider};

use super::super::parts::{self, Blocks, section};
use super::super::{Prefs, explain};
use crate::ui::text_size;
use agenthail_ui::theme::{self, BODY, META, space};

const DRAFT: &str = "text.scale";
const RANGE: (f32, f32) = (0.8, 1.6);
const STEP: f32 = 0.05;
const SAMPLE: &str = "The import test passes now. Shall I open the pull request?";
const LETTER: f32 = 24.0;

pub fn percent(scale: f32) -> String {
    format!("{}%", (scale * 100.0).round() as i32)
}

fn picked(value: f32) -> f32 {
    ((value / STEP).round() * STEP).clamp(RANGE.0, RANGE.1)
}

fn sample(scale: f32, k: &Kit) -> El {
    let mut font = k.text(BODY);
    let by = scale / text_size::now();
    (font.size, font.line_height) = (font.size * by, font.line_height * by);
    col().w_full().px(space::S16).py(space::S16).child(text(SAMPLE).key("text-size-sample").font(font).color(theme::ink()).wrap())
}

fn slider(scale: f32, k: &Kit) -> El {
    let letter = |size| row().w(LETTER).shrink_by(0.0).justify_center().a11y_hidden().child(text("A").font(rune::TextStyle { size, line_height: 0.0, ..k.text(BODY) }).color(theme::ink2()));
    let slide = Slider::new("settings-text-size", scale)
        .range(RANGE.0..=RANGE.1)
        .step(STEP)
        .label("Text size")
        .hide_label()
        .width((parts::page_room() - agenthail_ui::form::beside_clock() - 2.0 * (LETTER + space::S12)).max(LETTER))
        .on_change(|s: &mut Prefs, value, done| {
            let scale = picked(value);
            if done {
                s.appearance.drafts.remove(DRAFT);
                text_size::choose(scale);
            } else {
                s.appearance.drafts.insert(DRAFT, scale);
            }
        })
        .on_cancel(|s: &mut Prefs| {
            s.appearance.drafts.remove(DRAFT);
        })
        .build(k)
        .touch_drag_axis(true);
    row().w_full().min_h(agenthail_ui::form::TARGET).px(space::S16).gap(space::S12).items_center().child(letter(13.0)).child(slide).child(letter(21.0))
}

fn note(k: &Kit) -> El {
    let shown = !feed::notice::shared().hidden;
    let label = "Show the note in terminal chats";
    let flip = parts::switch("turn-notice", label, shown, false, |_: &mut Prefs| {
        feed::notice::change(|n| n.set_shown(n.hidden));
        agenthail_ui::wake::poke();
    }, k);
    section("Message box", vec![parts::line(label, None, flip, k)], Some("In a chat that runs in a terminal, a line above the message box says that what you write arrives as a note, not as your own turn.".into()), k)
}

pub fn page(s: &Prefs, k: &Kit) -> Blocks {
    let scale = s.appearance.drafts.get(DRAFT).copied().unwrap_or_else(text_size::now);
    let foot = if text_size::unsaved() { format!("{} on this phone. {} hasn't saved it yet; this phone keeps trying.", percent(scale), crate::pairing::here()) } else { format!("{} on this phone.", percent(scale)) };
    let first = section("", vec![slider(scale, k), sample(scale, k)], Some(foot), k);
    let problem = text_size::problem().map(|f| parts::wrapped(text(format!("Couldn't save the text size: {}", explain(s, &f).message)).font(k.text(META)).color(theme::fail())));
    Blocks::new(Some(first), problem.into_iter().chain([note(k)]).collect())
}
