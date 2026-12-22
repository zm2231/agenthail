use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::time::Duration;

use feed::catalog::Client;
use feed::host::Endpoint;
use feed::wake::Sender;
use feed::watch::Reconnect;
use feed::look::{self as fl, Fit, Look, Rgb, Tint, View, Wallpaper};
use rune::{Color, Cx, El, Pixels, PixelsWrap, SystemMaterial, Tx, el};
use rune_kit::{Kit, KitCx, KitEnv, KitTheme};

use agenthail_ui::legible::{Backdrops, hold_kit, hold_paint, over};

use agenthail_ui::text_roles::{Role, Roles};
use agenthail_ui::theme::{self, Paint};
use agenthail_ui::wake::channel;

const SAMPLE_SIDE: u32 = 512;
const WASH: Color = Color { r: 1.0, g: 1.0, b: 1.0, a: 0.025 };
const SIGN_IN_WAIT: Duration = Duration::from_secs(10);
const FIRST_READ_RETRY: Duration = Duration::from_secs(10);

type Raw = (u32, u32, Vec<u8>);

struct Picture {
    pixels: Pixels,
    original: (u32, u32),
    brightest: Raw,
    darkest: Raw,
    worst: HashMap<(bool, usize, [u32; 3]), Rgb>,
    see_through: bool,
}

enum Got {
    Device(String),
    View(u64, Box<View>),
    Image(String, u32, Result<fl::Decoded, String>),
    Problem(Option<String>),
}

#[derive(Default)]
struct State {
    look: Look,
    view: Option<View>,
    device: String,
    pictures: HashMap<String, Result<Picture, String>>,
    meshes: HashMap<String, Picture>,
    kits: Vec<(String, KitTheme)>,
    rx: Option<Receiver<Got>>,
    tx: Option<Sender<Got>>,
    problem: Option<String>,
    area: (f32, f32),
    scale: f32,
    applied: u64,
    generation: u64,
    seen_main: u64,
    seen_settings: u64,
    increased: bool,
    screen: u32,
    held_scale: Option<f32>,
    accent: Option<Rgb>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State { area: (1440.0, 900.0), scale: 2.0, ..State::default() });
    static DEEP: Cell<Color> = const { Cell::new(Color::BLACK) };
}

pub fn view() -> Option<View> {
    STATE.with_borrow(|s| s.view.clone())
}

pub fn accent() -> Option<Color> {
    STATE.with_borrow(|s| s.accent.map(rgb))
}

pub fn text_scale() -> Option<f32> {
    STATE.with_borrow(|s| s.view.is_some().then_some(s.look.text_scale))
}

pub fn hold_text_scale(scale: Option<f32>) {
    STATE.with_borrow_mut(|s| {
        s.held_scale = scale;
        if let Some(scale) = scale.filter(|scale| *scale != s.look.text_scale) {
            s.look.text_scale = scale;
            s.generation += 1;
        }
    });
}

pub fn device() -> String {
    STATE.with_borrow(|s| s.device.clone())
}

pub fn problem() -> Option<String> {
    STATE.with_borrow(|s| {
        let failed = s.look.images().into_iter().find_map(|p| match s.pictures.get(&p) {
            Some(Err(e)) => Some(format!("Couldn't show the background {p}: {e}")),
            _ => None,
        });
        s.problem.clone().or(failed)
    })
}

fn scheme_of(look: &Look) -> rune::ColorScheme {
    match look.theme {
        fl::Theme::System => rune::ColorScheme::System,
        fl::Theme::Dark => rune::ColorScheme::Dark,
        fl::Theme::Light => rune::ColorScheme::Light,
    }
}

static TICKET: AtomicU64 = AtomicU64::new(0);
static SCREEN: AtomicU32 = AtomicU32::new(2880);
static CHOSEN: AtomicU64 = AtomicU64::new(0);

pub fn ticket() -> u64 {
    TICKET.fetch_add(1, Ordering::Relaxed) + 1
}

pub fn take_view(ticket: u64, view: View) {
    STATE.with_borrow_mut(|s| {
        if let Some(tx) = &s.tx {
            let _ = tx.send(Got::View(ticket, Box::new(view)));
        }
    });
}

#[cfg(test)]
static FOLLOWERS: AtomicU32 = AtomicU32::new(0);

