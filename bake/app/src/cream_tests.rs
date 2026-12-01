use super::*;

fn light<S: 'static>(rt: &mut Runtime<S>, focused: bool) {
    rt.set_system_dark(false);
    rt.frame(DT);
    rt.settle_all();
    rt.window_focus(focused);
    for _ in 0..30 {
        rt.frame(DT);
    }
    rt.settle_all();
}

fn render<S: 'static>(rt: &mut Runtime<S>, size: (f32, f32), path: &std::path::Path) {
    let gpu = rune::render::Gpu::headless();
    let mut renderer = rune::render::Renderer::new(&gpu.device, rune::render::OFFSCREEN_FORMAT);
    let target = rune::render::Offscreen::new(&gpu.device, size.0 as u32, size.1 as u32);
    rt.frame(DT);
    renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, rt);
    rune::render::write_png(path, size.0 as u32, size.1 as u32, &target.read(&gpu.device)).unwrap();
}

#[test]
fn shot() {
    let Some(out) = std::env::var_os("AGENTHAIL_SHOT_DIR") else { return };
    if !isolated("cream::shot") {
        return;
    }
    let out = PathBuf::from(out);
    let size = (1440.0, 900.0);
    let dir = Dir::new("cream-shot");
    for focused in [true, false] {
        let tag = if focused { "focused" } else { "unfocused" };
        for screen in ["now", "session", "work", "project"] {
            let mut rt = super::text_scale::laid_out(1.0, screen, &dir);
            light(&mut rt, focused);
            render(&mut rt, size, &out.join(format!("{screen}-{tag}.png")));
        }
        let mut rt = super::open_need::asking(&dir);
        light(&mut rt, focused);
        render(&mut rt, size, &out.join(format!("needs-now-{tag}.png")));
        rt.update(|s, _| crate::over::open_session(s, "c"));
        super::rows_memo_lines::settle(&mut rt);
        render(&mut rt, size, &out.join(format!("needs-session-{tag}.png")));
        let mut rt = super::text_scale::settings_on(0, 0);
        light(&mut rt, focused);
        render(&mut rt, super::text_scale::SETTINGS, &out.join(format!("settings-{tag}.png")));
    }
}
