use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use agenthail_ui::form;
use agenthail_ui::nav::{ProjectView, Route};
use agenthail_ui::wake::{self, Window};
use rune::{Drag, El, Phase, ScrollPos, Tx, col, el, row};

use crate::App;

const FLUNG: f32 = 50.0;

thread_local! {
    static AT: RefCell<HashMap<String, f32>> = RefCell::default();
    static CARET: Cell<[(Option<[f32; 4]>, f32); 2]> = const { Cell::new([(None, 0.0); 2]) };
    static OVER: RefCell<Option<(String, f32)>> = const { RefCell::new(None) };
    static LANDING: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
    static SHOWN: RefCell<[Option<Typing>; 2]> = const { RefCell::new([None, None]) };
}

pub fn remember(list: &str) -> impl Fn(ScrollPos) + 'static {
    let list = list.to_string();
    move |at| {
        AT.with_borrow_mut(|lists| match lists.get_mut(&list) {
            Some(y) => *y = at.offset[1],
            None => drop(lists.insert(list.clone(), at.offset[1])),
        });
    }
}

pub fn scrolls(list: &str, scroller: El, inset: f32) -> El {
    scrolls_in::<App>(list, None, scroller, inset)
}

pub fn scrolls_headed(list: &str, scroller: El, inset: f32) -> El {
    scrolls_headed_in::<App>(list, scroller, inset)
}

pub fn scrolls_headed_in<S: super::keep::Screen + 'static>(list: &str, scroller: El, inset: f32) -> El {
    wide::<S>(list, None, scroller, inset, Starts::Beside)
}

pub fn scrolls_rows(list: &str, rows: Option<super::keep::Rows>, scroller: El, inset: f32) -> El {
    wide::<App>(list, rows, scroller, inset, Starts::Beside)
}

pub fn scrolls_in<S: super::keep::Screen + 'static>(list: &str, rows: Option<super::keep::Rows>, scroller: El, inset: f32) -> El {
    wide::<S>(list, rows, scroller, inset, Starts::Below)
}

#[derive(Clone, Copy, PartialEq)]
enum Starts {
    Below,
    Beside,
}

fn wide<S: super::keep::Screen + 'static>(list: &str, rows: Option<super::keep::Rows>, scroller: El, inset: f32, starts: Starts) -> El {
    if !form::touch() {
        return scroller.key(list.to_string());
    }
    super::keep::kept::<S>(list, rows, laid(list, scroller, inset, starts))
}

pub fn scrolls_unkept(list: &str, scroller: El, headed: bool) -> El {
    laid(list, scroller, 0.0, if headed { Starts::Beside } else { Starts::Below })
}

fn laid(list: &str, scroller: El, inset: f32, starts: Starts) -> El {
    AT.with_borrow_mut(|lists| *lists.entry(list.to_string()).or_insert(0.0));
    let scroller = scroller.key(list.to_string()).chain_scroll_offset(remember(list));
    let scroller = match form::beside_clock() {
        0.0 => scroller,
        clock => scroller.w(form::column() - inset + clock).shrink_by(0.0).pr(inset),
    };
    let room = room(list);
    let spacer = el().key("line-room").w_full().h(if starts == Starts::Beside { room } else { 0.0 }).shrink_by(0.0).no_scroll_anchor().a11y_hidden();
    scroller.child(stop(under_clock(list).max(room), starts)).child(spacer)
}

/// The page's first block, laid out beside the clock on the folded cover and at least as tall as what is left of it, so
/// the next block starts below the clock at full width. `above` is the page's own padding over the block. Use it for a
/// block that fills most of that height, about 130 points: a shorter one leaves a hole under it, and a page that has
/// nothing taller should start below the clock with [`scrolls`].
pub fn head(list: &str, above: f32, block: El) -> El {
    if !form::touch() {
        return block;
    }
    let left = if form::beside_clock() > 0.0 { (under_clock(list) - above - room(list)).max(0.0) } else { 0.0 };
    col().key("beside-clock").w_full().shrink_by(0.0).min_h(left).pr(form::beside_clock()).child(block)
}

pub fn starts_below(key: &str, block: El) -> El {
    let block = block.key(key.to_string());
    match form::beside_clock() {
        0.0 => block,
        clock => block.w(form::column() + clock).shrink_by(0.0).pt(under_clock(key)),
    }
}

