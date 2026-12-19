use agenthail_ui::theme::{space, radius};
use rune_kit::Kit;
use super::*;
use feed::composer::Busy;
use crate::Confirm;
use super::chat_look as look;

const COMPOSER_BELOW: f32 = 18.0;
const COMPOSER_OVER: f32 = 120.0;
// Taller than the composer's overlap, so the composer covers only conversation, never a waiting card.
const CONVERSATION_MIN: f32 = COMPOSER_OVER + 48.0;
const REFUSED_MAX: f32 = 220.0;
const SENDS_AS_YOU: &str = "Sends as you";
const SEND_KEYS: &str = "Return to send · Shift-Return for a new line";

pub(crate) fn header(s: &App, x: &Session, k: &Kit) -> El {
    let (label_value, tone) = x.status(feed::derive::sessions::listed_need(x, &s.ov.needs), s.ov.d.shown);
    let mark = if tone == feed::catalog::Tone::NeedsYou { Some(crate::marks::Mark::YourMove) } else { crate::marks::Mark::of(x, tone == feed::catalog::Tone::Working) };
    let place: Vec<String> = std::iter::once(x.project_name()).chain(x.checkout.branch.clone()).chain(std::iter::once(x.host.name.clone())).filter(|p| !p.trim().is_empty()).collect();
    let dirty = x.checkout.dirty.then(|| {
        let note = feed::edits::checkout_note(x, &s.sessions).unwrap_or_default();
        text("· uncommitted").font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink2()).help(note).key("checkout-dirty")
    });
    let title = row()
        .grow(1.0)
        .w(1.0)
        .min_w(0.0)
        .gap(space::S8)
        .items_center()
        .child(crate::marks::kind(&x.surface, k).help(x.surface.clone()))
        .child(text(x.title()).font(k.text(agenthail_ui::theme::TITLE)).color(agenthail_ui::theme::ink()).truncate().max_w(k.text_size(360.0)))
        .children(super::ready::led_by(s, &x.id).map(|_| look::lead_pill(k)))
        .child(row().key("session-status").help(label_value).children(mark.map(|m| crate::marks::glyph(m, k))))
        .child(row().grow(1.0).w(1.0).min_w(0.0).gap(space::S4).items_center().child(text(place.join(" · ")).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink3()).truncate().shrink().min_w(0.0)).children(dirty));
    row()
        .key("session-header")
        .w_full()
        .min_h(44.0)
        .gap(space::S8)
        .items_center()
        .px(space::S32)
        .py(space::S4)
        .window_drag()
        .child(title)
        .child(focus_switch(k))
        .child(crate::over::panel::button(s, k))
        .child(session_menu::button(x, k))
}

fn lead_strip(s: &App, x: &Session, k: &Kit) -> Option<El> {
    let project = super::ready::led_by(s, &x.id)?;
    let working = s.ov.d.crew(&x.id).into_iter().filter(|c| c.state(s.ov.d.shown) == State::Working).count();
    let words = match working {
        0 => format!("Leads {}", project.name),
        n => format!("Leads {} · {n} crew working", project.name),
    };
    let key = project.key.clone();
    Some(
        row()
            .key("lead-strip")
            .w_full()
            .max_w(look::COLUMN)
            .px(look::COLUMN_PAD)
            .pb(space::S8)
            .child(
                row()
                    .gap(space::S4)
                    .items_center()
                    .radius(radius::CONTROL)
                    .role("link")
                    .label(words.clone())
                    .hover(agenthail_ui::theme::hover())
                    .on_press(move |s: &mut App| crate::over::nav::send(s, agenthail_ui::nav::Event::ProjectRow(key.clone())))
                    .child(text(words).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink2()))
                    .child(icon(&icons::ARROW_RIGHT, k.text_size(12.0)).color(agenthail_ui::theme::ink3())),
            ),
    )
}

