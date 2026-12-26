use feed::delivery::{OUTCOMES, Outcome, Tone, outcomes};
use feed::handoffs::Handoffs;
use feed::queue::Queued;
use rune::{El, col, row, text};
use rune_kit::{ControlSize, Kit};
use time::OffsetDateTime;

use super::super::parts;
use super::super::{Prefs, Section, saving};
use super::{change, status};
use agenthail_ui::theme::{self, BODY, META};

pub fn take_back(s: &mut Prefs, row: &Queued) {
    crate::ui::delivery::ask(crate::ui::delivery::Asked::TakeBack(Box::new(row.clone())));
    super::forget(s);
    super::super::touch::away(s);
}

pub fn cancel_key(row: &Queued) -> String {
    format!("queue-cancel-{}", row.id)
}

pub fn cancel(s: &mut Prefs, row: &Queued) {
    let (id, host) = (row.id, row.host.clone());
    change(s, Section::Queue, cancel_key(row), move |c| c.queue_remove(id, &host));
}

fn item(s: &Prefs, q: &Queued, now: OffsetDateTime, off: bool, k: &Kit) -> El {
    let mut words = parts::lead(col().gap(2.0))
        .child(text(feed::delivery::who(if q.target.trim().is_empty() { &q.session_id } else { &q.target })).font(k.text(BODY)).color(theme::ink()).truncate())
        .child(text(q.headline()).font(k.text(META)).color(theme::ink2()).wrap().max_lines(2))
        .child(text(q.summary(now)).font(k.text(META)).color(if q.last_error.as_deref().is_some_and(|e| !e.trim().is_empty()) { theme::fail() } else { theme::ink2() }).wrap().max_lines(3).selectable(true));
    words = words.child(text(q.status_label()).font(k.text(META)).color(if q.stuck() { theme::fail() } else { theme::ink2() }));
    let mut actions = parts::spread(row().gap(4.0).items_center());
    if q.can_take_back() {
        let it = q.clone();
        actions = actions.child(
            parts::button("Take back")
                .control_size(ControlSize::Small)
                .disabled(off)
                .help("Cancel this queued message and put its text back in the conversation's composer")
                .on_press(move |s: &mut Prefs| take_back(s, &it))
                .build(k)
                .key(format!("settings-queue-take-{}", q.id)),
        );
    }
    if !q.ask_id.is_empty() {
        let (session, ask) = (q.session_id.clone(), q.ask_id.clone());
        actions = actions.child(
            parts::button("Open")
                .control_size(ControlSize::Small)
                .help("Open what this message is waiting on: its decision, or the conversation")
                .on_press(move |s: &mut Prefs| {
                    crate::ui::delivery::ask(crate::ui::delivery::Asked::Answer { session: session.clone(), ask: ask.clone() });
                    super::super::touch::away(s);
                })
                .build(k)
                .key(format!("settings-queue-open-{}", q.id)),
        );
    }
    if q.can_cancel() {
        let it = q.clone();
        let key = cancel_key(q);
        actions = actions.child(
            parts::button("Cancel")
                .control_size(ControlSize::Small)
                .disabled(off || saving(s, &key))
                .on_press(move |s: &mut Prefs| cancel(s, &it))
                .build(k)
                .key(format!("settings-{key}")),
        );
    }
    parts::beside(words, actions)
}

pub fn waiting(s: &Prefs, h: &Handoffs, off: bool, k: &Kit) -> El {
    let now = OffsetDateTime::now_utc();
    let mut rows: Vec<El> = h.queue.iter().map(|q| item(s, q, now, off, k)).collect();
    if rows.is_empty() {
        rows.push(parts::words("Nothing is waiting to be delivered.", k));
    }
    rows.extend(status(s, Section::Queue, k));
    parts::section(&format!("Waiting to go out · {}", h.queue.len()), rows, Some("Messages Agenthail is holding for every chat, including ones that need a decision.".into()), k)
}

pub fn close_up(words: &str) -> String {
    words.lines().map(str::trim_end).filter(|line| !line.is_empty()).collect::<Vec<_>>().join("\n")
}

pub fn finished(h: &Handoffs, history: &[feed::search::Entry]) -> Vec<Outcome> {
    outcomes(history).into_iter().filter(|o| o.queue_id.is_none_or(|id| !h.queue.iter().any(|w| w.id == id && w.host.is_empty()))).take(OUTCOMES).collect()
}

pub fn recent(h: &Handoffs, k: &Kit) -> El {
    let now = OffsetDateTime::now_utc();
    let mut rows: Vec<El> = Vec::new();
    match &h.history {
        None => rows.push(parts::words("Reading delivery history…", k)),
        Some(Err(error)) => rows.push(text(error.clone()).font(k.text(META)).color(theme::you()).wrap().px(16.0).py(12.0)),
        Some(Ok(history)) => {
            let list = finished(h, history);
            if list.is_empty() {
                rows.push(parts::words("No delivery outcomes have been recorded yet.", k));
            }
            for o in list {
                rows.push(
                    col()
                        .w_full()
                        .gap(2.0)
                        .px(16.0)
                        .py(12.0)
                        .child(
                            row()
                                .w_full()
                                .gap(8.0)
                                .items_center()
                                .child(text(format!("{} · {}", o.label, o.route)).font(k.text(BODY)).color(if o.tone == Tone::Problem { theme::fail() } else { theme::ink() }).truncate().grow(1.0).min_w(0.0))
                                .child(text(feed::catalog::ago(&o.created_at, now)).font(k.text(META)).color(theme::ink2())),
                        )
                        .children(o.detail.clone().filter(|d| !d.is_empty()).map(|d| text(d).font(k.text(META)).color(theme::ink2()).wrap().max_lines(3).selectable(true)))
                        .children(o.problem.map(|p| text(p).font(k.text(META)).color(theme::fail()).wrap())),
                );
            }
        }
    }
    parts::section("Recent outcomes", rows, None, k)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_message_shows_without_its_empty_lines() {
        assert_eq!(super::close_up("Ship it.\n\n  - one  \n \n\n"), "Ship it.\n  - one");
        assert_eq!(super::close_up("\n \n"), "");
    }
}
