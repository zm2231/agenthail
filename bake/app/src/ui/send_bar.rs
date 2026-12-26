use agenthail_ui::theme::{self, META, SPRING, radius, space};
use feed::catalog::Session;
use feed::queue::{Op, Queued};
use rune::{El, col, icon, row, text};
use rune_kit::Kit;

use agenthail_ui::{form, icons};
use crate::App;

pub(crate) enum Offer {
    Draft,
    Queued(Queued),
}

pub(crate) fn offer(s: &App, x: &Session) -> Option<Offer> {
    if !x.capabilities.steer || !crate::busy_now(s, &x.id) {
        return None;
    }
    if !crate::shown_text(s, &x.id).trim().is_empty() || super::attach::has(s, &x.id) {
        return Some(Offer::Draft);
    }
    let rows = super::queue::rows(s, &x.id);
    let receipts = s.queued.get(&x.id)?;
    receipts.iter().rev().find_map(|(_, receipt)| {
        let id = receipt.queue_id().flatten()?;
        rows.iter().find(|r| r.id == id && r.steer_refusal(&x.capabilities).is_none()).cloned()
    }).map(Offer::Queued)
}

pub(crate) fn steer(s: &App, x: &Session, k: &Kit) -> Option<El> {
    let offer = offer(s, x)?;
    let id = x.id.clone();
    let help = match offer {
        Offer::Draft => "Send this into the turn that's running",
        Offer::Queued(_) => "Send your queued message into the turn that's running",
    };
    Some(
        row()
            .key("steer-now")
            .gap(space::S4)
            .items_center()
            .px(space::S8)
            .h(form::target(k.text_size(24.0)))
            .radius(radius::CONTROL)
            .role("button")
            .label("Steer now")
            .help(help)
            .hover(theme::hover())
            .motion(SPRING)
            .on_press(super::chat_pane::act(s.chat().id, move |s, tx| match &offer {
                Offer::Draft => crate::steer_now(s, &id, tx),
                Offer::Queued(row) => super::queue::run(s, &id, row.clone(), Op::Steer),
            }))
            .child(icon(&icons::BOLT, k.text_size(12.0)).color(theme::ink2()))
            .child(text("Steer now").font(k.text(META)).color(theme::ink())),
    )
}

pub(crate) fn send(s: &App, id: &str, k: &Kit) -> El {
    let ready = !crate::shell::swipe::draft(s).text.trim().is_empty() || super::attach::has(s, id);
    let to = id.to_string();
    send_disc(ready, k).on_press(super::chat_pane::act(s.chat().id, move |s, tx| super::complete::submit(s, &to, tx)))
}

pub(crate) fn send_disc(ready: bool, k: &Kit) -> El {
    disc("send", "Send", if ready { theme::accent() } else { theme::ink3().alpha(0.4) }, k, icon(&icons::ARROW_UP, k.text_size(14.0)).color(if ready { theme::mark_on(theme::accent()) } else { theme::ground() }))
}

fn disc(key: &str, name: &str, fill: rune::Color, k: &Kit, mark: El) -> El {
    let side = k.text_size(24.0);
    let button = |e: El| e.key(key.to_string()).role("button").label(name.to_string()).press_scale(0.92).motion(SPRING);
    let disc = col().size(side, side).radius(side / 2.0).items_center().justify_center().fill(fill).child(mark);
    if form::touch() {
        let slot = super::composer_fit::slot(k);
        button(col().size(slot, slot).items_center().justify_center().child(disc))
    } else {
        button(disc)
    }
}

pub(crate) fn stop(s: &App, id: &str, k: &Kit) -> Option<El> {
    if !crate::can_stop(s, id) {
        return None;
    }
    let to = id.to_string();
    Some(
        disc("stop", "Stop", theme::fail().alpha(if s.stopping.contains(id) { 0.35 } else { 0.9 }), k, icon(&icons::STOP, k.text_size(11.0)).color(theme::ground()))
            .on_press(move |s: &mut App| crate::stop(s, &to)),
    )
}

pub(crate) fn attention(s: &App, x: &Session, k: &Kit) -> Option<El> {
    let now = feed::composer::now_ms();
    let unsent = s.unsent.list(&x.id).iter().any(|u| !u.redelivering(now));
    let note = crate::composer_note(s, &x.id);
    if x.moving.is_some() {
        let moving = text(feed::moves::COMPOSER_NOTE).font(k.text(META)).color(theme::ink2()).key("move-note");
        return Some(match note {
            Some(note) => moving.help(note),
            None => moving,
        });
    }
    if let Some(note) = note {
        return Some(text(note).font(k.text(META)).color(if unsent { theme::fail() } else { theme::ink2() }).key("composer-note"));
    }
    let said_above = form::compact() && super::notice::shows_turn(x);
    (x.capabilities.reaches_as_note && !said_above).then(|| text(feed::notice::SENDS_AS_NOTE).font(k.text(META)).color(theme::ink3()).key("sends-as-note"))
}

pub const CONFIRMED_FOR: std::time::Duration = std::time::Duration::from_secs(2);

pub(crate) fn note_briefly(s: &mut App, id: &str, text: String) {
    let until = std::time::Instant::now() + CONFIRMED_FOR;
    s.status_line.insert(id.to_string(), text);
    s.status_until.insert(id.to_string(), until);
    agenthail_ui::wake::by(until);
}

pub(crate) fn expire_notes(s: &mut App) -> bool {
    let done: Vec<String> = s.status_until.iter().filter(|(_, at)| agenthail_ui::wake::due(**at)).map(|(id, _)| id.clone()).collect();
    for id in &done {
        s.status_until.remove(id);
        s.status_line.remove(id);
    }
    !done.is_empty()
}
