use super::rows_memo_lines::settle;
use super::text_scale::{laid_out, Capture};
use super::*;

const WIDE: (u32, u32) = (1440, 900);
const GRADIENT: &str = "gradient: 135deg, #1b2230 0%, #4a2c8a 100%";
const STRIPES: &str = "image: stripes.png";
const BRIGHT: &str = "image: bright.png";
const BAND: &str = "image: band.png";

fn base() -> serde_json::Value {
    json!({
        "theme": "dark",
        "background": GRADIENT,
        "background.opacity": 1,
        "background.session-opacity": 1,
        "background.dim": 0,
        "background.fit": "cover",
        "background.position": "center",
        "glass": "on",
        "glass.opacity": 0.3,
        "glass.blur": 0,
        "glass.tint": "ground",
        "glass.border": 0.08,
        "glass.composer.opacity": 0.5,
        "glass.readability": "off",
        "glass.gutter": 0,
        "texture": "none",
    })
}

fn image(w: u32, h: u32, at: impl Fn(u32, u32) -> [u8; 3]) -> (u32, u32, Vec<u8>) {
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let [r, g, b] = at(x, y);
            rgba.extend_from_slice(&[r, g, b, 255]);
        }
    }
    (w, h, rgba)
}

fn hold(path: &str, raw: (u32, u32, Vec<u8>)) {
    crate::look::take_picture(path, feed::look::Decoded { original: (raw.0, raw.1), shown: raw.clone(), brightest: raw.clone(), darkest: raw, see_through: false });
}

fn pictures() {
    hold("stripes.png", image(400, 400, |x, _| if (x / 4) % 2 == 0 { [250, 250, 250] } else { [10, 10, 10] }));
    hold("bright.png", image(400, 400, |_, _| [245, 240, 230]));
    hold("band.png", image(400, 100, |_, _| [230, 40, 40]));
    hold("photo.png", image(1200, 800, |x, y| {
        let (u, v) = (x as f32 / 1200.0, y as f32 / 800.0);
        let wave = ((u * 9.0).sin() * (v * 7.0).cos() * 0.5 + 0.5) * 255.0;
        [(40.0 + 180.0 * u) as u8, (wave * 0.6) as u8, (200.0 - 120.0 * v) as u8]
    }));
}

struct Window {
    rt: Runtime<App>,
    screen: Capture,
}

impl Window {
    fn on(screen: &str, dir: &Dir) -> Window {
        let mut rt = laid_out(1.0, screen, dir);
        rt.set_system_dark(true);
        if screen == "session" {
            rt.update(|s, _| s.ov.inspector.set_open(true));
        }
        settle(&mut rt);
        Window { rt, screen: Capture::new() }
    }

    fn drawn(&mut self, change: &[(&str, serde_json::Value)]) -> Vec<u8> {
        let mut values = base();
        for (key, value) in change {
            values[*key] = value.clone();
        }
        let view: feed::look::View = serde_json::from_value(json!({ "values": values })).unwrap();
        crate::look::take_view(crate::look::ticket(), view);
        pictures();
        for _ in 0..3 {
            self.rt.frame(DT);
        }
        settle(&mut self.rt);
        self.screen.pixels(&mut self.rt)
    }

    fn rect(&self, key: &str) -> [f32; 4] {
        self.rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("{key} is on screen")).rect
    }
}

#[derive(Clone, Copy, Debug)]
struct Area {
    name: &'static str,
    x: (f32, f32),
    y: (f32, f32),
}

fn mean(rgba: &[u8], a: Area) -> [f32; 3] {
    let (mut sum, mut n) = ([0.0f32; 3], 0.0f32);
    for y in a.y.0 as u32..a.y.1 as u32 {
        for x in a.x.0 as u32..a.x.1 as u32 {
            let i = ((y * WIDE.0 + x) * 4) as usize;
            for c in 0..3 {
                sum[c] += rgba[i + c] as f32;
            }
            n += 1.0;
        }
    }
    sum.map(|v| v / n.max(1.0))
}