fn under_clock(list: &str) -> f32 {
    let bottom = form::clock_bottom();
    if bottom <= 0.0 {
        return 0.0;
    }
    let top = rune::memo::window_layout_with(list, |r| r[1]).unwrap_or(form::shape().safe[0] + form::TARGET);
    (bottom - top).max(0.0)
}

const STUCK: f32 = 1.0;

// Rune stops a revealed row clear of whatever is stuck at the top of its list, and an element counts as stuck only once
// it has moved, so this one sits a point lower than its own place.
fn stop(clock: f32, starts: Starts) -> El {
    let h = (clock - STUCK).max(0.0);
    let e = el().key("clock-stop").w_full().h(h).shrink_by(0.0).sticky_top(STUCK).no_scroll_anchor().a11y_hidden();
    match starts {
        Starts::Below => e.mb(clock - h),
        Starts::Beside => e.mb(-h),
    }
}

pub fn land<S: 'static>(list: &str, key: &str, tx: &mut Tx) {
    tx.scroll_key_to(key.to_string(), room(list));
    if form::beside_clock() > 0.0 {
        LANDING.replace(Some((list.to_string(), key.to_string())));
        wake::poke();
    }
}

fn landed<S: 'static>(tx: &mut Tx) {
    let Some((list, key)) = LANDING.take() else { return };
    tx.read_layout(list, move |_: &mut S, rect, tx| {
        if let Some(rect) = rect {
            tx.scroll_key_to(key, (form::clock_bottom() - rect[1]).max(0.0));
        }
    });
}

pub fn lies_over(s: &App, room: f32) {
    let list = match page(s) {
        Some(Under::List(list)) if room > 0.0 => Some((list, room)),
        _ => None,
    };
    OVER.replace(list);
}

pub fn room(list: &str) -> f32 {
    OVER.with_borrow(|over| over.as_ref().filter(|(l, _)| l == list).map_or(0.0, |(_, room)| *room))
}

pub fn settle<S: 'static>(window: Window, tx: &mut Tx) {
    if window == Window::Main {
        landed::<S>(tx);
    }
    typing::<S>(window, tx);
}

