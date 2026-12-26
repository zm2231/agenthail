use rune_kit::Kit;
use feed::look::{self as fl, View, Wallpaper};
use rune::{Color, El, col, el, row, text};

use super::controls::chosen;
use super::{Prefs, set, writing};
use agenthail_ui::theme::{self, META};

const TILE_COLUMNS: usize = 4;
const TILE_COLUMNS_COMPACT: usize = 3;
const TILE_WIDTH: f32 = 120.0;

pub(super) fn swatch_fill(s: &Prefs, value: &str) -> El {
    let key = match fl::parse_background(value) {
        Some(Wallpaper::Image(path)) => path,
        Some(Wallpaper::Linear { angle, stops }) => {
            let stops: Vec<(f32, Color)> = stops.iter().map(|(c, at)| (*at, Color { r: fl::linear(c[0]), g: fl::linear(c[1]), b: fl::linear(c[2]), a: 1.0 })).collect();
            return el().linear_gradient(angle.to_radians(), stops);
        }
        Some(Wallpaper::Mesh { columns, rows, colors }) if !s.appearance.thumbs.contains_key(value) => {
            let (w, h, rgba) = fl::mesh(columns, rows, &colors, 1.6);
            let p = rune::Pixels::new();
            p.set(w, h, rgba);
            return el().pixels(&p);
        }
        _ => value.to_string(),
    };
    match s.appearance.thumbs.get(&key) {
        Some(p) => el().pixels_fit(p, rune::SurfaceFit::Fill),
        None => el().fill(theme::selected()),
    }
}

pub(super) fn tile(name: &str, key: String, fill: El, selected: bool, press: impl Fn(&mut Prefs, &mut rune::Tx) + 'static, k: &Kit) -> El {
    let border = if selected { (2.5, k.c.border_focus) } else { (1.0, theme::line()) };
    let tile = if agenthail_ui::form::touch() { col().w(1.0).grow(1.0).min_w(0.0) } else { col().w(TILE_WIDTH) };
    tile
        .gap(4.0)
        .items_center()
        .key(key)
        .role("button")
        .label(name.to_string())
        .checked(selected)
        .on_press(press)
        .child(el().w_full().h(56.0).radius(10.0).padding(2.0).border(border.0, border.1).child(fill.w_full().h_full().radius(6.0)))
        .child(text(name.to_string()).font(k.text(if selected { rune::TextStyle { weight: 600.0, ..META } } else { META })).color(if selected { theme::ink() } else { theme::ink2() }).truncate())
}

pub(super) fn grid(s: &Prefs, view: &View, k: &Kit) -> El {
    let dark = theme::paint().dark;
    let current = chosen(view, "background", "").to_string();
    let presets = match &s.appearance.presets {
        Some(Ok(p)) => p.clone(),
        _ => Vec::new(),
    };
    let mut tiles = Vec::new();
    for p in &presets {
        let fill = swatch_fill(s, if dark { &p.dark } else { &p.light });
        let (value, name) = (p.value.clone(), p.name.clone());
        let label = format!("background to {name}");
        tiles.push(tile(&p.name, format!("appearance-bg-{}", p.value), fill, current == p.value, move |s: &mut Prefs, _| {
            if !writing(s) {
                set(s, "background", &value, &label);
            }
        }, k));
    }
    tiles.push(tile("Desktop", "appearance-bg-desktop".into(), el().fill(theme::selected()), current == "desktop", |s: &mut Prefs, _| {
        if !writing(s) {
            set(s, "background", "desktop", "background to the desktop picture");
        }
    }, k));
    tiles.push(tile("None", "appearance-bg-none".into(), el().fill(theme::ground()), current == "none", |s: &mut Prefs, _| {
        if !writing(s) {
            set(s, "background", "none", "no background");
        }
    }, k));
    let preset = presets.iter().any(|p| p.value == current);
    let custom = current.starts_with("mesh:") || current.starts_with("gradient:") && !preset;
    let custom_fill = if custom { swatch_fill(s, &current) } else { el().fill(theme::selected()).center().child(text("Make…").font(k.text(META)).color(theme::ink2())) };
    tiles.push(tile("Custom…", "appearance-bg-custom".into(), custom_fill, custom, |s: &mut Prefs, _| {
        if !writing(s) {
            super::custom::open_mesh(s);
        }
    }, k));
    let image_fill = if current.starts_with("image:") { swatch_fill(s, &current) } else { el().fill(theme::selected()).center().child(text("Choose…").font(k.text(META)).color(theme::ink2())) };
    tiles.push(tile("Image…", "appearance-bg-image".into(), image_fill, current.starts_with("image:"), super::choose_image, k));
    let mut grid = col().w_full().gap(12.0).px(16.0).py(12.0).key("appearance-backgrounds");
    let mut it = tiles.into_iter().map(|tile| super::super::standing::faded(s, tile)).peekable();
    let columns = if agenthail_ui::form::compact() { TILE_COLUMNS_COMPACT } else { TILE_COLUMNS };
    while it.peek().is_some() {
        let line: Vec<El> = it.by_ref().take(columns).collect();
        let short = if agenthail_ui::form::touch() { columns - line.len() } else { 0 };
        grid = grid.child(row().w_full().gap(12.0).children(line).children((0..short).map(|_| el().w(1.0).grow(1.0))));
    }
    if s.appearance.presets.is_none() {
        grid = grid.child(text("Reading the built-in backgrounds…").font(k.text(META)).color(theme::ink2()));
    }
    if let Some(Err(f)) = &s.appearance.presets {
        grid = grid.child(text(format!("Couldn't read the built-in backgrounds: {}", f.message)).font(k.text(META)).color(theme::fail()).wrap());
    }
    grid
}
