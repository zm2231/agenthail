use feed::voice::{ELSEWHERE, MIC_SETTINGS, MIC_WHERE, OCCUPIED, Pick, Role, matching, without_tools_notice};
use rune::{Cx, El, Key, KeyEvent, ScrollSpec, TextStyle, Tx, col, el, icon, row, text, text_input};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, KitCx};
use rune_theme_opencode::icons as theme_icons;

use super::{Ask, Win, open_timeline};
use agenthail_ui::{form, icons};
use agenthail_ui::theme::{self, BODY, BODY_STRONG, META, CAPTION, TITLE, ink, fail, ink3, line, ink2, hover};

pub fn view(w: &Win, cx: &mut Cx<Win>) -> El {
    super::trace("view", w);
    crate::shell::narrow::measure(cx);
    crate::look::frame(cx, false, false, |cx, _| if form::touch() { super::touch::window(w, cx) } else { window(w, cx) })
}

fn window(w: &Win, cx: &mut Cx<Win>) -> El {
    let k = cx.kit();
    col()
        .w_full()
        .h_full()
        .fill(theme::ground())
        .children(w.audio_page())
        .child(header(w, &k))
        .child(col().key("voice-body").w_full().grow(1.0).shrink().scroll(ScrollSpec { stick_bottom: true }).scroll_edge_fade(24.0).child(body(w, &k)))
        .child(controls(w, &k))
}

pub(super) const STOP_ORCHESTRATOR: &str = "Stop the orchestrator";
pub(super) const OPEN_CHAT: &str = "Open its chat";
const MIC_OFF: &str = "Microphone access is off for Agenthail";

fn small(label: impl Into<String>, variant: ButtonVariant) -> Button {
    Button::new(label).variant(variant).control_size(ControlSize::Small)
}

fn header(w: &Win, k: &Kit) -> El {
    let live = w.call.audio_connected;
    let glyph = col()
        .size(36.0, 36.0)
        .radius(18.0)
        .items_center()
        .justify_center()
        .fill(hover())
        .child(icon(&theme_icons::WAVEFORM, k.text_size(18.0)).color(if live { ink() } else { ink2() }));
    let titles = col()
        .gap(2.0)
        .grow(1.0)
        .shrink()
        .child(text(w.call.title()).font(k.text(BODY_STRONG)).color(theme::ink()).key("voice-status"))
        .child(text(goes_to(w)).font(k.text(META)).color(ink2()).truncate());
    let new = small("New conversation", ButtonVariant::Ghost)
        .icon(&icons::PENCIL)
        .help("Start a new orchestrator conversation")
        .disabled(!w.call.can_start_new())
        .on_press(|w: &mut Win| w.ask = Some(Ask::NewConversation))
        .build(k)
        .key("voice-new");
    let mut head = col().w_full().px(20.0).pt(40.0).pb(14.0).gap(10.0).window_drag().border_sides([0.0, 0.0, 1.0, 0.0], line())
        .child(row().w_full().gap(12.0).items_center().child(glyph).child(titles).child(new));
    if let Some(asked) = new_confirm(w, k) {
        head = head.child(asked);
    }
    head
}

pub(super) fn goes_to(w: &Win) -> String {
    match w.call.route_name() {
        Some(name) => name,
        None if w.call.has_local_call() && w.call.routed() => shown_name(w),
        None if !w.call.has_local_call() && !destination(w).0.is_empty() => shown_destination(w).1,
        None => "Orchestrator".into(),
    }
}

pub(super) fn new_confirm(w: &Win, k: &Kit) -> Option<El> {
    (w.ask == Some(Ask::NewConversation)).then(|| {
        confirm(
            "Start a new orchestrator conversation?",
            "This creates a separate Codex thread. The current conversation stays in Chats.",
            "Start new conversation",
            |w: &mut Win| {
                w.ask = None;
                w.act(|call| call.start_new());
            },
            k,
        )
    })
}