#[derive(Clone, Debug, PartialEq)]
pub enum Web {
    Page,
    Panel,
    View(crate::views::Key),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Under {
    List(String),
    Web(Web),
}

impl Under {
    pub fn list(key: impl Into<String>) -> Option<Under> {
        Some(Under::List(key.into()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Slide {
    Down(f32),
    Move(f32),
    Up(f32),
}

impl Slide {
    pub fn script(self) -> String {
        let (step, by) = match self {
            Slide::Down(at) => ("down", at),
            Slide::Move(by) => ("move", by),
            Slide::Up(speed) => ("up", speed),
        };
        format!("{}({step:?}, {by});", include_str!("slide.js"))
    }
}

pub trait Slides {
    fn slide(&self, _: &Web, _: Slide) {}
}

impl Slides for crate::settings::Prefs {}

impl Slides for App {
    fn slide(&self, web: &Web, by: Slide) {
        match web {
            Web::Page => self.ov.ext.web.slide(by),
            Web::Panel => self.panel_web.slide(by),
            Web::View(key) => self.views.slide(key, by),
        }
    }
}

pub fn strip<S: Slides + 'static>(key: &str, wide: f32, under: impl Fn(&S) -> Option<Under> + 'static) -> El {
    el().key(key.to_string()).w(wide).a11y_hidden().claims_drag_axis(false).on_drag(move |s: &mut S, d: &mut Drag, tx: &mut Tx| {
        let flung = d.velocity()[1].abs() > FLUNG && !d.cancelled();
        match under(s) {
            None => {}
            Some(Under::List(list)) => match d.phase {
                Phase::Down => {
                    d.data = AT.with_borrow(|lists| lists.get(&list).copied().unwrap_or_default());
                    tx.stop_scroll(list);
                }
                Phase::Move => tx.scroll_to_y(list, d.data - d.dy),
                Phase::Up if flung => tx.fling(list, [0.0, d.velocity()[1]]),
                Phase::Up => {}
            },
            Some(Under::Web(web)) => match d.phase {
                Phase::Down => s.slide(&web, Slide::Down((d.y / d.h.max(1.0)).clamp(0.0, 1.0))),
                Phase::Move => s.slide(&web, Slide::Move(d.dy)),
                Phase::Up if flung => s.slide(&web, Slide::Up(d.velocity()[1])),
                Phase::Up => {}
            },
        }
        tx.live_only();
    })
}

const BAND_FADE: f32 = 24.0;
const AROUND: f32 = agenthail_ui::theme::space::S16;
const SIDE_FADE: f32 = agenthail_ui::theme::space::S16;
const ROOM_LEAST: f32 = 200.0;

pub fn clock_cover<S: Slides + 'static>(list: Option<Under>, top: f32, ground: rune::Color, k: &rune_kit::Kit) -> Option<El> {
    let clock = form::beside_clock();
    let tall = form::clock_bottom() - top;
    let Some(under @ Under::List(_)) = list.filter(|under| *under != Under::List(crate::ui::session::DIFF_SCROLL.into())) else { return None };
    let chat = matches!(&under, Under::List(list) if list.starts_with("transcript-"));
    let soft = if chat { k.text(agenthail_ui::theme::BODY).line_px() } else { agenthail_ui::theme::space::S8 };
    if clock <= 0.0 || tall <= 0.0 {
        return None;
    }
    let solid = strip("clock-band", clock, move |_: &S| Some(under.clone())).h(tall).fill(ground);
    let fade = el().key("clock-band-fade").w(clock).h(soft).linear_gradient(std::f32::consts::PI, vec![(0.0, ground), (1.0, rune::Color { a: 0.0, ..ground })]);
    let cover = col().child(solid).child(fade);
    let side = (!chat).then(|| el().key("clock-band-side").w(SIDE_FADE).h(tall).linear_gradient(std::f32::consts::FRAC_PI_2, vec![(0.0, rune::Color { a: 0.0, ..ground }), (1.0, ground)]));
    Some(row().pin(None, Some(0.0), Some(0.0), None).a11y_hidden().children(side).child(cover))
}

#[derive(Clone, Debug, PartialEq)]
struct Typing {
    field: String,
    caret: Option<[u32; 2]>,
    keyboard: u32,
}

pub fn caret(window: Window, at: Option<[f32; 4]>) {
    let mut all = CARET.get();
    let now = (at, form::shape().keyboard);
    if std::mem::replace(&mut all[window as usize], now) != now {
        CARET.set(all);
        match window {
            Window::Main => wake::MAIN.ring(),
            Window::Settings => wake::SETTINGS.ring(),
        }
    }
}

#[cfg(test)]
pub fn caret_now() -> Option<[f32; 4]> {
    CARET.get()[Window::Main as usize].0
}

fn inside(path: &str, list: &str, key: &str) -> String {
    let mut steps: Vec<_> = path.split('/').skip_while(|part| *part != list).filter(|part| !part.starts_with('#')).collect();
    steps.pop();
    steps.push(key);
    steps.join("/")
}

fn typing<S: 'static>(window: Window, tx: &mut Tx) {
    let shape = form::shape();
    let field = (form::touch() && shape.keyboard > 0.0 && tx.text_focused()).then(|| tx.focused_path().map(str::to_string)).flatten();
    let list = field.as_ref().and_then(|path| AT.with_borrow(|lists| path.split('/').rev().find(|part| lists.contains_key(*part)).map(str::to_string)));
    let field = field.zip(list.as_ref()).zip(tx.focused()).map(|((path, list), key)| inside(&path, list, key));
    let (Some(field), Some(list)) = (field, list) else {
        SHOWN.with_borrow_mut(|shown| shown[window as usize] = None);
        return;
    };
    let caret = CARET.get()[window as usize].0;
    let now = Typing { field: field.clone(), caret: caret.map(|c| [c[0].to_bits(), (c[1] + AT.with_borrow(|lists| lists.get(&list).copied().unwrap_or_default())).round().to_bits()]), keyboard: shape.keyboard.to_bits() };
    if SHOWN.with_borrow(|shown| shown[window as usize].as_ref() == Some(&now)) {
        return;
    }
    SHOWN.with_borrow_mut(|shown| shown[window as usize] = Some(now));
    let view = Rc::new(Cell::new(None));
    let seen = view.clone();
    tx.read_layout(list.clone(), move |_: &mut S, rect, _| seen.set(rect));
    tx.read_layout(field, move |_: &mut S, rect, tx| {
        let (Some(rect), Some(view)) = (rect, view.get()) else { return };
        let by_clock = rect[0] + rect[2] > shape.size.0 - form::beside_clock();
        let top = view[1] + room(&list);
        let from = if by_clock { form::clock_bottom().max(top) } else { top };
        let to = (view[1] + view[3]).min(shape.size.1 - shape.keyboard);
        let [_, y, _, h] = if rect[3] <= to - from { rect } else { caret.unwrap_or(rect) };
        let clear = ((to - from - h) / 2.0).clamp(0.0, AROUND);
        let (from, to) = (from + clear, to - clear);
        let by = if y < from { y - from } else { (y + h - to).max(0.0).min(y - from) };
        if by.abs() > 0.5 {
            let at = AT.with_borrow(|lists| lists.get(&list).copied().unwrap_or_default());
            tx.scroll_to_y(list, at + by);
        }
    });
}

pub struct Band {
    pub clear: f32,
    pub fade: Option<El>,
}

pub fn full_width(above: Option<f32>) -> bool {
    form::beside_clock() > 0.0 && above.is_none_or(|top| top - form::clock_bottom() >= ROOM_LEAST)
}

pub fn band(cover: &feed::composer::Cover) -> Option<Band> {
    if !full_width(cover.box_top) {
        return None;
    }
    let bottom = form::clock_bottom();
    let clear = (bottom - cover.view.map_or(0.0, |v| v[1])).max(0.0);
    let ground = agenthail_ui::theme::ground();
    let fade = (clear > 0.0).then(|| {
        el().key("clock-fade").pin(None, Some(0.0), Some(0.0), None).w(BAND_FADE).h(clear).a11y_hidden().linear_gradient(std::f32::consts::FRAC_PI_2, vec![(0.0, rune::Color { a: 0.0, ..ground }), (1.0, ground)])
    });
    Some(Band { clear, fade })
}

pub fn edge<S: Slides + 'static>(key: &str, wide: f32, under: impl Fn(&S) -> Option<Under> + 'static) -> Option<El> {
    (wide > 0.0).then(|| strip(key, wide, under).pin(None, Some(0.0), Some(0.0), Some(0.0)))
}

pub fn page(s: &App) -> Option<Under> {
    if let Some(whole) = crate::ui::connect::whole_shown(s) {
        return Under::list(whole);
    }
    match s.route() {
        None | Some(Route::Home) => Under::list("home-page"),
        Some(Route::Project { view: ProjectView::Overview, .. }) => Under::list("board"),
        Some(Route::Project { view: ProjectView::Decisions, .. }) => Under::list("decisions-page"),
        Some(Route::Project { view: ProjectView::Work, .. }) => Under::list("lanes"),
        Some(Route::Project { view: ProjectView::Page(_), .. } | Route::Page { .. }) => Some(Under::Web(Web::Page)),
        Some(Route::Work { key }) => Under::list(format!("work-{}-{}", key.ledger, key.id)),
        Some(Route::Sessions { .. }) => Under::list("sessions"),
        Some(Route::Apps) => Under::list("extensions"),
        Some(Route::NewSession { .. }) => Under::list("new-session"),
        Some(Route::Session { .. }) => {
            let id = s.selected()?;
            match crate::session(s, id).filter(|x| !x.archived) {
                Some(_) => Under::list(crate::transcript::list(s, id)),
                None => crate::ui::gone::list(s, id).and_then(Under::list),
            }
        }
    }
}

pub fn panel(s: &App) -> Option<Under> {
    use crate::ui::{panel, panel_decisions, panel_views};
    let x = crate::session(s, s.selected()?)?;
    let tab = panel::selected(s, x);
    match tab.as_str() {
        panel::OVERVIEW => Under::list("rail"),
        panel::CHANGES => Under::list(crate::ui::session::DIFF_SCROLL),
        panel_decisions::DECISIONS => Under::list("panel-decisions"),
        id if id.starts_with(panel::EXTENSION) => Some(Under::Web(Web::Panel)),
        id => {
            let name = id.strip_prefix(panel_views::VIEW)?;
            Some(Under::Web(Web::View(crate::views::Key::new(&x.id, name, crate::views::Place::Tab))))
        }
    }
}

pub fn sidebar(_: &App) -> Option<Under> {
    Under::list("sidebar-scroll")
}
