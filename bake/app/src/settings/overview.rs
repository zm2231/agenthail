use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::Arc;

use feed::catalog::Session;
use feed::health::{self, Card, Fix, Grant, Permissions, Standing, Tally, Tone};
use feed::prefs::Failure;
use rune::{Color, El, col, el, row, text};
use rune_kit::{ControlSize, Kit, Spinner};

use super::parts::{self, section};
use super::{Prefs, Read, Section, WINDOW, busy, fetch, reread, saving, write};
use agenthail_ui::theme::{self, BODY, BODY_STRONG, META};

pub const TAB: usize = 0;

#[derive(Default)]
pub struct Overview {
    pub permissions: Option<Result<Permissions, Failure>>,
    pub tally: Tally,
    pub needs: usize,
    shown: HashSet<String>,
    stale: bool,
}

thread_local! {
    static LIVE: RefCell<(Tally, usize)> = const { RefCell::new((Tally::new(), 0)) };
    static CHATS: RefCell<Arc<Vec<Session>>> = RefCell::default();
}

pub fn initial() -> Overview {
    let (tally, needs) = LIVE.with(|l| l.borrow().clone());
    Overview { tally, needs, ..Overview::default() }
}

pub fn forget() {
    LIVE.take();
    CHATS.take();
}

pub fn chats() -> Arc<Vec<Session>> {
    CHATS.with_borrow(Arc::clone)
}

pub fn sessions_changed(sessions: &Arc<Vec<Session>>, needs: &[feed::derive::Need], counted: Option<usize>) {
    CHATS.set(sessions.clone());
    let fresh = (health::tally(sessions, needs), counted.unwrap_or_default());
    let moved = LIVE.with(|l| {
        let mut held = l.borrow_mut();
        let moved = *held != fresh;
        *held = fresh.clone();
        moved
    });
    if !moved {
        return;
    }
    WINDOW.with(|w| {
        if let Some((handle, _)) = w.get() {
            handle.update(move |s: &mut Prefs, _| (s.overview.tally, s.overview.needs) = fresh);
        }
    });
}

pub fn opened(s: &mut Prefs) {
    if s.tab == TAB && s.client.is_some() {
        fetch(s, Read::Permissions);
        s.overview.stale = true;
        flush(s);
    }
}

pub fn flush(s: &mut Prefs) {
    if s.overview.stale && reread(s) {
        s.overview.stale = false;
    }
}

pub fn focused(s: &mut Prefs) {
    if s.tab == TAB && super::visible() {
        opened(s);
    }
}

pub fn changed(s: &mut Prefs) {
    if s.tab != TAB || s.client.is_none() {
        return;
    }
    s.overview.stale = true;
    flush(s);
}

fn repair(s: &mut Prefs, surface: String, action: String) {
    write(s, format!("repair-{surface}"), Section::Overview, &[Read::Base], move |c| c.repair(&action));
}

fn ask(s: &mut Prefs) {
    write(s, "permissions-ask", Section::Overview, &[], |c| c.request_permissions());
}

fn fix(s: &mut Prefs, card: &Card, fix: &Fix) {
    match fix {
        Fix::BrowserSignIn => super::signin::show(s),
        Fix::Repair { action, .. } => repair(s, card.surface.clone(), action.clone()),
    }
}

fn dot(label: String, color: Color, k: &Kit) -> El {
    row().gap(4.0).min_w(0.0).shrink().items_center().child(el().size(7.0, 7.0).shrink_by(0.0).radius(3.5).fill(color)).child(parts::told(text(label).font(k.text(META)).color(theme::ink2())))
}

fn grant_row(g: &Grant, k: &Kit) -> El {
    let color = match g.standing() {
        Standing::Granted => theme::pass(),
        Standing::Refused => theme::fail(),
        Standing::Unchecked => theme::ink3(),
    };
    let mut line = parts::spread(row().w_full().gap(12.0).items_center().px(16.0).py(8.0)).child(parts::told(text(g.title()).font(k.text(BODY)).color(theme::ink()))).child(dot(g.state_label(), color, k)).child(el().grow(1.0));
    if !g.granted() && !g.url.is_empty() && !agenthail_ui::form::touch() {
        let url = g.url.clone();
        line = line.child(
            parts::button("Open System Settings")
                .control_size(ControlSize::Small)
                .help(g.pane.clone())
                .on_press(move |_: &mut Prefs| crate::device::open_settings(&url))
                .build(k)
                .key(format!("settings-grant-{}", g.id())),
        );
    }
    line
}

