use std::cell::RefCell;
use std::collections::HashMap;

use agenthail_ui::form;
use agenthail_ui::nav::{ProjectView, Route};
use rune::{Drag, El, Phase, ScrollPos, Tx, el};

use crate::App;

const FLUNG: f32 = 50.0;

thread_local! {
    static AT: RefCell<HashMap<String, f32>> = RefCell::default();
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

pub fn scrolls_rows(list: &str, rows: Option<super::keep::Rows>, scroller: El, inset: f32) -> El {
    scrolls_in::<App>(list, rows, scroller, inset)
}

pub fn scrolls_in<S: super::keep::Screen + 'static>(list: &str, rows: Option<super::keep::Rows>, scroller: El, inset: f32) -> El {
    if !form::touch() {
        return scroller.key(list.to_string());
    }
    let scroller = super::keep::kept::<S>(list, rows, scroller.key(list.to_string()).chain_scroll_offset(remember(list)));
    match form::beside_clock() {
        0.0 => scroller,
        clock => scroller.w(form::column() - inset + clock).shrink_by(0.0).pr(inset + clock),
    }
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
const ROOM_LEAST: f32 = 200.0;

pub fn clock_cover(s: &App, k: &rune_kit::Kit) -> Option<El> {
    let clock = form::beside_clock();
    let chat = matches!(page(s), Some(Under::List(list)) if list.starts_with("transcript-"));
    if clock <= 0.0 || !chat {
        return None;
    }
    let ground = agenthail_ui::theme::ground();
    let solid = el().key("clock-band").w(clock).h(form::clock_bottom()).fill(ground);
    let fade = el().key("clock-band-fade").w(clock).h(k.text(agenthail_ui::theme::BODY).line_px()).linear_gradient(std::f32::consts::PI, vec![(0.0, ground), (1.0, rune::Color { a: 0.0, ..ground })]);
    Some(rune::col().pin(None, Some(0.0), Some(0.0), None).a11y_hidden().child(solid).child(fade))
}

pub struct Band {
    pub clear: f32,
    pub fade: Option<El>,
}

pub fn band(cover: &feed::composer::Cover) -> Option<Band> {
    if form::beside_clock() <= 0.0 {
        return None;
    }
    let bottom = form::clock_bottom();
    if cover.box_top.is_some_and(|top| top - bottom < ROOM_LEAST) {
        return None;
    }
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
                Some(_) => Under::list(format!("transcript-{id}")),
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
