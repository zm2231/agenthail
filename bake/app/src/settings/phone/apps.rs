use feed::health::{self, Card, Fix, Permissions, Standing, Tone};
use rune::{El, col, icon, row, text};
use rune_kit::{ControlSize, Kit, Spinner};

use super::super::parts::{self, Blocks};
use super::super::{Prefs, Section, busy, overview, saving, standing};
use agenthail_ui::form::TARGET;
use agenthail_ui::theme::{self, BODY, META, space};

fn counts(card: &Card) -> Option<String> {
    let said: Vec<_> = [(card.working, "working".to_string()), (card.current, card.current_label.to_lowercase()), (card.queued, "waiting to send".to_string())].into_iter().filter(|(n, _)| *n > 0).map(|(n, what)| format!("{n} {what}")).collect();
    (!said.is_empty()).then(|| said.join(" · "))
}

fn head(card: &Card, k: &Kit) -> El {
    let state = match card.health {
        health::Health::Healthy => "Ready",
        other => other.label(),
    };
    let color = if card.health.tone() == Tone::Failed { theme::fail() } else { theme::ink2() };
    let surface = card.surface.clone();
    let words = col().grow(1.0).min_w(0.0).gap(2.0).child(parts::told(text(card.name.clone()).font(k.text(BODY)).color(theme::ink()))).children(counts(card).map(|c| parts::wrapped(text(c).font(k.text(META)).color(theme::ink2()))));
    row()
        .key(format!("settings-sessions-{}", card.surface))
        .w_full()
        .min_h(TARGET + space::S8)
        .gap(space::S12)
        .px(space::S16)
        .py(space::S8)
        .items_center()
        .hover(theme::hover())
        .role("button")
        .label(format!("{}, {state}. Show its chats", card.name))
        .on_press(move |s: &mut Prefs| {
            crate::ui::delivery::ask(crate::ui::delivery::Asked::ShowSurface(surface.clone()));
            super::super::touch::away(s);
        })
        .child(words)
        .child(text(state).font(k.text(META)).color(color).shrink_by(0.0))
        .child(icon(&agenthail_ui::icons::CHEVRON_RIGHT, k.text_size(14.0)).color(theme::ink3()))
}

fn trouble(s: &Prefs, card: &Card, k: &Kit) -> Option<El> {
    let (said, more) = match &card.problem {
        Some(p) => (Some(parts::here(&p.sentence)), p.details.iter().filter(|d| **d != p.sentence).cloned().collect()),
        None => (None, Some(card.more()).filter(|more| more.len() > card.availability.iter().count()).unwrap_or_default()),
    };
    let mut out = col().w_full().gap(space::S8).px(space::S16).pb(space::S12);
    out = out.children(said.map(|words| parts::wrapped(text(words).font(k.text(META)).color(theme::ink2()))));
    let mut any = card.problem.is_some();
    match card.problem.as_ref().and_then(|p| p.fix.clone()) {
        Some(Fix::BrowserSignIn) if standing::paired(s) => out = out.child(parts::wrapped(text(format!("Set up browser sign-in in Agenthail on {}.", crate::pairing::here())).font(k.text(META)).color(theme::ink2()))),
        Some(fix) => {
            let running = saving(s, &format!("repair-{}", card.surface));
            let (c, label) = (card.clone(), fix.label().to_string());
            let press = parts::button(label).control_size(ControlSize::Small).disabled(running || busy(s)).on_press(move |s: &mut Prefs| overview::fix(s, &c, &fix)).build(k).key(format!("settings-fix-{}", card.surface));
            out = out.child(row().gap(space::S8).items_center().child(press).children(running.then(|| Spinner::new().size(k.text_size(11.0)).build(k))));
        }
        None => {}
    }
    if let Some(details) = overview::details(s, &card.surface, &more, k) {
        (out, any) = (out.child(details), true);
    }
    any.then_some(out)
}

fn list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

fn refused(p: &Permissions) -> Option<String> {
    let off: Vec<String> = p.grants.iter().filter(|g| g.standing() == Standing::Refused).map(|g| g.title()).collect();
    if !p.supported || off.is_empty() {
        return None;
    }
    let (are, them) = if off.len() == 1 { ("is", "it") } else { ("are", "them") };
    Some(format!("{} {are} off on {}. Turn {them} on there.", list(&off), crate::pairing::here()))
}

pub fn page(s: &Prefs, k: &Kit) -> Blocks {
    let base = match &s.base {
        None => return Blocks::new(None, vec![parts::reading("agent apps", k)]),
        Some(Err(_)) => return Blocks::new(None, Vec::new()),
        Some(Ok(b)) => b,
    };
    let mut cards = health::cards(&base.surfaces, &s.overview.tally, base.codex_recent_hours);
    cards.sort_by_key(|c| (c.health.tone() != Tone::Failed, c.problem.is_none()));
    let rows = if cards.is_empty() { vec![parts::words(health::NO_APPS, k)] } else { cards.iter().map(|c| col().w_full().child(head(c, k)).children(trouble(s, c, k))).collect() };
    let stale = (base.daemon.stale == Some(true) && !standing::away(s)).then(|| base.daemon.refresh_error.clone().filter(|e| !e.is_empty()).map_or_else(|| "This may be out of date.".to_string(), |why| format!("This may be out of date. {why}")));
    let said = |words: String| parts::wrapped(text(parts::here(&words)).font(k.text(META)).color(theme::ink2()));
    let grants = s.overview.permissions.as_ref().and_then(|p| p.as_ref().ok());
    let mut out = parts::led("", rows, k);
    out.rest.extend(stale.map(said));
    out.rest.extend(s.notes.get(&Section::Overview).map(|f| parts::failure(s, f, k)));
    out.rest.extend(grants.and_then(|p| p.problem.clone()).filter(|p| !p.is_empty()).map(said));
    out.rest.extend(grants.and_then(refused).map(|words| col().key("settings-permissions-there").w_full().child(said(words))));
    out
}
