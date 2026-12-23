use rune::{El, col, el, row, text};
use rune_kit::Kit;

use feed::derive::phase::PHASES;

use agenthail_ui::theme::{self, BODY, CAPTION, META, radius, space};
use crate::over::{Work, plain};
use crate::over::ui;
use crate::App;

const SEGMENT: (f32, f32) = (10.0, 3.0);
pub const TABULAR: &str = "'tnum' 1";

pub fn phase_meter(phase: Option<usize>, now: rune::Color, _k: &Kit) -> El {
    let mut r = row().gap(space::S2).items_center();
    let Some(phase) = phase else { return r };
    for i in 0..PHASES.len() {
        let color = match i.cmp(&phase) {
            std::cmp::Ordering::Less => theme::ink2(),
            std::cmp::Ordering::Equal => now,
            std::cmp::Ordering::Greater => theme::line(),
        };
        r = r.child(el().size(SEGMENT.0, SEGMENT.1).radius(2.0).fill(color));
    }
    r
}

pub fn work_row(s: &App, w: &Work, meter: bool, k: &Kit) -> El {
    let key = w.key();
    let whose = s.ov.d.whose_move(w);
    let step = ui::Step::of(s, w);
    let yours = step.yours;
    let now = step.color();
    let who = if yours { "Your move".to_string() } else if whose == "Anyone" { String::new() } else { ui::short_title(&whose, 22) };
    let (phase, label) = ui::mini_shown(w);
    let fit = format!("work-row-{}-{}", w.ledger_key(), w.id);
    let width = ui::fit_width(s, &fit);
    let title = plain(&w.text);
    let age = s.ov.d.ago(w.last_at());
    let lines = if meter && agenthail_ui::form::short() { 1 } else { 2 };
    let shows = (&key, phase, &label, yours, now, &who, &title, &age, width.map(f32::to_bits), k.text_size(1.0).to_bits(), lines, meter);
    agenthail_ui::rows::memo(fit.clone(), shows, || {
        let open = key.clone();
        let named = [title.as_str(), label.as_str(), who.as_str(), age.as_str()].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(", ");
        col()
            .key(fit.clone())
            .role("button")
            .label(named)
            .w_full()
            .min_w(0.0)
            .gap(space::S4)
            .px(space::S12)
            .py(space::S8)
            .radius(radius::CONTROL)
            .fill(theme::raised())
            .hover(theme::hover())
            .on_press(move |s: &mut App| crate::over::nav::go(s, agenthail_ui::nav::Route::Work { key: open.clone() }))
            .child(ui::fitted(&fit, &title, width, BODY, theme::ink(), lines, k).a11y_hidden())
            .child(
                row()
                    .w_full()
                    .gap(space::S8)
                    .items_center()
                    .children(meter.then(|| phase_meter(phase, now, k)))
                    .child(text(label.clone()).font(k.text(META)).color(theme::ink2()))
                    .child(ui::spacer())
                    .child(text(who.clone()).font(k.text(META)).color(if yours { theme::you() } else { theme::ink3() }).truncate().shrink().min_w(0.0))
                    .child(text(age.clone()).font(k.text(CAPTION.features(TABULAR))).color(theme::ink3()))
                    .a11y_hidden(),
            )
    })
}
