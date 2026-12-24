//! A window's panes side by side. Each draws the page its own tabs are on, as it would alone in the window.
use agenthail_ui::form::{self, Form};
use agenthail_ui::nav::{Nav, Route};
use agenthail_ui::page::{Detail, Page};
use agenthail_ui::theme::{self, space};
use rune::{Cx, Cursor, Drag, El, Phase, PointerEvent, Tx, col, el, row, text};
use rune_kit::shell::{DockAxis, DockBranch, DockEdge, DockNode, DockPath, hit_test_leaf, preview_rect};
use rune_kit::{Kit, KitCx, KitTheme};
use serde_json::{Value, json};

use crate::App;
use crate::ui::chat_pane::{self, Id};
use crate::ui::window;

const BAND: f32 = 40.0;
const GRIP: f32 = 9.0;
const LEAST: (f32, f32) = (320.0, 220.0);
const NUDGE: f32 = 0.02;

/// What the active pane hands the window while the panes are drawn.
#[derive(Default)]
pub struct Around {
    sidebar: Option<El>,
    detail: Option<Detail>,
}

fn allowed() -> bool {
    form::now() == Form::Window && !form::touch() && crate::ui::tabs::on()
}

pub fn possible(s: &App) -> bool {
    allowed() && s.windows.current() == window::MAIN
}

/// The panes of a window that are drawn: all of them, the one that fills it, or the one in use where there are no splits.
pub fn drawn(panes: &chat_pane::Chats) -> impl Iterator<Item = &chat_pane::ChatPane> {
    let only = if allowed() { panes.layout.maximized().copied() } else { Some(panes.active()) };
    panes.iter().filter(move |p| only.is_none_or(|id| p.id == id))
}

pub fn on(s: &App) -> bool {
    possible(s) && s.chats.iter().count() > 1
}

pub fn shows(s: &App, id: Id) -> bool {
    drawn(&s.chats).any(|p| p.id == id)
}

/// Whether this is being drawn as one pane among several.
pub fn drawing(s: &App) -> bool {
    s.chats.around.borrow().is_some()
}

/// Whether the pane being drawn is one the window's own parts don't follow.
pub fn aside(s: &App) -> bool {
    drawing(s) && !chat_pane::is_active(s)
}

pub fn view(s: &App, cx: &mut Cx<App>, chrome: &KitTheme, mut page: impl FnMut(&App, &mut Cx<App>) -> El) -> El {
    let k = cx.kit();
    s.chats.around.replace(Some(Around::default()));
    let mut area = el().key("panes").w_full().h_full();
    let size = s.chats.area.map_or((0.0, 0.0), |r| (r[2], r[3]));
    let several = s.chats.layout.maximized().is_none();
    for (id, [x, y, w, h]) in s.chats.layout.leaf_rects([0.0, 0.0, size.0, size.1]) {
        let id = *id;
        let drawn = chat_pane::draw(s, id, || page(s, cx));
        area = area.child(place(s, id, drawn).absolute(x, y).size(w, h));
    }
    if several && let Some(root) = s.chats.layout.node_at(&[]) {
        for line in lines(root, [0.0, 0.0, size.0, size.1], DockPath::root()) {
            area = area.child(divider(line));
        }
    }
    let Around { sidebar, detail } = s.chats.around.replace(None).unwrap_or_default();
    cx.with_kit(chrome, |cx| {
        let c = cx.kit();
        let page = Page { title: crate::over::nav::arrows(s, &c), actions: Some(row().children(crate::over::ui::needs_button(s, &c))), body: area, detail };
        crate::over::ui::split(cx, s, sidebar, page, &k)
    })
}

fn place(s: &App, id: Id, drawn: El) -> El {
    el().key(format!("pane-{id}"))
        .role("region")
        .label(crate::ui::tabs::pane_title(s, id))
        .clip_soft(0.0)
        .on_any_press(move |s: &mut App, _, p: PointerEvent, _| {
            // The dividers lie over the panes' edges, and dragging one changes nothing about which pane is in use.
            let edge = GRIP / 2.0;
            if (edge..=p.w - edge).contains(&p.x) && (edge..=p.h - edge).contains(&p.y) {
                chat_pane::activate(s, id);
            }
        })
        .chain_on_focus_within_change(chat_pane::focused(id))
        .child(drawn)
}

