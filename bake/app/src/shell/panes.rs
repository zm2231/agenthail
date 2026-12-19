use rune::El;
use rune_kit::shell::PaneState;

use crate::App;

pub const CENTRE_MIN: f32 = 640.0;
const WINDOW_WIDTH: &str = "window-width";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fit {
    chosen: Option<f32>,
    fitted: Option<f32>,
}

impl Fit {
    pub fn chosen(&self) -> Option<f32> {
        self.chosen
    }

    fn take(&mut self, p: &PaneState) -> f32 {
        let expected = self.fitted.or(self.chosen);
        if p.is_resizing() || expected.is_none_or(|w| (w - p.width()).abs() > 0.5) {
            self.chosen = Some(p.width());
        }
        self.chosen.unwrap_or(p.width())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Chosen {
    pub sidebar: Fit,
    pub inspector: Fit,
    pub now_side: Fit,
    pub now_rail: Fit,
}

fn apart_from_default(p: &PaneState, chosen: f32, target: f32) -> f32 {
    let default = p.default_width();
    if (target - default).abs() > 0.5 || (chosen - default).abs() <= 0.5 {
        return target;
    }
    if target - 1.0 >= p.min_width() { target - 1.0 } else { target + 1.0 }
}

pub fn fit_panes(window: f32, side: Option<(&mut PaneState, &mut Fit)>, rail: Option<(&mut PaneState, &mut Fit)>) {
    let mut panes: Vec<(&mut PaneState, &mut Fit, f32)> = [rail, side]
        .into_iter()
        .flatten()
        .map(|(p, fit)| {
            let w = fit.take(p);
            (p, fit, w)
        })
        .collect();
    let mut over = panes.iter().filter(|(p, _, _)| p.is_open()).map(|(_, _, w)| *w).sum::<f32>() + CENTRE_MIN - window;
    for (p, fit, w) in panes.iter_mut() {
        if p.is_resizing() {
            continue;
        }
        let give = if p.is_open() { over.min(*w - p.min_width()).max(0.0) } else { 0.0 };
        over -= give;
        let target = apart_from_default(p, w.round(), (*w - give.ceil()).round().max(p.min_width()));
        if (p.width() - target).abs() > 0.5 {
            p.set_width(target);
        }
        fit.fitted = Some(p.width());
    }
}

#[derive(Clone, Copy)]
pub enum Shown {
    Main(bool, bool),
    Now(bool, bool),
}

pub fn window_measured(e: El, shown: Shown) -> El {
    e.on_layout(move |s: &mut App, r: [f32; 4]| {
        if crate::over::ui::fit_width(s, WINDOW_WIDTH).is_none_or(|w| (w - r[2]).abs() > 0.5) {
            s.ov.widths.insert(WINDOW_WIDTH.to_string(), r[2]);
        }
        let ov = &mut s.ov;
        let ((side, side_chosen), (rail, rail_chosen), (has_side, has_rail)) = match shown {
            Shown::Main(a, b) => ((&mut ov.sidebar, &mut ov.chosen.sidebar), (&mut ov.inspector, &mut ov.chosen.inspector), (a, b)),
            Shown::Now(a, b) => ((&mut ov.now_side, &mut ov.chosen.now_side), (&mut ov.now_rail, &mut ov.chosen.now_rail), (a, b)),
        };
        fit_panes(r[2], has_side.then_some((side, side_chosen)), has_rail.then_some((rail, rail_chosen)));
    })
}
