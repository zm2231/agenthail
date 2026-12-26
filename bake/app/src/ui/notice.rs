use std::collections::HashSet;

use feed::catalog::{LeadReplacement, Session};
use rune::{El, col, icon, row, text};
use rune_kit::{Button, ButtonVariant, Kit};

use agenthail_ui::theme::{self, BODY, BODY_STRONG, META, ink, you, ink3, ink2};
use agenthail_ui::{form, icons};

use crate::{App, Bg};

#[derive(Default)]
pub struct Notices {
    replacements: Vec<LeadReplacement>,
    acking: HashSet<i64>,
    acked: HashSet<i64>,
    error: Option<String>,
    seen: u64,
    in_doubt: HashSet<String>,
}

pub fn poll(s: &mut App) -> bool {
    let now = feed::notice::changes();
    let changed = s.notices.seen != now;
    s.notices.seen = now;
    changed
}

pub enum Done {
    Acked(i64, Result<(), String>),
}

pub fn take_replacements(s: &mut App, list: Vec<LeadReplacement>) -> bool {
    let n = &mut s.notices;
    n.acked.retain(|id| list.iter().any(|r| r.id == *id));
    let shown = list.into_iter().filter(|r| !n.acked.contains(&r.id)).collect();
    crate::differs::set(&mut n.replacements, shown)
}

pub fn take(s: &mut App, done: Done) {
    match done {
        Done::Acked(id, Ok(())) => {
            s.notices.replacements.retain(|r| r.id != id);
            s.notices.acking.remove(&id);
            s.notices.acked.insert(id);
        }
        Done::Acked(id, Err(error)) => {
            s.notices.acking.remove(&id);
            s.notices.error = Some(format!("Couldn't acknowledge: {error}"));
        }
    }
}

fn acknowledge(s: &mut App, id: i64) {
    s.notices.error = None;
    let Some(client) = s.hosts.client().cloned() else {
        s.notices.error = Some("Fixture mode: not acknowledged".into());
        return;
    };
    s.notices.acking.insert(id);
    let out = s.outbox.clone();
    std::thread::spawn(move || {
        let result = client.acknowledge_lead_replacement(id).map_err(|e| e.message);
        let _ = out.send(Bg::Notice(Done::Acked(id, result)));
    });
}

