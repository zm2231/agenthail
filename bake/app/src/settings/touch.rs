use std::time::Instant;

use agenthail_ui::form::{self, Fold, Form, Shape, TARGET};
use agenthail_ui::theme::{self, BODY, META, PAGE, space};
use rune::{Anim, Cx, Drag, El, Live, Phase, ScrollSpec, Spring, SwipeEdge, Transition, Tx, col, el, icon, row, text};
use rune_kit::Kit;

use super::{Prefs, TAB_LIST, WINDOW, accounts, devices, open_tab, parts, phone, standing, tab_key, unfollowed};
use crate::shell::beside;
use crate::shell::narrow::{self, EDGE_SWIPE, bar_button};
use crate::shell::swipe::{self, LANDS_IN, UNDER_LAG, commits, spring};

const SIDE: f32 = 240.0;
const SIDE_MOST: f32 = 0.4;

const LIST_LEAST: f32 = 4.0 * TARGET;

struct Slide {
    screen: swipe::Screen,
    far: f32,
    moving: Live<[f32; 2]>,
    under: Live<[f32; 2]>,
    lands: Option<(Instant, bool)>,
}

#[derive(Default)]
pub struct State {
    pub open: bool,
    slide: Option<Slide>,
}

impl Slide {
    fn track(&self, by: f32) {
        let by = by.clamp(0.0, self.far);
        self.moving.snap([by, 0.0]);
        self.under.snap([(by / self.far - 1.0) * UNDER_LAG * self.far, 0.0]);
    }

    fn release(&self, commit: bool, speed: f32) {
        let done = if commit { 1.0 } else { 0.0 };
        self.moving.set_with_velocity([done * self.far, 0.0], [speed, 0.0]);
        self.under.set([(done - 1.0) * UNDER_LAG * self.far, 0.0]);
    }
}

pub fn opened(s: &mut Prefs, tab: Option<usize>) {
    if !form::follows_width() {
        return;
    }
    s.touch = State { open: tab.is_some(), slide: None };
    if let Some(tab) = tab {
        s.tab = tab;
    }
}

fn unwatch(s: &mut Prefs) {
    s.rewatch = false;
    s.watcher.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
}

pub fn restart(s: &mut Prefs) {
    devices::put_away(s);
    unwatch(s);
    accounts::close(s);
    super::overview::forget();
    crate::ui::delivery::forget_asked();
    let mut next = super::init();
    next.watcher = s.watcher.clone();
    (next.tab, next.touch.open) = (s.tab, s.touch.open);
    *s = next;
}

pub fn away(s: &mut Prefs) {
    if !form::touch() {
        return;
    }
    devices::put_away(s);
    unwatch(s);
    accounts::close(s);
    WINDOW.with(|w| {
        if let Some((_, place)) = w.get() {
            place.hide();
        }
    });
}

fn finish(s: &mut Prefs, commit: bool) {
    if s.touch.slide.take().is_some() && commit {
        back(s);
    }
}

pub fn settle(s: &mut Prefs) -> bool {
    if form::touch() && !phone::listed(s, s.tab) {
        open_tab(s, phone::ALERTS);
        devices::put_away(s);
        (s.touch.open, s.touch.slide) = (false, None);
        return true;
    }
    let beside = matches!(form::now(), Form::Medium | Form::Wide);
    match s.touch.slide.as_ref() {
        _ if beside && !s.touch.open => {
            (s.touch.open, s.touch.slide) = (true, None);
            true
        }
        Some(slide) if beside || slide.screen != swipe::screen() => {
            s.touch.slide = None;
            true
        }
        Some(Slide { lands: Some((at, commit)), .. }) if agenthail_ui::wake::due(*at) => {
            let commit = *commit;
            finish(s, commit);
            true
        }
        _ => false,
    }
}