pub(crate) fn composer(s: &App, x: &Session, k: &Kit) -> El {
    let input = super::paste::field(text_input(&s.composer, k.text(BODY))
        .key("composer")
        .w_full()
        .min_h(26.0)
        .color(agenthail_ui::theme::ink())
        .placeholder(placeholder(s, x), agenthail_ui::theme::ink3())
        .on_edit(|s: &mut App| &mut s.composer))
        .on_input_key(super::complete::key)
        .on_submit(|s: &mut App, tx: &mut Tx| send(s, tx));
    let ready = !s.composer.text.trim().is_empty() || super::attach::has(s, &x.id);
    let send_button = col()
        .key("send")
        .size(k.text_size(24.0), k.text_size(24.0))
        .radius(k.text_size(12.0))
        .items_center()
        .justify_center()
        .fill(if ready { agenthail_ui::theme::ink() } else { agenthail_ui::theme::ink3().alpha(0.4) })
        .role("button")
        .label("Send")
        .press_scale(0.92)
        .motion(SPRING)
        .on_press(|s: &mut App, tx: &mut Tx| {
            if let Some(id) = s.selected().map(str::to_string) {
                super::complete::submit(s, &id, tx);
            }
        })
        .child(icon(&icons::ARROW_UP, k.text_size(14.0)).color(agenthail_ui::theme::ground()));
    let busy = crate::busy_delivery(s, &x.id);
    let unsent = s.unsent.has(&x.id);
    let status = match crate::composer_note(s, &x.id) {
        note if x.moving.is_some() => {
            let moving = text(feed::moves::COMPOSER_NOTE).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink2()).key("move-note");
            match note {
                Some(note) => moving.help(note),
                None => moving,
            }
        }
        Some(note) => text(note).font(k.text(agenthail_ui::theme::META)).color(if unsent { agenthail_ui::theme::you() } else { agenthail_ui::theme::ink2() }),
        None if x.capabilities.reaches_as_note => text(feed::notice::SENDS_AS_NOTE).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink3()),
        None => match crate::send_busy(s, &x.id) {
            Some(b) => text(b.hint()).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink3()),
            None => text(SENDS_AS_YOU).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink3()).help(SEND_KEYS),
        },
    };
    let mut tools = row()
        .key("composer-tools")
        .grow(1.0)
        .w(1.0)
        .min_w(0.0)
        .flex_wrap()
        .gap(space::S4)
        .items_center()
        .children(super::attach::button(s, &x.id, k))
        .child(row().key("composer-agent").gap(space::S4).px(6.0).items_center().child(crate::marks::kind(&x.surface, k)).child(text(x.surface.clone()).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink2())))
        .children(crate::ui::chips::turn(s, x, k))
        .children(super::turn_options::chip(s, x, k))
        .children(super::holders::picker(s, x, k));
    if let Some(choice) = busy {
        let id = x.id.clone();
        tools = tools.child(
            row()
                .key("busy-delivery")
                .gap(space::S4)
                .items_center()
                .px(6.0)
                .py(space::S2)
                .radius(radius::CONTROL)
                .hover(agenthail_ui::theme::hover())
                .motion(SPRING)
                .on_press(move |s: &mut App| crate::pick_busy(s, &id, choice.other()))
                .child(icon(if choice == Busy::Steer { &icons::BOLT } else { &icons::CLOCK }, k.text_size(12.0)).color(agenthail_ui::theme::ink2()))
                .child(text(choice.label()).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink())),
        );
    }
    let mut sending = row().gap(space::S8).items_center().shrink().min_w(0.0);
    let stuck = if unsent {
        Some(stuck(s, &x.id, status, k))
    } else {
        sending = sending.child(status.truncate().shrink().min_w(0.0).max_w(260.0));
        None
    };
    if crate::can_stop(s, &x.id) {
        let id = x.id.clone();
        sending = sending.child(
            col()
                .key("stop")
                .size(k.text_size(24.0), k.text_size(24.0))
                .radius(k.text_size(12.0))
                .items_center()
                .justify_center()
                .fill(agenthail_ui::theme::fail().alpha(if s.stopping.contains(&x.id) { 0.35 } else { 0.9 }))
                .role("button")
                .label("Stop")
                .press_scale(0.92)
                .motion(SPRING)
                .on_press(move |s: &mut App| crate::stop(s, &id))
                .child(icon(&icons::STOP, k.text_size(11.0)).color(agenthail_ui::theme::ground())),
        );
    }
    let controls = row().w_full().px(space::S8).pb(space::S8).gap(space::S8).items_end().child(tools).child(sending.child(send_button));
    let box_el = col()
        .key("composer-box")
        .w_full()
        .max_w(look::COLUMN)
        .min_h(56.0)
        .radius(radius::CARD)
        .fill(agenthail_ui::theme::raised())
        .border(if s.attach.dropping { 1.5 } else { 1.0 }, if s.attach.dropping { agenthail_ui::theme::focus() } else { agenthail_ui::theme::line() })
        .child(
            col()
                .key("composer-stack")
                .w_full()
                .shrink()
                .min_h(0.0)
                .scroll(ScrollSpec { stick_bottom: false })
                .children(super::notice::above(s, x, k))
                .children(crate::ui::background::dock(s, x, k))
                .children(crate::ui::queue::dock(s, x, k))
                .children(super::attach::chips(s, &x.id, k).map(|c| col().w_full().px(space::S12).pt(10.0).child(c))),
        )
        .children(super::complete::search(s, x, k))
        .children(super::complete::menu(s, x, k))
        .children(super::paste::editor(s, k))
        .child(col().w_full().px(space::S16).pt(space::S12).pb(space::S4).child(input))
        .children(stuck)
        .child(controls)
        .on_layout(|s: &mut App, r: [f32; 4]| {
            s.cover.set_composer(r);
            crate::trace::composer(r);
        });
    let box_el = match s.cover.room(COMPOSER_BELOW) {
        Some(room) => box_el.max_h(room),
        None => box_el,
    };
    col().w_full().items_center().px(space::S24).pb(COMPOSER_BELOW).mt(-COMPOSER_OVER).child(box_el)
}

