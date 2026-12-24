use rune::{Anim, Cx, Drag, El, Spring, SwipeEdge, Transition, Tx, col, el, icon, row, text};
use rune::{DisplayFeatureOrientation, Icon};
use rune_kit::{Kit, KitCx};

use agenthail_ui::form::{self, Fold, Form, Holes, Shape, TARGET};
use agenthail_ui::page::{Detail, Page};
use agenthail_ui::theme::{self, META, space};
use agenthail_ui::wake::Window;

use super::beside;
use super::swipe::{self, What};
use crate::App;

const PANEL_MOST: f32 = 360.0;
const DRAWER_MOST: f32 = 340.0;
const SIDEBAR_LEAST: f32 = 240.0;
const SHEET_TOP: f32 = 24.0;
const SHEET_RADIUS: f32 = 16.0;
pub const EDGE_SWIPE: f32 = 24.0;
const SHADE: f32 = 0.45;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Drawer {
    pub open: bool,
    floor: usize,
}

pub fn measure<S>(cx: &Cx<S>, window: Window) {
    if !form::follows_width() {
        return;
    }
    sized(cx);
    let typing = form::shape().keyboard > 0.0;
    let roots: &[&str] = if window == Window::Main { &["one-page", "wide-page", "half-open"] } else { &["settings-narrow"] };
    beside::caret(window, typing.then(|| roots.iter().find_map(|root| cx.caret(root))).flatten());
}

pub fn sized<S>(cx: &Cx<S>) {
    if !form::follows_width() {
        return;
    }
    let size = cx.window_size();
    let fold = cx.display_features().iter().find(|f| f.separating).map(|f| {
        let across = f.orientation == DisplayFeatureOrientation::Horizontal;
        let (from, long) = if across { (f.bounds[1], f.bounds[3]) } else { (f.bounds[0], f.bounds[2]) };
        Fold { across, from, to: from + long }
    });
    let holes = Holes::new(cx.display_features().iter().filter(|f| f.is_occluding() && !f.separating).map(|f| f.bounds));
    form::set(Shape { form: form::for_width(size.0), size, safe: cx.safe_area(), keyboard: cx.keyboard_inset(), fold, holes });
}

pub fn depth(s: &App) -> usize {
    swipe::nav(s).state().back().len()
}

pub fn launched(s: &mut App) {
    if form::follows_width() {
        crate::over::nav::go(s, agenthail_ui::nav::Route::home());
        s.ov.drawer = Drawer { open: false, floor: depth(s) };
    }
}

pub fn resumed(s: &mut App, open: bool) {
    s.ov.drawer = Drawer { open, floor: depth(s) };
}

pub fn picked(s: &mut App) {
    if std::mem::take(&mut s.ov.drawer.open) {
        s.ov.drawer.floor = depth(s);
    }
}

pub fn above_sidebar(s: &App) -> bool {
    depth(s) > s.ov.drawer.floor && crate::over::nav::can_back(s)
}

pub fn back(s: &mut App) {
    if s.ov.inspector.is_open() && s.selected().is_some() && form::one_page() {
        s.ov.inspector.set_open(false);
    } else if !above_sidebar(s) || !crate::over::nav::back(s) {
        s.ov.drawer.open = true;
    }
}

pub fn bar_button(key: &str, glyph: &'static Icon, name: &str, k: &Kit) -> El {
    row().key(key.to_string()).h(TARGET).min_w(TARGET).shrink_by(0.0).center().radius(theme::radius::CONTROL).hover(theme::hover()).role("button").label(name.to_string()).child(icon(glyph, k.text_size(18.0)).color(theme::ink2()))
}

fn sidebar_button(k: &Kit) -> El {
    bar_button("show-sidebar", &rune_kit::shell::SIDEBAR, "Show sidebar", k).on_press(|s: &mut App| s.ov.drawer.open = true)
}

