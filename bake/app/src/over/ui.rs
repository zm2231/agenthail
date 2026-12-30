use rune::{Color, Cx, El, Spring, TextStyle, col, el, icon, row, text};
use rune_kit::shell::{PaneMotion, SidebarToggle, SplitView, Toolbar};
use rune_kit::{Badge, BadgeVariant, Button, ButtonVariant, ControlSize, Keybind, KeybindVariant, Kit, KitCx, SegmentedControl};
use rune_theme_opencode::icons;


use agenthail_ui::form::{self, Form};
use agenthail_ui::page::Page;
use crate::over::next_need;
use crate::App;

pub use agenthail_ui::theme::{BODY, BODY_STRONG, CAPTION, META, PAGE, TITLE};

pub fn edge() -> Color {
    agenthail_ui::theme::paint().edge
}

pub fn strong(k: &Kit) -> Color {
    k.c.text_strong
}

pub fn base(k: &Kit) -> Color {
    k.c.text_base
}

pub fn weak(k: &Kit) -> Color {
    k.c.text_weak
}

pub fn rule(k: &Kit) -> Color {
    k.c.border_weak
}

pub fn avatar(name: &str, k: &Kit) -> El {
    crate::marks::monogram(name, k)
}

fn cut_to(word: &str, style: TextStyle, width: f32) -> String {
    let chars: Vec<char> = word.chars().collect();
    let mut n = chars.len();
    while n > 0 {
        let t: String = chars[..n].iter().collect::<String>() + "…";
        if rune::text::advance(&t, style) <= width {
            return t;
        }
        n -= 1;
    }
    "…".into()
}

type FitKey = (String, u64, u32, usize);

thread_local! {
    static FITTED: std::cell::RefCell<std::collections::HashMap<FitKey, (TextStyle, String)>> = std::cell::RefCell::default();
}

const KEPT_FITS: usize = 2048;

pub fn fit_lines(t: &str, style: TextStyle, width: f32, max: usize) -> String {
    let key = (t.to_string(), agenthail_ui::rows::hash(&style), width.to_bits(), max);
    if let Some(fit) = FITTED.with_borrow(|f| f.get(&key).filter(|(s, _)| *s == style).map(|(_, fit)| fit.clone())) {
        return fit;
    }
    let fit = fit_lines_now(t, style, width, max);
    FITTED.with_borrow_mut(|f| {
        if f.len() >= KEPT_FITS {
            f.clear();
        }
        f.insert(key, (style, fit.clone()));
    });
    fit
}