fn confirm(title: &str, detail: &str, yes: &str, act: fn(&mut Win), k: &Kit) -> El {
    col()
        .w_full()
        .gap(8.0)
        .padding(12.0)
        .radius(10.0)
        .fill(hover())
        .border(1.0, line())
        .child(text(title.to_string()).font(k.text(BODY_STRONG)).color(theme::ink()))
        .child(text(detail.to_string()).font(k.text(META)).color(ink2()).wrap().w_full())
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(el().grow(1.0))
                .child(small("Cancel", ButtonVariant::Ghost).on_press(|w: &mut Win| w.ask = None).build(k).key("voice-ask-cancel"))
                .child(small(yes.to_string(), ButtonVariant::Danger).on_press(act).build(k).key("voice-ask-yes")),
        )
}

fn shown_name(w: &Win) -> String {
    feed::search::one_line(if w.name.trim().is_empty() { &w.call.target } else { &w.name })
}

pub(super) fn note(value: impl Into<String>, color: rune::Color, k: &Kit) -> El {
    text(value.into()).font(k.text(BODY)).color(color).wrap().w_full()
}

pub(super) fn reason(w: &Win) -> Option<String> {
    if w.call.mic_denied {
        return Some(MIC_OFF.into());
    }
    let error = w.call.error.as_deref().and_then(|error| without_tools_notice(error).0);
    let message = w.call.state.as_ref().and_then(|s| s.message.as_deref()).filter(|_| !put_away(w)).and_then(|m| without_tools_notice(m).0);
    let note = message.map(|m| w.call.note(&m)).filter(|note| note.error).map(|note| note.text);
    error.or(note)
}

fn put_away(w: &Win) -> bool {
    form::touch() && !w.call.ended && !w.call.active() && w.call.state.as_ref().is_some_and(|s| s.phase == "ended")
}

pub(super) fn trouble(w: &Win, k: &Kit) -> Vec<El> {
    let mut said = Vec::new();
    if w.call.mic_denied {
        let settings = small(if form::touch() { "Open Settings" } else { "Open System Settings" }, ButtonVariant::Neutral).on_press(|_: &mut Win| crate::device::open_settings(MIC_SETTINGS)).build(k).key("voice-mic-settings");
        said.push(
            col()
                .key("voice-mic-denied")
                .w_full()
                .gap(8.0)
                .padding(12.0)
                .radius(10.0)
                .fill(fail().alpha(0.12))
                .border(1.0, fail().alpha(0.35))
                .child(row().gap(8.0).items_center().child(icon(&icons::MIC_OFF, k.text_size(15.0)).color(fail())).child(text(MIC_OFF).font(k.text(BODY_STRONG)).color(fail())))
                .child(note(MIC_WHERE, theme::ink(), k))
                .child(row().child(settings)),
        );
    }
    let (error, from_error) = w.call.error.as_deref().filter(|_| !w.call.mic_denied).map(without_tools_notice).unwrap_or_default();
    if let Some(error) = error {
        said.push(note(error, fail(), k).key("voice-error"));
    }
    if let Some(error) = w.call.connection_error.as_ref().filter(|_| !form::touch()) {
        said.push(note(error.clone(), fail(), k));
    }
    let raw = w.call.state.as_ref().and_then(|s| s.message.clone()).filter(|m| !m.is_empty() && w.call.error.as_ref() != Some(m));
    let (message, from_message) = raw.as_deref().map(without_tools_notice).unwrap_or_default();
    if let Some(message) = message.filter(|_| !put_away(w)) {
        let shown = w.call.note(&message);
        said.push(note(shown.text, if shown.error { fail() } else { ink2() }, k).key("voice-note"));
    }
    if let Some(notice) = from_message.or(from_error) {
        said.push(tools_notice(w, notice, k));
    }
    if w.call.state.as_ref().is_some_and(|s| s.occupied) {
        said.push(note(OCCUPIED, ink2(), k).key("voice-occupied"));
    } else if w.call.elsewhere() {
        said.push(note(ELSEWHERE, ink2(), k).key("voice-elsewhere"));
    }
    said
}

