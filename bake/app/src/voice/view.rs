use feed::voice::{ELSEWHERE, MIC_SETTINGS, OCCUPIED, Pick, Role, matching, without_tools_notice};
use rune::{Cx, El, Key, KeyEvent, ScrollSpec, Tx, col, el, icon, row, text, text_input};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, KitCx};
use rune_theme_opencode::icons as theme_icons;

use super::{Ask, Win, open_timeline};
use crate::icons;
use crate::theme::{self, BODY, BODY_BOLD, META, META_BOLD, TITLE, accent, failed, faint, line, muted, wash};

pub fn view(w: &Win, cx: &mut Cx<Win>) -> El {
    super::trace("view", w);
    crate::look::frame(cx, false, false, |cx, _| window(w, cx))
}

fn window(w: &Win, cx: &mut Cx<Win>) -> El {
    let k = cx.kit();
    col()
        .w_full()
        .h_full()
        .fill(theme::card_deep())
        .child(el().key("voice-peer").absolute(0.0, 0.0).size(1.0, 1.0).opacity(0.01).native_view(&w.slot))
        .child(header(w, &k))
        .child(col().key("voice-body").w_full().grow(1.0).shrink().scroll(ScrollSpec { stick_bottom: true }).scroll_edge_fade(24.0).child(body(w, &k)))
        .child(controls(w, &k))
}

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
        .fill(wash())
        .child(icon(&theme_icons::WAVEFORM, k.text_size(18.0)).color(if live { accent() } else { muted() }));
    let route = match w.call.route_name() {
        Some(name) => format!("Routed to {name}"),
        None if w.call.routed() => format!("Calls {}", shown_name(w)),
        None => "Codex Voice · Agenthail orchestrator".into(),
    };
    let titles = col()
        .gap(2.0)
        .grow(1.0)
        .shrink()
        .child(text(w.call.title()).font(k.text(BODY_BOLD)).color(theme::text()).key("voice-status"))
        .child(text(route).font(k.text(META)).color(muted()).truncate());
    let new = small("New conversation", ButtonVariant::Ghost)
        .icon(&icons::PENCIL)
        .help("Start a new orchestrator conversation")
        .disabled(!w.call.can_start_new())
        .on_press(|w: &mut Win| w.ask = Some(Ask::NewConversation))
        .build(k)
        .key("voice-new");
    let mut head = col().w_full().px(20.0).pt(40.0).pb(14.0).gap(10.0).window_drag().border_sides([0.0, 0.0, 1.0, 0.0], line())
        .child(row().w_full().gap(12.0).items_center().child(glyph).child(titles).child(new));
    if w.ask == Some(Ask::NewConversation) {
        head = head.child(confirm(
            "Start a new orchestrator conversation?",
            "This creates a separate Codex thread. The current conversation stays in Sessions.",
            "Start new conversation",
            |w: &mut Win| {
                w.ask = None;
                let effects = w.call.start_new();
                w.run(effects);
            },
            k,
        ));
    }
    head
}