fn placeholder(s: &App, x: &Session) -> String {
    match &s.link.problem {
        Some(problem) => format!("{} · Message {}…", problem.bar(None), x.title()),
        _ => format!("Message {}…", x.title()),
    }
}

pub(crate) fn counts(diff: &rune_kit::diff::FileDiff) -> (usize, usize) {
    let mut added = 0;
    let mut removed = 0;
    for hunk in &diff.hunks {
        for line in &hunk.lines {
            match line.kind {
                rune_kit::diff::LineKind::Added => added += 1,
                rune_kit::diff::LineKind::Removed => removed += 1,
                rune_kit::diff::LineKind::Context => {}
            }
        }
    }
    (added, removed)
}

pub(crate) struct FileTotal {
    pub(crate) path: String,
    pub(crate) added: usize,
    pub(crate) removed: usize,
    pub(crate) edits: usize,
}

pub(crate) fn file_totals(s: &App, id: &str) -> Vec<FileTotal> {
    let mut out: Vec<FileTotal> = Vec::new();
    for e in session_edits(s, id) {
        let path = short_path(s, id, &e.path);
        let (a, r) = counts(&rune_kit::diff::FileDiff::from_texts(path.clone(), &e.old, &e.new));
        match out.iter_mut().find(|f| f.path == path) {
            Some(f) => {
                f.added += a;
                f.removed += r;
                f.edits += 1;
            }
            None => out.push(FileTotal { path, added: a, removed: r, edits: 1 }),
        }
    }
    out
}

fn focus_switch(k: &Kit) -> El {
    let on = transcript::focused();
    let side = |key: &'static str, label: &'static str, chosen: bool, to: bool| look::segment(key, label, chosen, k).role("button").on_press(move |s: &mut App| transcript::set_focus(s, to));
    row()
        .key("focus-switch")
        .gap(space::S2)
        .items_center()
        .help(if on { "Show each turn's tool work where it happened" } else { "Fold each turn's tool work just before its reply" })
        .child(side("focus-on", "Focus", on, true))
        .child(side("focus-off", "Show work", !on, false))
}

