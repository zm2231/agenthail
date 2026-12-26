use rune::{Cx, El, GrowthSpec, Tx, col, row};
use rune_kit::{Kit, KitCx, SegmentedControl};

use agenthail_ui::form;
use agenthail_ui::page::Page;
use agenthail_ui::theme::{self, BODY, META, TITLE, space};
use feed::derive::Rows;
use feed::derive::needs::{Need, Target};

use super::{Lanes, pick};
use crate::App;
use crate::over::overview::{self, lanes as project, parts};
use crate::over::{Project, Work, ui, work_row};
use crate::shell::beside;

const LIST: &str = "lanes";
const SHOWN: usize = 5;
const FILTERS: [(&str, Option<usize>); 4] = [("All", None), ("Working", Some(1)), ("Up next", Some(2)), ("Shipped", Some(3))];
const HEADS: [&str; 4] = ["Your move", "Working now", "Up next", "Shipped this week"];
const NOTHING: [&str; 4] = ["Nothing waits on you.", "Nobody is working on anything right now.", "Nothing is waiting to be picked up.", "Nothing shipped this week."];
const FILTER_PAD: f32 = space::S8;
const ROW: f32 = 84.0;
const HEADED: usize = 2;

fn show(s: &mut App, lane: Option<usize>, tx: &mut Tx) {
    pick(s, lane);
    tx.scroll_to_y(LIST, 0.0);
}

fn filter(l: &Lanes, k: &Kit) -> El {
    let names = FILTERS.map(|(name, _)| name);
    let at = FILTERS.iter().position(|(_, lane)| *lane == l.lane).unwrap_or(0);
    let control = SegmentedControl::new(&names, Some(at)).label("Show");
    let widest = names.iter().map(|n| rune::text::advance(n, k.ty.ui)).fold(0.0, f32::max) + 2.0 * FILTER_PAD;
    let fits = widest * names.len() as f32 <= form::column() - form::beside_clock() - 2.0 * form::gutter(0.0);
    let control = if fits { ui::filter_wide(control) } else { control.fit() };
    let control = control.on_pick(|s: &mut App, i, tx| show(s, FILTERS.get(i).and_then(|(_, lane)| *lane), tx)).build(k).key("lanes-filter");
    if fits { row().w_full().child(control) } else { row().key("lanes-filter-scroll").w_full().scroll_x().scroll_fade(rune::ScrollFade::strength(18.0).full_at(4.0)).child(control) }
}

fn head(i: usize, count: usize, k: &Kit) -> El {
    row()
        .key(format!("lane-head-{i}"))
        .w_full()
        .gap(space::S8)
        .items_center()
        .pt(space::S16)
        .child(parts::words(HEADS[i], TITLE, theme::ink(), k))
        .child(parts::words(count.to_string(), META, if i == 0 { theme::you() } else { theme::ink3() }, k))
}

struct Groups<'a> {
    yours: Vec<&'a Need>,
    lanes: [Vec<&'a Work>; 3],
}

fn groups<'a>(s: &'a App, key: &str) -> Groups<'a> {
    let listed = overview::in_your_move(s, key);
    let board = s.ov.d.ledger(key);
    let rest = |i: usize| board.lanes[i].iter().copied().filter(|w| !listed.contains(&w.key())).collect::<Vec<_>>();
    Groups {
        yours: s.ov.needs.iter().filter(|n| n.project_key == key && matches!(n.target, Target::Work(_))).collect(),
        lanes: [[rest(0), rest(1)].concat(), rest(2), rest(3)],
    }
}

