use agenthail_ui::form::{self, Fold, Shape, TARGET};
use agenthail_ui::icons;
use agenthail_ui::theme::{self, BODY, BODY_STRONG, META, space};
use rune::{Cx, El, ScrollSpec, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, Kit, KitCx};

use agenthail_ui::dialog::over;
use agenthail_ui::menu::{Menu, MenuItem};
use rune::TxHandler;

use super::{Ask, Win, open_timeline, view};
use crate::shell::beside::{self, Under};
use crate::shell::narrow::{self, bar_button};

const READS: f32 = 640.0;
const DOCK_LEAST: f32 = 220.0;
const CALL_BUTTON: f32 = 48.0;
const BELOW: &str = "voice-below";

impl beside::Slides for Win {}

pub fn window(w: &Win, cx: &mut Cx<Win>) -> El {
    let k = cx.kit();
    let shape = form::shape();
    let mut layer = Vec::new();
    menu(w, &k, &mut layer);
    let root = |pages: Vec<El>| el().key("voice-window").w_full().h_full().fill(theme::ground()).children(pages).children(layer);
    if let Some(fold) = shape.fold
        && let Some((said, dock)) = halves(shape, fold)
    {
        let clear = said.2.safe[1];
        return root(vec![
            half("voice-said", said, false).child(clear_of(header(w, said.2, &k), clear)).children(trouble(w, said.2, &k).map(|t| clear_of(t, clear))).child(clear_of(said_so_far(w, said.2, None, &k), clear).grow(1.0).shrink().min_h(0.0)),
            half("voice-act", dock, true).child(clear_of(controls(w, &k), dock.2.safe[1])),
        ]);
    }
    let (x, shape) = shape.fold.map_or((0.0, shape), |fold| narrow::half(shape, fold));
    let clear = shape.safe[1];
    let below_clock = if form::foot_width().is_some() { 0.0 } else { clear };
    let wide = beside::full_width(rune::memo::window_layout_with("voice-controls", |r| r[1]));
    let trouble = trouble(w, shape, &k);
    let said = said_so_far(w, shape, wide.then_some(trouble.is_none()), &k);
    let trouble = trouble.map(|t| if wide { beside::head(BELOW, 0.0, t) } else { t });
    let below = col().key(BELOW).w_full().grow(1.0).shrink().min_h(0.0).pr(if wide { 0.0 } else { clear }).children(trouble).child(said);
    let cover = wide.then(|| beside::clock_cover::<Win>(Under::list(body_key(w)), 0.0, theme::ground(), &k)).flatten();
    let page = half("voice-page", (x, 0.0, shape), true).child(clear_of(header(w, shape, &k), clear)).child(below).child(clear_of(controls(w, &k), below_clock));
    root(vec![page.children(cover)])
}

type Placed = (f32, f32, Shape);

fn halves(shape: Shape, fold: Fold) -> Option<(Placed, Placed)> {
    let ([top, right, bottom, left], (w, h)) = (shape.safe, shape.size);
    if fold.across {
        let said = Shape { size: (w, fold.from), safe: [top, right, 0.0, left], keyboard: 0.0, ..shape };
        let dock = Shape { size: (w, h - fold.to), safe: [0.0, right, bottom, left], ..shape };
        return (dock.size.1 - shape.keyboard >= DOCK_LEAST).then_some(((0.0, 0.0, said), (0.0, fold.to, dock)));
    }
    let said = Shape { size: (fold.from, h), safe: [top, 0.0, bottom, left], ..shape };
    let dock = Shape { size: (w - fold.to, h), safe: [top, right, bottom, 0.0], ..shape };
    Some(((0.0, 0.0, said), (fold.to, 0.0, dock)))
}

fn half(key: &'static str, (x, y, shape): Placed, foot: bool) -> El {
    let [top, _, bottom, left] = shape.safe;
    let under = if shape.keyboard > 0.0 { shape.keyboard } else if foot { bottom } else { 0.0 };
    col().key(key).pin(Some(x), Some(y), None, None).w(shape.size.0).h(shape.size.1).pt(top).pb(under).pl(left)
}

fn clear_of(inside: El, clear: f32) -> El {
    col().w_full().pr(clear).child(inside)
}

fn title(w: &Win) -> String {
    if w.call.ended && !w.call.active() { "Call ended".into() } else { w.call.title() }
}

fn talking_to(w: &Win) -> String {
    let who = view::goes_to(w);
    match w.activity.as_ref().and_then(|a| a.state.as_deref()).filter(|_| w.call.has_local_call()) {
        Some(state) => format!("{who} · {state}"),
        None => who,
    }
}

