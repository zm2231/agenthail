use rune::El;
use rune_kit::shell::PaneState;

use crate::App;

const WINDOW_WIDTH: &str = "window-width";
const SIDEBAR: &str = "sidebar";
const INSPECTOR: &str = "inspector";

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

    pub fn wanted(&self, p: &PaneState) -> f32 {
        let expected = self.fitted.or(self.chosen);
        if self.resizing(p) || expected.is_none_or(|w| (w - p.width()).abs() > 0.5) {
            return p.width();
        }
        self.chosen.unwrap_or(p.width())
    }

    fn take(&mut self, p: &PaneState) -> f32 {
        let wanted = self.wanted(p);
        self.chosen = Some(wanted);
        wanted
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Chosen {
    pub sidebar: Fit,
    pub inspector: Fit,
}

pub fn saved(s: &App) -> serde_json::Value {
    let (panel, fit) = crate::ui::window::main_inspector(s);
    let widths = [(SIDEBAR, dragged(&s.ov.sidebar, &s.ov.chosen.sidebar)), (INSPECTOR, dragged(panel, fit))];
    widths.into_iter().filter_map(|(name, w)| Some((name.to_string(), w?.into()))).collect::<serde_json::Map<_, _>>().into()
}

pub fn dragged(p: &PaneState, fit: &Fit) -> Option<f32> {
    Some(fit.wanted(p)).filter(|w| (w - p.default_width()).abs() > 0.5)
}

pub fn restore(s: &mut App, saved: &serde_json::Value) {
    let ov = &mut s.ov;
    for (name, p) in [(SIDEBAR, &mut ov.sidebar), (INSPECTOR, &mut ov.inspector)] {
        if let Some(w) = saved[name].as_f64() {
            p.set_width(w as f32);
        }
    }
}

pub fn carry(from: &App, to: &mut App) {
    let (panel, fit) = crate::ui::window::main_inspector(from);
    let let_go = |p: &PaneState, fit: &Fit| Fit { chosen: Some(fit.wanted(p)), fitted: fit.fitted, held: false };
    to.ov.sidebar.set_width(from.ov.sidebar.width());
    to.ov.inspector.set_width(panel.width());
    to.ov.chosen = Chosen { sidebar: let_go(&from.ov.sidebar, &from.ov.chosen.sidebar), inspector: let_go(panel, fit) };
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
    let mut over = panes.iter().filter(|(p, _, _)| p.is_open()).map(|(_, _, w)| *w).sum::<f32>() + agenthail_ui::form::centre_min() - window;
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