fn body(w: &Win, k: &Kit) -> El {
    let mut b = col().w_full().gap(14.0).padding(20.0).children(trouble(w, k)).child(transcript(w, k));
    if let Some(brief) = briefing(w, k) {
        b = b.child(brief);
    }
    if let Some(state) = w.call.state.as_ref().filter(|s| s.session.is_some()) {
        let watched = match state.current() {
            Some(target) => (target.id.clone(), w.call.route_name()),
            None => (state.session.as_ref().map(|p| p.id.clone()).unwrap_or_default(), None),
        };
        b = b.child(operator(w, watched, k));
    }
    let toggle = small(if w.details { "Hide voice details" } else { "Voice details" }, ButtonVariant::GhostMuted)
        .on_press(|w: &mut Win| w.details = !w.details)
        .build(k)
        .key("voice-details-toggle");
    b = b.child(row().w_full().gap(8.0).flex_wrap().child(toggle));
    if w.details { b.child(details(w, k)) } else { b }
}

fn tools_notice(w: &Win, notice: String, k: &Kit) -> El {
    let new = small("New conversation", ButtonVariant::Neutral)
        .icon(&icons::PENCIL)
        .disabled(!w.call.can_start_new())
        .on_press(|w: &mut Win| w.ask = Some(Ask::NewConversation))
        .build(k)
        .key("voice-tools-new");
    col()
        .key("voice-tools-notice")
        .w_full()
        .gap(8.0)
        .padding(12.0)
        .radius(10.0)
        .fill(ink().alpha(0.08))
        .border(1.0, ink().alpha(0.3))
        .child(row().gap(8.0).items_center().child(icon(&icons::SPARKLES, k.text_size(15.0)).color(ink())).child(text("Newer voice tools are available").font(k.text(BODY_STRONG)).color(theme::ink())))
        .child(note(notice, ink2(), k))
        .child(row().child(new))
}

fn operator(w: &Win, (id, routed): (String, Option<String>), k: &Kit) -> El {
    let who = routed.clone().unwrap_or_else(|| "Orchestrator".into());
    let label = match w.activity.as_ref().and_then(|a| a.state.as_deref()) {
        Some(state) => format!("{who} · {state}"),
        None => who,
    };
    let who = row()
        .items_center()
        .gap(8.0)
        .shrink()
        .min_w(0.0)
        .child(icon(&icons::TERMINAL, k.text_size(13.0)).color(ink2()))
        .child(text(label).font(k.text(META)).color(ink2()).truncate().shrink().key("voice-operator-state"));
    let mut head = row().w_full().items_center().gap(8.0).child(who).child(el().grow(1.0));
    if routed.is_none() && w.activity.as_ref().is_some_and(|a| a.busy) {
        head = head.child(
            small(STOP_ORCHESTRATOR, ButtonVariant::Ghost)
                .icon(&icons::STOP)
                .help("Interrupt the orchestrator's current turn")
                .disabled(!w.call.can_interrupt())
                .on_press(|w: &mut Win| w.ask = Some(Ask::Interrupt))
                .build(k)
                .key("voice-interrupt"),
        );
    }
    head = head.child(small(OPEN_CHAT, ButtonVariant::GhostMuted).on_press(move |_: &mut Win| open_timeline(&id)).build(k).key("voice-timeline"));
    let mut block = col().key("voice-operator").w_full().gap(6.0).child(head);
    if let Some(latest) = w.activity.as_ref().and_then(|a| a.latest.clone()) {
        block = block.child(text(latest).font(k.text(META)).color(ink3()).wrap().w_full().key("voice-operator-latest"));
    }
    block.children(interrupt_confirm(w, routed.is_some(), k))
}

