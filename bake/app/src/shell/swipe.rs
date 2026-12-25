use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use agenthail_ui::form::{self, Fold, Form};
use agenthail_ui::nav::{Event, Nav, step};
use agenthail_ui::wake;
use rune::{Anim, Drag, El, Live, Phase, Spring, TextEdit, Transition, Tx};

use super::narrow;
use crate::App;

const FAR: f32 = 80.0;
const FAST: f32 = 500.0;
const TURNED_BACK: f32 = -100.0;
const WRONG_WAY: f32 = -8.0;
pub const CARRYING: f32 = 1.0;
const REFUSED: f32 = 2.0;
pub const UNDER_LAG: f32 = 0.3;
const UNDER_SHADE: f32 = 0.2;
pub const LANDS_IN: Duration = Duration::from_millis(320);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    Page,
    Sidebar,
    SidebarAway,
    Panel,
    Sheet,
}

struct Before {
    nav: Nav,
    draft: TextEdit,
    drawn: RefCell<Option<El>>,
}

pub type Screen = (Form, (f32, f32), Option<Fold>);

pub fn screen() -> Screen {
    let shape = form::shape();
    (shape.form, shape.size, shape.fold)
}

pub struct Slide {
    pub what: What,
    screen: Screen,
    from: usize,
    far: f32,
    moving: Live<[f32; 2]>,
    under: Live<[f32; 2]>,
    shade: Live<f32>,
    before: Option<Before>,
    lands: Option<(Instant, bool)>,
}

#[derive(Default)]
pub struct State {
    slide: Option<Slide>,
    peeking: Cell<bool>,
}

pub fn spring() -> Anim {
    Spring::new(0.3, 0.0).into()
}

impl Slide {
    fn track(&self, by: f32) {
        let by = by.clamp(0.0, self.far);
        let done = by / self.far;
        match self.what {
            What::Sheet => self.moving.snap([0.0, by]),
            What::Sidebar => self.moving.snap([by - self.far, 0.0]),
            What::SidebarAway => self.moving.snap([-by, 0.0]),
            What::Page | What::Panel => self.moving.snap([by, 0.0]),
        };
        self.under.snap([(done - 1.0) * UNDER_LAG * self.far, 0.0]);
        self.shade.snap(if self.what == What::Sidebar { done } else { 1.0 - done });
    }

    fn release(&self, commit: bool, velocity: f32) {
        let done = if commit { 1.0 } else { 0.0 };
        let (to, velocity) = match self.what {
            What::Sheet => ([0.0, done * self.far], [0.0, velocity]),
            What::Sidebar => ([(done - 1.0) * self.far, 0.0], [velocity, 0.0]),
            What::SidebarAway => ([-done * self.far, 0.0], [-velocity, 0.0]),
            What::Page | What::Panel => ([done * self.far, 0.0], [velocity, 0.0]),
        };
        self.moving.set_with_velocity(to, velocity);
        self.under.set([(done - 1.0) * UNDER_LAG * self.far, 0.0]);
        self.shade.set(if self.what == What::Sidebar { done } else { 1.0 - done });
    }

    pub fn moves(&self, e: El) -> El {
        e.transition(Transition::none()).live_offset(self.moving.smooth_with(spring()))
    }

    pub fn shades(&self, e: El) -> El {
        e.transition(Transition::none()).live_opacity(self.shade.smooth_with(spring()))
    }
}

pub fn slide(s: &App, what: What) -> Option<&Slide> {
    s.ov.swipe.slide.as_ref().filter(|sl| sl.what == what && !peeking(s))
}

pub fn sliding(s: &App) -> bool {
    s.ov.swipe.slide.is_some()
}

pub fn covers_pages(s: &App) -> bool {
    s.ov.swipe.slide.as_ref().is_some_and(|sl| sl.what != What::Page || peeking(s))
}

pub fn peeking(s: &App) -> bool {
    s.ov.swipe.peeking.get()
}

fn before(s: &App) -> Option<&Before> {
    s.ov.swipe.slide.as_ref()?.before.as_ref()
}

