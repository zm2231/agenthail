use feed::look::Wallpaper;
use rune::{AppSpec, Env, Runtime, col, text};
use rune_kit::KitCx;

use super::{Win, scenes, spec};
use crate::theme;

const DT: f64 = 1.0 / 60.0;
const MAIN: (f32, f32) = (900.0, 1000.0);
const VOICE: (f32, f32) = (460.0, 620.0);

fn busy(_: &(), cx: &mut rune::Cx<()>) -> rune::El {
    page(cx)
}

fn page<S>(cx: &mut rune::Cx<S>) -> rune::El {
    crate::look::frame(cx, false, true, |cx, _| {
        let k = cx.kit();
        let mut page = col().w_full().h_full().child(crate::look::backdrop(false));
        let mut lines = col().absolute(40.0, 40.0).gap(10.0);
        for i in 0..34 {
            lines = lines.child(text(format!("Waiting on you · Next 2-minute phone run, line {i} of the busy window behind")).font(k.text(theme::TITLE)).color(theme::text()));
        }
        page = page.child(lines);
        page
    })
}

fn main_window(dark: bool) -> Runtime<()> {
    let spec = AppSpec::<()> { fonts: rune_theme_opencode::FONTS, families: rune_theme_opencode::FAMILIES, ..AppSpec::new("Main", MAIN, || (), busy) };
    rune::App::new(spec).headless_runtime(MAIN, Env { system_dark: dark, scale: 1.0 })
}

fn voice_window(dark: bool, scene: &str) -> Runtime<Win> {
    let app = rune::App::new(spec()).window_options(rune::WindowOptions { transparent: true, resizable: true, visible: true, ..Default::default() }).srgb_blend(true);
    let mut rt = app.headless_runtime(VOICE, Env { system_dark: dark, scale: 1.0 });
    let (_, play) = scenes::SCENES.iter().find(|(name, _)| *name == scene).expect("the scene exists");
    rt.update(|w, _| play(w));
    rt
}

fn desk(w: &Win, cx: &mut rune::Cx<Win>) -> rune::El {
    let back = page(cx);
    let front = super::view::view(w, cx);
    col().w_full().h_full().child(back).child(rune::el().absolute(220.0, 50.0).size(VOICE.0, MAIN.1 - 100.0).clip_rounded(10.0).child(front))
}

fn desktop(dark: bool, scene: &str) -> Runtime<Win> {
    let spec = AppSpec::<Win> { fonts: rune_theme_opencode::FONTS, families: rune_theme_opencode::FAMILIES, ..AppSpec::new("Desk", MAIN, Win::blank, desk) };
    let mut rt = rune::App::new(spec).srgb_blend(true).headless_runtime(MAIN, Env { system_dark: dark, scale: 1.0 });
    let (_, play) = scenes::SCENES.iter().find(|(name, _)| *name == scene).expect("the scene exists");
    rt.update(|w, _| play(w));
    rt
}

fn stripes() -> Wallpaper {
    let stops = vec![([0.9, 0.45, 0.2], 0.0), ([0.1, 0.4, 0.45], 0.33), ([0.95, 0.7, 0.35], 0.66), ([0.15, 0.25, 0.45], 1.0)];
    Wallpaper::Linear { angle: 30.0, stops }
}

#[test]
fn the_call_window_stays_solid_while_the_main_window_is_glass() {
    crate::look::hold_glass(stripes());
    for dark in [true, false] {
        let mut main = main_window(dark);
        let mut voice = voice_window(dark, "transferred");
        main.frame(DT);
        if dark {
            assert!(theme::card_deep().a < 1.0, "the main window draws glass in dark mode");
        }
        voice.frame(DT);
        let solid = theme::card_deep().a;
        if let Some(mut shots) = Shots::new() {
            shots.take(dark);
        }
        assert_eq!(solid, 1.0, "the call window paints its own solid background (dark: {dark})");
    }
}

struct Shots {
    gpu: rune::render::Gpu,
    renderer: rune::render::Renderer,
    dir: std::path::PathBuf,
}

impl Shots {
    fn new() -> Option<Shots> {
        let dir = std::path::PathBuf::from(std::env::var_os("AGENTHAIL_SHOT_DIR")?);
        let gpu = rune::render::Gpu::headless();
        let renderer = rune::render::Renderer::new(&gpu.device, rune::render::OFFSCREEN_FORMAT);
        Some(Shots { gpu, renderer, dir })
    }

    fn read<S>(&mut self, rt: &mut Runtime<S>, size: (f32, f32)) -> Vec<u8> {
        let target = rune::render::Offscreen::new(&self.gpu.device, size.0 as u32, size.1 as u32);
        self.renderer.render_runtime_to_offscreen(&self.gpu.device, &self.gpu.queue, &target, rt);
        target.read(&self.gpu.device)
    }

    fn take(&mut self, dark: bool) {
        for scene in ["transferred", "ready"] {
            let mut rt = desktop(dark, scene);
            rt.frame(DT);
            rt.frame(DT);
            let rgba = self.read(&mut rt, MAIN);
            let name = format!("{scene}-{}", if dark { "dark" } else { "light" });
            rune::render::write_png(&self.dir.join(format!("{name}.png")), MAIN.0 as u32, MAIN.1 as u32, &rgba).unwrap();
        }
    }
}

#[test]
fn light_call_window_shots() {
    let Some(mut shots) = Shots::new() else { return };
    for focused in [true, false] {
        for scene in ["connected", "transferred"] {
            let mut rt = voice_window(false, scene);
            rt.window_focus(focused);
            rt.frame(DT);
            rt.frame(DT);
            let rgba = shots.read(&mut rt, VOICE);
            let name = format!("voice-{scene}-{}.png", if focused { "focused" } else { "unfocused" });
            rune::render::write_png(&shots.dir.join(name), VOICE.0 as u32, VOICE.1 as u32, &rgba).unwrap();
        }
    }
}