pub(super) fn interrupt_confirm(w: &Win, routed: bool, k: &Kit) -> Option<El> {
    (!routed && w.ask == Some(Ask::Interrupt)).then(|| {
        confirm(
            "Stop the orchestrator's current turn?",
            "This stops the orchestrator only, not the agents it has already messaged.",
            STOP_ORCHESTRATOR,
            |w: &mut Win| {
                w.ask = None;
                w.act(|call| call.interrupt());
            },
            k,
        )
    })
}

pub(super) fn briefing(w: &Win, k: &Kit) -> Option<El> {
    let (brief, target) = w.call.state.as_ref()?.shown_brief()?;
    let name = &w.call.shown(&target);
    let mut card = col()
        .key("voice-brief")
        .w_full()
        .gap(4.0)
        .padding(12.0)
        .radius(10.0)
        .fill(hover())
        .border(1.0, line())
        .child(text(brief.summary(name, time::OffsetDateTime::now_utc())).font(k.text(META)).color(ink2()).wrap().w_full());
    if let Some(left) = brief.left_out() {
        card = card.child(text(left).font(k.text(META)).color(ink3()).wrap().w_full());
    }
    Some(card)
}

pub(super) fn details(w: &Win, k: &Kit) -> El {
    let mut list = col().key("voice-details").w_full().gap(14.0).padding(12.0).radius(10.0).fill(hover()).border(1.0, line());
    for section in w.call.details() {
        let mut group = col().w_full().gap(4.0).child(text(section.title).font(k.text(CAPTION)).color(ink2()));
        for (name, value) in section.rows {
            group = group.child(
                row()
                    .w_full()
                    .gap(12.0)
                    .child(text(name).font(k.text(META)).color(ink3()).w(130.0))
                    .child(text(value).font(k.text(META)).color(theme::ink()).wrap().grow(1.0).shrink().min_w(0.0).selectable(true)),
            );
        }
        list = list.child(group);
    }
    list
}

pub(super) fn route_field(w: &Win, k: &Kit) -> El {
    let input = text_input(&w.route_edit, k.text(BODY))
        .single_line()
        .key("voice-route")
        .label("Who to call")
        .grow(1.0)
        .min_w(0.0)
        .color(theme::ink())
        .placeholder(if form::touch() { "Find a chat or project lead" } else { "Find a chat or project lead, or type an ID or alias" }, ink3())
        .on_edit(|w: &mut Win| &mut w.route_edit)
        .on_input_change(|w: &mut Win, tx: &mut Tx| {
            w.held = None;
            if form::touch() {
                tx.scroll_to_y(super::touch::body_key(w), 0.0);
            }
            if w.route_edit.text.trim().is_empty() || w.picked_as(w.route_edit.text.trim()).is_some() {
                w.picking = None;
            } else {
                w.picking.get_or_insert(0);
            }
        })
        .on_input_key(|w: &mut Win, ev: &KeyEvent, _: &mut Tx| pick_key(w, ev));
    let hint = w.route_edit.text.trim().is_empty().then(|| text("Leave empty to talk to the orchestrator.").font(k.text(META)).color(ink3()).wrap().w_full());
    let mut field = col()
        .w_full()
        .gap(4.0)
        .on_focus_within_change(|w: &mut Win, within, _: &mut Tx| {
            if !within {
                w.finish_typing();
            }
            if !within && w.picking.is_some() {
                w.held = highlighted(w).map(|pick| (pick, w.call.attempt().map(str::to_string)));
                w.picking = None;
            }
        })
        .child(text("Who to call").font(k.text(CAPTION)).color(ink2()))
        .child(field_row(input));
    if let Some(list) = pick_list(w, k) {
        field = field.child(list);
    }
    field.children(hint)
}