fn swiped(s: &mut Prefs, d: &mut Drag, far: f32, still: bool, tx: &mut Tx) {
    match d.phase {
        Phase::Down => match s.touch.slide.as_ref().map(|slide| slide.lands) {
            Some(lands) => finish(s, lands.is_some_and(|(_, commit)| commit)),
            None => tx.live_only(),
        },
        Phase::Move => {
            let (was, open, by) = (s.touch.slide.is_some(), s.touch.open, d.dx);
            let follows = swipe::follows(d, by, was, || open);
            if was || !follows {
                tx.live_only();
            }
            if !follows {
                return;
            }
            s.touch.slide.get_or_insert_with(|| Slide { screen: swipe::screen(), far: far.max(1.0), moving: Live::new([0.0, 0.0]), under: Live::new([0.0, 0.0]), lands: None });
            if let Some(slide) = s.touch.slide.as_ref().filter(|slide| slide.lands.is_none()) {
                slide.track(d.dx);
            }
        }
        Phase::Up => {
            let Some(slide) = s.touch.slide.as_mut().filter(|slide| d.data == swipe::CARRYING && slide.lands.is_none()) else { return tx.live_only() };
            let speed = d.velocity()[0];
            let commit = commits(d, d.dx, speed);
            if still {
                return finish(s, commit);
            }
            let at = Instant::now() + LANDS_IN;
            slide.lands = Some((at, commit));
            slide.release(commit, speed);
            agenthail_ui::wake::by(at);
            tx.live_only();
        }
    }
}

fn back(s: &mut Prefs) {
    s.touch.open = false;
    s.open_select = None;
    devices::put_away(s);
}

fn done(k: &Kit) -> El {
    row().key("settings-done").h(TARGET).min_w(TARGET).px(space::S12).shrink_by(0.0).center().radius(theme::radius::CONTROL).hover(theme::hover()).role("button").label("Done").on_press(away).child(text("Done").font(k.text(BODY)).color(theme::accent()))
}

fn heading(close: bool, k: &Kit) -> El {
    row().w_full().h(TARGET).pl(space::S16).pr(space::S4).shrink_by(0.0).items_center().child(text("Settings").font(k.text(PAGE)).color(theme::ink()).grow(1.0)).children(close.then(|| done(k)))
}

fn tab_row(s: &Prefs, tab: usize, whole: bool, k: &Kit) -> El {
    let chosen = !whole && s.tab == tab;
    let ink = if whole || chosen { theme::ink() } else { theme::ink2() };
    let value = phone::value(s, tab);
    let label = value.as_ref().map_or_else(|| phone::name(tab).to_string(), |v| format!("{}, {}", phone::name(tab), phone::spoken(tab, v)));
    let item = row()
        .key(tab_key(tab))
        .w_full()
        .min_h(form::target(if whole { TARGET + space::S4 } else { TARGET }))
        .gap(space::S12)
        .px(space::S8)
        .py(space::S8)
        .items_center()
        .radius(theme::radius::CONTROL)
        .role("button")
        .label(label)
        .child(icon(phone::glyph(tab), k.text_size(16.0)).color(theme::ink2()).shrink_by(0.0))
        .child(text(phone::name(tab)).font(k.text(BODY)).color(ink).wrap().grow(1.0).min_w(0.0))
        .children(value.map(|v| text(v).key(format!("settings-value-{tab}")).font(k.text(BODY)).color(theme::ink2()).shrink_by(0.0)))
        .children(whole.then(|| icon(&agenthail_ui::icons::CHEVRON_RIGHT, k.text_size(14.0)).color(theme::ink3()).shrink_by(0.0)))
        .on_press(move |s: &mut Prefs| {
            open_tab(s, tab);
            s.touch.open = true;
        });
    if chosen { item.fill(theme::selected()) } else { item.hover(theme::hover()) }
}

fn group(s: &Prefs, title: El, note: Option<El>, tabs: &[usize], whole: bool, k: &Kit) -> El {
    let title = parts::told(title.font(k.text(META)).color(theme::ink2()));
    let head = col().w_full().px(space::S8).pb(space::S4).gap(space::S4).child(title).children(note);
    col().w_full().gap(2.0).child(head).children(tabs.iter().map(|tab| tab_row(s, *tab, whole, k)))
}

