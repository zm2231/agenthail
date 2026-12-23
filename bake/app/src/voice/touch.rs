use agenthail_ui::form::{self, Fold, Shape, TARGET};
use agenthail_ui::icons;
use agenthail_ui::theme::{self, BODY, BODY_STRONG, META, space};
use rune::{Cx, El, ScrollSpec, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, KitCx};

use super::{Ask, Win, view};
use crate::shell::narrow::{self, bar_button};

const READS: f32 = 640.0;
const DOCK_LEAST: f32 = 220.0;

pub fn window(w: &Win, cx: &mut Cx<Win>) -> El {
    let k = cx.kit();
    let shape = form::shape();
    let root = el().key("voice-window").w_full().h_full().fill(theme::ground());
    if let Some(fold) = shape.fold
        && let Some((said, dock)) = halves(shape, fold)
    {
        let clear = said.2.safe[1];
        return root
            .child(half("voice-said", said, false).child(beside(header(w, said.2, &k), clear)).children(trouble(w, said.2, &k).map(|t| beside(t, clear))).child(beside(said_so_far(w, said.2, &k), clear).grow(1.0).shrink().min_h(0.0)))
            .child(half("voice-act", dock, true).child(beside(controls(w, &k), dock.2.safe[1])));
    }
    let (x, shape) = shape.fold.map_or((0.0, shape), |fold| narrow::half(shape, fold));
    let clear = shape.safe[1];
    let below_clock = if form::foot_width().is_some() { 0.0 } else { clear };
    let page = half("voice-page", (x, 0.0, shape), true)
        .child(beside(header(w, shape, &k), clear))
        .children(trouble(w, shape, &k).map(|t| beside(t, clear)))
        .child(beside(said_so_far(w, shape, &k), clear).grow(1.0).shrink().min_h(0.0))
        .child(beside(controls(w, &k), below_clock));
    root.child(page)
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

fn beside(inside: El, clear: f32) -> El {
    col().w_full().pr(clear).child(inside)
}

fn header(w: &Win, shape: Shape, k: &Kit) -> El {
    let top = form::shape().safe[0];
    let clear = form::beside_holes(top, top + TARGET).1;
    let line = |words: String| text(words).font(k.text(META)).color(theme::ink2()).truncate();
    let titles = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .child(text(w.call.title()).key("voice-status").font(k.text(BODY_STRONG)).color(theme::ink()).truncate())
        .child(match view::reason(w).filter(|_| cramped(shape)) {
            Some(reason) => line(reason).key("voice-reason").color(theme::fail()),
            None => line(view::goes_to(w)),
        })
        .children(w.at.as_ref().map(|at| line(format!("On {}", at.computer)).key("voice-computer")));
    let new = bar_button("voice-new", &icons::PENCIL, "New conversation", k);
    let new = if w.call.can_start_new() { new.on_press(|w: &mut Win| w.ask = Some(Ask::NewConversation)) } else { new.disabled(true).opacity(0.4) };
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
        .child(new);
    col().key("voice-header").w_full().shrink_by(0.0).border_sides([0.0, 0.0, 1.0, 0.0], theme::line()).child(bar)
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

fn said_so_far(w: &Win, shape: Shape, k: &Kit) -> El {
    let picking = w.picking.is_some();
    let above = if picking { col() } else { view::body(w, reroute(w, k), k) };
    let routing = routing(w, k).map(|r| r.px(space::S16).pt(if picking { space::S12 } else { 0.0 }).pb(space::S16));
    let trouble = Some(view::trouble(w, k)).filter(|said| cramped(shape) && !said.is_empty());
    let trouble = trouble.map(|said| col().w_full().gap(space::S12).px(space::S16).py(space::S12).children(said));
    let body = col().w_full().child(above).children(routing).children(trouble);
    col().key("voice-body").w_full().grow(1.0).shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: !picking }).scroll_edge_fade(24.0).child(middle(body))
}

fn routing(w: &Win, k: &Kit) -> Option<El> {
    if w.away() || w.ask == Some(Ask::NewConversation) || view::hanging_up(w, k).is_some() {
        return None;
    }
    let part = col().key("voice-routing").w_full().gap(space::S12);
    if settled(w) {
        let stop = view::stop_selected(w, k)?;
        return Some(part.child(row().w_full().child(stop)).children(view::stop_confirm(w, k)));
    }
    Some(
        part.child(view::route_field(w, k))
            .child(row().w_full().gap(space::S8).flex_wrap().children(view::transfer(w, k)).children(view::stop_selected(w, k)))
            .children(view::stop_confirm(w, k)),
    )
}

fn settled(w: &Win) -> bool {
    w.call.has_local_call() && !w.routing && w.offer.is_none()
}

fn reroute(w: &Win, k: &Kit) -> Option<El> {
    let shown = settled(w) && !w.away() && view::hanging_up(w, k).is_none();
    shown.then(|| small("Talk to another chat").on_press(|w: &mut Win| w.routing = true).build(k).key("voice-reroute"))
}

fn small(label: &str) -> Button {
    Button::new(label).variant(ButtonVariant::GhostMuted).control_size(ControlSize::Small)
}

fn controls(w: &Win, k: &Kit) -> El {
    let dock = col().w_full().gap(space::S12).px(space::S16).py(space::S12);
    let dock = if let Some(asked) = view::new_confirm(w, k) {
        dock.child(asked)
    } else if let Some(ending) = view::hanging_up(w, k) {
        dock.children(ending)
    } else if !w.call.has_local_call() {
        dock.child(view::call_button(w, k)).children(view::cannot_call(w, k)).children(w.picking.is_none().then(|| view::unroute(w, k)).flatten())
    } else {
        let side = |button: El| el().w(1.0).grow(1.0).child(button.w_full());
        dock.children(w.call.connected_call().then(|| typing(w, k)))
            .child(row().w_full().gap(space::S12).child(side(view::mute(w, k))).child(side(view::hang_up(w, k))))
            .children((form::shape().keyboard == 0.0).then(|| view::hang_up_note(k).wrap().w_full()))
    };
    let away = w.at.as_ref().filter(|at| at.away && form::shape().keyboard == 0.0).map(|at| {
        let words = format!("This call is on {}. Hang up to call from {}.", at.computer, crate::pairing::here());
        view::note(words, theme::ink2(), k).key("voice-away")
    });
    col().key("voice-controls").w_full().shrink_by(0.0).border_sides([1.0, 0.0, 0.0, 0.0], theme::line()).child(middle(match away {
        Some(away) => col().child(row().w_full().px(space::S16).pt(space::S12).child(away)).child(dock),
        None => dock,
    }))
}

fn typing(w: &Win, k: &Kit) -> El {
    let ready = !w.typed.text.trim().is_empty();
    let send = bar_button("voice-send", &icons::ARROW_UP, "Send", k);
    let send = if ready { send.on_press(|w: &mut Win| view::send_typed(w)) } else { send.disabled(true).opacity(0.4) };
    row().w_full().gap(space::S4).items_center().child(view::type_row(w, k).w(1.0).grow(1.0)).child(send)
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