fn shown_picks(w: &Win) -> Vec<&Pick> {
    if w.picking.is_none() {
        return Vec::new();
    }
    let on = w.call.state.as_ref().and_then(|s| s.target.as_ref()).map_or("", |t| t.id.as_str());
    let operator = w.call.state.as_ref().and_then(|s| s.session.as_ref()).map_or("", |s| s.id.as_str());
    let chosen = w.typed_route();
    matching(&w.picks, w.route_edit.text.trim(), &[on, operator]).into_iter().filter(|p| p.id != chosen).collect()
}

pub(super) fn highlighted(w: &Win) -> Option<Pick> {
    if w.picking.is_none() {
        let (pick, attempt) = w.held.as_ref()?;
        let on = w.call.state.as_ref().and_then(|s| s.target.as_ref()).map_or("", |t| t.id.as_str());
        let live = attempt.as_deref() == w.call.attempt() && pick.id != on && w.picks.iter().any(|p| super::same_pick(p, pick));
        return live.then(|| pick.clone());
    }
    let picks = shown_picks(w);
    let at = w.picking?.min(picks.len().checked_sub(1)?);
    Some(picks[at].clone())
}

fn destination(w: &Win) -> (String, String) {
    if let Some(pick) = highlighted(w) {
        return (pick.id.clone(), pick.label());
    }
    let typed = w.typed_route().to_string();
    let name = if typed == w.call.target {
        w.name.clone()
    } else {
        w.offer.as_ref().filter(|(target, _)| *target == typed).map(|(_, name)| name.clone()).unwrap_or_default()
    };
    (typed, name)
}

fn shown_destination(w: &Win) -> (String, String) {
    let (id, name) = destination(w);
    let shown = feed::search::one_line(if name.trim().is_empty() { &id } else { &name });
    (id, shown)
}

fn commit_route(w: &mut Win) {
    let (id, name) = destination(w);
    w.picking = None;
    w.held = None;
    w.route(&id, &name);
}

fn pick_key(w: &mut Win, ev: &KeyEvent) -> bool {
    if w.picking.is_none() {
        if ev.key != Key::Down {
            return false;
        }
        w.picking = Some(0);
        return true;
    }
    let count = shown_picks(w).len();
    let Some(at) = w.picking else { return false };
    match ev.key {
        Key::Escape => {
            w.picking = None;
            w.held = None;
        }
        Key::Down if count > 0 => w.picking = Some((at + 1).min(count - 1)),
        Key::Up if count > 0 => w.picking = Some(at.saturating_sub(1)),
        Key::Enter if count > 0 => {
            let pick = shown_picks(w)[at.min(count - 1)].clone();
            w.pick(&pick);
        }
        _ => return false,
    }
    true
}

fn pick_list(w: &Win, k: &Kit) -> Option<El> {
    let picks = shown_picks(w);
    if picks.is_empty() {
        return None;
    }
    let at = w.picking.unwrap_or(0).min(picks.len() - 1);
    let mut list = col().key("voice-picks").w_full().gap(2.0).padding(6.0).radius(8.0).fill(theme::ground()).border(1.0, line());
    let mut last = "";
    for (i, pick) in picks.into_iter().enumerate() {
        if pick.group != last {
            list = list.child(text(pick.group.to_string()).font(k.text(CAPTION)).color(ink3()).px(8.0).pt(if last.is_empty() { 2.0 } else { 8.0 }).pb(2.0));
            last = pick.group;
        }
        let chosen = pick.clone();
        let mut r = col()
            .key(format!("voice-pick-{}", pick.id))
            .w_full()
            .min_h(form::target(0.0))
            .justify_center()
            .gap(1.0)
            .px(8.0)
            .py(5.0)
            .radius(6.0)
            .focusable(true)
            .on_press(move |w: &mut Win, tx: &mut Tx| {
                w.pick(&chosen);
                if form::touch() {
                    tx.blur();
                }
            })
            .child(text(feed::derive::text::preview(&pick.label())).font(k.text(BODY)).color(theme::ink()).truncate())
            .child(text(feed::derive::text::preview(&pick.status)).font(k.text(META)).color(ink2()).truncate());
        r = if i == at { r.fill(hover()) } else { r.hover(hover()) };
        list = list.child(r);
    }
    Some(list)
}