fn header(w: &Win, shape: Shape, k: &Kit) -> El {
    let top = form::shape().safe[0];
    let spare = ((shape.size.0 - shape.safe[1] - shape.safe[3] - READS) / 2.0).max(0.0);
    let clear = (form::beside_holes(top, top + TARGET).1 - spare).max(0.0);
    let line = |words: String| text(words).font(k.text(META)).color(theme::ink2()).truncate();
    let titles = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .child(text(title(w)).key("voice-status").font(k.text(BODY_STRONG)).color(theme::ink()).truncate())
        .child(match view::reason(w).filter(|_| cramped(shape)) {
            Some(reason) => line(reason).key("voice-reason").color(theme::fail()),
            None => line(talking_to(w)).key("voice-with"),
        })
        .children(w.at.as_ref().map(|at| line(format!("On {}", at.computer)).key("voice-computer")));
    let bar = row()
        .w_full()
        .min_h(TARGET)
        .pl(space::S4)
        .pr(space::S4 + clear)
        .py(space::S8)
        .gap(space::S4)
        .items_center()
        .child(bar_button("voice-close", &icons::CHEVRON_DOWN, "Close the call screen", k).on_press(|_: &mut Win| super::leave()))
        .child(titles)
        .child(bar_button("voice-menu", &icons::MORE, "More actions", k).on_press(|w: &mut Win| w.menu = true));
    col().key("voice-header").w_full().shrink_by(0.0).border_sides([0.0, 0.0, 1.0, 0.0], theme::line()).child(middle(bar))
}

fn menu(w: &Win, k: &Kit, layer: &mut Vec<El>) {
    if w.details {
        let body = col().w_full().gap(space::S12).px(space::S16).pb(space::S8).children(view::briefing(w, k)).child(view::details(w, k));
        let close = TxHandler::new(|w: &mut Win, _: &mut rune::Tx| w.details = false);
        layer.extend(over("voice-details-sheet", "Voice details", Some(&close), body, k));
        return;
    }
    let ask = |label: &str, key: &str, act: Box<dyn Fn(&mut Win)>| {
        MenuItem::new(label).key(key).on_select(move |w: &mut Win| {
            w.menu = false;
            act(w);
        })
    };
    let live = w.call.has_local_call();
    let state = w.call.state.as_ref();
    let routed = state.and_then(|s| s.current());
    let mut m = Menu::new("voice-menu").title("Call").open(w.menu).on_close(|w: &mut Win| w.menu = false);
    if live && routed.is_none() && w.activity.as_ref().is_some_and(|a| a.busy) {
        m = m.item(ask(view::STOP_ORCHESTRATOR, "voice-interrupt", Box::new(|w| w.ask = Some(Ask::Interrupt))).icon(&icons::STOP).disabled(!w.call.can_interrupt()));
    }
    if let Some(stop) = w.call.stop_target().filter(|_| w.call.connected_call()) {
        m = m.item(ask("Stop selected chat", "voice-stop-target", Box::new(move |w| w.ask = Some(Ask::StopTarget(stop.clone())))).icon(&icons::STOP).disabled(w.call.working()));
    }
    let chat = routed.map(|t| t.id).or_else(|| state.and_then(|s| s.session.as_ref()).map(|s| s.id.clone()));
    if let Some(id) = chat.filter(|_| !w.away()) {
        m = m.item(ask(view::OPEN_CHAT, "voice-timeline", Box::new(move |_| open_timeline(&id))).icon(&icons::TERMINAL));
    }
    if settled(w) && !w.away() {
        m = m.item(ask("Talk to another chat", "voice-reroute", Box::new(|w| w.routing = true)).icon(&icons::PHONE));
    }
    if !live && !w.away() && w.call.routed() {
        m = m.item(ask("Talk to the orchestrator instead", "voice-unroute", Box::new(|w| w.route("", ""))).icon(&icons::PHONE));
    }
    if !w.away() {
        let new = ask("New conversation", "voice-new", Box::new(|w| w.ask = Some(Ask::NewConversation))).icon(&icons::PENCIL).disabled(!w.call.can_start_new());
        m = m.item(if live { new.description("Hang up first") } else { new });
    }
    m.item(ask("Voice details", "voice-details-toggle", Box::new(|w| w.details = true)).icon(&icons::SPARKLES)).build(k, layer);
}

fn middle(inside: El) -> El {
    col().w_full().items_center().child(inside.w_full().max_w(READS))
}

fn room(shape: Shape) -> f32 {
    shape.size.1 - shape.safe[0] - shape.safe[2].max(shape.keyboard)
}

fn cramped(shape: Shape) -> bool {
    room(shape) < TROUBLE_ROOM
}

