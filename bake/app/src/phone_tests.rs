use feed::push::Handset;
use rune::{DisplayFeature, DisplayFeatureOrientation, DisplayFeatureState};

use super::*;

pub(super) const COVER: (f32, f32) = (466.0, 678.0);
pub(super) const PHONE: (f32, f32) = (402.0, 874.0);
pub(super) const UPRIGHT: (f32, f32) = (669.0, 951.0);
pub(super) const SIDEWAYS: (f32, f32) = (951.0, 669.0);
pub(super) const CLOCK: f32 = 84.0;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Screen {
    Cover,
    Phone,
    Upright,
    Sideways,
}

impl Screen {
    pub(crate) const ALL: [Screen; 4] = [Screen::Cover, Screen::Phone, Screen::Upright, Screen::Sideways];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Screen::Cover => "cover",
            Screen::Phone => "phone",
            Screen::Upright => "upright",
            Screen::Sideways => "sideways",
        }
    }

    pub(crate) fn size(self) -> (f32, f32) {
        match self {
            Screen::Cover => COVER,
            Screen::Phone => PHONE,
            Screen::Upright => UPRIGHT,
            Screen::Sideways => SIDEWAYS,
        }
    }

    pub(crate) fn shape<S: 'static>(self, rt: &mut Runtime<S>) {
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

pub(crate) struct Shots {
    gpu: rune::render::Gpu,
    renderer: rune::render::Renderer,
    out: std::path::PathBuf,
}

impl Shots {
    pub(crate) fn new() -> Option<Shots> {
        let out = std::path::PathBuf::from(std::env::var_os("AGENTHAIL_SHOT_DIR")?);
        let gpu = rune::render::Gpu::headless();
        let renderer = rune::render::Renderer::new(&gpu.device, rune::render::OFFSCREEN_FORMAT);
        Some(Shots { gpu, renderer, out })
    }

    pub(super) fn scrolled_to<S: 'static>(&mut self, rt: &mut Runtime<S>, size: (f32, f32), list: &str, y: f32) {
        let offset = |rt: &Runtime<S>| rt.scroll_offset_f64(list).unwrap_or_else(|| panic!("{list} scrolls")).1 as f32;
        let target = rune::render::Offscreen::new(&self.gpu.device, size.0 as u32, size.1 as u32);
        let mut frame = |rt: &mut Runtime<S>| {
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

    pub(super) fn take<S: 'static>(&mut self, rt: &mut Runtime<S>, size: (f32, f32), name: &str) {
        rt.settle_all();
        self.take_as_is(rt, size, name);
    }

    pub(crate) fn take_as_is<S: 'static>(&mut self, rt: &mut Runtime<S>, size: (f32, f32), name: &str) {
        let target = rune::render::Offscreen::new(&self.gpu.device, size.0 as u32, size.1 as u32);
        for _ in 0..3 {
            rt.frame(DT);
            self.renderer.render_runtime_to_offscreen(&self.gpu.device, &self.gpu.queue, &target, rt);
        }
        rune::render::write_png(&self.out.join(format!("{name}.png")), size.0 as u32, size.1 as u32, &target.read(&self.gpu.device)).unwrap();
    }
}

pub(super) fn frames<S: 'static>(rt: &mut Runtime<S>) {
    for _ in 0..60 {
        rt.frame(DT);
    }
}

/// Until a swipe let go of has landed. It lands by the real clock, so no number of frames is sure to be enough.
pub(super) fn landed(rt: &mut Runtime<App>) {
    // The app hears that the finger lifted with this one.
    rt.frame(DT);
    let started = std::time::Instant::now();
    while crate::shell::swipe::sliding(&rt.state) {
        assert!(started.elapsed() < WAIT, "the swipe never landed");
        std::thread::sleep(std::time::Duration::from_millis(5));
        rt.frame(DT);
    }
    frames(rt);
}