fn list(s: &Prefs, whole: bool, under: f32, k: &Kit) -> El {
    let away = whole.then(|| standing::unreached(s, k)).flatten();
    let rest = (standing::paired(s) && standing::known(s)).then(|| {
        let words = format!("Other settings are changed in Agenthail on {}.", crate::pairing::here());
        col().w_full().px(space::S8).child(parts::wrapped(text(words).key("settings-elsewhere").font(k.text(META)).color(theme::ink2())))
    });
    let rows = col()
        .w_full()
        .gap(space::S24)
        .px(space::S8)
        .pt(space::S8)
        .pb(space::S16 + under)
        .child(group(s, text("This phone"), None, phone::own(), whole, k))
        .child(group(s, text(crate::pairing::here()).key("settings-whose"), away, &phone::computers(s), whole, k))
        .children(rest);
    beside::scrolls_in::<Prefs>(TAB_LIST, None, col().w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }), 0.0).child(rows)
}

fn page_of(s: &Prefs, page: El, k: &Kit) -> El {
    col().key(format!("settings-page-{}", s.tab)).w_full().grow(1.0).min_h(0.0).children(unfollowed(s, k)).child(parts::scroll(page).min_h(0.0))
}

fn title(s: &Prefs, k: &Kit) -> El {
    text(phone::title(s.tab)).key("settings-title").font(k.text(PAGE)).color(theme::ink()).truncate().grow(1.0).min_w(0.0)
}

fn stacked(s: &Prefs, page: El, shape: Shape, still: bool, k: &Kit) -> El {
    let [top, right, bottom, left] = shape.safe;
    let far = shape.size.0;
    let whole = || el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(theme::ground());
    let slide = s.touch.slide.as_ref();
    let first = col().w_full().h_full().pt(top).pl(left).pr(right).child(heading(true, k)).child(list(s, true, bottom, k)).children(cover(TAB_LIST, k));
    let first = if s.touch.open { first.inert().a11y_hidden() } else { first };
    let under = whole().key("settings-list").child(first);
    let under = match slide {
        Some(slide) => under.live_offset(slide.under.smooth_with(spring())),
        None => under,
    };
    let mut root = el().key("settings-panes").w_full().h_full().clip_soft(0.0).child(under);
    if s.touch.open {
        let bar = row().w_full().h(TARGET).pl(space::S4).pr(space::S4).items_center().child(bar_button("settings-back", &agenthail_ui::icons::CHEVRON_LEFT, "Back to Settings", k).on_press(back)).child(title(s, k)).child(done(k));
        let front = whole().key("settings-front").child(col().key("settings-main").w_full().h_full().pt(top).pl(left).pr(right).pb(shape.keyboard).child(bar).child(page_of(s, page, k)).children(cover("settings-scroll", k)));
        let front = swipe::sideways(front, move |s: &mut Prefs, d, tx| swiped(s, d, far, still, tx));
        root = root.child(match slide {
            Some(slide) => front.transition(Transition::none()).live_offset(slide.moving.smooth_with(spring())),
            None if still => front.transition(Transition::none()),
            None => {
                let motion: Anim = Spring::new(0.32, 0.0).into();
                front.transition(Transition::offset(far, 0.0)).transition_motion(motion, motion)
            }
        });
    }
    root.on_edge_drag(SwipeEdge::Left, EDGE_SWIPE, move |s: &mut Prefs, d: &mut Drag, tx: &mut Tx| swiped(s, d, far, still, tx))
}

pub fn side_width() -> f32 {
    (SIDE * crate::ui::text_size::now()).min(form::shape().size.0 * SIDE_MOST)
}

fn cover(list: &str, k: &Kit) -> Option<El> {
    beside::clock_cover::<Prefs>(beside::Under::list(list), 0.0, theme::ground(), k)
}

fn page_strip() -> Option<El> {
    beside::edge("settings-beside-clock", form::clock_column(), |_: &Prefs| beside::Under::list("settings-scroll"))
}