pub(crate) fn panel_button(s: &App, k: &Kit) -> El {
    let asks = s.selected().and_then(|id| crate::session(s, id)).map_or(0, |x| crate::ui::panel_decisions::count(s, x));
    let b = bar_button("show-panel", &agenthail_ui::icons::PANEL_RIGHT, if asks > 0 { "Show panel, needs you" } else { "Show panel" }, k).gap(space::S4).on_press(|s: &mut App| {
        if std::mem::take(&mut s.ov.drawer.open) {
            s.ov.inspector.set_open(true);
        } else {
            s.ov.inspector.toggle();
        }
    });
    if asks > 0 && s.ov.own() == feed::decisions::Own::Heard { b.child(text(asks.to_string()).font(k.text(META)).color(theme::you())) } else { b }
}

fn slide(e: El, dx: f32, dy: f32, still: bool) -> El {
    if still {
        return e.transition(Transition::none());
    }
    let spring: Anim = Spring::new(0.32, 0.0).into();
    e.transition(Transition::offset(dx, dy)).transition_motion(spring, spring)
}

fn shade(key: &str, still: bool, close: fn(&mut App)) -> El {
    let e = el().key(key.to_string()).pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(rune::Color::BLACK.alpha(SHADE)).label("Close").on_press(move |s: &mut App| close(s));
    if still { e.transition(Transition::none()) } else { e }
}

fn foot(s: &App, k: &Kit) -> El {
    let computers = crate::pairing::view::entry(s).map(|e| crate::pairing::view::entry_el(&e, k)).or_else(|| super::status::offline(s, k).map(|line| row().h(TARGET).px(space::S16).items_center().child(line)));
    let settings = row()
        .key("open-settings")
        .h(TARGET)
        .px(space::S16)
        .gap(space::S8)
        .shrink_by(0.0)
        .items_center()
        .radius(theme::radius::CONTROL)
        .hover(theme::hover())
        .role("button")
        .label("Settings")
        .on_press(|_: &mut App| crate::settings::open())
        .child(icon(&rune_theme_opencode::icons::SETTINGS_GEAR, k.text_size(18.0)).color(theme::ink2()))
        .child(text("Settings").font(k.text(META)).color(theme::ink2()));
    let Shape { size: (_, tall), safe: [_, _, bottom, _], .. } = form::shape();
    let camera = form::beside_holes(tall - bottom - 2.0 * TARGET, tall - bottom).0;
    row().key("sidebar-foot").w_full().pl(camera).shrink_by(0.0).items_center().justify_between().flex_wrap().children(computers.map(|c| c.shrink().min_w(0.0))).child(settings)
}

fn drawer_width(shape: Shape) -> f32 {
    if shape.form == Form::Compact { shape.size.0 } else { DRAWER_MOST.min(shape.size.0 - TARGET) + shape.safe[3] }
}

fn panel_width(shape: Shape) -> f32 {
    PANEL_MOST.min(shape.size.0 - TARGET) + shape.safe[1]
}

fn sheet_height(shape: Shape) -> f32 {
    shape.size.1 - shape.safe[0] - SHEET_TOP
}

fn drawer(s: &App, sidebar: El, shape: Shape, still: bool, k: &Kit) -> Vec<El> {
    let pulled = swipe::slide(s, What::Sidebar).or_else(|| swipe::slide(s, What::SidebarAway));
    if !s.ov.drawer.open && pulled.is_none() {
        return Vec::new();
    }
    let [top, right, bottom, left] = shape.safe;
    let whole = shape.form == Form::Compact;
    let w = drawer_width(shape);
    let end = if whole { right } else { 0.0 };
    let body = col()
        .key("sidebar-screen")
        .role("navigation")
        .w(w)
        .pin(Some(0.0), Some(0.0), None, Some(0.0))
        .fill(theme::ground())
        .pt(top + space::S8)
        .pb(bottom)
        .pl(left + space::S8)
        .pr(end + space::S8)
        .child(col().w_full().grow(1.0).min_h(0.0).child(sidebar))
        .child(if whole && form::foot_width().is_some() { foot(s, k).w(w - left - 2.0 * space::S8) } else { foot(s, k) })
        .children(whole.then(|| beside::edge("sidebar-beside-clock", clock_in(shape), beside::sidebar)).flatten())
        .children(whole.then(|| beside::clock_cover::<App>(beside::sidebar(s), 0.0, theme::ground(), k)).flatten());
    let body = if whole { body } else { body.claims_drag_axis(true).on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| swipe::sidebar_away(s, d, w, still, tx)) };
    let shade = (!whole).then(|| shade("sidebar-shade", still, |s| s.ov.drawer.open = false));
    match pulled {
        Some(p) => shade.map(|e| p.shades(e)).into_iter().chain([p.moves(body)]).collect(),
        None => shade.into_iter().chain([slide(body, -w, 0.0, still)]).collect(),
    }
}