fn start(s: &mut State) {
    let (tx, rx) = channel();
    s.rx = Some(rx);
    s.tx = Some(tx.clone());
    s.screen = screen_side();
    SCREEN.store(s.screen, Ordering::Relaxed);
    if crate::settings::fixtures() {
        let _ = tx.send(Got::View(ticket(), Box::default()));
    } else {
        #[cfg(test)]
        FOLLOWERS.fetch_add(1, Ordering::SeqCst);
        std::thread::spawn(move || follow(tx));
    }
}

fn redecode(s: &mut State) {
    let side = screen_side();
    if side == s.screen {
        return;
    }
    s.screen = side;
    SCREEN.store(side, Ordering::Relaxed);
    let (Some(tx), paths) = (s.tx.clone(), s.look.images()) else { return };
    let chosen = CHOSEN.load(Ordering::Relaxed);
    std::thread::spawn(move || {
        let Ok(client) = Endpoint::local().and_then(|e| e.client()) else { return };
        for path in paths {
            if SCREEN.load(Ordering::Relaxed) != side || CHOSEN.load(Ordering::Relaxed) != chosen {
                return;
            }
            let got = client.ui_background(&path).and_then(|data| fl::decode(&data, side, SAMPLE_SIDE));
            if tx.send(Got::Image(path, side, got)).is_err() {
                return;
            }
        }
    });
}

fn screen_side() -> u32 {
    rune::displays().iter().map(|d| d.size.0.max(d.size.1)).max().unwrap_or(2880)
}

struct Reader {
    class: &'static str,
    device: String,
    decoded_at: u32,
    fetched: Vec<String>,
    tx: Sender<Got>,
}

fn follow(tx: Sender<Got>) {
    let mut client = loop {
        match Endpoint::local().and_then(|e| e.client()) {
            Ok(client) => break client,
            Err(e) => {
                if tx.send(Got::Problem(Some(format!("Can't read appearance settings without Agenthail's sign-in ({e}); waiting for it.")))).is_err() {
                    return;
                }
                std::thread::sleep(SIGN_IN_WAIT);
            }
        }
    };
    let device = feed::platform::current().device_name();
    if tx.send(Got::Device(device.clone())).is_err() {
        return;
    }
    let reader = RefCell::new(Reader { class: feed::platform::current().device_class(), device, decoded_at: 0, fetched: Vec::new(), tx: tx.clone() });
    let mut cursor: Option<u64> = None;
    let mut reconnect = Reconnect::default();
    loop {
        if let Ok(fresh) = Endpoint::local().and_then(|e| e.client()) {
            client = fresh;
        }
        let after = match cursor {
            Some(after) => after,
            None => match client.base_settings() {
                Ok(base) => base.event_cursor,
                Err(f) => {
                    if tx.send(Got::Problem(Some(format!("Couldn't read appearance settings: {}", f.message)))).is_err() {
                        return;
                    }
                    std::thread::sleep(FIRST_READ_RETRY);
                    continue;
                }
            },
        };
        let (open, last, heard) = (Cell::new(true), Cell::new(after), Cell::new(false));
        let result = client.follow_events(
            after,
            || open.set(read(&client, &mut reader.borrow_mut())),
            |kind, id| {
                last.set(last.get().max(id));
                heard.set(true);
                if kind == "ui.changed" || kind == "stream.reset" {
                    open.set(read(&client, &mut reader.borrow_mut()));
                }
                open.get()
            },
        );
        if !open.get() {
            return;
        }
        cursor = Some(last.get());
        if heard.get() {
            reconnect.reset();
        }
        if let Err(e) = result
            && tx.send(Got::Problem(Some(format!("Can't follow appearance changes right now ({e}); reconnecting.")))).is_err()
        {
            return;
        }
        std::thread::sleep(reconnect.next());
    }
}

fn read(client: &Client, r: &mut Reader) -> bool {
    let ticket = ticket();
    let view = match client.ui_view(r.class, &r.device) {
        Ok(view) => view,
        Err(f) => return r.tx.send(Got::Problem(Some(format!("Couldn't read appearance settings: {}", f.message)))).is_ok(),
    };
    let paths = Look::from_view(&view).images();
    let side = SCREEN.load(Ordering::Relaxed);
    if side != r.decoded_at {
        r.decoded_at = side;
        r.fetched.clear();
    }
    r.fetched.retain(|p| paths.contains(p));
    if r.tx.send(Got::View(ticket, Box::new(view))).is_err() {
        return false;
    }
    for path in paths {
        if r.fetched.contains(&path) {
            continue;
        }
        let got = client.ui_background(&path).and_then(|data| fl::decode(&data, side, SAMPLE_SIDE));
        if got.is_ok() {
            r.fetched.push(path.clone());
        }
        if r.tx.send(Got::Image(path, side, got)).is_err() {
            return false;
        }
    }
    true
}

