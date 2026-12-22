use rune::{El, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};

use crate::App;
use agenthail_ui::form;
use agenthail_ui::rows::{Part, hash};
use agenthail_ui::theme::{self, META, space};

const HEIGHT: f32 = 22.0;
const BAR_W: f32 = 40.0;
const BAR_H: f32 = 3.0;
const DOT: f32 = 6.0;
const COMPUTERS_NAMED: usize = 3;
const NEAR: f64 = 80.0;
const OVER: f64 = 95.0;

#[derive(Hash)]
struct Meter {
    who: String,
    tier: u8,
    fill: u32,
    pct: String,
    until: String,
}

#[derive(Hash)]
struct Computer {
    id: String,
    label: String,
    full: String,
    up: bool,
}

fn tier_color(tier: u8) -> rune::Color {
    match tier {
        2 => theme::fail(),
        1 => theme::you(),
        _ => theme::ink2(),
    }
}

fn meters(s: &App) -> Vec<Meter> {
    feed::derive::meter::shown(&s.ov.d.usage, s.now)
        .into_iter()
        .map(|m| {
            let pct = m.percent;
            let tier = if pct > OVER { 2 } else if pct > NEAR { 1 } else { 0 };
            Meter { who: m.who, tier, fill: ((BAR_W as f64 * pct / 100.0).clamp(2.0, BAR_W as f64) as f32).to_bits(), pct: format!("{pct:.0}%"), until: m.until }
        })
        .collect()
}

fn computers(s: &App) -> Vec<Computer> {
    let named = feed::projects::host_labels(s.ov.d.hosts.iter().map(|h| (h.id.as_str(), h.name.as_str())));
    s.ov.d
        .hosts
        .iter()
        .map(|h| {
            let label = named.get(&h.id).cloned().unwrap_or_else(|| h.name.clone());
            let full = if label.starts_with(&h.name) { label.clone() } else { h.name.clone() };
            Computer { id: h.id.clone(), label, full, up: matches!(h.state.as_str(), "local" | "connected") }
        })
        .collect()
}

fn dot(up: bool, k: &Kit) -> El {
    let d = k.text_size(DOT);
    el().size(d, d).radius(d / 2.0).fill(if up { theme::ink3() } else { theme::fail() })
}

fn words(t: impl Into<String>, k: &Kit) -> El {
    text(t.into()).font(k.text(META)).color(theme::ink3())
}

fn computers_el(hosts: &[Computer], k: &Kit) -> Option<El> {
    let down = hosts.iter().filter(|h| !h.up).count();
    if hosts.len() <= 1 && down == 0 {
        return None;
    }
    let state = |up: bool| if up { "connected" } else { "not connected" };
    if hosts.len() > COMPUTERS_NAMED {
        let said = if down == 0 { format!("{} computers", hosts.len()) } else { format!("{} computers · {down} not connected", hosts.len()) };
        let each = hosts.iter().map(|h| format!("{}: {}", h.full, state(h.up))).collect::<Vec<_>>().join("\n");
        return Some(row().key("status-computers").gap(k.text_size(space::S4)).items_center().help(each).label(said.clone()).child(dot(down == 0, k)).child(words(said, k)));
    }
    let mut r = row().key("status-computers").gap(k.text_size(space::S12)).items_center().shrink().min_w(0.0);
    for h in hosts {
        let name = text(h.label.clone()).font(k.text(META)).color(if h.up { theme::ink3() } else { theme::fail() }).truncate().max_w(160.0);
        r = r.child(row().key(format!("status-computer-{}", h.id)).gap(k.text_size(space::S4)).items_center().help(format!("{}: {}", h.full, state(h.up))).child(dot(h.up, k)).child(name));
    }
    Some(r)
}

pub fn offline(s: &App, k: &Kit) -> Option<El> {
    let hosts = computers(s);
    let down: Vec<&str> = hosts.iter().filter(|h| !h.up).map(|h| h.full.as_str()).collect();
    (!down.is_empty()).then(|| row().key("offline-computers").gap(k.text_size(space::S8)).items_center().label(format!("Not connected: {}", down.join(", "))).child(dot(false, k)).child(words(format!("{} not connected", down.len()), k)))
}

fn meters_el(meters: &[Meter], k: &Kit) -> El {
    let h = form::target(k.text_size(HEIGHT));
    let mut r = row().key("usage-meters").h(h).shrink().min_w(0.0).flex_wrap().clip_soft(0.0).a11y_clip().gap(k.text_size(space::S12)).px(space::S4).radius(theme::radius::CONTROL).hover(theme::hover()).label("Usage by account").on_press(crate::ui::accounts::open);
    for m in meters {
        let color = tier_color(m.tier);
        let bar = row().w(BAR_W).h(BAR_H).radius(BAR_H / 2.0).fill(theme::line()).child(el().w(f32::from_bits(m.fill)).h(BAR_H).radius(BAR_H / 2.0).fill(color));
        let mut one = row().key(format!("meter-{}", m.who)).h(h).gap(k.text_size(space::S4)).items_center().help(m.until.clone()).child(words(format!("{} {}", m.who, m.pct), k)).child(bar);
        if !m.until.is_empty() {
            one = one.child(words(m.until.clone(), k).key("until"));
        }
        if m.tier > 0 {
            one = one.label(format!("{} {}, nearly used up", m.who, m.pct));
        }
        r = r.child(one);
    }
    r
}

fn version_el(s: &App, version: &str, k: &Kit) -> El {
    let restart = Button::new(if s.link.starting { "Restarting…" } else { "Restart for this version" })
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .disabled(s.link.starting)
        .on_press(crate::ui::connect::start_daemon)
        .build(k)
        .key("version-restart");
    row()
        .gap(k.text_size(space::S4))
        .items_center()
        .shrink()
        .min_w(0.0)
        .child(icon(&rune_theme_opencode::icons::INFO, k.text_size(12.0)).color(theme::you()))
        .child(text(version.to_string()).font(k.text(META)).color(theme::you()).truncate().shrink())
        .child(restart)
}

pub fn bar(s: &App, k: &Kit, main_kit: &Kit) -> El {
    part(s, k, main_kit).el()
}

pub fn part<'a>(s: &'a App, k: &'a Kit, main_kit: &'a Kit) -> Part<'a> {
    let meters = meters(s);
    let hosts = computers(s);
    let down = crate::ui::connect::bar(s, main_kit);
    let entry = crate::pairing::view::entry(s);
    let shows = hash(&(&meters, &s.ov.inbox.version, s.link.starting, &hosts, &entry));
    let build = move |down: Option<El>| {
        let mut r = row().key("status-bar").w_full().h(form::target(k.text_size(HEIGHT))).px(space::S12).gap(k.text_size(space::S12)).items_center().fill(theme::paint().side);
        r = r.children(entry.as_ref().map(|e| crate::pairing::view::entry_el(e, k)).or_else(|| computers_el(&hosts, k)));
        if let Some(down) = down {
            r = r.child(down);
        } else if let Some(v) = &s.ov.inbox.version {
            r = r.child(version_el(s, v, k));
        }
        r.child(el().grow(1.0)).child(meters_el(&meters, k))
    };
    if down.is_some() {
        return Part::always("status-bar", move || build(down));
    }
    Part::group("status-bar", Some(shows), move || build(None))
}