fn moved(a: &[u8], b: &[u8], area: Area) -> f32 {
    let (a, b) = (mean(a, area), mean(b, area));
    (0..3).map(|c| (a[c] - b[c]).abs()).fold(0.0, f32::max)
}

fn spread(rgba: &[u8], a: Area) -> f32 {
    let mut light = Vec::new();
    for y in a.y.0 as u32..a.y.1 as u32 {
        for x in a.x.0 as u32..a.x.1 as u32 {
            let i = ((y * WIDE.0 + x) * 4) as usize;
            light.push(rgba[i] as f32 + rgba[i + 1] as f32 + rgba[i + 2] as f32);
        }
    }
    let m = light.iter().sum::<f32>() / light.len().max(1) as f32;
    (light.iter().map(|v| (v - m) * (v - m)).sum::<f32>() / light.len().max(1) as f32).sqrt()
}

fn areas(w: &Window) -> [Area; 5] {
    let main = w.rect("main-detail");
    let panel = w.rect("inspector-pane");
    let composer = w.rect("composer-box");
    [
        Area { name: "sidebar", x: (20.0, main[0] - 40.0), y: (WIDE.1 as f32 - 160.0, WIDE.1 as f32 - 40.0) },
        Area { name: "title bar", x: (main[0] + 220.0, main[0] + 420.0), y: (14.0, 46.0) },
        Area { name: "main pane", x: (main[0] + 12.0, main[0] + 60.0), y: (main[1] + 200.0, composer[1] - 40.0) },
        Area { name: "panel", x: (panel[0] + 24.0, panel[0] + panel[2] - 24.0), y: (WIDE.1 as f32 - 120.0, WIDE.1 as f32 - 40.0) },
        Area { name: "message box", x: (composer[0] + composer[2] * 0.4, composer[0] + composer[2] * 0.7), y: (composer[1] + composer[3] - 14.0, composer[1] + composer[3] - 4.0) },
    ]
}

fn changes(w: &mut Window, key: &str, from: serde_json::Value, to: serde_json::Value, setup: &[(&str, serde_json::Value)], must: &[&str]) {
    let mut a = setup.to_vec();
    a.push((key, from.clone()));
    let mut b = setup.to_vec();
    b.push((key, to.clone()));
    let (first, second) = (w.drawn(&a), w.drawn(&b));
    let all = areas(w);
    for name in must {
        let area = *all.iter().find(|a| a.name == *name).unwrap();
        let by = moved(&first, &second, area);
        assert!(by >= 2.0, "{key} {from} → {to} changes the {name} ({area:?}): moved {by}");
    }
}

fn unchanged(w: &mut Window, key: &str, from: serde_json::Value, to: serde_json::Value, setup: &[(&str, serde_json::Value)]) {
    let mut a = setup.to_vec();
    a.push((key, from.clone()));
    let mut b = setup.to_vec();
    b.push((key, to.clone()));
    let (first, second) = (w.drawn(&a), w.drawn(&b));
    let differ = first.chunks(4).zip(second.chunks(4)).filter(|(p, q)| p != q).count();
    assert_eq!(differ, 0, "{key} {from} → {to} draws nothing different");
}

const PANES: [&str; 4] = ["sidebar", "title bar", "main pane", "panel"];

#[test]
fn background_keys_change_the_session_window() {
    if !isolated("glass_keys::background_keys_change_the_session_window") {
        return;
    }
    let dir = Dir::new("glass-background");
    let mut w = Window::on("session", &dir);
    changes(&mut w, "background", json!("none"), json!(GRADIENT), &[], &PANES);
    changes(&mut w, "background", json!(GRADIENT), json!(STRIPES), &[], &PANES);
    changes(&mut w, "background.dim", json!(0), json!(0.6), &[], &PANES);
    changes(&mut w, "background.session-opacity", json!(1), json!(0.2), &[], &PANES);
    unchanged(&mut w, "background.opacity", json!(1), json!(0.2), &[]);
    let tall = w.rect("main-detail");
    let top = Area { name: "top", x: (tall[0] + 12.0, tall[0] + 60.0), y: (60.0, 110.0) };
    let small = [("background", json!(BAND)), ("glass.opacity", json!(0))];
    for (key, from, to) in [("background.fit", json!("cover"), json!("contain")), ("background.position", json!("center"), json!("top"))] {
        let setup = if key == "background.position" { [&small[..], &[("background.fit", json!("contain"))]].concat() } else { small.to_vec() };
        let mut a = setup.clone();
        a.push((key, from.clone()));
        let mut b = setup;
        b.push((key, to.clone()));
        let (first, second) = (w.drawn(&a), w.drawn(&b));
        let by = moved(&first, &second, top);
        assert!(by >= 2.0, "{key} {from} → {to} moves the picture under the top of the window: moved {by}");
    }
}