pub(super) fn transcript(w: &Win, k: &Kit) -> El {
    let calls = super::history::calls(w.call.state.as_ref());
    if calls.is_empty() {
        let live = w.call.has_local_call() || w.call.state.as_ref().is_some_and(|s| s.has_call());
        if live {
            return col().key("voice-transcript").w_full();
        }
        return col()
            .w_full()
            .gap(6.0)
            .py(8.0)
            .child(text("What would you like to work on?").font(k.text(TITLE)).color(theme::ink()))
            .child(note("Talk to the orchestrator, or pick one of your chats.", ink2(), k));
    }
    let mut list = col().w_full().gap(12.0).key("voice-transcript");
    for (i, call) in calls.into_iter().enumerate() {
        if i > 0 {
            let at = call.divider(crate::ui::background::clock(), |at| crate::ui::session_ops::offset(at).whole_seconds());
            list = list.child(
                row()
                    .key(format!("voice-call-{}", call.attempt))
                    .w_full()
                    .gap(10.0)
                    .items_center()
                    .pt(4.0)
                    .child(el().h(1.0).grow(1.0).fill(line()))
                    .child(text(at).font(k.text(META)).color(ink3()))
                    .child(el().h(1.0).grow(1.0).fill(line())),
            );
        }
        list = said(w, list, &call, k);
    }
    list
}

pub(super) fn sendable(w: &Win, attempt: &str, held: &feed::voice::KeptLine) -> bool {
    w.call.attempt() == Some(attempt) && w.call.can_send_kept(held)
}

fn said(w: &Win, mut list: El, call: &feed::voice::Said, k: &Kit) -> El {
    for line in call.lines.iter().cloned() {
        let who = match (line.role, line.by) {
            (Role::You, _) => "You".to_string(),
            (Role::Agent, Some(party)) => w.call.shown(&party),
            (Role::Agent, None) => "Orchestrator".to_string(),
        };
        let words = if line.open { format!("{}…", line.text) } else { line.text };
        let mut said = col()
            .key(format!("voice-line-{}-{}", call.attempt, line.id))
            .w_full()
            .gap(4.0)
            .child(text(who).font(k.text(CAPTION)).color(ink2()).truncate().max_w_full())
            .child(text(words).font(k.text(BODY)).color(theme::ink()).wrap().w_full().selectable(true));
        if let Some(held) = line.kept {
            let mut kept = row().gap(8.0).items_center().child(text("Kept with voice, not sent").font(k.text(META)).color(ink3()));
            if sendable(w, &call.attempt, &held) {
                let send = small(format!("Send to {}", shown_name(w)), ButtonVariant::Ghost)
                    .on_press(move |w: &mut Win| {
                        w.act(|call| call.send_kept(&held));
                    })
                    .build(k)
                    .key(format!("voice-send-kept-{}-{}", call.attempt, line.id));
                kept = kept.child(send);
            }
            said = said.child(kept);
        }
        list = list.child(said);
    }
    list
}

fn controls(w: &Win, k: &Kit) -> El {
    let dock = col().key("voice-controls").w_full().gap(10.0).padding(20.0).border_sides([1.0, 0.0, 0.0, 0.0], line());
    let call = &w.call;
    if let Some(ending) = hanging_up(w, k) {
        return dock.children(ending);
    }
    let dock = dock.child(route_field(w, k));
    if !call.has_local_call() {
        return dock.child(call_button(w, k)).children(cannot_call(w, k)).children(unroute(w, k));
    }
    let buttons = row()
        .w_full()
        .gap(8.0)
        .items_center()
        .flex_wrap()
        .children(transfer(w, k))
        .children(stop_selected(w, k))
        .child(row().grow(1.0).gap(8.0).items_center().justify_end().child(mute(w, k)).child(hang_up(w, k)));
    dock.children(stop_confirm(w, k))
        .child(buttons)
        .child(row().w_full().justify_end().child(hang_up_note(k)))
        .children(call.connected_call().then(|| type_row(w, k)))
}