fn picture(d: fl::Decoded) -> Picture {
    let pixels = Pixels::new();
    let (w, h, rgba) = d.shown;
    pixels.set(w, h, rgba);
    Picture { pixels, original: d.original, brightest: d.brightest, darkest: d.darkest, worst: HashMap::new(), see_through: d.see_through }
}

impl Picture {
    fn size(&self, scale: f32, screen: u32) -> (f32, f32) {
        let (w, h) = (self.original.0 as f32, self.original.1 as f32);
        let fit = (screen as f32 / w.max(h).max(1.0)).min(1.0);
        (w * fit / scale.max(1.0), h * fit / scale.max(1.0))
    }

    fn worst(&mut self, bright: bool, blur: f32, shown: (f32, f32), ground: Rgb) -> Rgb {
        let sample = if bright { &self.brightest } else { &self.darkest };
        let per_point = (sample.0 as f32 / shown.0.max(1.0)).min(sample.1 as f32 / shown.1.max(1.0));
        let cell = (blur * per_point).round().max(1.0) as usize;
        let under = ground.map(quant);
        *self.worst.entry((bright, cell, under)).or_insert_with(|| fl::worst(&on_ground(&sample.2, under), sample.0, bright, cell))
    }
}

fn on_ground(rgba: &[u8], ground: [u32; 3]) -> std::borrow::Cow<'_, [u8]> {
    if rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255) {
        return std::borrow::Cow::Borrowed(rgba);
    }
    let under = ground.map(|c| c.min(255) as f32);
    let mix = |c: u8, g: f32, a: f32| (g + (c as f32 - g) * a).round() as u8;
    std::borrow::Cow::Owned(
        rgba.as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| {
                let a = p[3] as f32 / 255.0;
                [mix(p[0], under[0], a), mix(p[1], under[1], a), mix(p[2], under[2], a), 255]
            })
            .collect(),
    )
}

pub fn release_text_scale() {
    STATE.with_borrow_mut(|s| {
        s.held_scale = None;
        relook(s);
        s.generation += 1;
    });
}

fn relook(s: &mut State) {
    if let Some(v) = &s.view {
        s.look = if s.increased { Look::with_increased_contrast(v) } else { Look::from_view(v) };
        if let Some(scale) = s.held_scale {
            s.look.text_scale = scale;
        }
        #[cfg(all(debug_assertions, target_os = "ios"))]
        match std::env::var("AGENTHAIL_THEME").as_deref() {
            Ok("dark") => s.look.theme = fl::Theme::Dark,
            Ok("light") => s.look.theme = fl::Theme::Light,
            _ => {}
        }
    }
}

fn pump(s: &mut State) {
    if s.rx.is_none() {
        start(s);
    }
    let got: Vec<Got> = s.rx.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
    for g in got {
        if matches!(&g, Got::Problem(p) if *p == s.problem) {
            continue;
        }
        s.generation += 1;
        match g {
            Got::Device(d) => s.device = d,
            Got::View(ticket, v) if ticket > s.applied => {
                s.applied = ticket;
                s.view = Some(*v);
                let before = s.look.images();
                relook(s);
                if s.look.images() != before {
                    CHOSEN.fetch_add(1, Ordering::Relaxed);
                }
                redecode(s);
                let keep = s.look.images();
                s.pictures.retain(|p, _| keep.contains(p));
                let meshes = [wallpaper_key(&s.look.background), wallpaper_key(&s.look.background_light)];
                s.meshes.retain(|k, _| meshes.contains(k));
                s.problem = None;
            }
            Got::View(..) => {}
            Got::Image(path, side, _) if side != s.screen || !s.look.images().contains(&path) => {}
            Got::Image(path, _, Ok(d)) => {
                let p = picture(d);
                s.pictures.insert(path, Ok(p));
            }
            Got::Image(path, _, Err(e)) => {
                if !matches!(s.pictures.get(&path), Some(Ok(_))) {
                    s.pictures.insert(path, Err(e));
                }
            }
            Got::Problem(p) => s.problem = p,
        }
    }
}