fn banner(r: &LeadReplacement, k: &Kit) -> El {
    let id = r.id;
    let ack = Button::new("Acknowledge").variant(ButtonVariant::Ghost).build(k).key(format!("lead-replacement-ack-{id}")).on_press(move |s: &mut App| acknowledge(s, id));
    row()
        .key(format!("lead-replacement-{id}"))
        .w_full()
        .gap(10.0)
        .items_start()
        .px(14.0)
        .py(9.0)
        .radius(10.0)
        .fill(you().alpha(0.10))
        .border(1.0, you().alpha(0.35))
        .child(icon(&icons::ROTATE, k.text_size(14.0)).color(you()))
        .child(
            col()
                .grow(1.0)
                .w(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(text(format!("@{} runs in this new conversation", r.name)).font(k.text(BODY_STRONG)).color(theme::ink()).wrap().w_full())
                .child(text(r.reason.clone()).font(k.text(BODY)).color(ink2()).wrap().w_full().max_lines(2)),
        )
        .child(ack)
}

pub fn message_in_doubt(s: &mut App, id: &str) {
    s.notices.in_doubt.insert(id.to_string());
}

pub fn message_settled(s: &mut App, id: &str) {
    s.notices.in_doubt.remove(id);
}

fn in_doubt(s: &App, id: &str, k: &Kit) -> Option<El> {
    if !s.notices.in_doubt.contains(id) || crate::shown_text(s, id).trim().is_empty() {
        return None;
    }
    let settled = id.to_string();
    let side = if form::touch() { form::TARGET } else { k.text_size(18.0) };
    let close = col()
        .key("message-in-doubt-close")
        .size(side, side)
        .radius(5.0)
        .items_center()
        .justify_center()
        .hover(theme::tone(0.08))
        .role("button")
        .label("Hide")
        .on_press(move |s: &mut App| message_settled(s, &settled))
        .child(icon(&icons::CLOSE, k.text_size(11.0)).color(ink3()));
    let words = text("This chat started, but your message may not have arrived. It's in the box below; check the chat before sending it again.");
    Some(row().key("message-in-doubt").w_full().gap(theme::space::S8).items_start().px(theme::space::S4).child(words.font(k.text(META)).color(you()).wrap().grow(1.0).w(1.0).min_w(0.0)).child(close))
}

pub fn shows_turn(x: &Session) -> bool {
    x.capabilities.reaches_as_note && feed::notice::shared().shows(&x.id)
}

fn turn(s: &App, x: &Session, k: &Kit) -> Option<El> {
    if !shows_turn(x) {
        return None;
    }
    let notice = feed::notice::turn_notice(x);
    let more = format!("turn-notice:{}", x.id);
    let open = !form::compact() || s.open.contains(&more);
    let id = x.id.clone();
    let never = text("Don\u{2019}t show again")
        .font(k.text(META))
        .color(ink())
        .key("turn-notice-hide")
        .role("button")
        .help("Hide this note for every terminal session. Turn it back on in Settings > General.")
        .on_press(|s: &mut App| {
            feed::notice::change(|n| n.set_shown(false));
            crate::settings::redraw();
            crate::over::layout::save(s);
        });
    let close = col()
        .key("turn-notice-close")
        .size(k.text_size(18.0), k.text_size(18.0))
        .radius(5.0)
        .items_center()
        .justify_center()
        .hover(agenthail_ui::theme::tone(0.08))
        .label("Hide for this chat")
        .help("Hide for this chat")
        .on_press(move |s: &mut App| {
            feed::notice::change(|n| n.dismiss(&id));
            crate::settings::redraw();
            crate::over::layout::save(s);
        })
        .child(icon(&icons::CLOSE, k.text_size(11.0)).color(ink3()));
    let words = text(notice).font(k.text(META)).color(ink2()).wrap();
    let whole = row().key("turn-notice").w_full().gap(8.0).items_start().px(15.0).pb(8.0);
    Some(if form::touch() {
        let hide = row().key("turn-notice-actions").w_full().items_center().justify_between().child(never.py((form::TARGET - k.text_size(18.0)) / 2.0)).child(close.size(form::TARGET, form::TARGET));
        let line = form::compact().then(|| {
            row()
                .key("turn-notice-more")
                .w_full()
                .h(form::TARGET)
                .gap(theme::space::S4)
                .items_center()
                .role("button")
                .label(feed::notice::SENDS_AS_NOTE)
                .expanded(open)
                .on_press(move |s: &mut App| {
                    if !s.open.remove(&more) {
                        s.open.insert(more.clone());
                    }
                })
                .child(text(feed::notice::SENDS_AS_NOTE).font(k.text(META)).color(ink2()).truncate().shrink().min_w(0.0))
                .child(icon(if open { &rune_theme_opencode::icons::CHEVRON_DOWN } else { &rune_theme_opencode::icons::CHEVRON_RIGHT }, k.text_size(12.0)).color(ink3()))
        });
        let body = col().w_full().children(line);
        whole.pb(0.0).child(if open { body.child(words.w_full()).child(hide) } else { body })
    } else {
        whole.child(words.grow(1.0).w(1.0).min_w(0.0)).child(never).child(close)
    })
}

pub fn above(s: &App, x: &Session, k: &Kit) -> Option<El> {
    let banners: Vec<El> = s.notices.replacements.iter().filter(|r| r.session_id == x.id && !s.notices.acking.contains(&r.id)).map(|r| banner(r, k)).collect();
    let error = s.notices.error.as_ref().filter(|_| !banners.is_empty()).map(|e| text(e.clone()).font(k.text(META)).color(you()).wrap().w_full());
    let turn = turn(s, x, k);
    let in_doubt = in_doubt(s, &x.id, k);
    if banners.is_empty() && turn.is_none() && in_doubt.is_none() {
        return None;
    }
    Some(col().key("composer-notices").w_full().gap(8.0).px(10.0).pt(if banners.is_empty() && in_doubt.is_none() && form::compact() { 0.0 } else { 10.0 }).children(banners).children(error).children(in_doubt).children(turn))
}