pub(super) fn hanging_up(w: &Win, k: &Kit) -> Option<Vec<El>> {
    w.call.can_hang_up_again().then(|| {
        let again = if form::touch() {
            super::touch::hang_up_again(w, k)
        } else {
            small("Hang up again", ButtonVariant::Danger)
                .icon(&icons::PHONE_OFF)
                .disabled(occupied(w) || w.call.working())
                .on_press(|w: &mut Win| {
                    w.act(|call| call.hangup());
                })
                .build(k)
                .key("voice-hangup-again")
        };
        let host = w.call.host();
        let (words, said) = if w.call.left_over().is_none() {
            (format!("{host} didn't answer. It ends the call by itself within a minute."), form::touch() && w.call.error.is_some())
        } else if w.call.unanswered_again {
            (format!("{host} didn't confirm that the last call ended. Try again in a moment."), false)
        } else {
            (format!("{host} still has the last call. Hang up again before you call it."), false)
        };
        (!said).then(|| note(words, ink2(), k)).into_iter().chain([row().w_full().child(again)]).collect()
    })
}

fn occupied(w: &Win) -> bool {
    w.call.state.as_ref().is_some_and(|s| s.occupied)
}

fn cut_short(label: String) -> impl FnOnce(TextStyle, rune::Color) -> El {
    move |font, ink| text(label).font(font).color(ink).truncate().shrink().min_w(0.0)
}

pub(super) fn call_button(w: &Win, k: &Kit) -> El {
    let (id, shown) = shown_destination(w);
    let label = if id.is_empty() { "Talk to orchestrator".to_string() } else { format!("Call {shown}") };
    Button::new(label.clone())
        .label_with(cut_short(label))
        .variant(ButtonVariant::Contrast)
        .icon(&icons::PHONE)
        .disabled(!w.call.can_call())
        .on_press(|w: &mut Win| {
            commit_route(w);
            w.act(|call| call.call());
        })
        .build(k)
        .key("voice-call")
        .w_full()
}

pub(super) fn cannot_call(w: &Win, k: &Kit) -> Option<El> {
    let call = &w.call;
    if call.hangup_pending {
        return None;
    }
    if form::touch() && call.connection_error.is_some() {
        let words = format!("{} can't be reached right now.", call.host());
        return call.ended.then(|| text(words).font(k.text(META)).color(ink3()).wrap().w_full().key("voice-unavailable"));
    }
    let reason = call.unavailable().filter(|r| r != OCCUPIED && r != ELSEWHERE && call.error.as_ref() != Some(r) && call.connection_error.as_ref() != Some(r))?;
    let tone = if call.setup_stuck() { fail() } else { ink3() };
    Some(text(reason).font(k.text(META)).color(tone).wrap().w_full().key("voice-unavailable"))
}

pub(super) fn unroute(w: &Win, k: &Kit) -> Option<El> {
    w.call.routed().then(|| row().child(small("Talk to the orchestrator instead", ButtonVariant::GhostMuted).on_press(|w: &mut Win| w.route("", "")).build(k).key("voice-unroute")))
}

pub(super) fn stop_confirm(w: &Win, k: &Kit) -> Option<El> {
    let Some(Ask::StopTarget(stop)) = &w.ask else { return None };
    (w.call.stop_target().as_ref() == Some(stop)).then(|| {
        confirm(
            "Stop the selected chat's active turn?",
            "Audio stays connected. This doesn't hang up or stop any other agent.",
            "Stop selected chat",
            |w: &mut Win| {
                let Some(Ask::StopTarget(stop)) = w.ask.take() else { return };
                w.act(|call| call.interrupt_target(&stop));
            },
            k,
        )
    })
}