pub fn nav(s: &App) -> &Nav {
    match before(s).filter(|_| peeking(s)) {
        Some(b) => &b.nav,
        None => &s.chat().nav,
    }
}

pub fn draft(s: &App) -> &TextEdit {
    match before(s).filter(|_| peeking(s)) {
        Some(b) => &b.draft,
        None => &s.chat().composer,
    }
}

pub fn measured(s: &App, e: El, f: impl Fn(&mut App, [f32; 4]) + 'static) -> El {
    if peeking(s) {
        return e;
    }
    let pane = s.chat().id;
    e.chain_on_layout_tx(move |s: &mut App, r, _| {
        crate::ui::chat_pane::within(s, pane, |s| f(s, r));
    })
}

fn peek<T>(s: &App, f: impl FnOnce() -> T) -> T {
    s.ov.swipe.peeking.set(true);
    let out = super::keep::under(f);
    s.ov.swipe.peeking.set(false);
    out
}

pub fn draw_before(s: &App, draw: impl FnOnce() -> El) {
    if let Some(b) = before(s) {
        let page = peek(s, draw);
        *b.drawn.borrow_mut() = Some(page);
    }
}

pub fn under(s: &App) -> Vec<El> {
    let Some(sl) = slide(s, What::Page) else { return Vec::new() };
    let Some(page) = sl.before.as_ref().and_then(|b| b.drawn.borrow_mut().take()) else { return Vec::new() };
    let shade = rune::el().key("page-shade").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(rune::Color::BLACK.alpha(UNDER_SHADE)).inert().a11y_hidden();
    vec![page.inert().a11y_hidden().live_offset(sl.under.smooth_with(spring())), sl.shades(shade)]
}

fn page_before(s: &mut App) -> Option<Before> {
    let mut nav = s.chat().nav.clone();
    step(&mut nav, &crate::over::nav::facts(s), Event::Back);
    let route = nav.route()?.clone();
    let target = crate::over::nav::facts(s).composer(&route).map(|id| feed::composer::current(&s.rekeyed, &id).to_string());
    let text = target.map(|id| crate::unsent_text(s, &id)).unwrap_or_default();
    let mut draft = crate::ui::paste::edit(&text);
    draft.focused = false;
    Some(Before { nav, draft, drawn: RefCell::new(None) })
}

fn begin(s: &mut App, what: What, far: f32) -> bool {
    let before = if what == What::Page { page_before(s) } else { None };
    if what == What::Page && before.is_none() {
        return false;
    }
    s.ov.swipe.slide = Some(Slide { what, screen: screen(), from: narrow::depth(s), far: far.max(1.0), moving: Live::new([0.0, 0.0]), under: Live::new([0.0, 0.0]), shade: Live::new(0.0), before, lands: None });
    true
}

fn finish(s: &mut App, commit: bool) {
    let Some(sl) = s.ov.swipe.slide.take().filter(|_| commit) else { return };
    match sl.what {
        What::Page if sl.from == narrow::depth(s) => {
            crate::over::nav::back(s);
        }
        What::Page => {}
        What::Sidebar => s.ov.drawer.open = true,
        What::SidebarAway => s.ov.drawer.open = false,
        What::Panel | What::Sheet => s.ov.inspector.set_open(false),
    }
}

fn target(s: &App, form: Form) -> Option<What> {
    if s.ov.drawer.open {
        None
    } else if s.ov.inspector.is_open() && s.selected().is_some() {
        (form == Form::Medium).then_some(What::Panel)
    } else if narrow::above_sidebar(s) {
        Some(What::Page)
    } else {
        Some(What::Sidebar)
    }
}

pub fn commits(d: &Drag, by: f32, speed: f32) -> bool {
    !d.cancelled() && (speed > FAST || by > FAR && speed > TURNED_BACK)
}

pub fn follows(d: &mut Drag, by: f32, sliding: bool, begin: impl FnOnce() -> bool) -> bool {
    if d.data == 0.0 && by > 0.0 {
        d.data = if sliding || begin() { CARRYING } else { REFUSED };
    } else if d.data == 0.0 && by < WRONG_WAY || d.data == CARRYING && !sliding {
        d.data = REFUSED;
    }
    d.data == CARRYING
}

