use rune::{Color, Cursor, Drag, El, Phase, Spring, Tx, col, el, row};
use rune_kit::Kit;
use rune_kit::shell::toolbar_height;

use agenthail_ui::page::Detail;
use crate::App;

// rune-kit's Toolbar pads its band's trailing end by this much.
pub const BAND_END: f32 = 12.0;
const GRIP: f32 = 6.0;
const STEP: f32 = 8.0;

pub struct Docked {
    pub row: El,
    pub head: El,
}

fn shown(s: &App) -> f32 {
    s.ov.inspector.shown_width()
}

pub fn dock(s: &App, main: El, detail: Detail, spring: Spring, clear: f32, k: &Kit) -> Docked {
    let open = s.ov.inspector.is_open();
    let width = s.ov.inspector.width();
    let line = agenthail_ui::theme::paint().edge;
    let edge = |e: El| if open { e.border_sides([0.0, 0.0, 0.0, 1.0], line) } else { e };
    let mut slot = el()
        .key("inspector-pane")
        .role("region")
        .label("Inspector")
        .w(shown(s))
        .h_full()
        .shrink_by(0.0)
        .motion(spring)
        .clip_soft(0.0)
        .child(col().key("pane-content").w(width).h_full().pin(Some(0.0), Some(0.0), None, Some(0.0)).child(detail.body.w_full().h_full()));
    if open {
        slot = edge(slot);
    } else {
        slot = slot.a11y_hidden();
    }
    if open || s.ov.chosen.inspector.held() {
        slot = slot.child(grip(s));
    }
    let head = edge(
        row()
            .key("inspector-head")
            .w((shown(s) - BAND_END).max(0.0))
            .h(toolbar_height(k))
            .shrink_by(0.0)
            .motion(spring)
            .clip_soft(0.0)
            .items_center()
            .child(row().w((width - BAND_END - clear).max(0.0)).h_full().items_center().child(detail.head.w_full())),
    );
    let head = if open { head } else { head.a11y_hidden() };
    let row = row().key("main-row").w_full().h_full().min_h(0.0).child(col().key("main-detail").grow(1.0).min_w(0.0).h_full().child(main)).child(slot);
    Docked { row, head }
}

fn grip(s: &App) -> El {
    let p = &s.ov.inspector;
    el().key("inspector-grip")
        .role("separator")
        .label("Resize inspector")
        .range_value(f64::from(p.width()), f64::from(p.min_width()), f64::from(p.max_width()))
        .range_step(f64::from(STEP))
        .w(GRIP)
        .pin(Some(-GRIP / 2.0), Some(0.0), None, Some(0.0))
        .cursor(Cursor::ResizeColumn)
        .fill(Color::TRANSPARENT)
        .opacity(0.02)
        .on_drag(|s: &mut App, d: &mut Drag, tx: &mut Tx| match d.phase {
            Phase::Down => {
                d.data = s.ov.inspector.width();
                s.ov.chosen.inspector.hold(true);
            }
            Phase::Move => {
                s.ov.inspector.drag_to(d.data - d.dx);
                tx.instant();
            }
            Phase::Up => {
                if d.cancelled() {
                    s.ov.inspector.set_open(true);
                    s.ov.inspector.set_width(d.data);
                }
                s.ov.chosen.inspector.hold(false);
            }
        })
        .on_double_press(|s: &mut App| s.ov.inspector.reset_width())
        .on_step(|s: &mut App, steps: i32, _: &mut Tx| {
            let w = s.ov.inspector.width() + steps as f32 * STEP;
            s.ov.inspector.set_width(w);
        })
        .on_set_value(|s: &mut App, value: f64, _: &mut Tx| s.ov.inspector.set_width(value as f32))
}