fn front(main: El) -> El {
    col().key("settings-front").min_w(0.0).min_h(0.0).child(main)
}

fn beside(s: &Prefs, page: El, shape: Shape, k: &Kit) -> El {
    let [top, right, bottom, left] = shape.safe;
    let side = col().key("settings-side").w(side_width() + left).shrink_by(0.0).h_full().pt(top).pl(left).fill(theme::paint().side).child(heading(false, k)).child(list(s, false, bottom, k));
    let clear = form::beside_holes(top, top + TARGET).1;
    let bar = row().w_full().h(TARGET).pl(parts::gutter()).pr(parts::gutter() - space::S12 + clear).items_center().child(title(s, k)).child(done(k));
    let content = col().key("settings-main").w_full().h_full().pt(top).pr(right).pb(shape.keyboard).fill(theme::ground()).child(bar).child(page_of(s, page, k)).children(page_strip());
    row().key("settings-panes").w_full().h_full().child(side).child(front(content).w(1.0).grow(1.0).h_full())
}

fn both_halves(s: &Prefs, page: El, shape: Shape, fold: Fold, k: &Kit) -> El {
    let [top, right, bottom, left] = shape.safe;
    let clear = form::beside_holes(top, top + TARGET).1;
    let bar = row().w_full().h(TARGET).pl(parts::gutter()).pr(parts::gutter() - space::S12 + clear).items_center().child(title(s, k)).child(done(k));
    let main = col().key("settings-main").w_full().h_full().clip_soft(0.0).child(bar).child(page_of(s, page, k)).children(page_strip());
    let side = col().key("settings-side").min_w(0.0).min_h(0.0).clip_soft(0.0).fill(theme::paint().side).child(heading(false, k));
    let root = if fold.across { col() } else { row() }.key("settings-panes").w_full().h_full().fill(theme::ground());
    if !fold.across {
        let side = side.w(fold.from).shrink_by(0.0).h_full().pt(top).pl(left).child(list(s, false, bottom, k));
        let crease = el().w(fold.to - fold.from).h_full().shrink_by(0.0);
        return root.child(side).child(crease).child(front(main.pt(top).pr(right).pb(shape.keyboard)).w(1.0).grow(1.0).h_full());
    }
    let above = fold.from.min(shape.size.1 - shape.keyboard);
    let below = shape.size.1 - fold.to - shape.keyboard;
    let main = front(main.pt(top).pl(left).pr(right)).w_full().h(above).shrink_by(0.0);
    let crease = el().w_full().h(fold.to - above).shrink_by(0.0);
    let side = side.w_full().pl(left).pr(right).child(list(s, false, if shape.keyboard > 0.0 { 0.0 } else { bottom }, k)).children(beside::edge("settings-tabs-beside-clock", form::clock_column(), |_: &Prefs| beside::Under::list(TAB_LIST)));
    let side = if below < LIST_LEAST { side.h(shape.size.1 - fold.to).shrink_by(0.0).inert().a11y_hidden() } else { side.h(1.0).grow(1.0).pb(shape.keyboard) };
    root.child(main).child(crease).child(side)
}

pub fn frame(s: &Prefs, cx: &Cx<Prefs>, page: El, k: &Kit) -> El {
    let shape = form::shape();
    let placed = |x: f32, (w, h): (f32, f32), panes: El| el().key("settings-narrow").w_full().h_full().fill(theme::ground()).child(el().key("settings-half").pin(Some(x), Some(0.0), None, None).w(w).h(h).child(panes));
    if shape.form != Form::Compact {
        let panes = match shape.fold {
            Some(fold) => both_halves(s, page, shape, fold, k),
            None => beside(s, page, shape, k),
        };
        return placed(0.0, shape.size, panes);
    }
    let (x, half) = shape.fold.map_or((0.0, shape), |fold| narrow::half(shape, fold));
    placed(x, half.size, stacked(s, page, half, cx.is_reduced_motion(), k))
}