pub(super) fn transfer(w: &Win, k: &Kit) -> Option<El> {
    let (route, shown) = shown_destination(w);
    if !w.call.connected_call() || !w.call.can_transfer_to(&route) {
        return None;
    }
    let label = if route.is_empty() { "Return to orchestrator".to_string() } else { format!("Transfer to {shown}") };
    let button = small(&label, ButtonVariant::Neutral)
        .label_with(cut_short(label))
        .disabled(w.call.working())
        .on_press(|w: &mut Win| {
            commit_route(w);
            let target = w.route_id.clone();
            w.act(|call| call.transfer(&target));
        })
        .build(k)
        .key("voice-transfer")
        .shrink()
        .min_w(0.0);
    Some(button)
}

pub(super) fn stop_selected(w: &Win, k: &Kit) -> Option<El> {
    let stop = w.call.stop_target().filter(|_| w.call.connected_call())?;
    let button = small("Stop selected chat", ButtonVariant::Ghost)
        .icon(&icons::STOP)
        .disabled(w.call.working())
        .on_press(move |w: &mut Win| w.ask = Some(Ask::StopTarget(stop.clone())))
        .build(k)
        .key("voice-stop-target");
    Some(button)
}

pub(super) fn mute(w: &Win, k: &Kit) -> El {
    small(if w.call.muted { "Unmute" } else { "Mute" }, ButtonVariant::Neutral)
        .icon(if w.call.muted { &icons::MIC_OFF } else { &icons::MIC })
        .disabled(!w.call.audio_connected)
        .on_press(|w: &mut Win| {
            w.act(|call| call.toggle_mute());
        })
        .build(k)
        .key("voice-mute")
}

pub(super) fn hang_up(w: &Win, k: &Kit) -> El {
    small("Hang up", ButtonVariant::Danger)
        .icon(&icons::PHONE_OFF)
        .disabled(occupied(w))
        .on_press(|w: &mut Win| {
            w.act(|call| call.hangup());
        })
        .build(k)
        .key("voice-hangup")
}

pub(super) fn hang_up_note(k: &Kit) -> El {
    text("Hanging up ends the audio. Your agents keep working.").font(k.text(META)).color(ink3()).key("voice-hangup-note")
}

pub(super) fn type_row(w: &Win, k: &Kit) -> El {
    let input = text_input(&w.typed, k.text(BODY))
        .single_line()
        .key("voice-type")
        .label("Type to the call")
        .grow(1.0)
        .min_w(0.0)
        .color(theme::ink())
        .placeholder("Type to the call", ink3())
        .on_edit(|w: &mut Win| {
            w.typed_id = None;
            &mut w.typed
        })
        .on_submit(|w: &mut Win, _: &mut Tx| send_typed(w));
    field_row(input)
}

fn field_row(input: El) -> El {
    if form::touch() {
        return input.grow(0.0).w_full().min_h(form::TARGET).px(10.0).py(10.0).radius(8.0).fill(hover()).border(1.0, line());
    }
    row().w_full().items_center().px(10.0).py(7.0).radius(8.0).fill(hover()).border(1.0, line()).child(input)
}

pub(super) fn send_typed(w: &mut Win) {
    let words = w.typed.text.clone();
    let mut sent = None;
    w.act(|call| {
        let effects = call.send_text(&words);
        sent = effects.iter().find_map(|e| match e {
            feed::voice::Effect::Fetch(job) => job.action.as_ref().and_then(|a| a.message_id.clone()),
            _ => None,
        });
        effects
    });
    if sent.is_some() {
        w.typed_id = sent;
    }
}