#[test]
fn background_opacity_changes_home() {
    if !isolated("glass_keys::background_opacity_changes_home") {
        return;
    }
    let dir = Dir::new("glass-home");
    let mut w = Window::on("now", &dir);
    let first = w.drawn(&[("background.opacity", json!(1))]);
    let second = w.drawn(&[("background.opacity", json!(0.2))]);
    let sidebar = Area { name: "sidebar", x: (20.0, 200.0), y: (WIDE.1 as f32 - 160.0, WIDE.1 as f32 - 40.0) };
    let main = Area { name: "main pane", x: (WIDE.0 as f32 - 60.0, WIDE.0 as f32 - 20.0), y: (300.0, 600.0) };
    for area in [sidebar, main] {
        let by = moved(&first, &second, area);
        assert!(by >= 2.0, "background.opacity changes Home's {}: moved {by}", area.name);
    }
}

#[test]
fn glass_keys_change_every_pane_and_the_message_box() {
    if !isolated("glass_keys::glass_keys_change_every_pane_and_the_message_box") {
        return;
    }
    let dir = Dir::new("glass-keys");
    let mut w = Window::on("session", &dir);
    changes(&mut w, "glass", json!("on"), json!("off"), &[], &PANES);
    changes(&mut w, "glass.opacity", json!(0.1), json!(0.9), &[], &PANES);
    changes(&mut w, "glass.tint", json!("ground"), json!("#ff0000"), &[], &PANES);
    let stripes = [("background", json!(STRIPES)), ("glass.opacity", json!(0)), ("glass.composer.opacity", json!(0.1))];
    let sharp = w.drawn(&[&stripes[..], &[("glass.blur", json!(0))]].concat());
    let soft = w.drawn(&[&stripes[..], &[("glass.blur", json!(64))]].concat());
    for area in areas(&w) {
        let (before, after) = (spread(&sharp, area), spread(&soft, area));
        assert!(after < before * 0.5, "glass.blur 0 → 64 softens the picture under the {}: spread {before} → {after}", area.name);
    }
    changes(&mut w, "glass.composer.opacity", json!(0.1), json!(0.9), &[], &["message box"]);
    changes(&mut w, "glass.readability", json!("off"), json!("auto"), &[("background", json!(BRIGHT)), ("glass.opacity", json!(0))], &PANES);
    let edge = w.rect("main-detail");
    let border = Area { name: "card edge", x: (edge[0], edge[0] + 1.0), y: (edge[1] + 200.0, edge[1] + 400.0) };
    let (first, second) = (w.drawn(&[("glass.border", json!(0))]), w.drawn(&[("glass.border", json!(0.3))]));
    let by = moved(&first, &second, border);
    assert!(by >= 2.0, "glass.border changes the card's edge: moved {by}");
    let b = w.rect("composer-box");
    let outline = Area { name: "message box edge", x: (b[0] + b[2] * 0.3, b[0] + b[2] * 0.7), y: (b[1], b[1] + 1.0) };
    let by = moved(&first, &second, outline);
    assert!(by >= 2.0, "glass.border draws the message box's outline: moved {by}");
}

#[test]
fn glass_border_outlines_popovers() {
    if !isolated("glass_keys::glass_border_outlines_popovers") {
        return;
    }
    let dir = Dir::new("glass-jump-border");
    let mut w = Window::on("jump", &dir);
    let (first, second) = (w.drawn(&[("glass.border", json!(0))]), w.drawn(&[("glass.border", json!(0.3))]));
    let jump = w.rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("jump") && e.rect[2] > 400.0).expect("Jump is open").rect;
    let edge = Area { name: "Jump edge", x: (jump[0], jump[0] + 1.0), y: (jump[1] + 40.0, jump[1] + jump[3] - 40.0) };
    let by = moved(&first, &second, edge);
    assert!(by >= 2.0, "glass.border outlines Jump: moved {by}");
}