pub(crate) fn changes_panel(s: &App, id: &str, k: &Kit) -> El {
    if session_edits(s, id).is_empty() {
        let note = session(s, id).and_then(|x| feed::edits::checkout_note(x, &s.sessions)).map(|n| format!("{n} Only edits made in this conversation show here."));
        return col()
            .w_full()
            .grow(1.0)
            .items_center()
            .justify_center()
            .gap(space::S8)
            .padding(space::S24)
            .child(icon(&icons::BRANCH, k.text_size(22.0)).color(ink3()))
            .child(text("No file edits in this conversation yet").font(k.text(BODY_STRONG)).color(ink2()))
            .child(text("Edits the agent makes show here as diffs, newest first.").font(k.text(META)).color(ink3()).wrap().max_w(260.0))
            .children(note.map(|n| text(n).font(k.text(META)).color(you()).wrap().max_w(260.0).key("changes-checkout-note")));
    }
    col().key("changes-panel").w_full().grow(1.0).min_h(0.0).px(space::S8).pt(space::S8).pb(space::S8).child(rune_kit::diff::DiffView::new(|s: &App| &s.diff, |s: &mut App| &mut s.diff).key("diff").build(s, k))
}

const CARD_MOST: f32 = 400.0;

pub(crate) fn waiting_part(s: &App, x: &Session, k: &Kit) -> Option<El> {
    waiting_content(s, x, k).map(|(card, washed)| match washed {
        true => col().w_full().shrink().min_h(0.0).items_center().px(space::S32).pb(space::S12).child(card_region(card).max_w(look::COLUMN).max_h(k.text_size(CARD_MOST)).radius(radius::CARD).fill(agenthail_ui::theme::you_wash())),
        false => card_region(col().w_full().items_center().child(col().w_full().max_w(look::COLUMN).child(card))),
    })
}

pub(crate) fn card_region(card: El) -> El {
    col().key("card-region").w_full().shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(card)
}

fn waiting_content(s: &App, x: &Session, k: &Kit) -> Option<(El, bool)> {
    let open = open_request(s, x).is_some();
    let sent = has_settled(s, x);
    if let Some(stop) = x.limit(s.now).filter(|_| !open) {
        return Some((super::limit::card(s, x, &stop, k), false));
    }
    let listed = crate::over::need_acts::first_for(s, &x.id).is_some();
    if open && let Some(card) = in_panel(s, x) {
        return Some((answer_in_panel(s, x, card, k), false));
    }
    if open || feed::inspect::unreached(x).is_some() || ((x.state(s.ov.d.shown) == State::NeedsYou || listed) && !sent) {
        return Some((waiting_card(s, x, k), true));
    }
    if !sent {
        return None;
    }
    let request = settled_request(s, x).map(|r| r.id.clone()).unwrap_or_default();
    let in_flight = s.answering.as_deref() == Some(request.as_str());
    let (glyph, label) = match (in_flight, s.answer_status.get(&request)) {
        (true, _) => (&icons::CLOCK, "Sending your answer…"),
        (_, Some(status)) if status.starts_with("Sent, not confirmed") => (&icons::CLOCK, "Answer sent, not confirmed yet"),
        _ => (&icons::CHECK_CIRCLE, "Answer sent, waiting for the agent"),
    };
    let line = row().gap(6.0).items_center().child(icon(glyph, k.text_size(12.0)).color(agenthail_ui::theme::ink3())).child(text(label).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink2()));
    Some((col().key("answer-sent").w_full().items_center().px(space::S24).pb(space::S12).child(line), false))
}