fn fit_lines_now(t: &str, style: TextStyle, width: f32, max: usize) -> String {
    let fits = |x: &str| rune::text::advance(x, style) <= width;
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for w in t.split_whitespace() {
        let next = if cur.is_empty() { w.to_string() } else { format!("{cur} {w}") };
        if fits(&next) {
            cur = next;
            continue;
        }
        if !cur.is_empty() {
            lines.push(std::mem::take(&mut cur));
            if lines.len() == max {
                let last = lines.pop().unwrap_or_default();
                lines.push(end_line(&last, style, width));
                return lines.join("\n");
            }
        }
        if fits(w) {
            cur = w.to_string();
        } else {
            lines.push(cut_to(w, style, width));
            return lines.join("\n");
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines.join("\n")
}

fn end_line(line: &str, style: TextStyle, width: f32) -> String {
    let mut words: Vec<&str> = line.split(' ').collect();
    while !words.is_empty() {
        let t = format!("{}…", words.join(" "));
        if rune::text::advance(&t, style) <= width {
            return t;
        }
        if words.len() == 1 {
            return cut_to(words[0], style, width);
        }
        words.pop();
    }
    "…".into()
}

pub fn fit_width(s: &App, key: &str) -> Option<f32> {
    s.chat().sizes.get(key).copied()
}

/// Keeps a size of pane `pane`'s, taken when its page was drawn. Whether it changed.
pub fn keep_width(s: &mut App, pane: crate::ui::chat_pane::Id, key: &str, v: f32) -> bool {
    let Some(pane) = s.chats.get_mut(pane) else { return false };
    let changed = pane.sizes.get(key).is_none_or(|w| (w - v).abs() > 0.5);
    if changed {
        pane.sizes.insert(key.to_string(), v);
    }
    changed
}

pub const TOOLBAR_TITLE_MIN: f32 = 96.0;
pub const CRUMB_MAX: f32 = 380.0;
const TOOLBAR_FADE: f32 = 16.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Room {
    Labels,
    Fewer,
    Icons,
}

pub fn toolbar_fade(k: &Kit) -> f32 {
    k.text_size(TOOLBAR_FADE).max(TOOLBAR_FADE)
}

pub fn room(s: &App, free: f32, measured: impl Fn(Room) -> String) -> Room {
    for room in [Room::Labels, Room::Fewer] {
        match fit_width(s, &measured(room)) {
            Some(w) if w > free => continue,
            _ => return room,
        }
    }
    Room::Icons
}

pub fn fitted(s: &App, key: &str, t: &str, width: Option<f32>, style: TextStyle, color: Color, lines: usize, k: &Kit) -> El {
    let body = match width {
        Some(w) if w > 8.0 => text(fit_lines(t, k.text(style), w - 1.0, lines)).font(k.text(style)).color(color),
        _ => text(t.to_string()).font(k.text(style)).color(color).wrap_anywhere().max_lines(lines),
    };
    measured(s, col().key(format!("fit-{key}")).w_full().min_w(0.0).shrink(), key.to_string()).child(body)
}

pub fn measured(s: &App, e: El, key: String) -> El {
    let pane = s.chat().id;
    e.on_layout(move |s: &mut App, r: [f32; 4]| {
        keep_width(s, pane, &key, r[2]);
    })
}

pub fn spacer() -> El {
    el().grow(1.0)
}

pub fn ghost_keys(keys: &[&str], k: &Kit) -> El {
    if agenthail_ui::form::touch() {
        return el().a11y_hidden();
    }
    Keybind::new(keys).variant(KeybindVariant::Ghost).build(k)
}

pub fn needs_color(_k: &Kit) -> Color {
    agenthail_ui::theme::you()
}

pub struct Step {
    pub yours: bool,
    pub working: bool,
    pub shipped: bool,
}

impl Step {
    pub fn of(s: &crate::App, w: &feed::derive::Work) -> Step {
        let working = w.assignee.as_deref().and_then(|a| s.ov.d.session(a)).is_some_and(|x| feed::derive::sessions::live(x, &s.ov.needs));
        Step { yours: s.ov.d.whose_move(w) == "You", working, shipped: w.state == "done" }
    }

    pub fn color(&self) -> Color {
        if self.yours {
            agenthail_ui::theme::you()
        } else if self.working {
            agenthail_ui::theme::working()
        } else if self.shipped {
            agenthail_ui::theme::pass()
        } else {
            agenthail_ui::theme::ink()
        }
    }
}

pub const STEPS: &str = "work-steps";
/// The narrowest a step's name can be and still be read.
const STEP_MIN: f32 = 56.0;

/// Every step with its name, which takes two lines or is cut where there are many. Too narrow for that, only the one it's
/// on is named.
pub fn stepper(s: &App, w: &feed::derive::Work, step: &Step, k: &Kit) -> El {
    let Some(at) = w.shown_step() else { return step_word(w, k) };
    let its = w.shown_steps();
    if its.is_default() {
        return steps(at, step, &its, None, k);
    }
    let cell = fit_width(s, STEPS).map(|width| width / its.count() as f32);
    let shown = if cell.is_some_and(|cell| cell < k.text_size(STEP_MIN)) { short_steps(&its, at, step, k) } else { steps(at, step, &its, cell, k) };
    measured(s, col().key(STEPS).w_full(), STEPS.into()).child(shown)
}

pub fn short_steps(its: &feed::derive::phase::Steps, at: usize, step: &Step, k: &Kit) -> El {
    let name = text(its.name(at).to_string()).font(k.text(BODY_STRONG)).color(agenthail_ui::theme::ink()).truncate().shrink().min_w(0.0);
    row().w_full().gap(12.0).items_center().child(super::work_row::phase_meter(Some(at), its.count(), step.color(), k)).child(name)
}

/// Whether every step's name has room in `cell` on a line of its own.
pub fn steps_fit(names: &feed::derive::phase::Steps, at: usize, cell: f32, k: &Kit) -> bool {
    names.names().enumerate().all(|(i, n)| rune::text::advance(n, k.text(if i == at { BODY_STRONG } else { META })) + 4.0 <= cell)
}

pub fn step_word(w: &feed::derive::Work, k: &Kit) -> El {
    text(w.step_word()).font(k.text(META)).color(weak(k))
}

/// `cell` is the room each has, where the names may need more.
pub fn steps(phase: usize, step: &Step, names: &feed::derive::phase::Steps, cell: Option<f32>, k: &Kit) -> El {
    let cell = cell.filter(|cell| !steps_fit(names, phase, *cell, k));
    let mut r = row().w_full().items_start();
    let dot_size = k.text_size(16.0);
    for (i, name) in names.names().enumerate() {
        let done = i < phase;
        let current = i == phase;
        let now = step.color();
        let dot = if done {
            row().size(dot_size, dot_size).radius(dot_size / 2.0).center().fill(agenthail_ui::theme::selected()).child(icon(&icons::CHECK_SMALL, k.text_size(12.0)).color(agenthail_ui::theme::ink2()))
        } else if current {
            row().size(dot_size, dot_size).radius(dot_size / 2.0).center().border(1.5, now).child(el().size(6.0, 6.0).radius(3.0).fill(now))
        } else {
            row().size(dot_size, dot_size).radius(dot_size / 2.0).center().border(1.0, agenthail_ui::theme::line())
        };
        let line_l = el().h(1.0).grow(1.0).fill(if i == 0 { Color::TRANSPARENT } else if done || current { agenthail_ui::theme::ink3() } else { agenthail_ui::theme::line() });
        let line_r = el().h(1.0).grow(1.0).fill(if i + 1 == names.count() { Color::TRANSPARENT } else if done { agenthail_ui::theme::ink3() } else { agenthail_ui::theme::line() });
        let font = k.text(if current { BODY_STRONG } else { META });
        let said = text(name.to_string()).font(font).color(if current { agenthail_ui::theme::ink() } else if done { agenthail_ui::theme::ink2() } else { agenthail_ui::theme::ink3() });
        let said = match cell {
            None => said,
            Some(cell) if name.split_whitespace().all(|word| rune::text::advance(word, font) + 4.0 <= cell) => said.max_w(cell - 4.0).align(rune::Align::Center).wrap().max_lines(2).help(name.to_string()),
            Some(cell) => said.max_w(cell - 4.0).truncate().help(name.to_string()),
        };
        let step = col()
            .grow(1.0)
            .w(1.0)
            .items_center()
            .gap(8.0)
            .child(row().w_full().items_center().child(line_l).child(dot).child(line_r))
            .child(said);
        r = r.child(step);
    }
    r
}

pub fn mini_shown(w: &feed::derive::Work) -> (Option<usize>, String) {
    (w.shown_step(), w.step_word())
}

pub fn section_head(title: &str, count: Option<usize>, trailing: Option<El>, k: &Kit) -> El {
    let mut r = row().w_full().items_center().gap(8.0).flex_wrap().child(text(title.to_string()).font(k.text(TITLE)).color(strong(k)));
    if let Some(n) = count {
        r = r.child(Badge::new(n.to_string()).variant(BadgeVariant::Subtle).build(k));
    }
    r = r.child(spacer());
    if let Some(t) = trailing {
        r = r.child(t);
    }
    r
}

fn start_session(project: Option<&str>) -> impl Fn(&mut App, &mut rune::Tx) + 'static {
    let project = project.map(str::to_string);
    move |s: &mut App, tx: &mut rune::Tx| {
        let prefill = match &project {
            Some(key) => crate::ui::new_session::project_prefill(s, key),
            None => crate::ui::new_session::Prefill::default(),
        };
        crate::ui::new_session::open(s, prefill, tx);
    }
}

pub fn new_session_button(project: Option<&str>, k: &Kit) -> El {
    Button::new("New chat")
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .icon(&icons::PLUS)
        .shortcut("⌘N")
        .on_press(start_session(project))
        .build(k)
}

pub fn new_session_icon(project: Option<&str>, k: &Kit) -> El {
    rune_kit::IconButton::new(&icons::PLUS)
        .variant(rune_kit::IconButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .label("New chat")
        .shortcut("⌘N")
        .on_press(start_session(project))
        .build(k)
        .key("new-session")
}

pub fn notice(message: &str, k: &Kit) -> El {
    let toast = rune_kit::Toast::new("notice", message.to_string()).icon(k, &icons::INFO).on_close(|s: &mut App| s.ov.notice = None).closable().build(k);
    col().absolute(0.0, 0.0).w_full().h_full().items_end().justify_end().padding(24.0).child(toast)
}

pub fn session_notice(message: &str, session: String, k: &Kit) -> El {
    let toast = rune_kit::Toast::new("notice", message.to_string()).icon(k, &icons::INFO).on_close(move |s: &mut App| crate::over::dismiss_window_notice(s, &session)).closable().build(k);
    col().absolute(0.0, 0.0).w_full().h_full().items_end().justify_end().padding(24.0).child(toast)
}

pub fn needs_button(s: &App, k: &Kit) -> Option<El> {
    if crate::shell::splits::drawing(s) {
        return None;
    }
    let n = crate::over::needs_count(s);
    if form::one_page() {
        return n.filter(|n| *n > 0).map(|n| needs_labelled(n.to_string(), true, k).label(feed::derive::text::needs_you(n)));
    }
    match n {
        Some(0) => None,
        Some(n) => Some(needs_labelled(feed::derive::text::needs_you(n), true, k)),
        None => Some(needs_labelled("Needs you".into(), false, k)),
    }
}

fn needs_labelled(label: String, counted: bool, k: &Kit) -> El {
    Button::new(label)
        .variant(ButtonVariant::Ghost)
        .icon(&icons::NOTIFICATIONS)
        .shortcut("⌘J")
        .help(if counted { "Next thing that needs you (⌘J)" } else { "Looking for what needs you on this computer (⌘J)" })
        .on_press(|s: &mut App, tx: &mut rune::Tx| next_need(s, tx))
        .build(k)
}

pub use feed::derive::text::short_title;

pub fn project_for(s: &App, x: &feed::catalog::Session) -> Option<String> {
    Some(x.project_key()).filter(|k| s.ov.d.project(k).is_some())
}

pub fn frame(cx: &mut Cx<App>, s: &App, sidebar: Option<El>, page: Page, main_kit: &Kit) -> El {
    if crate::shell::splits::drawing(s) {
        let k = cx.kit();
        return crate::shell::splits::pane(s, sidebar, page, &k);
    }
    if let Some(fold) = form::shape().fold {
        return crate::shell::narrow::half_open(cx, s, sidebar, page, fold, main_kit);
    }
    match form::now() {
        Form::Window => split(cx, s, sidebar, page, main_kit),
        Form::Wide => crate::shell::narrow::wide(cx, s, sidebar, page, main_kit),
        Form::Compact | Form::Medium => crate::shell::narrow::frame(cx, s, sidebar, page, main_kit),
    }
}

pub fn filter_wide(control: SegmentedControl) -> SegmentedControl {
    if form::compact() { control.width(Some(form::column() - 2.0 * form::gutter(0.0))) } else { control.fit() }
}

const FRAME: f32 = 8.0;
const BAR_BOTTOM: f32 = FRAME + form::TARGET;

pub fn split(cx: &mut Cx<App>, s: &App, sidebar: Option<El>, page: Page, main_kit: &Kit) -> El {
    let k = cx.kit();
    let Page { title, actions, body, detail } = page;
    let body = crate::shell::splits::measured(s, body);
    let (has_side, has_rail) = (sidebar.is_some(), detail.is_some());
    let motion = PaneMotion::new().spring(Spring::new(0.3, 0.0));
    let spring = motion.spring_for(&k, if has_side { s.ov.sidebar.width() } else { s.ov.inspector.width() });
    let (start, end) = form::beside_holes(0.0, form::shape().safe[0] + BAR_BOTTOM);
    let clear = (end - FRAME - crate::shell::rail::BAND_END).max(0.0);
    let (body, head) = match detail {
        Some(d) => {
            let docked = crate::shell::rail::dock(s, body, d, spring, clear, main_kit);
            (docked.row, Some(docked.head))
        }
        None => (body, None),
    };
    let gap = (clear > 0.0 && !(has_rail && s.ov.inspector.is_open())).then(|| el().w(clear).shrink_by(0.0));
    let toolbar = actions.into_iter().chain(head).chain(gap).fold(title.into_iter().fold(Toolbar::new(), Toolbar::leading), Toolbar::trailing);
    let mut v = SplitView::new(body);
    if let Some(sb) = sidebar {
        v = v.sidebar(&s.ov.sidebar, |s: &mut App| &mut s.ov.sidebar, sb).sidebar_toggle(SidebarToggle::new().size(ControlSize::Large).past_lights(16.0).edge(18.0).gap(4.0).in_header());
    } else {
        v = v.hide_sidebar_toggle();
    }
    let split = v
        .toolbar(toolbar)
        .titlebar_inset(cx.titlebar_inset().max(start))
        .frame_inset(FRAME)
        .toolbar_in_panel()
        .sidebar_padding(14.0, 10.0)
        .pane_motion(motion)
        .reduced_motion(cx.is_reduced_motion())
        .build(&k);
    let bar = (!form::touch()).then(|| crate::shell::status::bar(s, &k, main_kit));
    crate::shell::panes::window_measured(col().w_full().h_full().child(col().w_full().grow(1.0).min_h(0.0).child(split)).children(bar), has_side, has_rail, (s.ov.sidebar.is_open(), s.ov.inspector.is_open()))
}

pub fn crumb(parts: &[(&str, bool)], k: &Kit) -> El {
    crumb_within(parts, CRUMB_MAX, k)
}

pub fn crumb_within(parts: &[(&str, bool)], most: f32, k: &Kit) -> El {
    let (parts, most) = if form::one_page() { (&parts[parts.len().saturating_sub(1)..], f32::MAX) } else { (parts, most) };
    let mut r = row().gap(8.0).items_center().shrink().min_w(0.0);
    for (i, (p, strong_)) in parts.iter().enumerate() {
        if i > 0 {
            r = r.child(text("/".to_string()).font(k.text(BODY)).color(weak(k)));
        }
        r = r.child(text(p.to_string()).font(k.text(if *strong_ { BODY_STRONG } else { BODY })).color(if *strong_ { strong(k) } else { weak(k) }).truncate().max_w(most).shrink().min_w(0.0));
    }
    r
}

#[cfg(test)]
#[path = "fit_tests.rs"]
mod fit_tests;