pub enum Window {
    Main,
    Settings,
}

pub fn poll(window: Window, tx: &mut Tx) -> bool {
    let (changed, other) = STATE.with_borrow_mut(|s| {
        pump(s);
        let generation = s.generation;
        let (mine, theirs) = match window {
            Window::Main => (&mut s.seen_main, s.seen_settings),
            Window::Settings => (&mut s.seen_settings, s.seen_main),
        };
        let changed = *mine != generation;
        *mine = generation;
        if changed && s.view.is_some() {
            tx.set_color_scheme(scheme_of(&s.look));
        }
        (changed, theirs != generation)
    });
    if other && matches!(window, Window::Main) {
        crate::settings::nudge();
    }
    changed
}

#[cfg(test)]
pub fn generation() -> u64 {
    STATE.with_borrow_mut(|s| {
        pump(s);
        s.generation
    })
}

pub fn tabs() -> feed::tabs::Setting {
    tabs_setting().unwrap_or_default()
}

pub fn tabs_setting() -> Option<feed::tabs::Setting> {
    STATE.with_borrow(|s| s.view.as_ref().map(|v| feed::tabs::setting(&v.values)))
}

pub fn poll_seen(seen: &mut u64, tx: &mut Tx) -> bool {
    STATE.with_borrow_mut(|s| {
        pump(s);
        let changed = *seen != s.generation;
        *seen = s.generation;
        if changed && s.view.is_some() {
            tx.set_color_scheme(scheme_of(&s.look));
        }
        changed
    })
}

fn rgb(c: Rgb) -> Color {
    Color { r: fl::linear(c[0]), g: fl::linear(c[1]), b: fl::linear(c[2]), a: 1.0 }
}

fn srgb(c: Color) -> Rgb {
    [fl::gamma(c.r), fl::gamma(c.g), fl::gamma(c.b)]
}

fn base(dark: bool) -> Paint {
    if dark { Paint::dark() } else { Paint::plain_light().map(agenthail_ui::cream::cream) }
}

fn text_surfaces(dark: bool) -> [Rgb; 3] {
    let p = base(dark);
    [p.ground, p.side, p.raised].map(srgb)
}

fn ground_rgb(dark: bool) -> Rgb {
    srgb(base(dark).side)
}

fn wallpaper_key(w: &Wallpaper) -> String {
    format!("{w:?}")
}

fn worst_of(s: &mut State, dark: bool, bright: bool) -> Option<Rgb> {
    let w = s.look.wallpaper(dark).clone();
    let blur = if s.look.translucent(dark) { s.look.blur / 3.0 } else { 0.0 };
    let (area, scale, fit, position, screen) = (s.area, s.scale, s.look.fit, s.look.position, s.screen);
    match &w {
        Wallpaper::Image(path) => s.pictures.get_mut(path).and_then(|p| p.as_mut().ok()).map(|p| {
            let placed = fl::place(fit, position, p.size(scale, screen), area);
            p.worst(bright, blur, (placed.rect[2], placed.rect[3]), ground_rgb(dark))
        }),
        Wallpaper::Mesh { .. } => mesh_picture(s, &w).map(|p| p.worst(bright, blur, area, ground_rgb(dark))),
        Wallpaper::Linear { stops, .. } => {
            let key = |c: &Rgb| fl::luminance(*c);
            let colors = stops.iter().map(|(c, _)| *c);
            if bright { colors.max_by(|a, b| key(a).total_cmp(&key(b))) } else { colors.min_by(|a, b| key(a).total_cmp(&key(b))) }
        }
        Wallpaper::None | Wallpaper::Desktop => None,
    }
}

fn samples(s: &mut State, dark: bool, ground: Rgb) -> [Rgb; 3] {
    let worst = worst_of(s, dark, dark).unwrap_or(ground);
    let other = worst_of(s, dark, !dark).unwrap_or(worst);
    [worst, other, if exposed(s, dark) { ground } else { worst }]
}

