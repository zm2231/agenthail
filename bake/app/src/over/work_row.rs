use rune::{El, col, el, row, text};
use rune_kit::Kit;

use agenthail_ui::theme::{self, BODY, CAPTION, META, radius, space};
use crate::over::{Work, plain};
use crate::over::ui;
use crate::App;

const SEGMENT: (f32, f32) = (10.0, 3.0);
pub const TABULAR: &str = "'tnum' 1";

pub fn phase_meter(phase: Option<usize>, count: usize, now: rune::Color, _k: &Kit) -> El {
    let mut r = row().gap(space::S2).items_center();
    let Some(phase) = phase else { return r };
    // More steps than six share the room six have.
    let wide = (SEGMENT.0 * 6.0 / count as f32).clamp(4.0, SEGMENT.0);
    for i in 0..count {
        let color = match i.cmp(&phase) {
            std::cmp::Ordering::Less => theme::ink2(),
            std::cmp::Ordering::Equal => now,
            std::cmp::Ordering::Greater => theme::line(),
        };
        r = r.child(el().size(wide, SEGMENT.1).radius(2.0).fill(color));
    }
    r
}

pub fn work_row(s: &App, w: &Work, meter: bool, k: &Kit) -> El {
    let key = w.key();
    let mut whose = s.ov.d.whose_move(w);
    let mut step = ui::Step::of(s, w);
    if !meter && step.yours && !crate::over::overview::in_your_move(s, &w.project).contains(&key) {
        step.yours = false;
        if w.assignee.as_deref() != Some(feed::ledger::PERSON) {
            whose = s.ov.d.worker(w);
        }
    }
    let yours = step.yours;
    let now = step.color();
    let project = s.ov.d.project(&w.project);
    let whose = match project {
        Some(p) if !meter && whose == p.lead_name => crate::over::overview::lead_name(s, p),
        _ => whose,
    };
    let shipped = !meter && w.state == "done";
    let whose = if shipped { s.ov.d.worker(w) } else { whose };
    let taken = meter || w.assignee.as_deref().is_some_and(|a| !a.trim().is_empty());
    let who = if yours { "Your move".to_string() } else if whose == "Anyone" || whose == "You" || !taken { String::new() } else { ui::short_title(&whose, 22) };
    let (phase, label) = ui::mini_shown(w);
    let (count, own_steps) = (w.shown_steps().count(), !w.steps.is_default());
    let label = if !meter && matches!(w.state.as_str(), "open" | "ready" | "done") { String::new() } else { label };
    let fit = format!("work-row-{}-{}", w.ledger_key(), w.id);
    let width = ui::fit_width(s, &fit);
    let title = plain(&w.text);
    let age = s.ov.d.ago(w.last_at());
    let lines = if meter { 2 } else { crate::over::overview::parts::title_lines(k) };
    let shows = (&key, (phase, count, own_steps), &label, yours, now, &who, &title, &age, width.map(f32::to_bits), k.text_size(1.0).to_bits(), lines, meter);
    agenthail_ui::rows::memo(s.chat().key(&fit), shows, || {
        let open = key.clone();
        let named = [title.as_str(), label.as_str(), who.as_str(), age.as_str()].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(", ");
        let second = meter || ![&label, &who, &age].iter().all(|t| t.is_empty());
        col()
            .key(fit.clone())
            .role("button")
            .label(named)
            .w_full()
            .min_w(0.0)
            .gap(space::S4)
            .px(if meter { space::S12 } else { space::S16 })
            .py(if meter { space::S8 } else { space::S12 })
            .radius(if meter { radius::CONTROL } else { radius::CARD })
            .fill(theme::raised())
            .hover(theme::hover())
            .on_press(move |s: &mut App| crate::over::nav::go(s, agenthail_ui::nav::Route::work(open.clone())))
            .child(ui::fitted(s, &fit, &title, width, BODY, theme::ink(), lines, k).a11y_hidden())
            .children(second.then(|| {
                row()
                    .w_full()
                    .gap(space::S8)
                    .items_center()
                    .children(meter.then(|| phase_meter(phase, count, now, k)))
                    .children((!label.is_empty()).then(|| {
                        let said = text(label.clone()).font(k.text(META)).color(theme::ink2());
                        if own_steps { said.truncate().shrink().min_w(0.0) } else { said }
                    }))
                    .child(ui::spacer())
                    .children((!who.is_empty()).then(|| text(who.clone()).font(k.text(META)).color(if yours { theme::you() } else { theme::ink3() }).truncate().shrink().min_w(0.0)))
                    .children((!age.is_empty()).then(|| text(age.clone()).font(k.text(CAPTION.features(TABULAR))).color(theme::ink3())))
                    .a11y_hidden()
            }))
    })
}