fn permissions(s: &Prefs, k: &Kit) -> Option<El> {
    let state = match s.overview.permissions.as_ref()? {
        Ok(p) if p.supported => p,
        Ok(_) => return None,
        Err(f) => return Some(section("Privacy permissions", vec![row().w_full().px(12.0).py(12.0).child(parts::failure(s, f, k).grow(1.0))], None, k)),
    };
    let mut rows = Vec::new();
    if let Some(problem) = state.problem.clone().filter(|p| !p.is_empty()) {
        rows.push(parts::problem(problem, k));
    }
    rows.extend(state.grants.iter().map(|g| grant_row(g, k)));
    if agenthail_ui::form::touch() {
        if !state.grants.iter().any(|g| g.standing() == Standing::Refused) {
            return Some(section("Privacy permissions", rows, state.held_by(), k));
        }
        let words = format!("macOS asks for these on its own screen. Open Agenthail's Settings on {} to allow them.", crate::pairing::here());
        rows.push(row().w_full().px(16.0).py(12.0).child(parts::lead(parts::wrapped(text(words).font(k.text(META)).color(theme::ink2())))).key("settings-permissions-there"));
    } else if state.askable() {
        let asking = saving(s, "permissions-ask");
        let button = parts::button("Ask macOS").control_size(ControlSize::Small).disabled(asking || busy(s)).on_press(ask).build(k).key("settings-permissions-ask");
        rows.push(
            parts::spread(row().w_full().gap(12.0).items_center().px(16.0).py(8.0))
                .child(parts::lead(text(health::ASK_NOTE).font(k.text(META)).color(theme::ink2()).wrap()))
                .children(asking.then(|| Spinner::new().size(k.text_size(11.0)).build(k)))
                .child(button),
        );
    }
    let footer = state.held_by();
    Some(section("Privacy permissions", rows, footer, k))
}

pub fn details(s: &Prefs, id: &str, lines: &[String], k: &Kit) -> Option<El> {
    if lines.is_empty() {
        return None;
    }
    let open = s.overview.shown.contains(id);
    let key = format!("settings-details-{id}");
    let id = id.to_string();
    let toggle = parts::button("Details")
        .control_size(ControlSize::Small)
        .on_press(move |s: &mut Prefs| {
            if !s.overview.shown.remove(&id) {
                s.overview.shown.insert(id.clone());
            }
        })
        .build(k)
        .key(key);
    let mut out = col().w_full().gap(4.0).child(row().child(toggle));
    if open {
        for line in lines {
            out = out.child(parts::wrapped(text(parts::here(line)).font(k.text(META)).color(theme::ink2())));
        }
    }
    Some(out)
}

fn problem_line(s: &Prefs, card: &Card, sentence: &str, k: &Kit) -> El {
    let mut line = parts::spread(row().w_full().gap(12.0).items_center()).child(parts::lead(parts::wrapped(text(parts::here(sentence)).font(k.text(META)).color(theme::ink2()))));
    if let Some(f) = card.problem.as_ref().and_then(|p| p.fix.clone()) {
        let key = format!("repair-{}", card.surface);
        let repairing = saving(s, &key);
        if repairing {
            line = line.child(Spinner::new().size(k.text_size(11.0)).build(k));
        }
        let (c, label) = (card.clone(), f.label().to_string());
        line = line.child(parts::button(label).control_size(ControlSize::Small).disabled(repairing || busy(s)).on_press(move |s: &mut Prefs| fix(s, &c, &f)).build(k).key(format!("settings-fix-{}", card.surface)));
    }
    line
}