#[test]
fn keys_this_app_does_not_draw_and_solid_modes_leave_the_window_alone() {
    if !isolated("glass_keys::keys_this_app_does_not_draw_and_solid_modes_leave_the_window_alone") {
        return;
    }
    let dir = Dir::new("glass-solid");
    let mut w = Window::on("session", &dir);
    unchanged(&mut w, "glass.gutter", json!(0), json!(12), &[]);
    unchanged(&mut w, "texture", json!("none"), json!("grain"), &[]);
    let off = [("glass", json!("off"))];
    unchanged(&mut w, "glass.opacity", json!(0.1), json!(0.9), &off);
    unchanged(&mut w, "glass.composer.opacity", json!(0.1), json!(0.9), &off);
    let light = [("theme", json!("light")), ("background.light", json!(GRADIENT))];
    unchanged(&mut w, "glass.opacity", json!(0.1), json!(0.9), &light);
    unchanged(&mut w, "glass.border", json!(0), json!(0.3), &light);
}

#[test]
fn composer_opacity_changes_popovers() {
    if !isolated("glass_keys::composer_opacity_changes_popovers") {
        return;
    }
    let dir = Dir::new("glass-jump");
    let mut w = Window::on("jump", &dir);
    let stripes = [("background", json!(STRIPES)), ("glass.opacity", json!(0)), ("glass.blur", json!(0))];
    let clear = w.drawn(&[&stripes[..], &[("glass.composer.opacity", json!(0.1))]].concat());
    let solid = w.drawn(&[&stripes[..], &[("glass.composer.opacity", json!(0.9))]].concat());
    let jump = w.rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("jump") && e.rect[2] > 400.0).expect("Jump is open").rect;
    let area = Area { name: "jump", x: (jump[0] + 20.0, jump[0] + jump[2] - 20.0), y: (jump[1] + jump[3] - 30.0, jump[1] + jump[3] - 6.0) };
    let (before, after) = (spread(&clear, area), spread(&solid, area));
    assert!(after < before * 0.5, "glass.composer.opacity 0.1 → 0.9 hides more of the picture behind Jump: spread {before} → {after}");
}

#[test]
fn glass_blur_softens_what_is_behind_a_popover() {
    if !isolated("glass_keys::glass_blur_softens_what_is_behind_a_popover") {
        return;
    }
    let dir = Dir::new("glass-jump-blur");
    let mut w = Window::on("jump", &dir);
    let clear = [("glass.composer.opacity", json!(0.1))];
    let sharp = w.drawn(&[&clear[..], &[("glass.blur", json!(0))]].concat());
    let soft = w.drawn(&[&clear[..], &[("glass.blur", json!(64))]].concat());
    let jump = w.rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("jump") && e.rect[2] > 400.0).expect("Jump is open").rect;
    let mut differ = 0;
    for y in jump[1] as u32..(jump[1] + jump[3]) as u32 {
        for x in jump[0] as u32..(jump[0] + jump[2]) as u32 {
            let i = ((y * WIDE.0 + x) * 4) as usize;
            differ += usize::from(sharp[i..i + 3].iter().zip(&soft[i..i + 3]).any(|(a, b)| a.abs_diff(*b) > 8));
        }
    }
    assert!(differ > 500, "glass.blur 0 → 64 blurs the page behind Jump: {differ} pixels changed");
}