fn exposed(s: &State, dark: bool) -> bool {
    let Wallpaper::Image(path) = s.look.wallpaper(dark) else { return false };
    let Some(Ok(p)) = s.pictures.get(path) else { return true };
    if p.see_through {
        return true;
    }
    let placed = fl::place(s.look.fit, s.look.position, p.size(s.scale, s.screen), s.area);
    let [x, y, w, h] = placed.rect;
    !placed.tile && s.look.fit != Fit::Cover && (x > 0.5 || y > 0.5 || x + w < s.area.0 - 0.5 || y + h < s.area.1 - 0.5)
}

fn mesh_picture<'a>(s: &'a mut State, w: &Wallpaper) -> Option<&'a mut Picture> {
    let Wallpaper::Mesh { columns, rows, colors } = w else { return None };
    let key = wallpaper_key(w);
    if !s.meshes.contains_key(&key) {
        let (mw, mh, rgba) = fl::mesh(*columns, *rows, colors, 1.0);
        let d = fl::Decoded { original: (mw, mh), shown: (mw, mh, rgba.clone()), brightest: (mw, mh, rgba.clone()), darkest: (mw, mh, rgba), see_through: false };
        s.meshes.insert(key.clone(), picture(d));
    }
    s.meshes.get_mut(&key)
}

fn tint_rgb(look: &Look, dark: bool, accent: Rgb) -> Rgb {
    match look.tint {
        Tint::Ground => ground_rgb(dark),
        Tint::Accent => accent,
        Tint::Color(c) => c,
    }
}

fn quant(x: f32) -> u32 {
    (x.clamp(0.0, 1.0) * 255.0).round() as u32
}

const KEPT_KITS: usize = 16;
const LIGHT_OFF_TRACK: f32 = 0.14;

fn cached(s: &mut State, key: String, build: impl Fn(&KitEnv) -> Kit + 'static) -> KitTheme {
    let hit = match s.kits.iter().position(|(k, _)| *k == key) {
        Some(i) => s.kits.remove(i),
        None => (key, KitTheme::new(build)),
    };
    let theme = hit.1.clone();
    s.kits.insert(0, hit);
    s.kits.truncate(KEPT_KITS);
    theme
}

fn main_kit(env: &KitEnv, paint: &Paint, roles: Roles, drawn: bool, behinds: Backdrops, scale: f32) -> Kit {
    let neutral = Kit::neutral(paint.dark);
    let mut k = if env.increased_contrast { neutral.increased_contrast() } else { neutral };
    if !paint.dark {
        agenthail_ui::cream::kit(&mut k);
    }
    toned(&mut k, paint, roles, drawn);
    finger_sized(hold_kit(k, env.increased_contrast, behinds).with_text_scale(scale))
}

fn chrome_kit(env: &KitEnv, paint: &Paint, roles: Roles, drawn: bool, behinds: Backdrops, scale: f32) -> Kit {
    let base = rune_theme_opencode::kit(paint.dark);
    let mut k = if env.increased_contrast { base.increased_contrast() } else { base.clone() };
    if !paint.dark {
        agenthail_ui::cream::kit(&mut k);
    }
    toned(&mut k, paint, roles, drawn);
    finger_sized(hold_kit(k, env.increased_contrast, behinds).with_text_scale(scale))
}