fn trouble(w: &Win, shape: Shape, k: &Kit) -> Option<El> {
    let said = view::trouble(w, k);
    let most = room(shape) * TROUBLE_MOST;
    (!said.is_empty() && !cramped(shape)).then(|| {
        let said = col().w_full().gap(space::S12).px(space::S16).pt(space::S12).pb(space::S8).children(said);
        col().key("voice-trouble").w_full().shrink_by(0.0).max_h(most).scroll(ScrollSpec { stick_bottom: false }).child(middle(said))
    })
}

pub(super) fn body_key(w: &Win) -> &'static str {
    if w.call.has_local_call() { "voice-talk" } else { "voice-body" }
}

fn said_so_far(w: &Win, shape: Shape, under_clock: Option<bool>, k: &Kit) -> El {
    let picking = w.picking.is_some();
    let live = w.call.has_local_call();
    let part = || col().w_full().px(space::S16).py(space::S12);
    let said = (!picking).then(|| part().child(view::transcript(w, k)));
    let routing = routing(w, k).map(|r| part().child(r));
    let trouble = Some(view::trouble(w, k)).filter(|said| cramped(shape) && !said.is_empty()).map(|said| part().gap(space::S12).children(said));
    let heading_first = live || super::history::calls(w.call.state.as_ref()).is_empty();
    let (before, after) = if heading_first { (said, None) } else { (None, said) };
    let (above, below) = if live { (None, trouble) } else { (trouble, None) };
    let list = body_key(w);
    let headed = under_clock == Some(true) && !live && (before.is_some() || routing.is_some());
    let mut head = headed;
    let body = [above, before, routing, after, below].into_iter().fold(col(), |body, part| {
        let part = part.map(|part| if std::mem::take(&mut head) { beside::head(list, 0.0, part) } else { part });
        body.child(col().w_full().children(part))
    });
    let scroller = col().w_full().grow(1.0).shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: live && !picking }).scroll_edge_fade(24.0);
    let scroller = if under_clock.is_some() { beside::scrolls_unkept(list, scroller, headed) } else { scroller.key(list) };
    scroller.child(middle(body.w_full()).key("voice-words"))
}

fn routing(w: &Win, k: &Kit) -> Option<El> {
    if w.away() || w.ask == Some(Ask::NewConversation) || w.call.can_hang_up_again() || settled(w) {
        return None;
    }
    Some(col().key("voice-routing").w_full().gap(space::S12).child(view::route_field(w, k)).children(view::transfer(w, k).map(|button| row().w_full().child(button))))
}

fn settled(w: &Win) -> bool {
    w.call.has_local_call() && !w.routing && w.offer.is_none()
}

fn big(key: &str, glyph: &'static rune::Icon, label: &str, fill: rune::Color, ink: rune::Color, k: &Kit) -> El {
    row()
        .key(key.to_string())
        .w(1.0)
        .grow(1.0)
        .h(CALL_BUTTON)
        .gap(space::S8)
        .center()
        .radius(theme::radius::CONTROL)
        .fill(fill)
        .role("button")
        .label(label.to_string())
        .child(icon(glyph, k.text_size(18.0)).color(ink))
        .child(text(label.to_string()).font(k.text(BODY_STRONG)).color(ink))
}

fn when(button: El, ready: bool, act: fn(&mut Win)) -> El {
    if ready { button.on_press(act) } else { button.disabled(true).opacity(0.4) }
}

fn mute(w: &Win, k: &Kit) -> El {
    let button = if w.call.muted {
        big("voice-mute", &icons::MIC_OFF, "Unmute", theme::ink(), theme::ground(), k)
    } else {
        big("voice-mute", &icons::MIC, "Mute", theme::ink().alpha(0.14), theme::ink(), k)
    };
    when(button, w.call.audio_connected, |w| w.act(|call| call.toggle_mute()))
}

fn hang_up(w: &Win, k: &Kit) -> El {
    let occupied = w.call.state.as_ref().is_some_and(|s| s.occupied);
    when(big("voice-hangup", &icons::PHONE_OFF, "Hang up", theme::fail(), theme::ground(), k), !occupied, |w| w.act(|call| call.hangup()))
}

pub(super) fn hang_up_again(w: &Win, k: &Kit) -> El {
    let ready = !w.call.working() && w.call.state.as_ref().is_none_or(|s| !s.occupied);
    when(big("voice-hangup-again", &icons::PHONE_OFF, "Hang up again", theme::fail(), theme::ground(), k), ready, |w| w.act(|call| call.hangup()))
}

fn asked(w: &Win, k: &Kit) -> Option<El> {
    let routed = w.call.state.as_ref().is_some_and(|s| s.current().is_some());
    view::stop_confirm(w, k).or_else(|| view::interrupt_confirm(w, routed, k))
}