/// The page as one pane: its tabs over its body. The active pane gives the window its sidebar and panel.
pub fn pane(s: &App, sidebar: Option<El>, page: Page, k: &Kit) -> El {
    let Page { title, actions, body, detail } = page;
    let active = chat_pane::is_active(s);
    if active {
        s.chats.around.replace(Some(Around { sidebar, detail }));
    }
    let title = crate::ui::tabs::pane_strip(s, k).or(title);
    let band = row()
        .key(s.chat().key("pane-band"))
        .w_full()
        .h(BAND)
        .shrink_by(0.0)
        .px(space::S8)
        .gap(space::S8)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], theme::line())
        .opacity(if active { 1.0 } else { 0.7 })
        .child(row().grow(1.0).min_w(0.0).children(title))
        .children(actions);
    col().w_full().h_full().child(band).child(col().w_full().grow(1.0).min_h(0.0).child(body))
}

struct Line {
    path: DockPath,
    axis: DockAxis,
    /// Where the split it divides starts and how long that is, along the axis.
    span: f32,
    at: [f32; 4],
}

fn lines(node: &DockNode<Id>, [x, y, w, h]: [f32; 4], path: DockPath) -> Vec<Line> {
    let DockNode::Split { axis, ratio, first, second } = node else { return Vec::new() };
    let (a, b, line) = match axis {
        DockAxis::Horizontal => {
            let at = w * ratio;
            ([x, y, at, h], [x + at, y, w - at, h], Line { path: path.clone(), axis: *axis, span: w, at: [x + at - GRIP / 2.0, y, GRIP, h] })
        }
        DockAxis::Vertical => {
            let at = h * ratio;
            ([x, y, w, at], [x, y + at, w, h - at], Line { path: path.clone(), axis: *axis, span: h, at: [x, y + at - GRIP / 2.0, w, GRIP] })
        }
    };
    let mut out = vec![line];
    out.extend(lines(first, a, path.with(DockBranch::First)));
    out.extend(lines(second, b, path.with(DockBranch::Second)));
    out
}

/// How far a divider may go before a pane on either side is too small to use.
fn bounds(axis: DockAxis, span: f32) -> (f32, f32) {
    let least = if axis == DockAxis::Horizontal { LEAST.0 } else { LEAST.1 };
    let edge = (least / span.max(1.0)).min(0.5);
    (edge, 1.0 - edge)
}

fn resize(s: &mut App, path: &DockPath, axis: DockAxis, span: f32, ratio: f32) {
    let (min, max) = bounds(axis, span);
    if s.chats.layout.set_ratio_in(path, ratio, min, max) {
        crate::over::layout::touched();
    }
}

fn divider(line: Line) -> El {
    let Line { path, axis, span, at: [x, y, w, h] } = line;
    let across = axis == DockAxis::Horizontal;
    let rule = if across { el().w(1.0).h_full() } else { el().h(1.0).w_full() };
    let (dragged, reset, stepped) = (path.clone(), path.clone(), path.clone());
    row()
        .key(format!("pane-divider-{}", path.key_suffix()))
        .absolute(x, y)
        .size(w, h)
        .items_center()
        .justify_center()
        .role("separator")
        .label("Resize panes")
        .cursor(if across { Cursor::ResizeColumn } else { Cursor::ResizeRow })
        .on_any_press(|s: &mut App, _, p: PointerEvent, _| {
            if (0.0..=p.w).contains(&p.x) && (0.0..=p.h).contains(&p.y) {
                s.chats.typing = s.chat().composer.focused;
            }
        })
        .on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| {
            let by = if across { d.dx } else { d.dy };
            match d.phase {
                Phase::Down => d.data = s.chats.layout.split_ratio(&dragged).unwrap_or(0.5),
                Phase::Move => {
                    resize(s, &dragged, axis, span, d.data + by / span.max(1.0));
                    tx.instant();
                }
                Phase::Up => {
                    if d.cancelled() {
                        resize(s, &dragged, axis, span, d.data);
                    }
                    if std::mem::take(&mut s.chats.typing) {
                        chat_pane::take_cursor(s);
                    }
                }
            }
        })
        .on_double_press(move |s: &mut App| resize(s, &reset, axis, span, 0.5))
        .focusable(false)
        .on_step(move |s: &mut App, by, _: &mut Tx| {
            let now = s.chats.layout.split_ratio(&stepped).unwrap_or(0.5);
            resize(s, &stepped, axis, span, now + by as f32 * NUDGE);
        })
        .child(rule.fill(theme::line()))
}

/// Keeps where a page or the panes sit, for the panes to share and a dragged tab to land on.
pub fn measured(s: &App, body: El) -> El {
    if !possible(s) {
        return body;
    }
    body.chain_on_layout_tx(|s: &mut App, r: [f32; 4], _| s.chats.area = Some(r))
}

