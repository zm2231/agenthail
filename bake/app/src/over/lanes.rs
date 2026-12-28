use rune::{Cx, El, ScrollSpec, col, row, text};
use rune_kit::{Kit, KitCx, SegmentedControl};

use feed::derive::Rows;
use feed::derive::board::LANES;

use crate::over::work_row::TABULAR;
use agenthail_ui::theme::{self, BODY_STRONG, META, PAGE, space};
use agenthail_ui::nav::{ProjectView, Route};
use agenthail_ui::page::Page;
use crate::over::overview::{lanes as project, parts};
use crate::over::{Work, ui, work_row};
use crate::App;

pub(crate) mod touch;

const COLUMNS_FROM: f32 = 1100.0;
pub(crate) const PAGE_MAX: f32 = 1120.0;
const MEASURED: &str = "lanes-width";
const EMPTY: [&str; 4] = ["Nothing waits on you.", "Nothing in flight.", "Nothing up next.", "Nothing shipped this week."];
const NO_LEDGER: &str = "No ledger yet. Work appears here when agents file items.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lanes {
    pub project: String,
    pub lane: Option<usize>,
}

pub fn shown(s: &App) -> Option<Lanes> {
    match s.route()?.view()? {
        ProjectView::Work => s.route()?.project_key().map(|key| Lanes { project: key.to_string(), lane: s.ov.lanes.get(key).copied().flatten().filter(|lane| *lane > 0 || !agenthail_ui::form::touch()) }),
        _ => None,
    }
}

pub fn open(s: &mut App, project: &str, lane: Option<usize>) {
    s.ov.lanes.insert(project.to_string(), lane);
    crate::over::nav::go(s, Route::project_view(project.to_string(), ProjectView::Work));
}

pub fn pick(s: &mut App, lane: Option<usize>) {
    if let Some(l) = shown(s) {
        s.ov.lanes.insert(l.project, lane);
    }
}

pub fn summary(open: usize, shipped: usize) -> String {
    format!("{open} open · {shipped} shipped this week")
}

fn head(i: usize, count: usize, k: &Kit) -> El {
    row()
        .key(format!("lane-head-{i}"))
        .w_full()
        .gap(space::S8)
        .items_center()
        .child(text(LANES[i].to_string()).font(k.text(BODY_STRONG)).color(if i == 0 && count > 0 { theme::you() } else { theme::ink() }))
        .child(text(count.to_string()).font(k.text(META.features(TABULAR))).color(theme::ink3()))
}

fn lane(s: &App, i: usize, items: &[&Work], k: &Kit) -> El {
    let mut c = col().key(format!("lane-{i}")).w_full().min_w(0.0).gap(space::S8).child(head(i, items.len(), k));
    if items.is_empty() {
        return c.child(text(EMPTY[i].to_string()).font(k.text(META)).color(theme::ink3()));
    }
    for w in items {
        c = c.child(work_row::work_row(s, w, true, k));
    }
    c
}

fn filter(l: &Lanes, k: &Kit) -> El {
    let names: Vec<&str> = std::iter::once("All").chain(LANES).collect();
    let filter = SegmentedControl::new(&names, Some(l.lane.map_or(0, |i| i + 1))).label("Show lane");
    ui::filter_wide(filter)
        .on_pick(|s: &mut App, i, _| pick(s, i.checked_sub(1)))
        .build(k)
        .key("lanes-filter")
}

fn body(s: &App, l: &Lanes, lanes: &[Vec<&Work>; 4], k: &Kit) -> El {
    let columns = l.lane.is_none() && ui::fit_width(s, MEASURED).is_some_and(|w| w >= COLUMNS_FROM);
    let picked: Vec<usize> = match l.lane {
        Some(i) => vec![i],
        None => (0..LANES.len()).collect(),
    };
    if columns {
        return row().key("lanes-columns").w_full().gap(space::S16).items_start().children(picked.into_iter().map(|i| lane(s, i, &lanes[i], k).grow(1.0).w(1.0)));
    }
    col().key("lanes-stacked").w_full().gap(space::S32).children(picked.into_iter().map(|i| lane(s, i, &lanes[i], k)))
}

pub fn view(s: &App, cx: &mut Cx<App>, l: &Lanes, main_kit: &Kit) -> El {
    let k = cx.kit();
    let key = l.project.as_str();
    let Some(p) = s.ov.d.project(key) else { return col() };
    if agenthail_ui::form::touch() {
        return touch::view(s, cx, p, l, main_kit);
    }
    let board = s.ov.d.ledger(key);
    let note = s.ov.d.rows.get(key).map(|r| r.note());
    let empty = s.ov.d.works().all(|w| w.project != key);
    let unread = s.ov.d.rows.get(key).copied().filter(|_| empty);
    let header = row()
        .w_full()
        .gap(space::S12)
        .items_center()
        .flex_wrap()
        .child(crate::marks::monogram(&p.name, &k))
        .child(col().gap(space::S2).shrink().min_w(0.0).child(text("Work".to_string()).font(k.text(PAGE)).color(theme::ink())).children((!empty).then(|| text(summary(board.open(), board.shipped())).font(k.text(META.features(TABULAR))).color(theme::ink2()))))
        .child(ui::spacer())
        .children((!empty).then(|| filter(l, &k)));
    let mut page = col().w_full().max_w(PAGE_MAX).gap(space::S24).px(space::S32).pt(space::S24).pb(space::S48).child(header);
    if let Some(n) = note.filter(|_| !empty) {
        page = page.child(text(n.to_string()).font(k.text(META)).color(theme::ink2()).wrap());
    }
    page = if unread == Some(Rows::Loading) {
        page.child(parts::skeleton_rows("lanes", 5, &k))
    } else if matches!(unread, Some(Rows::Unavailable | Rows::Stale)) {
        page.child(project::failed(s, key, project::NOT_LOADED, &k))
    } else if empty { page.child(text(NO_LEDGER.to_string()).font(k.text(META)).color(theme::ink3()).wrap().key("lanes-no-ledger")) } else { page.child(body(s, l, &board.lanes, &k)) };
    let main = col()
        .w_full()
        .h_full()
        .scroll(ScrollSpec { stick_bottom: false })
        .on_layout({
            let pane = s.chat().id;
            move |s: &mut App, r: [f32; 4]| {
                ui::keep_width(s, pane, MEASURED, r[2]);
            }
        });
    let main = crate::shell::beside::scrolls("lanes", main, 0.0).child(page);
    let pkey = key.to_string();
    let crumb = row().shrink().min_w(0.0).items_center().on_press(move |s: &mut App| crate::over::nav::send(s, agenthail_ui::nav::Event::ProjectRow(pkey.clone()))).child(ui::crumb(&[(&p.name, false), ("Work", true)], &k));
    let page = Page::new(main).title(crate::over::nav::title(s, &k, row().gap(space::S12).items_center().shrink().min_w(0.0).child(crate::marks::monogram(&p.name, &k)).child(crumb))).actions(ui::needs_button(s, &k));
    ui::frame(cx, s, Some(crate::shell::sidebar::sidebar(s, Some(key), None, &k)), page, main_kit)
}