fn card_view(s: &Prefs, card: &Card, k: &Kit) -> El {
    let color = match card.health.tone() {
        Tone::Done => theme::ink2(),
        Tone::Failed => theme::fail(),
        Tone::Quiet => theme::ink2(),
    };
    let mut head = parts::spread(row().w_full().gap(12.0).items_center()).child(text(card.name.clone()).font(k.text(BODY_STRONG)).color(theme::ink())).child(dot(card.health.label().into(), color, k)).child(el().grow(1.0));
    let surface = card.surface.clone();
    head = head.child(
        parts::button("Show chats")
            .control_size(ControlSize::Small)
            .help(format!("Show every {} chat in the main window", card.name))
            .on_press(move |s: &mut Prefs| {
                crate::ui::delivery::ask(crate::ui::delivery::Asked::ShowSurface(surface.clone()));
                super::touch::away(s);
            })
            .build(k)
            .key(format!("settings-sessions-{}", card.surface)),
    );
    let counts = format!("{} working · {} {} · {} queued", card.working, card.current, card.current_label.to_lowercase(), card.queued);
    let stats = parts::spread(row().w_full().gap(8.0).items_center()).child(text(counts).font(k.text(META)).color(theme::ink2())).child(text(card.current_window.clone()).font(k.text(META)).color(theme::ink3()));
    let mut body = col().w_full().gap(8.0).px(16.0).py(12.0).child(head).child(stats);
    match &card.problem {
        Some(p) => {
            body = body.child(problem_line(s, card, &p.sentence, k));
            body = body.children(details(s, &card.surface, &p.details, k));
        }
        None => {
            let touch = agenthail_ui::form::touch();
            if !touch {
                body = body.child(text(card.detail.clone()).font(k.text(META)).color(theme::ink2()).wrap());
            }
            if let Some(a) = card.availability.as_ref().filter(|_| !touch) {
                body = body.child(parts::wrapped(text(a.clone()).font(k.text(META)).color(theme::ink2())));
            }
            let more = if touch { card.more() } else { card.advice.clone() };
            body = body.children(details(s, &card.surface, &more, k));
        }
    }
    body
}

pub fn page(s: &Prefs, k: &Kit) -> El {
    let mut out = parts::page();
    let base = match &s.base {
        None => return out.child(parts::reading("this computer's agent apps", k)),
        Some(Err(_)) => return out,
        Some(Ok(b)) => b,
    };
    let (line, stale) = health::summary(&base.daemon, &base.surfaces, &s.overview.tally, s.overview.needs);
    out = out.child(section("Agenthail", vec![row().w_full().px(16.0).py(12.0).child(text(line).font(k.text(BODY)).color(if stale { theme::fail() } else { theme::ink2() }).wrap().grow(1.0))], None, k));
    out = out.children(permissions(s, k));
    let cards = health::cards(&base.surfaces, &s.overview.tally, base.codex_recent_hours);
    let rows = if cards.is_empty() { vec![parts::words(health::NO_APPS, k)] } else { cards.iter().map(|c| card_view(s, c, k)).collect() };
    out = out.child(section("Agent apps", rows, None, k));
    if let Some(f) = s.notes.get(&Section::Overview) {
        out = out.child(parts::failure(s, f, k));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use feed::catalog::Client;

    fn prefs() -> Prefs {
        let mut s = super::super::init();
        s.client = Some(Client::new("http://127.0.0.1:9", "t"));
        s
    }

    #[test]
    fn a_repair_writes_once_and_rereads_the_surfaces() {
        let mut s = prefs();
        repair(&mut s, "codex".into(), "runtime-ensure".into());
        assert!(saving(&s, "repair-codex"));
        repair(&mut s, "codex".into(), "codex-launch".into());
        ask(&mut s);
        assert!(saving(&s, "repair-codex") && !saving(&s, "permissions-ask"));
    }

    #[test]
    fn the_sign_in_fix_opens_the_sign_in_tab() {
        let mut s = prefs();
        s.tab = TAB;
        let card = Card { surface: "notion".into(), name: "Notion".into(), health: health::Health::SigninOff, detail: String::new(), availability: None, advice: vec![], problem: None, working: 0, current: 0, current_label: "Recent", current_window: String::new(), queued: 0 };
        fix(&mut s, &card, &Fix::BrowserSignIn);
        assert_eq!((s.tab, s.signin.page), (super::super::signin::TAB, super::super::signin::PAGE));
        assert!(s.writing.is_none());
    }

    #[test]
    fn opening_the_tab_reads_permissions_and_the_surfaces() {
        let mut s = prefs();
        s.tab = 1;
        opened(&mut s);
        assert_eq!(s.in_flight, 0);
        s.tab = TAB;
        opened(&mut s);
        assert_eq!(s.in_flight, 2);
        assert!(s.rereading && !busy(&s));
    }

    #[test]
    fn a_change_while_a_write_runs_rereads_once_it_lands() {
        let mut s = prefs();
        s.tab = TAB;
        s.writing = Some("signin-add".into());
        changed(&mut s);
        assert_eq!(s.in_flight, 0);
        assert!(s.overview.stale);
        s.writing = None;
        flush(&mut s);
        assert_eq!(s.in_flight, 1);
        assert!(!s.overview.stale);
        s.tab = 1;
        changed(&mut s);
        assert!(!s.overview.stale);
    }
}
