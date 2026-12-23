use rune::{DisplayFeature, DisplayFeatureOrientation, DisplayFeatureState};

use super::*;

pub(super) const COVER: (f32, f32) = (466.0, 678.0);
pub(super) const PHONE: (f32, f32) = (402.0, 874.0);
pub(super) const UPRIGHT: (f32, f32) = (669.0, 951.0);
pub(super) const SIDEWAYS: (f32, f32) = (951.0, 669.0);
pub(super) const CLOCK: f32 = 84.0;

#[derive(Clone, Copy)]
pub(super) enum Screen {
    Cover,
    Phone,
    Upright,
    Sideways,
}

impl Screen {
    pub(super) const ALL: [Screen; 4] = [Screen::Cover, Screen::Phone, Screen::Upright, Screen::Sideways];

    pub(super) fn name(self) -> &'static str {
        match self {
            Screen::Cover => "cover",
            Screen::Phone => "phone",
            Screen::Upright => "upright",
            Screen::Sideways => "sideways",
        }
    }

    pub(super) fn size(self) -> (f32, f32) {
        match self {
            Screen::Cover => COVER,
            Screen::Phone => PHONE,
            Screen::Upright => UPRIGHT,
            Screen::Sideways => SIDEWAYS,
        }
    }

    pub(super) fn shape(self, rt: &mut Runtime<App>) {
        let covered = |bounds| DisplayFeature::fold(bounds, DisplayFeatureOrientation::Vertical, DisplayFeatureState::Flat).with_occlusion(rune::DisplayFeatureOcclusion::Full);
        match self {
            Screen::Cover => {
                rt.set_safe_area([0.0, CLOCK, 34.0, 0.0]);
                rt.set_display_features([covered([400.0, 29.0, 37.0, 37.0]), covered([COVER.0 - CLOCK, 0.0, CLOCK, 174.0])]);
            }
            Screen::Phone => {
                rt.set_safe_area([62.0, 0.0, 34.0, 0.0]);
                rt.set_display_features([]);
            }
            Screen::Upright => {
                rt.set_safe_area([24.0, 0.0, 20.0, 0.0]);
                rt.set_display_features([]);
            }
            Screen::Sideways => {
                rt.set_safe_area([20.0, 0.0, 20.0, 0.0]);
                rt.set_display_features([covered([SIDEWAYS.0 - CLOCK, 0.0, CLOCK, 174.0])]);
            }
        }
    }
}

pub(super) struct Shots {
    gpu: rune::render::Gpu,
    renderer: rune::render::Renderer,
    out: std::path::PathBuf,
}

impl Shots {
    pub(super) fn new() -> Option<Shots> {
        let out = std::path::PathBuf::from(std::env::var_os("AGENTHAIL_SHOT_DIR")?);
        let gpu = rune::render::Gpu::headless();
        let renderer = rune::render::Renderer::new(&gpu.device, rune::render::OFFSCREEN_FORMAT);
        Some(Shots { gpu, renderer, out })
    }

    pub(super) fn scrolled_to(&mut self, rt: &mut Runtime<App>, size: (f32, f32), list: &str, y: f32) {
        let offset = |rt: &Runtime<App>| rt.scroll_offset_f64(list).unwrap_or_else(|| panic!("{list} scrolls")).1 as f32;
        let target = rune::render::Offscreen::new(&self.gpu.device, size.0 as u32, size.1 as u32);
        let mut frame = |rt: &mut Runtime<App>| {
            rt.frame(DT);
            self.renderer.render_runtime_to_offscreen(&self.gpu.device, &self.gpu.queue, &target, rt);
        };
        let mut at = 100.0;
        for _ in 0..20 {
            let by = (offset(rt) - y).clamp(-280.0, 280.0);
            if by.abs() < 2.0 {
                break;
            }
            let (from, to) = if by > 0.0 { (220.0, 220.0 + by) } else { (520.0, 520.0 + by) };
            rt.touch(9, rune::TouchPhase::Started, 200.0, from, at);
            for i in 1..=20 {
                rt.touch(9, rune::TouchPhase::Moved, 200.0, from + (to - from) * i as f32 / 20.0, at + 0.05 * i as f64);
                frame(rt);
            }
            for _ in 0..10 {
                frame(rt);
            }
            rt.touch(9, rune::TouchPhase::Ended, 200.0, to, at + 2.0);
            for _ in 0..30 {
                frame(rt);
            }
            at += 5.0;
        }
    }

    pub(super) fn take(&mut self, rt: &mut Runtime<App>, size: (f32, f32), name: &str) {
        rt.settle_all();
        self.take_as_is(rt, size, name);
    }

    pub(super) fn take_as_is(&mut self, rt: &mut Runtime<App>, size: (f32, f32), name: &str) {
        let target = rune::render::Offscreen::new(&self.gpu.device, size.0 as u32, size.1 as u32);
        for _ in 0..3 {
            rt.frame(DT);
            self.renderer.render_runtime_to_offscreen(&self.gpu.device, &self.gpu.queue, &target, rt);
        }
        rune::render::write_png(&self.out.join(format!("{name}.png")), size.0 as u32, size.1 as u32, &target.read(&self.gpu.device)).unwrap();
    }
}

pub(super) fn frames(rt: &mut Runtime<App>) {
    for _ in 0..60 {
        rt.frame(DT);
    }
}

pub(super) fn reshape(rt: &mut Runtime<App>, to: Screen) {
    rt.set_viewport(to.size(), 1.0);
    to.shape(rt);
    for _ in 0..60 {
        rt.frame(DT);
    }
}

pub(super) fn daemon_down(rt: &mut Runtime<App>) {
    rt.update(|s, _| {
        s.fixtures = None;
        s.snapshots = 3;
        crate::ui::connect::down(s, feed::connect::Problem::NotRunning("http://127.0.0.1:7412".into()));
    });
}
