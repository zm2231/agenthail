use agenthail_ui::dialog::Dialog;
use agenthail_ui::form::TARGET;
use agenthail_ui::page::Page;
use agenthail_ui::theme::{self, BODY, META, PAGE, space};
use feed::computers::{self, Standing};
use rune::{Cx, El, IntoPressHandler, Tx, col, el, row, text, text_input};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, KitCx, KitTheme, Loader};

use super::{Joining, LOOPBACK, accept, close, on, open, paste, put_away, scan, stop_scan, typed, unpaired};
use crate::App;

const COLUMN: f32 = 420.0;
const CAMERA: f32 = 280.0;

pub fn screen(s: &App, cx: &mut Cx<App>, chrome: &KitTheme) -> Option<El> {
    if !unpaired() {
        return None;
    }
    let k = cx.kit();
    let page = crate::ui::connect::whole_page("pairing", col().w_full().max_w(COLUMN).gap(space::S16).children(steps(s, &k)));
    Some(cx.with_kit(chrome, |cx| crate::over::ui::frame(cx, s, None, Page::new(page), &k)))
}

fn steps(s: &App, k: &Kit) -> Vec<El> {
    match (&s.pair.invite, &s.pair.scan) {
        (Some(_), _) => confirm(s, k),
        (None, Some(scan)) => scanning(&scan.slot, k),
        (None, None) => ways(s, k),
    }
}

fn scanning(slot: &rune::NativeView, k: &Kit) -> Vec<El> {
    vec![
        said("Point the camera at the pairing code on your computer.", k),
        el().key("pairing-camera").w_full().h(CAMERA).radius(theme::radius::CARD).fill(theme::raised()).label("Camera").native_view(slot),
        wide_button("pairing-scan-stop", "Cancel", ButtonVariant::Neutral, stop_scan, k),
    ]
}

fn said(words: impl Into<String>, k: &Kit) -> El {
    text(words.into()).font(k.text(BODY)).color(theme::ink2()).wrap()
}

fn failed(s: &App, k: &Kit) -> Option<El> {
    s.pair.error.as_ref().map(|why| text(why.clone()).key("pairing-error").font(k.text(BODY)).color(theme::fail()).wrap().role("alert"))
}

fn wide_button<M>(key: &str, label: &str, variant: ButtonVariant, press: impl IntoPressHandler<M>, k: &Kit) -> El {
    Button::new(label).variant(variant).control_size(ControlSize::Large).on_press(press).build(k).key(key.to_string()).w_full().h(TARGET)
}

fn ways(s: &App, k: &Kit) -> Vec<El> {
    let title = if unpaired() { "Connect to your computer" } else { "Add a computer" };
    let help = "On the computer, open Agenthail's settings, choose Devices, and show a pairing code. Scan it, or copy its link and paste it here. You only do this once: your other computers join by themselves.";
    let entry = text_input(&s.pair.link, k.text(BODY))
        .single_line()
        .key("pairing-link")
        .label("Pairing link")
        .w_full()
        .py(space::S12)
        .color(theme::ink())
        .placeholder("Or type the pairing link", theme::ink3())
        .on_edit(|s: &mut App| &mut s.pair.link)
        .on_submit(|s: &mut App, _: &mut Tx| typed(s));
    let entry = row().w_full().min_h(TARGET).px(space::S12).items_center().radius(theme::radius::CONTROL).fill(theme::hover()).border(1.0, theme::line()).child(entry);
    let mut steps = vec![text(title).font(k.text(PAGE)).color(theme::ink()).wrap()];
    if let Some(name) = s.pair.removed_by.as_ref().filter(|_| unpaired()) {
        steps.push(said(format!("This phone was removed from {name}. Anything you were writing is kept for when you pair again."), k).key("pairing-removed").color(theme::ink()));
    }
    steps.push(said(help, k));
    steps.extend(failed(s, k));
    steps.push(
        col()
            .w_full()
            .gap(space::S8)
            .child(wide_button("pairing-scan", "Scan code", ButtonVariant::Contrast, scan, k))
            .child(wide_button("pairing-paste", "Paste link", ButtonVariant::Neutral, paste, k))
            .child(entry),
    );
    if !s.pair.link.text.trim().is_empty() {
        steps.push(wide_button("pairing-continue", "Continue", ButtonVariant::Contrast, typed, k));
    }
    steps
}

fn confirm(s: &App, k: &Kit) -> Vec<El> {
    let Some(invite) = &s.pair.invite else { return Vec::new() };
    let known = computers::with(|b| b.get(&invite.host_id).is_some()) == Some(true);
    let name = invite.title();
    let title = if known { format!("Reconnect {name}?") } else { format!("Add {name}?") };
    let how = if LOOPBACK && invite.endpoint.starts_with("http:") { "directly" } else { "over Tailscale" };
    let mut steps = vec![text(title).font(k.text(PAGE)).color(theme::ink()).wrap(), said(format!("Agenthail will connect securely to {} {how}.", invite.address()), k)];
    steps.extend(failed(s, k));
    if s.pair.adding {
        steps.push(row().key("pairing-adding").h(TARGET).gap(space::S8).items_center().child(Loader::new().size(k.text_size(14.0)).color(theme::ink3()).build(k)).child(said(format!("Connecting to {name}…"), k)));
        return steps;
    }
    let go = if s.pair.error.is_some() { "Try again" } else if known { "Reconnect" } else { "Add" };
    steps.push(
        col()
            .w_full()
            .gap(space::S8)
            .child(wide_button("pairing-accept", go, ButtonVariant::Contrast, accept, k))
            .child(wide_button("pairing-cancel", "Cancel", ButtonVariant::Ghost, put_away, k)),
    );
    steps
}