fn sheet(s: &App, detail: Detail, shape: Shape, still: bool, k: &Kit) -> Vec<El> {
    let [top, right, bottom, left] = shape.safe;
    let close = || bar_button("close-panel", &rune_theme_opencode::icons::CLOSE, "Close panel", k).on_press(|s: &mut App| s.ov.inspector.set_open(false));
    let head = row().key("panel-head").w_full().h(TARGET + space::S8).pl(space::S8).items_center().child(row().grow(1.0).min_w(0.0).child(detail.head.w_full())).child(close());
    let pane = col().key("panel-sheet").role("region").label("Panel").fill(theme::raised()).on_hover(|_: &mut App| {});
    let body = col().w_full().grow(1.0).min_h(0.0).child(detail.body.w_full().h_full());
    let strip = beside::edge("panel-beside-clock", clock_by(shape, beside::panel(s)), beside::panel);
    let shade = shade("panel-shade", still, |s| s.ov.inspector.set_open(false));
    let (pulled, pane, (dx, dy)) = if shape.form == Form::Compact {
        let h = sheet_height(shape);
        let head = col().key("panel-grip").w_full().child(row().w_full().h(space::S12).center().child(el().size(36.0, 4.0).radius(2.0).fill(theme::line()))).child(head).on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| swipe::grip(s, d, h, still, tx));
        let pane = pane.w_full().h(h + SHEET_RADIUS).pin(Some(0.0), None, Some(0.0), Some(-SHEET_RADIUS)).radius(SHEET_RADIUS).clip_soft(0.0).pl(left).pr(right).pb(bottom.max(shape.keyboard) + SHEET_RADIUS).child(head).child(body).children(strip).children(beside::clock_cover::<App>(beside::panel(s), shape.size.1 - h + SHEET_RADIUS, theme::raised(), k).map(|c| c.pin(None, Some(SHEET_RADIUS), Some(0.0), None)));
        (swipe::slide(s, What::Sheet), pane, (0.0, h))
    } else {
        let w = panel_width(shape);
        let pane = pane.w(w).pin(None, Some(0.0), Some(0.0), Some(0.0)).pt(top).pr(right).pb(bottom.max(shape.keyboard)).child(head).child(body).children(strip).claims_drag_axis(true).on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| swipe::panel_away(s, d, w, still, tx));
        (swipe::slide(s, What::Panel), pane, (w, 0.0))
    };
    match pulled {
        Some(p) => vec![p.shades(shade), p.moves(pane)],
        None => vec![shade, slide(pane, dx, dy, still)],
    }
}

pub fn frame(cx: &mut Cx<App>, s: &App, sidebar: Option<El>, page: Page, main_kit: &Kit) -> El {
    frame_in(cx, s, sidebar, page, form::shape(), main_kit)
}