fn listing(s: &App, l: &Lanes, k: &Kit) -> Vec<El> {
    let groups = groups(s, &l.project);
    let mut out = Vec::new();
    if l.lane.is_none() && !groups.yours.is_empty() {
        out.push(head(0, groups.yours.len(), k));
        out.extend(groups.yours.iter().map(|n| overview::need_card(n, k)));
    }
    for (i, items) in (1..).zip(&groups.lanes).filter(|(i, items)| l.lane == Some(*i) || l.lane.is_none() && !items.is_empty()) {
        out.push(head(i, items.len(), k));
        if items.is_empty() {
            out.push(parts::words(NOTHING[i], BODY, theme::ink2(), k).wrap().key("lanes-nothing"));
        }
        let most = if l.lane.is_some() { items.len() } else { SHOWN };
        out.extend(items.iter().take(most).map(|w| work_row::work_row(s, w, false, k)));
        if items.len() > most {
            out.push(row().key(format!("lanes-rest-{i}")).child(parts::text_button(&format!("All {}", items.len()), format!("lanes-all-{i}"), k).ml(-space::S4).on_press(move |s: &mut App, tx: &mut Tx| show(s, Some(i), tx))));
        } else if l.lane.is_some() && items.len() > SHOWN {
            out.push(row().key("lanes-end").child(parts::text_button("All work", "lanes-back".into(), k).ml(-space::S4).on_press(|s: &mut App, tx: &mut Tx| show(s, None, tx))));
        }
    }
    if out.is_empty() {
        out.push(parts::words("Nothing open right now.", BODY, theme::ink2(), k).key("lanes-nothing"));
    }
    out
}

fn rows(s: &App, p: &Project, l: &Lanes, k: &Kit) -> Vec<El> {
    let read = s.ov.d.rows.get(&p.key).copied();
    if !s.ov.d.has_work(&p.key) {
        return vec![match read {
            Some(Rows::Loading) => parts::skeleton_rows(LIST, SHOWN, k),
            Some(Rows::Unavailable | Rows::Stale) => project::failed(s, &p.key, project::NOT_LOADED, k),
            _ => project::nothing_yet(s, p, k),
        }];
    }
    let mut out = vec![filter(l, k)];
    if read == Some(Rows::Stale) && !project::said_above(s) {
        out.push(project::failed(s, &p.key, project::LAST_HAD, k));
    }
    out.extend(listing(s, l, k));
    let below = out.split_off(HEADED.min(out.len()));
    [beside::head(LIST, space::S8, col().w_full().gap(space::S8).children(out))].into_iter().chain(below).collect()
}

pub(super) fn view(s: &App, cx: &mut Cx<App>, p: &Project, l: &Lanes, main_kit: &Kit) -> El {
    let k = cx.kit();
    let list = col().key("lanes-rows").w_full().max_w(parts::MAIN_MAX).gap(space::S8).children(rows(s, p, l, &k)).growth(GrowthSpec::default()).virtualize(ROW);
    let page = col().w_full().px(form::gutter(space::S24)).pt(space::S8).pb(space::S48).child(list);
    let scroller = col().w_full().h_full().scroll(rune::ScrollSpec { stick_bottom: false });
    let body = if s.ov.d.has_work(&p.key) { beside::scrolls_rows(LIST, Some(crate::shell::keep::Rows::Page("lanes-rows")), scroller, 0.0) } else { beside::scrolls_in::<App>(LIST, Some(crate::shell::keep::Rows::Page("lanes-rows")), scroller, 0.0) }.child(page);
    let pkey = p.key.clone();
    let page = Page::new(body).title(bar(s, &p.name, move |s| crate::over::nav::send(s, agenthail_ui::nav::Event::ProjectRow(pkey.clone())), &k)).actions(ui::needs_button(s, &k));
    ui::frame(cx, s, Some(crate::shell::sidebar::sidebar(s, Some(&p.key), None, &k)), page, main_kit)
}

pub(crate) fn bar(s: &App, project: &str, open: impl Fn(&mut App) + 'static, k: &Kit) -> El {
    let named = !project.trim().is_empty();
    let crumbs: Vec<(&str, bool)> = named.then_some((project, false)).into_iter().chain([("Work", true)]).collect();
    let words = row().shrink().min_w(0.0).min_h(form::target(0.0)).items_center().on_press(open).child(ui::crumb(&crumbs, k));
    crate::over::nav::title(s, k, row().gap(space::S12).items_center().shrink().min_w(0.0).children(named.then(|| crate::marks::monogram(project, k))).child(words))
}