/// How much of a pane along each side splits it, rather than joining its tabs.
const SIDE: f32 = 0.25;

fn landing(s: &App, [px, py]: [f32; 2], from: Id, alone: bool) -> Option<(Id, DockEdge)> {
    let area = s.chats.area.filter(|_| possible(s))?;
    let (id, [x, y, w, h]) = s.chats.layout.leaf_rects(area).into_iter().find(|(_, [x, y, w, h])| (*x..x + w).contains(&px) && (*y..y + h).contains(&py))?;
    let edge = hit_test_leaf(px - x, py - y, w, h, SIDE)?;
    let nowhere = *id == from && (alone || edge == DockEdge::Center);
    (!nowhere).then_some((*id, edge))
}

fn held(s: &App, tab: agenthail_ui::nav::TabId) -> String {
    let nav = &s.chat().nav;
    nav.index_of(tab).map(|i| crate::ui::tabs::tab_title(s, &nav.tabs()[i])).unwrap_or_default()
}

/// A tab pulled out of its row and still held.
pub fn hovers(s: &mut App, tab: agenthail_ui::nav::TabId, at: Option<[f32; 2]>) {
    let (from, alone) = (s.chat().id, s.chat().nav.tabs().len() == 1);
    s.chats.landing = at.and_then(|at| landing(s, at, from, alone)).map(|(id, edge)| (id, edge, held(s, tab)));
}

/// Lets go of it: beside a pane, among its tabs, or back where it was.
pub fn lands(s: &mut App, tab: agenthail_ui::nav::TabId, at: Option<[f32; 2]>) {
    hovers(s, tab, at);
    let from = s.chat().id;
    if let Some((id, edge, _)) = s.chats.landing.take() {
        move_tab(s, from, tab, id, edge);
    }
}

pub fn overlays(s: &App, layer: &mut Vec<El>, k: &Kit) {
    let (Some((id, edge, title)), Some(area)) = (&s.chats.landing, s.chats.area) else { return };
    let Some((_, at)) = s.chats.layout.leaf_rects(area).into_iter().find(|(x, _)| *x == id) else { return };
    let [x, y, w, h] = preview_rect(at, *edge, 0.5);
    layer.push(el().key("tab-landing").absolute(x + 4.0, y + 4.0).size(w - 8.0, h - 8.0).radius(8.0).fill(theme::accent().alpha(0.16)).border(1.5, theme::accent()).inert().a11y_hidden().items_center().justify_center().child(text(title.clone()).font(k.text(theme::BODY_STRONG)).color(theme::ink()).px(space::S12).py(space::S8).radius(theme::radius::CONTROL).fill(theme::raised()).truncate()));
}

/// Opens a pane at `edge` of this one, on the same page if two panes can have it.
pub fn split(s: &mut App, edge: DockEdge) {
    let route = s.route().filter(|r| crate::kinds::of(r).copies()).cloned().unwrap_or(Route::home());
    open_beside(s, Nav::new(route), edge);
}

pub fn open_beside(s: &mut App, nav: Nav, edge: DockEdge) -> Option<Id> {
    if !possible(s) {
        return None;
    }
    let beside = s.chat().id;
    let id = chat_pane::add(s, nav, beside, edge);
    chat_pane::activate(s, id);
    chat_pane::within(s, id, crate::over::nav::restored);
    crate::over::layout::touched();
    Some(id)
}

/// Moves one tab, with its way back, to the edge of `target`, or in among its tabs at the center.
pub fn move_tab(s: &mut App, from: Id, tab: agenthail_ui::nav::TabId, target: Id, edge: DockEdge) {
    if !possible(s) || s.chats.get(target).is_none() {
        return;
    }
    let Some(tabs) = s.chats.get(from).map(|p| p.nav.tabs().len()) else { return };
    if from == target && (edge == DockEdge::Center || tabs == 1) {
        return;
    }
    let Some(moved) = chat_pane::within(s, from, |s| s.chat_mut().nav.take(tab)).flatten() else { return };
    let to = if edge == DockEdge::Center {
        chat_pane::within(s, target, |s| s.chat_mut().nav.put(moved));
        target
    } else {
        chat_pane::add(s, Nav::of(moved), target, edge)
    };
    if tabs == 1 {
        chat_pane::remove(s, from);
    } else {
        chat_pane::within(s, from, crate::over::nav::restored);
    }
    chat_pane::activate(s, to);
    chat_pane::within(s, to, crate::over::nav::restored);
    crate::over::layout::touched();
}