fn frame_in(cx: &mut Cx<App>, s: &App, sidebar: Option<El>, page: Page, shape: Shape, main_kit: &Kit) -> El {
    let k = cx.kit();
    let still = cx.is_reduced_motion();
    let [top, right, _, left] = shape.safe;
    let Page { title, actions, body, detail } = page;
    let mut bar = row().key("page-bar").w_full().min_h(TARGET).pl(space::S4).pr(space::S8).items_center();
    if sidebar.is_some() {
        let returns = above_sidebar(s);
        if shape.form == Form::Medium || !returns {
            bar = bar.child(sidebar_button(&k));
        }
        if returns {
            bar = bar.child(bar_button("page-back", &agenthail_ui::icons::CHEVRON_LEFT, "Back", &k).on_press(back));
        }
    }
    bar = bar.child(row().key("page-title").grow(1.0).shrink().min_w(0.0).py(space::S4).items_center().children(title)).children(actions.map(|a| a.shrink_by(0.0)));
    if detail.is_some() {
        bar = bar.child(panel_button(s, &k));
    }
    let main = col()
        .key("page")
        .w_full()
        .h_full()
        .pt(top)
        .pl(left)
        .pr(right)
        .pb(shape.keyboard)
        .child(bar)
        .child(under_line(s, body, 0.0, main_kit))
        .children(beside::edge("page-beside-clock", clock_by(shape, beside::page(s)), beside::page))
        .children(beside::clock_cover::<App>(beside::page(s), 0.0, theme::ground(), main_kit));
    let front = el().key(format!("page-{}", depth(s))).pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(theme::ground()).transition(Transition::none());
    if swipe::peeking(s) {
        return front.instant_entrances().child(main);
    }
    let covered = sidebar.is_some() && s.ov.drawer.open || detail.is_some() && s.ov.inspector.is_open();
    let main = if covered { main.inert().a11y_hidden() } else { main };
    let far = move |what| match what {
        What::Page => shape.size.0,
        What::Sidebar | What::SidebarAway => drawer_width(shape),
        What::Panel => panel_width(shape),
        What::Sheet => sheet_height(shape),
    };
    let front = match swipe::slide(s, What::Page) {
        Some(p) => p.moves(front),
        None => front,
    };
    let front = if sidebar.is_some() { swipe::sideways(front, move |s: &mut App, d, tx| swipe::page(s, d, shape.form, far, still, tx)) } else { front };
    let mut root = el().key("one-page").on_layout_tx(|_: &mut App, r, tx| page_starts(r[0], tx)).w_full().h_full().clip_soft(0.0).children(swipe::under(s)).child(front.child(main));
    if let Some(sidebar) = sidebar {
        root = root.children(drawer(s, sidebar, shape, still, &k)).on_edge_drag(SwipeEdge::Left, EDGE_SWIPE, move |s: &mut App, d: &mut Drag, tx: &mut Tx| swipe::edge(s, d, shape.form, far, still, tx));
    }
    if let Some(d) = detail.filter(|_| s.ov.inspector.is_open()) {
        root = root.children(sheet(s, d, shape, still, main_kit));
    }
    root
}

fn under_line(s: &App, body: El, outline: f32, k: &Kit) -> El {
    let line = crate::ui::connect::line(s, k).map(|line| row().key("page-link").pin(Some(outline), Some(0.0), Some(outline), None).px(space::S16).fill(theme::ground()).child(line));
    let body = col().key("page-body").w_full().grow(1.0).min_h(0.0).child(body);
    let over_a_list = matches!(beside::page(s), Some(beside::Under::List(_)));
    col().w_full().grow(1.0).min_h(0.0).pt(if over_a_list { 0.0 } else { crate::ui::connect::room(s) }).child(body).children(line)
}

fn page_starts(x: f32, tx: &mut Tx) {
    crate::device::page_starts(x);
    tx.live_only();
}

fn swipes_back(page: El, still: bool) -> El {
    swipe::sideways(page, move |s: &mut App, d, tx| swipe::pane(s, d, still, tx))
}

const OUTLINE: f32 = 1.0;

fn pane(s: &App, body: El, outline: f32, corners: [f32; 4]) -> El {
    let front = el().key(format!("page-{}", depth(s))).pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).transition(Transition::none());
    let body = col().w_full().h_full().child(body);
    if swipe::peeking(s) {
        return front.fill(theme::ground()).instant_entrances().child(body);
    }
    let inside = el().key("page-inside").pin(Some(outline), Some(0.0), Some(outline), Some(outline));
    let (front, inside) = match swipe::slide(s, What::Page) {
        Some(p) => (p.moves(front.fill(theme::ground())), inside.clip_corners(corners)),
        None => (front, inside),
    };
    let pages = el().pin(Some(-outline), Some(0.0), Some(-outline), Some(-outline)).children(swipe::under(s)).child(front.child(body));
    el().key("page-pane").on_layout_tx(|_: &mut App, r, tx| page_starts(r[0], tx)).w_full().h_full().clip_soft(0.0).child(inside.child(pages))
}