fn toned(k: &mut Kit, p: &Paint, roles: Roles, drawn: bool) {
    let c = &mut k.c;
    c.bg_deep = if drawn { p.side } else { Color::TRANSPARENT };
    (c.bg_base, c.page) = (p.pane, p.pane);
    (c.layer_01, c.surface_base, c.surface_raised, c.surface_raised_base) = (p.raised, p.raised, p.raised, p.raised);
    c.surface_float = p.float;
    (c.hover, c.surface_hover, c.surface_raised_hover) = (p.hover, p.hover, over(p.hover, p.raised));
    (c.pressed, c.bg_accent, c.knob_on) = (p.selected, p.accent, theme::mark_on(p.accent));
    (c.knob, c.layer_04) = if p.dark { (p.ink, p.selected) } else { (p.ink2, Color::BLACK.alpha(LIGHT_OFF_TRACK)) };
    (c.border_muted, c.border_weak) = (p.edge, p.line);
    (c.border_focus, c.icon_accent) = (p.accent, p.accent);
    (c.bg_icon_button_contrast, c.submit_fg) = (p.you_fill, theme::on_you());
    (c.submit_hover, c.submit_highlight) = (Color::BLACK.alpha(0.06), Color::BLACK.alpha(0.12));
    (c.text_strong, c.text_base, c.text_accent) = (p.ink, p.ink, roles.link);
    (c.text_weak, c.text_muted, c.text_faint) = (p.ink2, p.ink2, p.ink3);
    for (state, ink, wash) in [(&mut c.warning, p.you, p.you_wash), (&mut c.danger, p.fail, p.fail.alpha(0.12)), (&mut c.success, p.pass, p.pass.alpha(0.12)), (&mut c.info, p.ink2, p.hover)] {
        (state.fg, state.icon, state.bg, state.border) = (ink, ink, wash, Color::TRANSPARENT);
    }
    k.motion.hover = Some((theme::FADE, theme::FADE));
    let float = vec![theme::float_shadow(p.dark)];
    (k.elevation.floating, k.elevation.overlay, k.elevation.md) = (float.clone(), float.clone(), float);
    (k.elevation.raised, k.elevation.button_neutral, k.elevation.button_contrast) = (Vec::new(), Vec::new(), Vec::new());
    k.metrics.popup_backdrop = (p.float.a < 1.0).then_some(rune_kit::PopupBackdrop { sigma: p.blur, fill_alpha: 1.0, fill: Some(p.float) });
    k.metrics.popover = (p.float.a < 1.0).then(|| rune_kit::PopoverMetrics { border_color: Some(p.edge), ..rune_kit::PopoverMetrics::kit(k) });
    k.metrics.radio_look = Some(rune_kit::RadioLook { border_width: 1.0, unchecked_border: Some(p.ink3), ..rune_kit::RadioLook::kit(k) });
    k.roles = roles.kit();
    k.c.warning.fg = roles.needs_attention;
    k.metrics.switch_look = Some(rune_kit::SwitchLook::flat(k));
}

pub(crate) fn finger_sized(mut k: Kit) -> Kit {
    if !agenthail_ui::form::touch() {
        return k;
    }
    let target = agenthail_ui::form::TARGET;
    let (mut push, mut square) = (k.metrics.button.unwrap_or_else(|| rune_kit::ButtonMetrics::kit(&k)), k.metrics.icon_button.unwrap_or_else(|| rune_kit::IconButtonMetrics::kit(&k)));
    for b in [&mut push.mini, &mut push.small, &mut push.regular, &mut push.large, &mut push.extra_large] {
        b.height = b.height.max(target);
    }
    for b in [&mut square.mini, &mut square.small, &mut square.regular, &mut square.large, &mut square.extra_large] {
        b.size = b.size.max(target);
    }
    (k.metrics.button, k.metrics.icon_button) = (Some(push), Some(square));
    k.metrics.segmented = Some(rune_kit::SegmentedMetrics { height: target, ..rune_kit::SegmentedMetrics::kit(&k) });
    let fields = k.metrics.field.unwrap_or_else(|| rune_kit::FieldMetrics::kit(&k));
    k.metrics.field = Some(rune_kit::FieldMetrics { height: fields.height.max(target), large_height: fields.large_height.max(target), ..fields });
    k.segments_fit_labels = true;
    k
}

fn kit_key(paint: &Paint, roles: &Roles, drawn: bool, behinds: Backdrops, scale: f32) -> String {
    let q = |c: Color| [quant(fl::gamma(c.r)), quant(fl::gamma(c.g)), quant(fl::gamma(c.b)), quant(c.a)];
    let p = paint;
    let tokens = [p.ground, p.side, p.raised, p.float, p.pane, p.glass, p.hover, p.selected, p.line, p.ink, p.ink2, p.ink3, p.working, p.accent, p.on_accent, p.you, p.you_fill, p.you_wash, p.fail, p.pass, p.edge];
    let colors: Vec<[u32; 4]> = tokens.into_iter().chain(behinds).chain(Role::ALL.map(|r| roles.get(r))).map(q).collect();
    format!("{}:{drawn}:{}:{}:{}:{colors:?}", paint.dark, scale.to_bits(), paint.blur.to_bits(), agenthail_ui::form::touch())
}

