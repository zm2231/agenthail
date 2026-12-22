use rune::El;
use rune_kit::shell::PaneState;

use crate::App;

const WINDOW_WIDTH: &str = "window-width";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fit {
    chosen: Option<f32>,
    fitted: Option<f32>,
    held: bool,
}

impl Fit {
    pub fn chosen(&self) -> Option<f32> {
        self.chosen
    }

    pub fn hold(&mut self, held: bool) {
        self.held = held;
    }

    pub fn held(&self) -> bool {
        self.held
    }

    fn resizing(&self, p: &PaneState) -> bool {
        self.held || p.is_resizing()
    }

    fn take(&mut self, p: &PaneState) -> f32 {
        let expected = self.fitted.or(self.chosen);
        if self.resizing(p) || expected.is_none_or(|w| (w - p.width()).abs() > 0.5) {
            self.chosen = Some(p.width());
        }
        self.chosen.unwrap_or(p.width())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Chosen {
    pub sidebar: Fit,
    pub inspector: Fit,
}

fn apart_from_default(p: &PaneState, chosen: f32, target: f32) -> f32 {
    let default = p.default_width();
    if (target - default).abs() > 0.5 || (chosen - default).abs() <= 0.5 {
        return target;
    }
    if target - 1.0 >= p.min_width() { target - 1.0 } else { target + 1.0 }
}

pub fn fit_panes(window: f32, side: Option<(&mut PaneState, &mut Fit)>, rail: Option<(&mut PaneState, &mut Fit)>) {
    let mut panes: Vec<(&mut PaneState, &mut Fit, f32)> = [side, rail]
        .into_iter()
        .flatten()
        .map(|(p, fit)| {
            let w = fit.take(p);
            (p, fit, w)
        })
        .collect();
    let mut over = panes.iter().filter(|(p, _, _)| p.is_open()).map(|(_, _, w)| *w).sum::<f32>() + agenthail_ui::page::metrics().centre_min - window;
    for (p, fit, w) in panes.iter_mut() {
        if fit.resizing(p) {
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

// Rune reports a layout only when an element first lays out or moves, and the window keeps its
// rect when a screen adds, drops, opens or closes a pane, so the probe is keyed by the panes shown.
pub fn window_measured(e: El, has_side: bool, has_rail: bool, open: (bool, bool)) -> El {
    let probe = rune::el().key(format!("window-fit-{has_side}-{has_rail}-{}-{}", open.0, open.1)).absolute(0.0, 0.0).w_full().h(0.0).on_layout(move |s: &mut App, r: [f32; 4]| {
        if crate::over::ui::fit_width(s, WINDOW_WIDTH).is_none_or(|w| (w - r[2]).abs() > 0.5) {
            s.ov.widths.insert(WINDOW_WIDTH.to_string(), r[2]);
        }
        let ov = &mut s.ov;
        fit_panes(r[2], has_side.then_some((&mut ov.sidebar, &mut ov.chosen.sidebar)), has_rail.then_some((&mut ov.inspector, &mut ov.chosen.inspector)));
    });
    e.child(probe)
}