fn dragged(s: &mut App, d: &mut Drag, by: f32, speed: f32, still: bool, tx: &mut Tx, start: impl FnOnce(&App) -> Option<(What, f32)>) {
    match d.phase {
        Phase::Down => match s.ov.swipe.slide.as_ref().map(|sl| sl.lands) {
            Some(lands) => finish(s, lands.is_some_and(|(_, commit)| commit)),
            None => tx.live_only(),
        },
        Phase::Move => {
            let was = sliding(s);
            let follows = follows(d, by, was, || start(s).is_some_and(|(what, far)| begin(s, what, far)));
            if was || !follows {
                tx.live_only();
            }
            if !follows {
                return;
            }
            if let Some(sl) = s.ov.swipe.slide.as_ref().filter(|sl| sl.lands.is_none()) {
                sl.track(by);
            }
        }
        Phase::Up => {
            let Some(sl) = s.ov.swipe.slide.as_mut().filter(|sl| d.data == CARRYING && sl.lands.is_none()) else { return tx.live_only() };
            let commit = commits(d, by, speed);
            if still {
                return finish(s, commit);
            }
            let at = Instant::now() + LANDS_IN;
            sl.lands = Some((at, commit));
            sl.release(commit, speed);
            // Asked for here, as `live_only` keeps the app from being polled, and the page may have no way left to move.
            s.wake.until(tx, at);
            tx.live_only();
        }
    }
}

pub fn edge(s: &mut App, d: &mut Drag, form: Form, far: impl Fn(What) -> f32, still: bool, tx: &mut Tx) {
    dragged(s, d, d.dx, d.velocity()[0], still, tx, |s| target(s, form).map(|what| (what, far(what))));
}

pub fn sideways<S: 'static>(page: El, f: impl Fn(&mut S, &mut Drag, &mut Tx) + 'static) -> El {
    page.touch_drag_axis(true).claims_drag_axis(true).drag_threshold(f32::INFINITY).on_drag(move |s: &mut S, d: &mut Drag, tx: &mut Tx| if d.touch() { f(s, d, tx) } else { tx.live_only() })
}

pub fn page(s: &mut App, d: &mut Drag, form: Form, far: impl Fn(What) -> f32, still: bool, tx: &mut Tx) {
    let from_here = |what: &What| form == Form::Compact || *what != What::Sidebar;
    dragged(s, d, d.dx, d.velocity()[0], still, tx, |s| target(s, form).filter(from_here).map(|what| (what, far(what))));
}

pub fn pane(s: &mut App, d: &mut Drag, still: bool, tx: &mut Tx) {
    let far = d.w;
    dragged(s, d, d.dx, d.velocity()[0], still, tx, |s| (!s.ov.drawer.open && crate::over::nav::can_back(s)).then_some((What::Page, far)));
}

pub fn grip(s: &mut App, d: &mut Drag, far: f32, still: bool, tx: &mut Tx) {
    dragged(s, d, d.dy, d.velocity()[1], still, tx, |_| Some((What::Sheet, far)));
}

pub fn sidebar_away(s: &mut App, d: &mut Drag, far: f32, still: bool, tx: &mut Tx) {
    dragged(s, d, -d.dx, -d.velocity()[0], still, tx, |s| s.ov.drawer.open.then_some((What::SidebarAway, far)));
}

pub fn panel_away(s: &mut App, d: &mut Drag, far: f32, still: bool, tx: &mut Tx) {
    dragged(s, d, d.dx, d.velocity()[0], still, tx, |_| Some((What::Panel, far)));
}

pub fn settle(s: &mut App) -> bool {
    let Some(sl) = &s.ov.swipe.slide else { return false };
    if sl.from != narrow::depth(s) || sl.screen != screen() || !matches!(sl.what, What::SidebarAway | What::Page) && !form::one_page() {
        s.ov.swipe.slide = None;
        return true;
    }
    match sl.lands {
        Some((at, commit)) if wake::due(at) => {
            crate::ui::window::asked(s, |s| finish(s, commit));
            true
        }
        _ => false,
    }
}