pub fn wide(cx: &mut Cx<App>, s: &App, sidebar: Option<El>, mut page: Page, main_kit: &Kit) -> El {
    let k = cx.kit();
    let still = cx.is_reduced_motion();
    let panel = page.detail.is_some() && s.ov.inspector.is_open();
    let round = k.radius.lg - OUTLINE;
    page.body = pane(s, under_line(s, page.body, OUTLINE, main_kit), OUTLINE, [0.0, 0.0, if panel { 0.0 } else { round }, round]);
    if swipe::peeking(s) {
        return page.body;
    }
    page.body = swipes_back(page.body, still);
    let shape = form::shape();
    let [top, right, bottom, left] = shape.safe;
    let (docked, over) = if panel { (None, sidebar) } else { (sidebar.map(|e| col().w_full().h_full().child(col().w_full().grow(1.0).min_h(0.0).child(e)).child(foot(s, &k))), None) };
    if over.is_some() {
        page.title = Some(row().items_center().shrink().min_w(0.0).child(sidebar_button(&k)).children(page.title.take()));
    }
    let body = crate::over::ui::split(cx, s, docked, page, main_kit);
    let left = if over.is_some() { left + form::beside_holes(shape.size.1 - bottom - 2.0 * TARGET, shape.size.1).0 } else { left };
    let edge = || el().shrink_by(0.0).fill(k.c.bg_deep);
    let across = row().w_full().grow(1.0).min_h(0.0).child(edge().w(left).h_full()).child(col().grow(1.0).w(1.0).min_w(0.0).h_full().child(body)).child(edge().w(right).h_full().children(beside::edge("wide-beside-clock", clock_in(shape), if panel { beside::panel } else { beside::page })));
    let under = col().w_full().h_full().child(edge().w_full().h(top)).child(across).child(edge().w_full().h(bottom.max(shape.keyboard)));
    let under = if over.is_some() && s.ov.drawer.open { under.inert().a11y_hidden() } else { under };
    let root = el().key("wide-page").w_full().h_full().child(under);
    match over {
        Some(sidebar) => root.children(drawer(s, sidebar, Shape { form: Form::Medium, ..shape }, still, &k)),
        None => root,
    }
}

fn clock_in(shape: Shape) -> f32 {
    if form::beside_clock() > 0.0 { 0.0 } else { form::clock_column().min(shape.safe[1]) }
}

fn clock_by(shape: Shape, under: Option<beside::Under>) -> f32 {
    if matches!(under, Some(beside::Under::Web(_))) { form::clock_column().min(shape.safe[1]) } else { clock_in(shape) }
}

pub fn foot_of(e: El) -> El {
    match form::foot_width() {
        Some(w) => e.w(w).shrink_by(0.0),
        None => e.w_full(),
    }
}

fn half_bar(s: &App, page: &mut Page, sidebar_hidden: bool, k: &Kit) -> El {
    let back = crate::over::nav::can_back(s).then(|| {
        bar_button("page-back", &agenthail_ui::icons::CHEVRON_LEFT, "Back", k).on_press(|s: &mut App| {
            crate::over::nav::back(s);
        })
    });
    let title = row().grow(1.0).items_center().shrink().min_w(0.0).py(space::S4).children(sidebar_hidden.then(|| sidebar_button(k))).children(back).children(page.title.take());
    let bar = row().w_full().min_h(TARGET).px(space::S8).items_center().child(title).children(page.actions.take());
    if page.detail.is_some() { bar.child(panel_button(s, k)) } else { bar }
}

fn one_half(cx: &mut Cx<App>, s: &App, sidebar: Option<El>, page: Page, fold: Fold, main_kit: &Kit) -> El {
    let shape = form::shape();
    let (x, half) = half(shape, fold);
    let (wide, tall) = half.size;
    let page = frame_in(cx, s, sidebar, page, half, main_kit);
    el().key("half-open").w_full().h_full().fill(theme::ground()).child(col().key("one-half").pin(Some(x), Some(0.0), None, None).w(wide).h(tall).clip_soft(0.0).child(page))
}