/// Closes a pane with every tab in it. Its pages hear of it as they do when their tabs close.
pub fn close(s: &mut App, id: Id) {
    if s.chats.iter().count() > 1 && let Some(pane) = s.chats.get(id) {
        let shown = pane.nav.route().cloned();
        let tabs: Vec<_> = pane.nav.tabs().iter().map(crate::ui::tabs::saved_route).collect();
        if let Some(at) = shown {
            chat_pane::within(s, id, |s| crate::over::nav::leave(s, &at));
        }
        chat_pane::remove(s, id);
        chat_pane::within(s, s.chats.active(), |s| tabs.iter().for_each(|at| crate::kinds::of(at).closed(s, at)));
        crate::over::layout::touched();
    }
}

pub fn zoom(s: &mut App) {
    let id = s.chat().id;
    if on(s) {
        s.chats.layout.toggle_maximize(id);
        crate::over::layout::touched();
    }
}

/// Goes to the pane on that side, the one most level with this one.
pub fn go(s: &mut App, edge: DockEdge) {
    if !on(s) {
        return;
    }
    let here = s.chat().id;
    let rects: Vec<(Id, [f32; 4])> = s.chats.layout.all_leaf_rects([0.0, 0.0, 1.0, 1.0]).into_iter().map(|(id, r)| (*id, r)).collect();
    let Some((_, [x, y, w, h])) = rects.iter().find(|(id, _)| *id == here).copied() else { return };
    let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
    let level = |[ox, oy, ow, oh]: [f32; 4]| match edge {
        DockEdge::Left if near(ox + ow, x) => Some((y + h).min(oy + oh) - y.max(oy)),
        DockEdge::Right if near(ox, x + w) => Some((y + h).min(oy + oh) - y.max(oy)),
        DockEdge::Top if near(oy + oh, y) => Some((x + w).min(ox + ow) - x.max(ox)),
        DockEdge::Bottom if near(oy, y + h) => Some((x + w).min(ox + ow) - x.max(ox)),
        _ => None,
    };
    let best = rects.iter().filter_map(|(id, r)| level(*r).filter(|l| *l > 1e-3).map(|l| (*id, l))).max_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((id, _)) = best {
        chat_pane::activate(s, id);
        if !s.chat().composer.focused && s.selected().is_some() {
            chat_pane::take_cursor(s);
        }
    }
}

fn node_json(node: &DockNode<Id>) -> Value {
    match node {
        DockNode::Leaf(id) => json!(id),
        DockNode::Split { axis, ratio, first, second } => json!({ "down": *axis == DockAxis::Vertical, "at": ratio, "first": node_json(first), "second": node_json(second) }),
    }
}

fn node_of(v: &Value) -> Option<DockNode<Id>> {
    if let Some(id) = v.as_u64() {
        return Some(DockNode::Leaf(id.try_into().ok()?));
    }
    let (first, second) = (node_of(v.get("first")?)?, node_of(v.get("second")?)?);
    let axis = if v["down"].as_bool()? { DockAxis::Vertical } else { DockAxis::Horizontal };
    Some(DockNode::Split { axis, ratio: v["at"].as_f64()? as f32, first: Box::new(first), second: Box::new(second) })
}

/// The arrangement alone, without what is in each pane. None for a single pane.
pub fn saved(panes: &chat_pane::Chats) -> Option<Value> {
    let root = panes.layout.node_at(&[])?;
    (panes.layout.pane_count() > 1).then(|| json!({ "tree": node_json(root), "active": panes.active(), "zoomed": panes.layout.maximized().is_some() }))
}

/// Puts saved panes back. Anything that doesn't add up is left as the one pane there is.
pub fn load(s: &mut App, arranged: &Value, mut navs: std::collections::HashMap<Id, Nav>) -> bool {
    let Some(tree) = node_of(&arranged["tree"]) else { return false };
    let mut seen = Vec::new();
    tree.visit_panes(&mut seen);
    let ids: Vec<Id> = seen.into_iter().copied().collect();
    let mut once = ids.clone();
    once.sort_unstable();
    once.dedup();
    if once.len() != ids.len() || ids.len() != navs.len() || !ids.iter().all(|id| navs.contains_key(id)) {
        return false;
    }
    let panes = ids.iter().filter_map(|id| Some((*id, navs.remove(id)?))).collect();
    let read = |v: &Value| v.as_u64().and_then(|id| Id::try_from(id).ok()).filter(|id| ids.contains(id));
    s.chats = chat_pane::Chats::arranged(panes, tree, read(&arranged["active"]).unwrap_or(ids[0]), arranged["zoomed"] == true || arranged["zoomed"].is_u64());
    true
}