fn served(look: &Look, dark: bool, system_accent: Rgb) -> (Paint, Roles, Rgb) {
    let mut paint = if dark { Paint::dark() } else { Paint::plain_light() };
    let accent_rgb = look.accent.map(|(d, l)| if dark { d } else { l }).unwrap_or_else(|| fl::readable_text(system_accent, &text_surfaces(dark), dark, look.target));
    let role = |name: &str, fallback: Color| {
        if look.accent_roles.iter().any(|r| r == name) {
            return rgb(accent_rgb);
        }
        look.role(name, dark).map(rgb).unwrap_or(fallback)
    };
    paint.accent = rgb(accent_rgb);
    paint.ink = role("body", paint.ink);
    paint.ink2 = role("muted", paint.ink2);
    paint.ink3 = role("faint", paint.ink3);
    paint.you = role("needs-you", paint.you);
    paint.fail = role("error", paint.fail);
    paint.pass = role("done", paint.pass);
    paint.working = role("working", paint.accent);
    let roles = Roles {
        meta: role("meta", paint.ink3),
        link: role("link", paint.accent),
        code: role("code", paint.ink),
        working: paint.working,
        added: paint.pass,
        removed: role("diff.removed", paint.fail),
        peer: role("peer", paint.ink),
        needs_attention: paint.you,
        done: paint.pass,
        error: paint.fail,
    };
    if dark {
        return (paint, roles, accent_rgb);
    }
    (paint.map(agenthail_ui::cream::cream), agenthail_ui::cream::roles(roles), accent_rgb)
}

pub fn frame<S, R>(cx: &mut Cx<S>, session: bool, glass: bool, build: impl FnOnce(&mut Cx<S>, &theme::Themes) -> R) -> R {
    let system_dark = cx.system_dark();
    let system_accent = srgb(cx.accent());
    let increased = cx.system_increased_contrast();
    let (paint, kit, chrome) = STATE.with_borrow_mut(|s| {
        if increased != s.increased {
            s.increased = increased;
            relook(s);
        }
        let dark = s.look.dark(system_dark);
        let (mut paint, mut roles, accent_rgb) = served(&s.look, dark, system_accent);
        s.accent = Some(accent_rgb);
        paint.increased = increased;
        let translucent = glass && s.look.translucent(dark);
        let drawn = s.look.drawn(dark);
        let behinds = if translucent {
            let ground = ground_rgb(dark);
            let tint = tint_rgb(&s.look, dark, accent_rgb);
            let strength = if session { s.look.session_opacity } else { s.look.opacity };
            let [worst, other, bare] = samples(s, dark, ground);
            let (pane, pane_rgb) = s.look.pane_tint(dark, accent_rgb, worst, ground, tint, strength, s.look.pane_opacity);
            let (float, float_rgb) = s.look.pane_tint(dark, accent_rgb, worst, ground, tint, strength, s.look.float_opacity);
            paint.blur = s.look.blur / 3.0;
            paint.side = rgb(pane_rgb).alpha(pane);
            paint.pane = WASH;
            paint.glass = rgb(float_rgb).alpha(float);
            paint.float = paint.glass;
            paint.edge = Color::WHITE.alpha(s.look.border);
            let ink = if dark { [0.0; 3] } else { [1.0; 3] };
            [worst, other, bare].map(|w| rgb(fl::blend(fl::blend(ground, w, strength), ink, s.look.dim)))
        } else {
            paint.blur = 0.0;
            [paint.side; 3]
        };
        DEEP.set(over(if drawn { paint.side } else { Color::TRANSPARENT }, behinds[0]));
        let floors: Vec<Color> = behinds.iter().map(|&b| over(paint.side, b)).collect();
        hold_paint(&mut paint, &mut roles, &floors, s.look.target.max(if increased { 7.0 } else { 4.5 }), increased);
        let scale = s.look.text_scale * agenthail_ui::form::text_scale();
        let key = kit_key(&paint, &roles, drawn, behinds, scale);
        let kit = cached(s, format!("kit:{key}"), move |env| main_kit(env, &paint, roles, drawn, behinds, scale));
        let chrome = cached(s, format!("chrome:{key}"), move |env| chrome_kit(env, &paint, roles, drawn, behinds, scale));
        (paint, kit, chrome)
    });
    let themes = theme::Themes { main: kit, chrome };
    theme::set(paint);
    cx.with_kit(&themes.main, |cx| build(cx, &themes))
}

const DIFF_TINT_REACH: f32 = 0.35;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Pane,
    Float,
}