/// Runs a window in real time as a phone does, with a frame only when something moves, its bell rings or a wake is due,
/// until `done`.
pub(super) fn left_alone<S: 'static>(rt: &mut Runtime<S>, bell: &feed::wake::Bell, what: &str, done: impl Fn(&Runtime<S>) -> bool) {
    let started = std::time::Instant::now();
    let mut last = started;
    while !done(rt) {
        // Sooner than anything else would wake it.
        assert!(started.elapsed() < WAIT / 2, "{what}: nothing wakes the app");
        std::thread::sleep(std::time::Duration::from_millis(4));
        let since = last.elapsed().as_secs_f64();
        if rt.animating() || rt.wake_deadline().is_some_and(|due| due <= rt.clock() + since) || bell.rung() {
            rt.frame(since);
            last = std::time::Instant::now();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Arrives {
    Together,
    SizeFirst,
    SizeLast,
}

pub(super) fn reshape<S: 'static>(rt: &mut Runtime<S>, to: Screen) {
    reshape_as(rt, to, Arrives::Together);
}

pub(super) fn reshape_as<S: 'static>(rt: &mut Runtime<S>, to: Screen, arrives: Arrives) {
    if arrives == Arrives::SizeLast {
        to.shape(rt);
    } else {
        rt.set_viewport(to.size(), 1.0);
    }
    if arrives != Arrives::Together {
        rt.frame(DT);
    }
    if arrives == Arrives::SizeLast {
        rt.set_viewport(to.size(), 1.0);
    } else {
        to.shape(rt);
    }
    frames(rt);
}

pub(super) fn daemon_down(rt: &mut Runtime<App>) {
    rt.update(|s, _| {
        s.fixtures = None;
        s.snapshots = 3;
        crate::ui::connect::down(s, feed::connect::Problem::NotRunning("http://127.0.0.1:7412".into()));
    });
}

struct TestPhone(Option<&'static dyn Handset>);

impl feed::platform::Platform for TestPhone {
    fn read_picked(&self, path: &std::path::Path, most: u64) -> Result<Vec<u8>, feed::platform::Picked> {
        feed::platform::read_file(path, most)
    }
    fn convert_image(&self, input: &std::path::Path, to: feed::platform::Convert) -> Result<Vec<u8>, String> {
        feed::platform::desktop::Desktop.convert_image(input, to)
    }
    fn device_class(&self) -> &'static str {
        "phone"
    }
    fn device_name(&self) -> String {
        "Test phone".into()
    }
    fn local_socket(&self) -> Option<std::path::PathBuf> {
        None
    }
    fn restart_daemon(&self) -> Result<(), feed::connect::Problem> {
        Err(feed::connect::Problem::StartFailed("a phone doesn't start Agenthail".into()))
    }
    fn starts_daemon(&self) -> bool {
        false
    }
    fn sign_in_return(&self) -> Result<Box<dyn feed::platform::SignInReturn>, String> {
        Err("no sign-in on a test phone".into())
    }
    fn handset(&self) -> Option<&dyn Handset> {
        self.0
    }
}

pub(super) fn as_phone() {
    as_phone_with(None);
}

pub(super) fn as_phone_with(handset: Option<&'static dyn Handset>) {
    let _ = feed::platform::install(Box::new(TestPhone(handset)));
}

#[test]
fn a_phone_ends_in_the_same_shape_whichever_of_its_size_and_its_clock_arrives_first() {
    if !isolated("phone::a_phone_ends_in_the_same_shape_whichever_of_its_size_and_its_clock_arrives_first") {
        return;
    }
    agenthail_ui::form::follow_width();
    let dir = Dir::new("phone-arrives");
    let mut rt = runtime(app(sessions(&["a"]), &dir), COVER);
    for (from, to) in [(Screen::Cover, Screen::Upright), (Screen::Upright, Screen::Cover), (Screen::Upright, Screen::Sideways), (Screen::Sideways, Screen::Phone)] {
        let ends = [Arrives::Together, Arrives::SizeFirst, Arrives::SizeLast].map(|arrives| {
            reshape(&mut rt, from);
            reshape_as(&mut rt, to, arrives);
            let shape = agenthail_ui::form::shape();
            assert_eq!(shape.size, to.size(), "{arrives:?}");
            (shape.safe, agenthail_ui::form::clock_column())
        });
        assert!(ends.iter().all(|end| *end == ends[0]), "{} to {}: {ends:?}", from.name(), to.name());
    }
}
