use std::time::Instant;

use agenthail_ui::form::{self, Fold, Shape, TARGET};
use agenthail_ui::theme::{self, BODY, META, PAGE, space};
use rune::{Anim, Cx, Drag, El, Live, Phase, ScrollSpec, Spring, SwipeEdge, Transition, Tx, col, el, icon, row, text};
use rune_kit::Kit;

use super::{Prefs, TAB_LIST, WINDOW, accounts, devices, open_tab, parts, phone, standing, tab_key, unfollowed};
use super::parts::Blocks;
use super::phone::messages::Form;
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
    s.handoffs.shown.page = None;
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
    let beside = matches!(form::now(), form::Form::Medium | form::Form::Wide);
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
            // As for a page in the main window.
            s.wake.until(tx, at);
            tx.live_only();
        }
    }
}

fn back(s: &mut Prefs) {
    if phone::messages::back(s) {
        return;
    }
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
            s.handoffs.shown.page = None;
            s.touch.open = true;
        });
    if chosen { item.fill(theme::selected()) } else { item.hover(theme::hover()) }
}

fn group(s: &Prefs, title: El, tabs: &[usize], whole: bool, k: &Kit) -> El {
    let title = parts::told(title.font(k.text(META)).color(theme::ink2()));
    let head = col().w_full().px(space::S8).pb(space::S4).gap(space::S4).child(title);
    col().w_full().gap(2.0).child(head).children(tabs.iter().map(|tab| tab_row(s, *tab, whole, k)))
}

fn list(s: &Prefs, whole: bool, under: f32, k: &Kit) -> El {
    let whose = whole.then(|| standing::unreached(s, k)).flatten().unwrap_or_else(|| text(crate::pairing::here()).key("settings-whose"));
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
        .child(beside::head(TAB_LIST, space::S8, group(s, text("This phone"), phone::own(), whole, k)))
        .child(group(s, whose, &phone::computers(s), whole, k))
        .children(rest);
    beside::scrolls_headed_in::<Prefs>(TAB_LIST, col().w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }), 0.0).child(rows)
}

struct Shown {
    page: Blocks,
    form: Option<Form>,
}

fn form_page(s: &Prefs, form: Form, clear: f32, under: f32, k: &Kit) -> [El; 2] {
    let name = text(form.title).key("settings-form-title").font(k.text(PAGE)).color(theme::ink()).truncate().grow(1.0).min_w(0.0);
    let bar = row().w_full().h(TARGET).pl(space::S4).pr(parts::gutter() - space::S12 + clear).shrink_by(0.0).items_center().child(bar_button("settings-form-back", &agenthail_ui::icons::CHEVRON_LEFT, "Back to Messages", k).on_press(back)).child(name).child(done(k));
    let under = if form::shape().keyboard > 0.0 { 0.0 } else { under };
    let foot = col().key("settings-form-foot");
    let foot = if form::beside_clock() > 0.0 { foot.w(form::column() + form::beside_clock()) } else { foot.w_full() };
    let body = col().key("settings-page-form").w_full().grow(1.0).min_h(0.0).children(unfollowed(s, k)).child(parts::scroll_as("settings-form-scroll", false, form.body).min_h(0.0)).child(foot.shrink_by(0.0).pb(under).child(form.foot));
    [bar, body]
}

fn wide_page(s: &Prefs, shown: Shown, clear: f32, under: f32, k: &Kit) -> [El; 2] {
    match shown.form {
        Some(form) => form_page(s, form, clear, under, k),
        None => {
            let bar = row().w_full().h(TARGET).pl(parts::gutter()).pr(parts::gutter() - space::S12 + clear).items_center().child(title(s, k)).child(done(k));
            [bar, page_of(s, shown.page, k)]
        }
    }
}

fn page_of(s: &Prefs, page: Blocks, k: &Kit) -> El {
    let (pinned, headed) = if form::beside_clock() > 0.0 { (None, standing::told(s, k)) } else { (standing::line(s, k), None) };
    col().key(format!("settings-page-{}", s.tab)).w_full().grow(1.0).min_h(0.0).children(pinned).child(parts::blocks(headed, page).min_h(0.0))
}

fn title(s: &Prefs, k: &Kit) -> El {
    text(phone::title(s.tab)).key("settings-title").font(k.text(PAGE)).color(theme::ink()).truncate().grow(1.0).min_w(0.0)
}