pub fn diff(k: &Kit, on: Surface) -> (Kit, rune_kit::diff::DiffLook) {
    let paint = theme::paint();
    let pane = over(paint.pane, DEEP.get());
    let behind = match on {
        Surface::Pane => pane,
        Surface::Float => over(paint.float, pane),
    };
    let mut kit = k.clone();
    (kit.c.bg_base, kit.c.page) = (behind, behind);
    let tinted = [rune_kit::TextRole::Added, rune_kit::TextRole::Removed].map(|role| behind.mix(kit.role_color(role), DIFF_TINT_REACH));
    let numbers = rune_kit::legible_on_all(kit.c.text_muted, &[behind, tinted[0], tinted[1]], if kit.is_increased_contrast() { 7.0 } else { 4.5 });
    let see_through = Color { a: k.c.bg_base.a, ..behind };
    let look = rune_kit::diff::DiffLook::from_kit(&kit).bg(see_through).faint(numbers).added_number(numbers).removed_number(numbers);
    (kit, look)
}

pub fn backdrop(session: bool) -> El {
    STATE.with_borrow_mut(|s| {
        let paint = theme::paint();
        let dark = paint.dark;
        let base = el().key("backdrop").absolute(0.0, 0.0).w_full().h_full().on_layout_any(|r, tx| {
            let scale = tx.scale();
            STATE.with_borrow_mut(|s| {
                s.area = (r[2], r[3]);
                if s.scale != scale {
                    s.scale = scale;
                    redecode(s);
                }
            });
        });
        if !s.look.drawn(dark) {
            let base = base.fill(rgb(ground_rgb(dark)));
            return if dark && s.look.glass { base.system_material(SystemMaterial::Glass) } else { base };
        }
        let strength = if session { s.look.session_opacity } else { s.look.opacity };
        let w = s.look.wallpaper(dark).clone();
        let art = match &w {
            Wallpaper::Image(path) => match s.pictures.get(path) {
                Some(Ok(p)) => {
                    let placed = fl::place(s.look.fit, s.look.position, p.size(s.scale, s.screen), s.area);
                    let wrap = if s.look.fit == Fit::Tile { PixelsWrap::Repeat } else { PixelsWrap::Extend };
                    let full = el().w_full().h_full();
                    Some(if placed.tile || s.look.fit == Fit::Cover { full.pixels_wrap(&p.pixels, placed.rect, wrap) } else { el().clip_rounded(0.0).w_full().h_full().child(el().absolute(placed.rect[0], placed.rect[1]).size(placed.rect[2], placed.rect[3]).pixels(&p.pixels)) })
                }
                _ => None,
            },
            Wallpaper::Mesh { .. } => mesh_picture(s, &w).map(|p| el().w_full().h_full().pixels(&p.pixels)),
            Wallpaper::Linear { angle, stops } => {
                let stops: Vec<(f32, Color)> = stops.iter().map(|(c, at)| (*at, rgb(*c))).collect();
                Some(el().w_full().h_full().linear_gradient(angle.to_radians(), stops))
            }
            Wallpaper::None | Wallpaper::Desktop => None,
        };
        let blur = if s.look.translucent(dark) { s.look.blur / 3.0 } else { 0.0 };
        let mut root = base.clip_rounded(0.0).fill(rgb(ground_rgb(dark)));
        if let Some(art) = art {
            root = root.child(el().absolute(0.0, 0.0).w_full().h_full().opacity(strength).blur(blur).child(art));
        }
        if s.look.dim > 0.0 {
            root = root.child(el().absolute(0.0, 0.0).w_full().h_full().fill(if dark { Color::BLACK } else { paint.float }.alpha(s.look.dim)));
        }
        root
    })
}

#[cfg(test)]
pub fn take_picture(path: &str, decoded: fl::Decoded) {
    STATE.with_borrow_mut(|s| {
        if let Some(tx) = &s.tx {
            let _ = tx.send(Got::Image(path.to_string(), s.screen, Ok(decoded)));
        }
    });
}

#[cfg(test)]
pub fn hold_glass(background: Wallpaper) {
    STATE.with_borrow_mut(|s| {
        s.look.background = background;
        s.look.glass = true;
        s.generation += 1;
    });
}

#[cfg(test)]
#[path = "look_tests.rs"]
mod tests;