pub fn half(shape: Shape, fold: Fold) -> (f32, Shape) {
    let ([top, right, bottom, left], (w, h)) = (shape.safe, shape.size);
    if fold.across {
        (0.0, Shape { size: (w, fold.from.min(h - shape.keyboard)), safe: [top, right, 0.0, left], keyboard: 0.0, ..shape })
    } else if w - fold.to >= fold.from {
        (fold.to, Shape { size: (w - fold.to, h), safe: [top, right, bottom, 0.0], ..shape })
    } else {
        (0.0, Shape { size: (fold.from, h), safe: [top, 0.0, bottom, left], ..shape })
    }
}

pub fn half_open(cx: &mut Cx<App>, s: &App, sidebar: Option<El>, mut page: Page, fold: Fold, main_kit: &Kit) -> El {
    let shape = form::shape();
    if shape.form == Form::Compact {
        return one_half(cx, s, sidebar, page, fold, main_kit);
    }
    page.body = pane(s, under_line(s, page.body, 0.0, main_kit), 0.0, [0.0; 4]);
    if swipe::peeking(s) {
        return page.body;
    }
    let k = cx.kit();
    let still = cx.is_reduced_motion();
    let [top, right, bottom, left] = shape.safe;
    let panel = page.detail.is_some() && s.ov.inspector.is_open() && !s.ov.drawer.open;
    let bar = half_bar(s, &mut page, panel && sidebar.is_some(), &k);
    let main = col()
        .key("page")
        .min_w(0.0)
        .min_h(0.0)
        .clip_soft(0.0)
        .fill(theme::ground())
        .child(bar)
        .child(page.body);
    let main = swipes_back(main, still);
    let side = match page.detail.filter(|_| panel) {
        Some(d) => col().key("panel").child(row().w_full().h(TARGET + space::S8).px(space::S8).items_center().child(d.head.w_full())).child(col().w_full().grow(1.0).min_h(0.0).child(d.body.w_full().h_full())),
        None => col().key("half-sidebar").px(space::S8).children(sidebar.map(|sidebar| col().w_full().grow(1.0).min_h(0.0).child(sidebar))).child(foot(s, &k)),
    };
    let clock = clock_in(shape);
    let main = main.children(beside::edge("page-beside-clock", if fold.across || !panel { clock } else { 0.0 }, beside::page));
    let side = side.children(beside::edge("side-beside-clock", if fold.across || panel { clock } else { 0.0 }, if panel { beside::panel } else { beside::sidebar }));
    let side = side.min_w(0.0).min_h(0.0).clip_soft(0.0).fill(theme::ground());
    let root = if fold.across { col() } else { row() }.key("half-open").w_full().h_full().fill(theme::ground());
    let end = bottom.max(shape.keyboard);
    if fold.across {
        let above = fold.from.min(shape.size.1 - shape.keyboard);
        let crease = el().key("crease").w_full().h(fold.to - above).shrink_by(0.0);
        let root = root.child(main.w_full().h(above).shrink_by(0.0).pt(top).pl(left).pr(right)).child(crease);
        let left_below = shape.size.1 - fold.to - end;
        let least = if panel { TARGET * 2.0 } else { SIDEBAR_LEAST };
        let side = side.w_full().pl(left).pr(right);
        return root.child(if left_below < least { side.h(shape.size.1 - fold.to).shrink_by(0.0).pb(bottom).inert().a11y_hidden() } else { side.h(1.0).grow(1.0).pb(end) });
    }
    let crease = el().key("crease").w(fold.to - fold.from).h_full().shrink_by(0.0);
    let (first, second) = if panel { (main, side) } else { (side, main) };
    let first = first.w(fold.from).shrink_by(0.0).pl(left);
    root.child(first.h_full().pt(top).pb(end)).child(crease).child(second.w(1.0).grow(1.0).h_full().pt(top).pb(end).pr(right))
}