#[test]
fn shot() {
    let Some(out) = std::env::var_os("AGENTHAIL_SHOT_DIR") else { return };
    if !isolated("glass_keys::shot") {
        return;
    }
    let out = std::path::PathBuf::from(out);
    let dir = Dir::new("glass-shot");
    let settings = [("glass.readability", json!("auto")), ("glass.blur", json!(30)), ("glass.opacity", json!(0.3)), ("glass.composer.opacity", json!(0.5))];
    for (theme, screen) in [("dark", "session"), ("light", "session"), ("dark", "now"), ("dark", "jump"), ("light", "now")] {
        for wall in ["none", "image: photo.png"] {
            let mut w = Window::on(screen, &dir);
            w.rt.set_system_dark(theme == "dark");
            let mut change = settings.to_vec();
            change.extend([("theme", json!(theme)), ("background", json!(wall)), ("background.light", json!(wall))]);
            let rgba = w.drawn(&change);
            let name = format!("glass-{screen}-{theme}-{}.png", if wall == "none" { "plain" } else { "wallpaper" });
            rune::render::write_png(&out.join(name), WIDE.0, WIDE.1, &rgba).unwrap();
        }
    }
}

#[test]
fn zain_shot() {
    let Some(out) = std::env::var_os("AGENTHAIL_SHOT_DIR") else { return };
    if !isolated("glass_keys::zain_shot") {
        return;
    }
    let out = std::path::PathBuf::from(out);
    let art = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../internal/uiconf/art/field-dark.jpg")).expect("the field art is in the repository");
    let dir = Dir::new("glass-zain");
    for screen in ["session", "now"] {
        let mut w = Window::on(screen, &dir);
        let view: feed::look::View = serde_json::from_value(json!({
            "values": {"theme": "dark", "background": "image: art/field-dark.jpg", "glass": "on", "glass.opacity": 0, "glass.blur": 0, "glass.composer.opacity": 0.3, "glass.readability": "auto", "glass.border": 0.08, "glass.tint": "ground"},
            "colors": {"accent": {"dark": "#a371f7", "light": "#a371f7"}},
            "chosen": {"background": "art: field", "theme.accent": "#a371f7"},
        }))
        .unwrap();
        crate::look::take_view(crate::look::ticket(), view);
        crate::look::take_picture("art/field-dark.jpg", feed::look::decode(&art, 2880, 512).expect("the field art decodes"));
        for _ in 0..3 {
            w.rt.frame(DT);
        }
        settle(&mut w.rt);
        let rgba = w.screen.pixels(&mut w.rt);
        rune::render::write_png(&out.join(format!("zain-{}-dark.png", if screen == "now" { "home" } else { "chat" })), WIDE.0, WIDE.1, &rgba).unwrap();
    }
}

#[test]
fn the_cards_edge_runs_all_the_way_round_without_a_wallpaper() {
    if !isolated("glass_keys::the_cards_edge_runs_all_the_way_round_without_a_wallpaper") {
        return;
    }
    let dir = Dir::new("card-edge");
    for (screen, panel) in [("session", true), ("session", false), ("sessions", false), ("now", false)] {
        for theme in ["dark", "light"] {
            let mut w = Window::on(screen, &dir);
            w.rt.update(move |s, _| s.ov.inspector.set_open(panel));
            w.rt.set_system_dark(theme == "dark");
            let rgba = w.drawn(&[("theme", json!(theme)), ("background", json!("none")), ("background.light", json!("none"))]);
            let card = w.rect("main-pane");
            let at = |x: f32, y: f32| {
                let i = ((y as u32 * WIDE.0 + x as u32) * 4) as usize;
                [rgba[i] as i32, rgba[i + 1] as i32, rgba[i + 2] as i32]
            };
            let apart = |a: [i32; 3], b: [i32; 3]| (0..3).map(|c| (a[c] - b[c]).abs()).max().unwrap_or(0);
            let (left, bottom) = (card[0], card[1] + card[3] - 1.0);
            for y in [card[1] + 120.0, card[1] + card[3] * 0.5, bottom - 20.0] {
                let by = apart(at(left, y), at(left + 4.0, y));
                assert!(by >= 3, "{screen} panel {panel} {theme}: the card's left edge shows at y {y}: {by}");
            }
            for x in [card[0] + 40.0, card[0] + card[2] * 0.5] {
                let by = apart(at(x, bottom), at(x, bottom - 4.0));
                assert!(by >= 3, "{screen} panel {panel} {theme}: the card's bottom edge shows at x {x}: {by}");
            }
        }
    }
}