fn controls(w: &Win, k: &Kit) -> El {
    let dock = col().w_full().gap(space::S12).px(space::S16).py(space::S12);
    let live = w.call.has_local_call();
    let keyboard = form::shape().keyboard > 0.0;
    let elsewhere = w.at.as_ref().filter(|at| at.away);
    let from_here = elsewhere.filter(|_| !live).map(|_| {
        Button::new(format!("Call from {}", crate::pairing::here())).variant(ButtonVariant::Contrast).icon(&icons::PHONE).on_press(|_: &mut Win| super::open("", "")).build(k).key("voice-call-here").w_full()
    });
    let dock = if let Some(asked) = view::new_confirm(w, k) {
        dock.child(asked)
    } else if let Some(ending) = view::hanging_up(w, k) {
        dock.children(ending).children(from_here)
    } else if from_here.is_some() {
        dock.children(from_here)
    } else if !live {
        dock.child(view::call_button(w, k)).children(view::cannot_call(w, k))
    } else {
        let asked = asked(w, k);
        let typing = (asked.is_none() && w.call.connected_call()).then(|| typing(w, k));
        let note = (asked.is_none() && !keyboard).then(|| view::hang_up_note(k).wrap().w_full());
        dock.children(asked).children(typing).child(row().w_full().gap(space::S12).child(mute(w, k)).child(hang_up(w, k))).children(note)
    };
    let away = elsewhere.filter(|_| live && !keyboard).map(|at| {
        let words = format!("This call is on {}. Hang up to call from {}.", at.computer, crate::pairing::here());
        view::note(words, theme::ink2(), k).key("voice-away")
    });
    col().key("voice-controls").w_full().shrink_by(0.0).border_sides([1.0, 0.0, 0.0, 0.0], theme::line()).child(middle(match away {
        Some(away) => col().child(row().w_full().px(space::S16).pt(space::S12).child(away)).child(dock),
        None => dock,
    }))
}

fn typing(w: &Win, k: &Kit) -> El {
    let reached = w.call.connection_error.is_none();
    let ready = reached && !w.typed.text.trim().is_empty();
    let send = bar_button("voice-send", &icons::ARROW_UP, "Send", k);
    let send = if ready { send.on_press(|w: &mut Win| view::send_typed(w)) } else { send.disabled(true).opacity(0.4) };
    row().w_full().gap(space::S4).items_center().child(view::type_row(w, k).w(1.0).grow(1.0).disabled(!reached).opacity(if reached { 1.0 } else { 0.4 })).child(send)
}

pub const STRIP: f32 = TARGET;
const TROUBLE_MOST: f32 = 0.35;
const TROUBLE_ROOM: f32 = 240.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Running {
    pub title: String,
    pub computer: String,
    pub failed: bool,
}

pub fn with_way_back<S: 'static>(cx: &mut Cx<S>, page: impl FnOnce(&mut Cx<S>) -> El) -> El {
    under_strip(super::strip().as_ref(), cx, |_| super::open_running(), page)
}

fn under_strip<S: 'static>(running: Option<&Running>, cx: &mut Cx<S>, open: fn(&mut S), page: impl FnOnce(&mut Cx<S>) -> El) -> El {
    form::banner(if running.is_some() { STRIP } else { 0.0 });
    let page = page(cx);
    form::banner(0.0);
    match running {
        Some(running) => el().w_full().h_full().child(page).child(crate::look::frame(cx, false, false, |cx, _| strip(running, &cx.kit(), open))),
        None => page,
    }
}

fn strip<S: 'static>(r: &Running, k: &Kit, open: fn(&mut S)) -> El {
    let shape = form::shape();
    let (x, shape) = shape.fold.map_or((0.0, shape), |fold| narrow::half(shape, fold));
    let [top, right, _, left] = shape.safe;
    let clear = form::beside_holes(top - STRIP, top).1;
    let title = format!("{} · {}", r.computer, r.title);
    let (go, glyph) = if r.failed { ("See why", &icons::PHONE_OFF) } else { ("Return to call", &icons::PHONE) };
    let (fill, ink) = if r.failed { (theme::fail(), theme::ground()) } else { (theme::accent(), theme::paint().on_accent) };
    row()
        .key("voice-strip")
        .pin(Some(x + left), Some(top - STRIP), None, None)
        .w(shape.size.0 - left - right)
        .h(STRIP)
        .pl(space::S16)
        .pr(space::S16 + clear)
        .gap(space::S8)
        .items_center()
        .fill(fill)
        .role("button")
        .label(format!("{go}. {title}"))
        .on_press(open)
        .child(icon(glyph, k.text_size(16.0)).color(ink))
        .child(text(title).font(k.text(BODY)).color(ink).truncate().grow(1.0).shrink().min_w(0.0))
        .child(text(go).font(k.text(BODY_STRONG)).color(ink).shrink_by(0.0))
}

#[cfg(test)]
#[path = "touch_tests.rs"]
mod tests;