struct Line {
    id: String,
    name: String,
    state: String,
    up: bool,
}

fn lines(s: &App) -> Vec<Line> {
    let paired = computers::with(|b| b.all().to_vec()).unwrap_or_default();
    let members = s.pair.members.as_deref();
    let apart = |id: &str| s.pair.at.as_deref() != Some(id) && members.is_some_and(|all| !all.iter().any(|m| m.id == id));
    let mut lines: Vec<Line> = paired
        .iter()
        .map(|c| {
            let current = s.pair.at.as_ref() == Some(&c.host_id);
            if apart(&c.host_id) {
                return Line { id: c.host_id.clone(), name: c.host_name.clone(), state: format!("Not joined to {}, so its chats aren't shown", super::here()), up: false };
            }
            let (state, up) = match s.pair.standing.get(&c.host_id) {
                _ if current && s.pair.down_since.is_none() => ("Connected", true),
                _ if current => ("Not connected", false),
                Some(Standing::Answers) => ("Ready", true),
                Some(_) => ("Asleep or offline", false),
                None => ("Checking…", true),
            };
            Line { id: c.host_id.clone(), name: c.host_name.clone(), state: state.into(), up }
        })
        .collect();
    for member in members.unwrap_or_default().iter().filter(|m| !paired.iter().any(|c| c.host_id == m.id)) {
        let (state, up) = match s.pair.joining.get(&member.id) {
            Some(Joining::Asleep) => ("Asleep or offline. Joins when it's back.".to_string(), false),
            Some(Joining::Refused(why)) => (why.clone(), false),
            _ => ("Joining…".to_string(), true),
        };
        lines.push(Line { id: member.id.clone(), name: member.name.clone(), state, up });
    }
    lines
}

fn dot(up: bool, k: &Kit) -> El {
    let d = k.text_size(6.0);
    el().size(d, d).shrink_by(0.0).radius(d / 2.0).fill(if up { theme::ink3() } else { theme::you() })
}

#[derive(Hash)]
pub struct Entry {
    words: String,
    all_up: bool,
}

pub fn entry(s: &App) -> Option<Entry> {
    if !on() || unpaired() {
        return None;
    }
    let lines = lines(s);
    let away = lines.iter().filter(|l| !l.up).count();
    let words = match (lines.as_slice(), away) {
        ([only], 0) => only.name.clone(),
        ([only], _) => s.link.problem.as_ref().map_or_else(|| format!("Can't reach {}", only.name), |problem| crate::ui::connect::phrase(Some(problem))),
        (all, 0) => format!("{} computers", all.len()),
        (all, away) => format!("{} computers · {away} not connected", all.len()),
    };
    Some(Entry { words, all_up: away == 0 })
}

pub fn entry_el(e: &Entry, k: &Kit) -> El {
    row().key("computers-entry").h(TARGET).px(space::S16).gap(space::S8).items_center().radius(theme::radius::CONTROL).hover(theme::hover()).role("button").label(e.words.clone()).on_press(open).child(dot(e.all_up, k)).child(text(e.words.clone()).font(k.text(META)).color(theme::ink3()).truncate())
}

fn listed(s: &App, k: &Kit) -> Vec<El> {
    let mut rows = vec![col().key("computers-list").w_full().children(lines(s).into_iter().map(|line| {
        let words = col().grow(1.0).min_w(0.0).child(text(line.name.clone()).font(k.text(BODY)).color(theme::ink()).truncate()).child(text(line.state.clone()).font(k.text(META)).color(theme::ink3()).wrap());
        row().key(format!("computer-{}", line.id)).w_full().min_h(TARGET + space::S8).gap(space::S12).items_center().label(format!("{}, {}", line.name, line.state)).child(dot(line.up, k)).child(words)
    }))];
    rows.push(wide_button("computers-add", "Add a computer", ButtonVariant::Neutral, |s: &mut App| s.pair.code = true, k));
    rows
}

pub fn overlays(s: &App, top: &mut Vec<El>, k: &Kit) {
    if !s.pair.sheet || unpaired() {
        return;
    }
    let steps = if s.pair.code || s.pair.invite.is_some() || s.pair.error.is_some() { steps(s, k) } else { listed(s, k) };
    Dialog::new("computers-sheet", "Computers").open(true).on_close(close).child(col().w_full().gap(space::S16).px(space::S16).pb(space::S8).children(steps)).build(k, top);
}
