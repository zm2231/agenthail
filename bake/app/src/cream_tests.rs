use super::*;

fn light<S: 'static>(rt: &mut Runtime<S>) {
    rt.set_system_dark(false);
    rt.frame(DT);
    rt.settle_all();
    rt.frame(DT);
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
    for screen in ["now", "session", "work", "project"] {
        let mut rt = super::text_scale::laid_out(1.0, screen, &dir);
        light(&mut rt);
        render(&mut rt, size, &out.join(format!("{screen}.png")));
    }
    let mut rt = super::open_need::asking(&dir);
    light(&mut rt);
    render(&mut rt, size, &out.join("needs-now.png"));
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("c")));
    super::rows_memo_lines::settle(&mut rt);
    render(&mut rt, size, &out.join("needs-session.png"));
    let mut rt = super::text_scale::settings_on(1, 0);
    light(&mut rt);
    render(&mut rt, super::text_scale::SETTINGS, &out.join("settings.png"));
}