fn in_panel(s: &App, x: &Session) -> Option<String> {
    let me = feed::composer::current(&s.rekeyed, &x.id);
    let here = s.selected().is_some_and(|id| feed::composer::current(&s.rekeyed, id) == me);
    if !here || !crate::over::panel::is_open(s) || super::panel::selected(s, x) != super::panel_decisions::DECISIONS {
        return None;
    }
    super::panel_decisions::open(s, x).into_iter().find(|d| feed::composer::current(&s.rekeyed, &d.session_id) == me).map(|d| format!("ask-card-{}", d.id()))
}

fn answer_in_panel(s: &App, x: &Session, card: String, k: &Kit) -> El {
    let questions: usize = open_requests(s, x).iter().map(|r| if r.uses_pager() { r.questions.as_ref().map_or(1, |q| q.len().max(1)) } else { 1 }).sum();
    let count = if questions == 1 { "1 question".to_string() } else { format!("{questions} questions") };
    let line = row()
        .key("answer-in-panel")
        .gap(space::S8)
        .items_center()
        .px(space::S8)
        .py(space::S4)
        .radius(radius::CONTROL)
        .hover(agenthail_ui::theme::hover())
        .child(icon(&icons::HAND, k.text_size(13.0)).color(agenthail_ui::theme::you()))
        .child(text(format!("Waiting on you · {count} · answer in the panel")).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::you()))
        .on_press(move |_: &mut App, tx: &mut Tx| tx.focus(card.clone(), true));
    col().w_full().items_center().pb(space::S12).child(col().w_full().max_w(look::COLUMN).px(look::COLUMN_PAD - space::S8).child(line))
}

pub(crate) fn session_screen(s: &App, k: &Kit) -> El {
    let Some(id) = s.selected().map(str::to_string) else { return transcript::loading("Pick a session".into(), k) };
    let refused = refused_replies(s, &id, k);
    let Some(x) = session(s, &id).filter(|x| !x.archived) else {
        let gone = super::gone::screen(s, &id, k);
        return match refused {
            Some(panel) => col().w_full().grow(1.0).h_full().min_h(0.0).child(panel).child(gone),
            None => gone,
        };
    };
    let center = col().grow(1.0).h_full().min_w(0.0).fill(agenthail_ui::theme::ground()).child(header(s, x, k)).children(lead_strip(s, x, k).map(|strip| col().w_full().items_center().child(strip))).children(crate::over::lead::part(s, &id, k)).children(refused).children(waiting_part(s, x, k));
    let bottom = match feed::notice::read_only(x) {
        Some(why) => read_only(s, x, why, k),
        None => composer(s, x, k),
    };
    let screen = conversation(s, &id, center, k).child(bottom).on_layout(|s: &mut App, r: [f32; 4]| s.cover.set_bottom(r[1] + r[3]));
    if x.read_only || !x.capabilities.send { screen } else { super::attach::drop_target(screen) }
}

pub(crate) fn every_refused_reply(s: &App, k: &Kit) -> Option<El> {
    refused_panel(crate::notify::every_refused(s), k)
}

fn refused_replies(s: &App, id: &str, k: &Kit) -> Option<El> {
    refused_panel(crate::notify::refused(s, id), k)
}

fn refused_panel(rows: Vec<(usize, String)>, k: &Kit) -> Option<El> {
    let list = col().w_full().children(rows.iter().map(|(i, words)| refused_reply(*i, words.clone(), k)));
    (!rows.is_empty()).then(|| col().key("refused-replies").w_full().max_h(REFUSED_MAX).px(space::S24).pb(space::S8).scroll(ScrollSpec { stick_bottom: false }).child(list))
}

fn refused_reply(index: usize, words: String, k: &Kit) -> El {
    let copy = words.clone();
    let buttons = row()
        .gap(6.0)
        .child(Button::new("Copy").variant(ButtonVariant::Ghost).build(k).key(format!("refused-reply-copy-{index}")).on_press(move |_: &mut App, tx: &mut Tx| tx.copy(copy.clone())))
        .child(Button::new("Dismiss").variant(ButtonVariant::Ghost).build(k).key(format!("refused-reply-dismiss-{index}")).on_press(move |s: &mut App| crate::notify::forget_refused(s, index)));
    col()
        .key(format!("refused-reply-{index}"))
        .w_full()
        .gap(6.0)
        .py(space::S8)
        .child(text("Your reply from a notification wasn't sent:").font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::you()))
        .child(text(words).font(k.text(BODY)).color(agenthail_ui::theme::ink()).wrap())
        .child(buttons)
}