fn stacked(s: &Prefs, shown: Shown, shape: Shape, still: bool, k: &Kit) -> El {
    let [top, right, bottom, left] = shape.safe;
    let far = shape.size.0;
    let whole = || el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(theme::ground());
    let slide = s.touch.slide.as_ref();
    let trails = |layer: El| match slide {
        Some(slide) => layer.live_offset(slide.under.smooth_with(spring())),
        None => layer,
    };
    let leads = |layer: El| {
        let layer = swipe::sideways(layer, move |s: &mut Prefs, d, tx| swiped(s, d, far, still, tx));
        match slide {
            Some(slide) => layer.transition(Transition::none()).live_offset(slide.moving.smooth_with(spring())),
            None if still => layer.transition(Transition::none()),
            None => {
                let motion: Anim = Spring::new(0.32, 0.0).into();
                layer.transition(Transition::offset(far, 0.0)).transition_motion(motion, motion)
            }
        }
    };
    let hidden = |layer: El, behind: bool| if behind { layer.inert().a11y_hidden() } else { layer };
    let formed = shown.form.is_some();
    let first = col().w_full().h_full().pt(top).pl(left).pr(right).child(heading(true, k)).child(list(s, true, bottom, k)).children(cover(TAB_LIST, k));
    let under = whole().key("settings-list").child(hidden(first, s.touch.open));
    let mut root = el().key("settings-panes").w_full().h_full().clip_soft(0.0).child(if formed { under } else { trails(under) });
    if s.touch.open {
        let bar = row().w_full().h(TARGET).pl(space::S4).pr(space::S4).items_center().child(bar_button("settings-back", &agenthail_ui::icons::CHEVRON_LEFT, "Back to Settings", k).on_press(back)).child(title(s, k)).child(done(k));
        let main = col().key("settings-main").w_full().h_full().pt(top).pl(left).pr(right).pb(shape.keyboard).child(bar).child(page_of(s, shown.page, k)).children(cover("settings-scroll", k));
        let front = whole().key("settings-front").child(hidden(main, formed));
        root = root.child(if formed { trails(front) } else { leads(front) });
        if let Some(form) = shown.form {
            let [bar, body] = form_page(s, form, 0.0, bottom, k);
            let main = col().w_full().h_full().pt(top).pl(left).pr(right).pb(shape.keyboard).child(bar).child(body).children(cover("settings-form-scroll", k));
            root = root.child(leads(whole().key("settings-form").child(main)));
        }
    }
    root.on_edge_drag(SwipeEdge::Left, EDGE_SWIPE, move |s: &mut Prefs, d: &mut Drag, tx: &mut Tx| swiped(s, d, far, still, tx))
}

pub fn side_width() -> f32 {
    (SIDE * crate::ui::text_size::now()).min(form::shape().size.0 * SIDE_MOST)
}

fn cover(list: &str, k: &Kit) -> Option<El> {
    beside::clock_cover::<Prefs>(beside::Under::list(list), 0.0, theme::ground(), k)
}

fn page_strip(formed: bool) -> Option<El> {
    beside::edge("settings-beside-clock", form::clock_column(), move |_: &Prefs| beside::Under::list(if formed { "settings-form-scroll" } else { "settings-scroll" }))
}

fn front(main: El) -> El {
    col().key("settings-front").min_w(0.0).min_h(0.0).child(main)
}

fn beside(s: &Prefs, shown: Shown, shape: Shape, k: &Kit) -> El {
    let [top, right, bottom, left] = shape.safe;
    let side = col().key("settings-side").w(side_width() + left).shrink_by(0.0).h_full().pt(top).pl(left).fill(theme::paint().side).child(heading(false, k)).child(list(s, false, bottom, k));
    let clear = form::beside_holes(top, top + TARGET).1;
    let formed = shown.form.is_some();
    let pane = wide_page(s, shown, clear, bottom, k);
    let content = col().key("settings-main").w_full().h_full().pt(top).pr(right).pb(shape.keyboard).fill(theme::ground()).children(pane).children(page_strip(formed));
    row().key("settings-panes").w_full().h_full().child(side).child(front(content).w(1.0).grow(1.0).h_full())
}

fn both_halves(s: &Prefs, shown: Shown, shape: Shape, fold: Fold, k: &Kit) -> El {
    let [top, right, bottom, left] = shape.safe;
    let clear = form::beside_holes(top, top + TARGET).1;
    let formed = shown.form.is_some();
    let pane = wide_page(s, shown, clear, if fold.across { 0.0 } else { bottom }, k);
    let main = col().key("settings-main").w_full().h_full().clip_soft(0.0).children(pane).children(page_strip(formed));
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

pub fn frame(s: &Prefs, cx: &Cx<Prefs>, page: Blocks, form: Option<Form>, k: &Kit) -> El {
    let shape = form::shape();
    let shown = Shown { page, form };
    let placed = |x: f32, (w, h): (f32, f32), panes: El| el().key("settings-narrow").w_full().h_full().fill(theme::ground()).child(el().key("settings-half").pin(Some(x), Some(0.0), None, None).w(w).h(h).child(panes));
    if shape.form != form::Form::Compact {
        let panes = match shape.fold {
            Some(fold) => both_halves(s, shown, shape, fold, k),
            None => beside(s, shown, shape, k),
        };
        return placed(0.0, shape.size, panes);
    }
    let (x, half) = shape.fold.map_or((0.0, shape), |fold| narrow::half(shape, fold));
    placed(x, half.size, stacked(s, shown, half, cx.is_reduced_motion(), k))
}