fn confirm(title: &str, detail: &str, yes: &str, act: fn(&mut Win), k: &Kit) -> El {
    col()
        .w_full()
        .gap(8.0)
        .padding(12.0)
        .radius(10.0)
        .fill(wash())
        .border(1.0, line())
        .child(text(title.to_string()).font(k.text(BODY_BOLD)).color(theme::text()))
        .child(text(detail.to_string()).font(k.text(META)).color(muted()).wrap().w_full())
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

fn note(value: impl Into<String>, color: rune::Color, k: &Kit) -> El {
    text(value.into()).font(k.text(BODY)).color(color).wrap().w_full()
}

fn body(w: &Win, k: &Kit) -> El {
    let mut b = col().w_full().gap(14.0).padding(20.0);
    if w.call.mic_denied {
        let settings = small("Open System Settings", ButtonVariant::Neutral).on_press(|_: &mut Win| crate::open_settings(MIC_SETTINGS)).build(k).key("voice-mic-settings");
        b = b.child(
            col()
                .key("voice-mic-denied")
                .w_full()
                .gap(8.0)
                .padding(12.0)
                .radius(10.0)
                .fill(failed().alpha(0.12))
                .border(1.0, failed().alpha(0.35))
                .child(row().gap(8.0).items_center().child(icon(&icons::MIC_OFF, k.text_size(15.0)).color(failed())).child(text("Microphone access is off for Agenthail").font(k.text(BODY_BOLD)).color(failed())))
                .child(note("Turn on Agenthail in System Settings, Privacy & Security, Microphone, then call again.", theme::text(), k))
                .child(row().child(settings)),
        );
    }
    let (error, from_error) = w.call.error.as_deref().filter(|_| !w.call.mic_denied).map(without_tools_notice).unwrap_or_default();
    if let Some(error) = error {
        b = b.child(note(error, failed(), k).key("voice-error"));
    }
    if let Some(error) = &w.call.connection_error {
        b = b.child(note(error.clone(), failed(), k));
    }
    let raw = w.call.state.as_ref().and_then(|s| s.message.clone()).filter(|m| !m.is_empty() && w.call.error.as_ref() != Some(m));
    let (message, from_message) = raw.as_deref().map(without_tools_notice).unwrap_or_default();
    if let Some(message) = message {
        let shown = w.call.note(&message);
        b = b.child(note(shown.text, if shown.error { failed() } else { muted() }, k).key("voice-note"));
    }
    if let Some(notice) = from_message.or(from_error) {
        b = b.child(tools_notice(w, notice, k));
    }
    if w.call.state.as_ref().is_some_and(|s| s.occupied) {
        b = b.child(note(OCCUPIED, muted(), k).key("voice-occupied"));
    } else if w.call.elsewhere() {
        b = b.child(note(ELSEWHERE, muted(), k).key("voice-elsewhere"));
    }
    b = b.child(transcript(w, k));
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
    b = b.child(row().child(toggle));
    if w.details {
        b = b.child(details(w, k));
    }
    b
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
        .fill(accent().alpha(0.08))
        .border(1.0, accent().alpha(0.3))
        .child(row().gap(8.0).items_center().child(icon(&icons::SPARKLES, k.text_size(15.0)).color(accent())).child(text("Newer voice tools are available").font(k.text(BODY_BOLD)).color(theme::text())))
        .child(note(notice, muted(), k))
        .child(row().child(new))
}

fn operator(w: &Win, (id, routed): (String, Option<String>), k: &Kit) -> El {
    let who = routed.clone().unwrap_or_else(|| "Orchestrator".into());
    let label = match w.activity.as_ref().and_then(|a| a.state.as_deref()) {
        Some(state) => format!("{who} · {state}"),
        None => who,
    };
    let mut head = row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(icon(&icons::TERMINAL, k.text_size(13.0)).color(muted()))
        .child(text(label).font(k.text(META)).color(muted()).truncate().shrink().key("voice-operator-state"))
        .child(el().grow(1.0));
    if routed.is_none() && w.activity.as_ref().is_some_and(|a| a.busy) {
        head = head.child(
            small("Interrupt turn", ButtonVariant::Ghost)
                .icon(&icons::STOP)
                .help("Interrupt the orchestrator's current turn")
                .disabled(!w.call.can_interrupt())
                .on_press(|w: &mut Win| w.ask = Some(Ask::Interrupt))
                .build(k)
                .key("voice-interrupt"),
        );
    }
    head = head.child(small("Open timeline", ButtonVariant::GhostMuted).on_press(move |_: &mut Win| open_timeline(&id)).build(k).key("voice-timeline"));
    let mut block = col().key("voice-operator").w_full().gap(6.0).child(head);
    if let Some(latest) = w.activity.as_ref().and_then(|a| a.latest.clone()) {
        block = block.child(text(latest).font(k.text(META)).color(faint()).wrap().w_full().key("voice-operator-latest"));
    }
    if routed.is_none() && w.ask == Some(Ask::Interrupt) {
        block = block.child(confirm(
            "Interrupt the orchestrator's current turn?",
            "This interrupts the orchestrator only, not the agents it has already messaged.",
            "Interrupt orchestrator",
            |w: &mut Win| {
                w.ask = None;
                let effects = w.call.interrupt();
                w.run(effects);
            },
            k,
        ));
    }
    block
}

fn briefing(w: &Win, k: &Kit) -> Option<El> {
    let (brief, target) = w.call.state.as_ref()?.shown_brief()?;
    let name = &w.call.shown(&target);
    let mut card = col()
        .key("voice-brief")
        .w_full()
        .gap(4.0)
        .padding(12.0)
        .radius(10.0)
        .fill(wash())
        .border(1.0, line())
        .child(text(brief.summary(name, time::OffsetDateTime::now_utc())).font(k.text(META)).color(muted()).wrap().w_full());
    if let Some(left) = brief.left_out() {
        card = card.child(text(left).font(k.text(META)).color(faint()).wrap().w_full());
    }
    Some(card)
}

fn details(w: &Win, k: &Kit) -> El {
    let mut list = col().key("voice-details").w_full().gap(14.0).padding(12.0).radius(10.0).fill(wash()).border(1.0, line());
    for section in w.call.details() {
        let mut group = col().w_full().gap(4.0).child(text(section.title).font(k.text(META_BOLD)).color(muted()));
        for (name, value) in section.rows {
            group = group.child(
                row()
                    .w_full()
                    .gap(12.0)
                    .child(text(name).font(k.text(META)).color(faint()).w(130.0))
                    .child(text(value).font(k.text(META)).color(theme::text()).wrap().grow(1.0).shrink().min_w(0.0).selectable(true)),
            );
        }
        list = list.child(group);
    }
    list
}

fn route_field(w: &Win, k: &Kit) -> El {
    let input = text_input(&w.route_edit, k.text(BODY))
        .single_line()
        .key("voice-route")
        .label("Session route")
        .grow(1.0)
        .min_w(0.0)
        .color(theme::text())
        .placeholder("Find a session or project lead, or type an ID or alias", faint())
        .on_edit(|w: &mut Win| &mut w.route_edit)
        .on_input_change(|w: &mut Win, _: &mut Tx| {
            w.held = None;
            if w.route_edit.text.trim().is_empty() {
                w.picking = None;
            } else {
                w.picking.get_or_insert(0);
            }
        })
        .on_input_key(|w: &mut Win, ev: &KeyEvent, _: &mut Tx| pick_key(w, ev));
    let hint = if w.route_edit.text.trim().is_empty() {
        "Leave blank to use Agenthail's normal orchestration workflow."
    } else {
        "This routes work only to that exact existing session."
    };
    let mut field = col()
        .w_full()
        .gap(4.0)
        .on_focus_within_change(|w: &mut Win, within, _: &mut Tx| {
            if !within && w.picking.is_some() {
                w.held = highlighted(w).map(|pick| (pick, w.call.attempt().map(str::to_string)));
                w.picking = None;
            }
        })
        .child(text("Session route (optional)").font(k.text(META_BOLD)).color(muted()))
        .child(row().w_full().px(10.0).py(7.0).radius(8.0).fill(wash()).border(1.0, line()).child(input));
    if let Some(list) = pick_list(w, k) {
        field = field.child(list);
    }
    field.child(text(hint).font(k.text(META)).color(faint()).wrap().w_full())
}

fn shown_picks(w: &Win) -> Vec<&Pick> {
    if w.picking.is_none() {
        return Vec::new();
    }
    let on = w.call.state.as_ref().and_then(|s| s.target.as_ref()).map_or("", |t| t.id.as_str());
    let operator = w.call.state.as_ref().and_then(|s| s.session.as_ref()).map_or("", |s| s.id.as_str());
    let typed = w.route_edit.text.trim();
    matching(&w.picks, typed, &[on, operator]).into_iter().filter(|p| p.id != typed).collect()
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
    let typed = w.route_edit.text.trim().to_string();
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
    let mut list = col().key("voice-picks").w_full().gap(2.0).padding(6.0).radius(8.0).fill(theme::card_deep()).border(1.0, line());
    let mut last = "";
    for (i, pick) in picks.into_iter().enumerate() {
        if pick.group != last {
            list = list.child(text(pick.group.to_string()).font(k.text(META_BOLD)).color(faint()).px(8.0).pt(if last.is_empty() { 2.0 } else { 8.0 }).pb(2.0));
            last = pick.group;
        }
        let chosen = pick.clone();
        let mut r = col()
            .key(format!("voice-pick-{}", pick.id))
            .w_full()
            .gap(1.0)
            .px(8.0)
            .py(5.0)
            .radius(6.0)
            .focusable(true)
            .on_press(move |w: &mut Win| w.pick(&chosen))
            .child(text(feed::derive::text::preview(&pick.label())).font(k.text(BODY)).color(theme::text()).truncate())
            .child(text(feed::derive::text::preview(&pick.status)).font(k.text(META)).color(muted()).truncate());
        r = if i == at { r.fill(wash()) } else { r.hover(wash()) };
        list = list.child(r);
    }
    Some(list)
}

fn transcript(w: &Win, k: &Kit) -> El {
    super::history::remember(w.call.state.as_ref());
    let calls = super::history::calls(w.call.attempt());
    if calls.is_empty() {
        let live = w.call.has_local_call() || w.call.state.as_ref().is_some_and(|s| s.has_call());
        if live {
            return col().key("voice-transcript").w_full();
        }
        return col()
            .w_full()
            .gap(6.0)
            .py(8.0)
            .child(text("What would you like to work on?").font(k.text(TITLE)).color(theme::text()))
            .child(note("Talk to the Agenthail orchestrator, or route this call to one exact existing Codex or Claude session.", muted(), k));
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
                    .child(text(at).font(k.text(META)).color(faint()))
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
            .child(text(who).font(k.text(META_BOLD)).color(muted()))
            .child(text(words).font(k.text(BODY)).color(theme::text()).wrap().w_full().selectable(true));
        if let Some(held) = line.kept {
            let mut kept = row().gap(8.0).items_center().child(text("Kept with voice, not sent").font(k.text(META)).color(faint()));
            if sendable(w, &call.attempt, &held) {
                let send = small(format!("Send to {}", shown_name(w)), ButtonVariant::Ghost)
                    .on_press(move |w: &mut Win| {
                        let effects = w.call.send_kept(&held);
                        w.run(effects);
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
    let mut dock = col().key("voice-controls").w_full().gap(10.0).padding(20.0).border_sides([1.0, 0.0, 0.0, 0.0], line());
    let call = &w.call;
    let occupied = call.state.as_ref().is_some_and(|s| s.occupied);
    if call.hangup_pending {
        return dock.child(note("Audio ended locally. Confirming hangup…", muted(), k));
    }
    if call.hangup_unconfirmed {
        return dock.child(note("Audio is off locally. Agenthail didn't confirm the hangup.", muted(), k)).child(
            row().child(
                small("Try hangup again", ButtonVariant::Danger)
                    .icon(&icons::PHONE_OFF)
                    .disabled(occupied)
                    .on_press(|w: &mut Win| {
                        let effects = w.call.hangup();
                        w.run(effects);
                    })
                    .build(k)
                    .key("voice-hangup-again"),
            ),
        );
    }
    dock = dock.child(route_field(w, k));
    if !call.has_local_call() {
        let (id, shown) = shown_destination(w);
        let label = if id.is_empty() { "Talk to orchestrator".to_string() } else { format!("Call {shown}") };
        dock = dock.child(
            Button::new(label)
                .variant(ButtonVariant::Contrast)
                .icon(&icons::PHONE)
                .disabled(!call.can_call())
                .on_press(|w: &mut Win| {
                    commit_route(w);
                    let effects = w.call.call();
                    w.run(effects);
                })
                .build(k)
                .key("voice-call")
                .w_full(),
        );
        if let Some(reason) = call.unavailable().filter(|r| r != OCCUPIED && r != ELSEWHERE && call.error.as_ref() != Some(r) && call.connection_error.as_ref() != Some(r)) {
            let tone = if call.setup_stuck() { failed() } else { faint() };
            dock = dock.child(text(reason).font(k.text(META)).color(tone).wrap().w_full().key("voice-unavailable"));
        }
        if call.routed() {
            dock = dock.child(
                row().child(small("Talk to the orchestrator instead", ButtonVariant::GhostMuted).on_press(|w: &mut Win| w.route("", "")).build(k).key("voice-unroute")),
            );
        }
        return dock;
    }
    let current = call.stop_target();
    if let Some(Ask::StopTarget(stop)) = &w.ask
        && current.as_ref() == Some(stop)
    {
        dock = dock.child(confirm(
            "Stop the selected session's active turn?",
            "Audio stays connected. This doesn't hang up or stop any other agent.",
            "Stop selected session",
            |w: &mut Win| {
                let Some(Ask::StopTarget(stop)) = w.ask.take() else { return };
                let effects = w.call.interrupt_target(&stop);
                w.run(effects);
            },
            k,
        ));
    }
    let connected = call.connected_call();
    let mut buttons = row().w_full().gap(8.0).items_center().flex_wrap();
    if connected {
        let (route, shown) = shown_destination(w);
        if call.can_transfer_to(&route) {
            let label = if route.is_empty() { "Return to orchestrator".to_string() } else { format!("Transfer to {shown}") };
            buttons = buttons.child(
                small(label, ButtonVariant::Neutral)
                    .disabled(call.working())
                    .on_press(|w: &mut Win| {
                        commit_route(w);
                        let target = w.route_typed.clone();
                        let effects = w.call.transfer(&target);
                        w.run(effects);
                    })
                    .build(k)
                    .key("voice-transfer"),
            );
        }
        if let Some(stop) = current {
            buttons = buttons.child(
                small("Stop selected session", ButtonVariant::Ghost)
                    .icon(&icons::STOP)
                    .disabled(call.working())
                    .on_press(move |w: &mut Win| w.ask = Some(Ask::StopTarget(stop.clone())))
                    .build(k)
                    .key("voice-stop-target"),
            );
        }
    }
    let call_buttons = row()
        .grow(1.0)
        .gap(8.0)
        .items_center()
        .justify_end()
        .child(
            small(if call.muted { "Unmute" } else { "Mute" }, ButtonVariant::Neutral)
                .icon(if call.muted { &icons::MIC_OFF } else { &icons::MIC })
                .disabled(!call.audio_connected)
                .on_press(|w: &mut Win| {
                    let effects = w.call.toggle_mute();
                    w.run(effects);
                })
                .build(k)
                .key("voice-mute"),
        )
        .child(
            small("Hang up", ButtonVariant::Danger)
                .icon(&icons::PHONE_OFF)
                .disabled(occupied)
                .on_press(|w: &mut Win| {
                    let effects = w.call.hangup();
                    w.run(effects);
                })
                .build(k)
                .key("voice-hangup"),
        );
    buttons = buttons.child(call_buttons);
    dock = dock.child(buttons).child(
        row().w_full().justify_end().child(text("Hanging up ends the audio. Your agents keep working.").font(k.text(META)).color(faint()).key("voice-hangup-note")),
    );
    if connected {
        let input = text_input(&w.typed, k.text(BODY))
            .single_line()
            .key("voice-type")
            .label("Type to the call")
            .grow(1.0)
            .min_w(0.0)
            .color(theme::text())
            .placeholder("Type to the call", faint())
            .on_edit(|w: &mut Win| {
                w.typed_id = None;
                &mut w.typed
            })
            .on_submit(|w: &mut Win, _: &mut Tx| send_typed(w));
        dock = dock.child(row().w_full().px(10.0).py(7.0).radius(8.0).fill(wash()).border(1.0, line()).child(input));
    }
    dock
}

fn send_typed(w: &mut Win) {
    let words = w.typed.text.clone();
    let effects = w.call.send_text(&words);
    let sent = effects.iter().find_map(|e| match e {
        feed::voice::Effect::Fetch(job) => job.action.as_ref().and_then(|a| a.message_id.clone()),
        _ => None,
    });
    if sent.is_some() {
        w.typed_id = sent;
    }
    w.run(effects);
}