pub(crate) fn closed_note(why: String, k: &Kit) -> El {
    col().w_full().px(space::S16).py(space::S12).child(text(why).font(k.text(BODY)).color(agenthail_ui::theme::ink2()).wrap())
}

pub(crate) fn read_only(s: &App, x: &Session, why: String, k: &Kit) -> El {
    let notice = col()
        .key("read-only")
        .w_full()
        .max_w(look::COLUMN)
        .radius(radius::CARD)
        .fill(agenthail_ui::theme::raised())
        .border(1.0, agenthail_ui::theme::line())
        .children(crate::ui::background::dock(s, x, k))
        .child(closed_note(why, k))
        .on_layout(|s: &mut App, r: [f32; 4]| s.cover.set_composer(r));
    col().w_full().items_center().px(space::S24).pb(COMPOSER_BELOW).mt(-COMPOSER_OVER).child(notice)
}

pub(crate) fn conversation(s: &App, id: &str, center: El, k: &Kit) -> El {
    let center = center.child(el().w_full().h(0.0).on_layout(|s: &mut App, r: [f32; 4]| s.cover.set_top(r[1] + r[3])));
    let empty = s.panes.get(id).is_none_or(|p| p.blocks.is_empty());
    let body = if empty {
        let status = s.panes.get(id).map(|p| p.status.clone()).unwrap_or_default();
        let note = if matches!(status.as_str(), "" | "loading" | "live") { "Loading the transcript…".to_string() } else { status };
        transcript::empty(s, id, note, k)
    } else {
        transcript::view(s, id, k)
    };
    center.child(col().w_full().grow(1.0).min_h(CONVERSATION_MIN).child(body))
}

pub(crate) fn stuck(s: &App, id: &str, status: El, k: &Kit) -> El {
    let status = match crate::confirm_question(s, id) {
        Some(q) => text(q).font(k.text(CAPTION)).color(theme::ink()).key("send-confirm"),
        None => status,
    };
    let actions = stuck_actions(s, id, k);
    col().key(format!("send-stuck-{id}")).w_full().px(10.0).pb(6.0).gap(space::S4).child(status.wrap().max_lines(2).w_full()).child(row().w_full().gap(space::S8).items_center().flex_wrap().children(actions))
}

fn stuck_actions(s: &App, id: &str, k: &Kit) -> Vec<El> {
    let (again, back, drop, new) = (id.to_string(), id.to_string(), id.to_string(), id.to_string());
    let mut out = Vec::new();
    if crate::unsent_held(s, id) {
        out.push(Button::new(crate::confirm_label(s, id, Confirm::PutBack)).variant(ButtonVariant::Ghost).build(k).key("send-put-back").on_press(move |s: &mut App| crate::put_back_unsent(s, &back)));
    }
    out.push(Button::new(crate::confirm_label(s, id, Confirm::Discard)).variant(ButtonVariant::Ghost).build(k).key("send-dismiss").on_press(move |s: &mut App| crate::dismiss_unsent(s, &drop)));
    if crate::offers_new_send(s, id) {
        out.push(Button::new(crate::confirm_label(s, id, Confirm::SendNew)).variant(ButtonVariant::Ghost).build(k).key("send-new").on_press(move |s: &mut App, tx: &mut Tx| crate::send_as_new(s, &new, tx)));
    }
    if crate::can_retry(s, id) {
        out.push(Button::new("Retry").variant(ButtonVariant::Ghost).icon(&icons::ROTATE).build(k).key("send-retry").on_press(move |s: &mut App, tx: &mut Tx| crate::retry(s, &again, tx)));
    }
    out
}
