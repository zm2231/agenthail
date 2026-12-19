use rune::{Color, Cx, El, Icon, Spring, TextStyle, col, el, icon, row, text};
use rune_kit::shell::{PaneMotion, SidebarToggle, SplitView, Toolbar};
use rune_kit::{Badge, BadgeVariant, Button, ButtonVariant, ControlSize, Keybind, KeybindVariant, Kit, KitCx};
use feed::derive::sessions::live;
use rune_theme_opencode::icons;

use feed::derive::needs::is_new;

use crate::over::rows::Part;
use crate::over::{Group, Happened, Need, NeedKind, PHASES, Target};
use crate::over::{go, next_need, open_target};
use crate::{App, Screen};

pub use crate::theme::{BODY, BODY_STRONG, CAPTION, META, PAGE, TITLE};

pub fn edge() -> Color {
    crate::theme::paint().edge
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
    let key = (t.to_string(), crate::over::rows::hash(&style), width.to_bits(), max);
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
    s.ov.widths.get(key).copied()
}

pub fn keep_width(s: &mut App, key: &str, v: f32) {
    if s.ov.widths.get(key).is_none_or(|w| (w - v).abs() > 0.5) {
        s.ov.widths.insert(key.to_string(), v);
    }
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

pub fn fitted(key: &str, t: &str, width: Option<f32>, style: TextStyle, color: Color, lines: usize, k: &Kit) -> El {
    let body = match width {
        Some(w) if w > 8.0 => text(fit_lines(t, k.text(style), w - 1.0, lines)).font(k.text(style)).color(color),
        _ => text(t.to_string()).font(k.text(style)).color(color).wrap_anywhere().max_lines(lines),
    };
    measured(col().key(format!("fit-{key}")).w_full().min_w(0.0).shrink(), key.to_string()).child(body)
}

pub fn measured(e: El, key: String) -> El {
    e.on_layout(move |s: &mut App, r: [f32; 4]| {
        if s.ov.widths.get(&key).is_none_or(|w| (w - r[2]).abs() > 0.5) {
            s.ov.widths.insert(key.clone(), r[2]);
        }
    })
}

pub fn spacer() -> El {
    el().grow(1.0)
}

pub fn label(value: &str, k: &Kit) -> El {
    text(value.to_string()).font(k.text(TITLE)).color(strong(k))
}

pub fn ghost_keys(keys: &[&str], k: &Kit) -> El {
    Keybind::new(keys).variant(KeybindVariant::Ghost).build(k)
}

pub fn kind_color(kind: NeedKind, k: &Kit) -> Color {
    let c = &k.c;
    match kind {
        NeedKind::Question | NeedKind::Waiting | NeedKind::Approval | NeedKind::Stopped | NeedKind::Check => c.warning.icon,
        NeedKind::CiFailing => c.danger.icon,
        NeedKind::Parked => c.text_weak,
    }
}

pub fn needs_color(_k: &Kit) -> Color {
    crate::theme::you()
}

pub fn kind_icon(kind: NeedKind) -> &'static Icon {
    match kind {
        NeedKind::Question => &icons::SPEECH_BUBBLE,
        NeedKind::Waiting => &crate::icons::HAND,
        NeedKind::Approval => &icons::CIRCLE_CHECK,
        NeedKind::Stopped => &icons::WARNING,
        NeedKind::Check => &icons::CHECKLIST,
        NeedKind::CiFailing => &icons::WARNING,
        NeedKind::Parked => &crate::icons::CLOCK,
    }
}

pub fn pill(glyph: &'static Icon, value: &str, color: Color, k: &Kit) -> El {
    row()
        .gap(5.0)
        .items_center()
        .px(8.0)
        .py(3.0)
        .radius(6.0)
        .fill(color.alpha(0.13))
        .child(icon(glyph, k.text_size(12.0)).color(color))
        .child(text(value.to_string()).font(k.text(META)).color(color))
}

pub fn need_pill(n: &Need, k: &Kit) -> El {
    pill(kind_icon(n.kind), &n.wanted(), kind_color(n.kind, k), k)
}

pub fn chip(glyph: &'static Icon, value: &str, k: &Kit) -> El {
    row()
        .gap(6.0)
        .items_center()
        .px(9.0)
        .py(4.0)
        .radius(7.0)
        .fill(k.c.surface_base)
        .border(1.0, if crate::theme::paint().dark { edge() } else { crate::theme::line() })
        .child(icon(glyph, k.text_size(13.0)).color(k.c.icon_base))
        .child(text(value.to_string()).font(k.text(META)).color(base(k)))
}

pub fn id_label(id: &str, k: &Kit) -> El {
    text(id.to_string()).font(k.text(META)).color(weak(k))
}

pub fn happened_style(kind: Happened, k: &Kit) -> (&'static Icon, Color) {
    let c = &k.c;
    match kind {
        Happened::Shipped => (&icons::CIRCLE_CHECK, c.success.icon),
        Happened::Waiting => (&icons::CHECKLIST, c.warning.icon),
        Happened::Failed => (&icons::CIRCLE_X, c.danger.icon),
        Happened::Moved => (&icons::ARROW_RIGHT, c.info.icon),
        Happened::Said => (&icons::SPEECH_BUBBLE, c.icon_base),
    }
}

pub fn stepper(w: &feed::derive::Work, k: &Kit) -> El {
    match feed::derive::phase::shown_step(&w.phase, &w.state) {
        Some(phase) => steps(phase, &w.steps, k),
        None => step_word(w, k),
    }
}

pub fn step_word(w: &feed::derive::Work, k: &Kit) -> El {
    text(feed::derive::phase::step_word(&w.phase, &w.state, &w.steps)).font(k.text(META)).color(weak(k))
}

fn steps(phase: usize, names: &feed::derive::phase::Steps, k: &Kit) -> El {
    let mut r = row().w_full().items_start();
    for (i, name) in names.names().enumerate() {
        let done = i < phase;
        let current = i == phase;
        let you = current && i == 4;
        let accent = if you { k.c.warning.icon } else { k.c.text_accent };
        let dot = if done {
            row().size(k.text_size(20.0), k.text_size(20.0)).radius(k.text_size(10.0)).center().fill(k.c.success.icon.alpha(0.18)).child(icon(&icons::CHECK_SMALL, k.text_size(14.0)).color(k.c.success.icon))
        } else if current {
            row().size(k.text_size(20.0), k.text_size(20.0)).radius(k.text_size(10.0)).center().fill(accent.alpha(0.18)).border(1.5, accent).child(el().size(8.0, 8.0).radius(4.0).fill(accent))
        } else {
            row().size(k.text_size(20.0), k.text_size(20.0)).radius(k.text_size(10.0)).center().border(1.5, k.c.border_base)
        };
        let line_l = el().h(1.5).grow(1.0).fill(if i == 0 { Color::TRANSPARENT } else if done || current { k.c.success.icon.alpha(0.5) } else { k.c.border_base });
        let line_r = el().h(1.5).grow(1.0).fill(if i + 1 == PHASES.len() { Color::TRANSPARENT } else if done { k.c.success.icon.alpha(0.5) } else { k.c.border_base });
        let step = col()
            .grow(1.0)
            .w(1.0)
            .items_center()
            .gap(7.0)
            .child(row().w_full().items_center().child(line_l).child(dot).child(line_r))
            .child(text(name.to_string()).font(k.text(if current { META } else { META })).color(if current { strong(k) } else if done { base(k) } else { weak(k) }));
        r = r.child(step);
    }
    r
}

pub fn mini_shown(w: &feed::derive::Work) -> (Option<usize>, String) {
    match feed::derive::phase::shown_step(&w.phase, &w.state) {
        Some(phase) => (Some(phase), w.steps.name(phase).to_string()),
        None => (None, feed::derive::phase::step_word(&w.phase, &w.state, &w.steps)),
    }
}

pub fn mini_phase(phase: Option<usize>, label: &str, k: &Kit) -> El {
    let Some(phase) = phase else { return text(label.to_string()).font(k.text(META)).color(weak(k)) };
    let mut r = row().gap(3.0).items_center();
    for i in 0..PHASES.len() {
        let color = if i < phase {
            k.c.success.icon
        } else if i == phase {
            if i == 4 { k.c.warning.icon } else { k.c.text_accent }
        } else {
            k.c.border_base
        };
        r = r.child(el().size(if i == phase { 14.0 } else { 8.0 }, 4.0).radius(2.0).fill(color));
    }
    r.child(text(label.to_string()).font(k.text(META)).color(weak(k)).ml(6.0))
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

pub fn section_note(note: impl Into<String>, k: &Kit) -> El {
    text(note.into()).font(k.text(META)).color(weak(k)).wrap().shrink().min_w(0.0)
}

pub fn card(content: El) -> El {
    col().w_full().radius(crate::theme::radius::CARD).fill(crate::theme::raised()).child(content)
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
    Button::new("New session")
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
        .label("New session")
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

pub fn need_part<'a>(s: &'a App, n: &'a Need, focused: bool, k: &'a Kit, main_kit: &'a Kit) -> Part<'a> {
    let who = if matches!(n.target, Target::Session(_)) || !n.host.is_empty() { format!("{} · {}", feed::derive::on_host(&short_title(&n.who, 24), &n.host), s.ov.d.ago(&n.at)) } else { s.ov.d.ago(&n.at) };
    let fit = format!("need-{}", n.title);
    let width = fit_width(s, &fit);
    let acts = crate::over::need_acts::Acts::of(s, n);
    let extras = crate::over::need_acts::Extras::of(s, n);
    let shows = crate::over::rows::hash(&((n.kind, n.questions), &n.project, &who, n.avatar_name(), &n.label, &n.title, width.map(f32::to_bits), focused, &n.target, &acts, &extras));
    let row_id = format!("need-{}", crate::over::rows::target_id(&n.target));
    let in_focus = focused && crate::over::need_acts::focus_answers(s).is_some();
    let draw = move |row_id: String| {
        let t = n.target.clone();
        let tag = format!("need-row-{}", crate::over::rows::target_id(&n.target));
        let buttons = extras.buttons(s, n, ControlSize::Small, &tag, acts.build(s, n, true, k), k);
        let r = row()
            .w_full()
            .items_center()
            .gap(16.0)
            .px(16.0)
            .py(13.0)
            .radius(10.0)
            .child(need_info(n, &who, &fit, width, extras.details(k), k))
            .child(buttons)
            .on_press(move |s: &mut App| {
                if let Some(at) = s.ov.needs.iter().position(|n| n.target == t) {
                    s.ov.need_ix = at;
                }
                open_target(s, &t);
            });
        let r = if focused { r.fill(k.c.surface_raised_hover) } else { r.hover(k.c.surface_raised_hover) };
        match crate::over::need_acts::panel(s, n, &tag, k, main_kit).filter(|_| !in_focus) {
            Some(p) => col().key(row_id).w_full().gap(10.0).child(r).child(col().w_full().px(16.0).pb(10.0).child(p)),
            None => r.key(row_id),
        }
    };
    let open = crate::over::need_acts::backing(s, n).is_some_and(|d| s.ov.inbox.open.as_deref() == Some(d.id().as_str())) && !in_focus;
    if open { Part::always(row_id.clone(), move || draw(row_id.clone())) } else { Part::row(row_id.clone(), shows, move || draw(row_id.clone())) }
}

fn need_info(n: &Need, who: &str, fit: &str, width: Option<f32>, details: Option<El>, k: &Kit) -> El {
    let mut meta = row().gap(8.0).items_center().child(need_pill(n, k)).child(text(n.project.clone()).font(k.text(META)).color(base(k)));
    meta = meta.child(text(who.to_string()).font(k.text(META)).color(weak(k)));
    if let Some(l) = &n.label {
        meta = meta.child(id_label(l, k));
    }
    let mut body = col().grow(1.0).shrink().min_w(0.0).gap(6.0).child(fitted(fit, &n.title, width, BODY_STRONG, strong(k), 2, k)).child(meta);
    if let Some(d) = details {
        body = body.child(d);
    }
    row().grow(1.0).shrink().min_w(0.0).items_center().gap(16.0).child(avatar(n.avatar_name(), k)).child(body)
}

pub fn group_head(g: Group, n: Option<usize>, k: &Kit) -> El {
    let color = if g == Group::Holding { needs_color(k) } else { weak(k) };
    let head = row().w_full().gap(8.0).items_center().px(10.0).pt(8.0).pb(2.0).child(text(g.label().to_string()).font(k.text(BODY_STRONG)).color(color));
    match n {
        Some(n) => head.child(text(n.to_string()).font(k.text(META)).color(weak(k))),
        None => head,
    }
}

pub fn new_divider(key: String, k: &Kit) -> El {
    let line = || el().h(1.0).grow(1.0).fill(k.c.text_accent.alpha(0.4));
    row().key(key).w_full().gap(8.0).items_center().px(10.0).py(4.0).child(line()).child(text("New since you looked".to_string()).font(k.text(CAPTION)).color(weak(k))).child(line())
}

pub enum Slot<'a> {
    Head(Group, usize),
    Need(usize, &'a Need),
    Divider,
}

pub fn need_slots<'a>(needs: &'a [Need], looked: Option<&str>, per_group: usize) -> Vec<Slot<'a>> {
    let mut out = Vec::new();
    for g in crate::over::GROUPS {
        let rows: Vec<(usize, &Need)> = needs.iter().enumerate().filter(|(_, n)| n.group == g).take(per_group).collect();
        if rows.is_empty() {
            continue;
        }
        out.push(Slot::Head(g, needs.iter().filter(|n| n.group == g).count()));
        let fresh = rows.iter().take_while(|(_, n)| is_new(&n.at, looked)).count();
        for (j, (i, n)) in rows.into_iter().enumerate() {
            out.push(Slot::Need(i, n));
            if j + 1 == fresh {
                out.push(Slot::Divider);
            }
        }
    }
    out
}

pub fn needs_list(s: &App, k: &Kit, main_kit: &Kit) -> El {
    needs_part(s, k, main_kit).el()
}

pub fn needs_part<'a>(s: &'a App, k: &'a Kit, main_kit: &'a Kit) -> Part<'a> {
    let parts: Vec<Part<'a>> = need_slots(&s.ov.needs, s.ov.looked_now.as_deref(), usize::MAX)
        .into_iter()
        .enumerate()
        .map(|(si, slot)| match slot {
            Slot::Head(g, count) => {
                let count = s.ov.needs_count().map(|_| count);
                Part::row(format!("needs-group-{si}"), (g, count), move || group_head(g, count, k).key(format!("needs-group-{si}")))
            }
            Slot::Divider => Part::row(format!("needs-new-{si}"), (), move || new_divider(format!("needs-new-{si}"), k)),
            Slot::Need(i, n) => need_part(s, n, i == s.ov.need_ix, k, main_kit),
        })
        .collect();
    Part::group("needs-list", crate::over::rows::version((), &parts), move || {
        let mut c = col().w_full().gap(2.0).padding(6.0);
        for p in parts {
            c = c.child(p.el());
        }
        card(c)
    })
}

pub fn needs_button(s: &App, k: &Kit) -> El {
    let n = s.ov.needs_count();
    needs_labelled(n.map_or_else(|| "Needs you".into(), |n| format!("{n} need you")), n.is_some(), k)
}

pub fn needs_count_button(s: &App, k: &Kit) -> El {
    let n = s.ov.needs_count();
    needs_labelled(n.map_or_else(|| "…".into(), |n| n.to_string()), n.is_some(), k)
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

pub fn strip(s: &App, current: Option<&str>, k: &Kit) -> El {
    let mut r = row().gap(4.0).items_center().flex_wrap();
    let mut ids: Vec<String> = s.ov.hands_on.clone();
    if let Some(c) = current.filter(|c| !ids.iter().any(|x| x == c)) {
        ids.push(c.to_string());
    }
    for (i, id) in ids.iter().enumerate() {
        let Some(x) = s.ov.d.session(id) else { continue };
        let on = current == Some(id.as_str());
        let busy = live(x, &s.ov.needs);
        let project = x.project_name();
        let title = short_title(&s.ov.d.title(x), 18);
        let keyed = i < s.ov.hands_on.len();
        let shows = (i, id, on, busy, &project, &title, keyed);
        r = r.child(crate::over::rows::memo(format!("tab-{id}"), shows, || {
            let id2 = id.clone();
            let mut tab = row()
                .key(format!("tab-{id}"))
                .gap(crate::theme::space::S8)
                .items_center()
                .px(crate::theme::space::S8)
                .py(crate::theme::space::S4)
                .radius(crate::theme::radius::CONTROL)
                .max_w(176.0)
                .child(avatar(&project, k))
                .child(text(title.clone()).font(k.text(META)).color(if on { strong(k) } else { base(k) }).truncate().shrink())
                .on_press(move |s: &mut App| crate::over::open_session(s, &id2));
            if busy {
                tab = tab.child(crate::marks::glyph(crate::marks::Mark::Working, k));
            }
            if keyed {
                tab = tab.child(ghost_keys(&[format!("⌘{}", i + 1).as_str()], k));
            } else {
                tab = tab.child(text("viewing".to_string()).font(k.text(META)).color(weak(k)));
            }
            if on { tab.fill(k.c.surface_raised_hover).border(1.0, edge()) } else { tab.hover(k.c.surface_raised_hover) }
        }));
    }
    r
}

pub use feed::derive::text::short_title;

pub fn project_for(s: &App, x: &feed::catalog::Session) -> Option<String> {
    Some(x.project_key()).filter(|k| s.ov.d.project(k).is_some())
}

pub fn frame(cx: &mut Cx<App>, s: &App, sidebar: Option<El>, main: El, inspector: Option<El>, toolbar: Toolbar, main_kit: &Kit) -> El {
    let k = cx.kit();
    let shown = crate::shell::panes::Shown::Main(sidebar.is_some(), inspector.is_some());
    let mut v = SplitView::new(main);
    if let Some(sb) = sidebar {
        v = v.sidebar(&s.ov.sidebar, |s: &mut App| &mut s.ov.sidebar, sb).sidebar_toggle(SidebarToggle::new().size(ControlSize::Large).past_lights(16.0).edge(18.0).gap(4.0).in_header());
    } else {
        v = v.hide_sidebar_toggle();
    }
    if let Some(i) = inspector {
        v = v.inspector(&s.ov.inspector, |s: &mut App| &mut s.ov.inspector, i);
    }
    let split = v
        .toolbar(toolbar)
        .titlebar_inset(cx.titlebar_inset())
        .frame_inset(8.0)
        .toolbar_in_panel()
        .sidebar_padding(14.0, 10.0)
        .pane_motion(PaneMotion::new().spring(Spring::new(0.3, 0.0)))
        .reduced_motion(cx.is_reduced_motion())
        .build(&k);
    crate::shell::panes::window_measured(col().w_full().h_full().child(col().w_full().grow(1.0).min_h(0.0).child(split)).child(crate::shell::status::bar(s, &k, main_kit)), shown)
}

pub struct Bar<'a> {
    pub leading: Part<'a>,
    pub center: Option<Part<'a>>,
    pub trailing: Part<'a>,
}

pub struct Panes<'a> {
    pub sidebar: Option<Part<'a>>,
    pub main: Part<'a>,
    pub inspector: Option<Part<'a>>,
}

pub fn frame_now<'a>(cx: &mut Cx<App>, s: &'a App, Panes { sidebar, main, inspector }: Panes<'a>, bar: Bar<'a>, k: &'a Kit, main_kit: &'a Kit) -> El {
    let inset = cx.titlebar_inset();
    let reduced = cx.is_reduced_motion();
    let status = crate::shell::status::part(s, k, main_kit);
    let panes = format!("{:?}{:?}", s.ov.now_side, s.ov.now_rail);
    let shown = crate::shell::panes::Shown::Now(sidebar.is_some(), inspector.is_some());
    let parts = [Some(&main), sidebar.as_ref(), inspector.as_ref(), Some(&bar.leading), bar.center.as_ref(), Some(&bar.trailing), Some(&status)];
    let shape: Vec<bool> = parts.iter().map(Option::is_some).collect();
    let v = crate::over::rows::version((inset.to_bits(), reduced, &panes, shape), parts.into_iter().flatten());
    Part::group("now-frame", v, move || {
        let mut v = SplitView::new(main.el());
        if let Some(sb) = sidebar {
            v = v.sidebar(&s.ov.now_side, |s: &mut App| &mut s.ov.now_side, sb.el()).sidebar_toggle(SidebarToggle::new().size(ControlSize::Large).past_lights(16.0).edge(18.0).gap(4.0).in_header());
        } else {
            v = v.hide_sidebar_toggle();
        }
        if let Some(i) = inspector {
            v = v.inspector(&s.ov.now_rail, |s: &mut App| &mut s.ov.now_rail, i.el());
        }
        let mut t = Toolbar::new().leading(bar.leading.el()).trailing(bar.trailing.el());
        if let Some(c) = bar.center {
            t = t.center(c.el());
        }
        let split = v
            .toolbar(t)
            .titlebar_inset(inset)
            .frame_inset(8.0)
            .toolbar_in_panel()
            .sidebar_padding(14.0, 10.0)
            .pane_motion(PaneMotion::new().spring(Spring::new(0.3, 0.0)))
            .reduced_motion(reduced)
            .build(k);
        crate::shell::panes::window_measured(col().w_full().h_full().child(col().w_full().grow(1.0).min_h(0.0).child(split)).child(status.el()), shown)
    })
    .el()
}

pub fn pane_strip(i: usize, glyph: &'static Icon, count: Option<(usize, Color)>, k: &Kit) -> El {
    let name = crate::over::layout::PANES[i];
    let (len, line) = (k.text_size(140.0), k.text_size(16.0));
    let label = el().w(line).h(len).child(text(name.to_string()).font(k.text(META)).color(base(k)).w(len).h(line).absolute((line - len) / 2.0, (len - line) / 2.0).rotate(std::f32::consts::FRAC_PI_2));
    let mut c = col()
        .key(format!("strip-{i}"))
        .w(40.0)
        .h_full()
        .items_center()
        .gap(10.0)
        .pt(14.0)
        .radius(10.0)
        .fill(k.c.surface_base)
        .border(1.0, edge())
        .hover(k.c.surface_raised_hover)
        .on_press(move |s: &mut App| crate::over::layout::expand_pane(s, i))
        .child(icon(glyph, k.text_size(15.0)).color(k.c.icon_base));
    if let Some((n, color)) = count {
        c = c.child(row().min_w(k.text_size(20.0)).h(k.text_size(18.0)).px(5.0).radius(k.text_size(9.0)).center().fill(color.alpha(0.18)).child(text(n.to_string()).font(k.text(CAPTION)).color(color)));
    }
    c.child(label).child(spacer()).child(ghost_keys(&[format!("⌥⌘{}", i + 1).as_str()], k).pb(12.0))
}

pub fn pane_head_part<'a>(s: &App, i: usize, title: &'a str, k: &'a Kit) -> Part<'a> {
    let focused = s.ov.now_focus.map(|(f, _)| f) == Some(i);
    Part::row(format!("pane-head-{i}"), (i, title, focused), move || {
        let focus = rune_kit::IconButton::new(if focused { &icons::COLLAPSE } else { &icons::EXPAND })
            .variant(rune_kit::IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .label(if focused { "Restore panes" } else { "Focus this pane" })
            .help(if focused { format!("Restore panes (⌥⇧⌘{} or esc)", i + 1) } else { format!("Focus this pane (⌥⇧⌘{})", i + 1) })
            .on_press(move |s: &mut App| crate::over::layout::focus_pane(s, i))
            .build(k);
        let hide = rune_kit::IconButton::new(if i == 2 { &icons::CHEVRON_DOUBLE_RIGHT } else { &icons::MINUS })
            .variant(rune_kit::IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .label("Collapse this pane")
            .help(format!("Collapse to a strip (⌥⌘{})", i + 1))
            .on_press(move |s: &mut App| crate::over::layout::toggle_pane(s, i))
            .build(k);
        let mut r = row().key(format!("pane-head-{i}")).w_full().h(k.text_size(36.0)).px(14.0).gap(6.0).items_center().border_sides([0.0, 0.0, 1.0, 0.0], rule(k)).child(label(title, k));
        if focused {
            r = r.child(text("focused".to_string()).font(k.text(META)).color(k.c.text_accent));
        }
        r.child(spacer()).child(focus).child(hide)
    })
}

pub fn head_part<'a>(id: &str, title: &'a str, count: Option<usize>, note: Option<String>, k: &'a Kit) -> Part<'a> {
    Part::row(id.to_string(), crate::over::rows::hash(&(title, count, &note)), move || section_head(title, count, note.map(|n| section_note(n, k)), k))
}

pub fn crumb(parts: &[(&str, bool)], k: &Kit) -> El {
    crumb_within(parts, CRUMB_MAX, k)
}

pub fn crumb_within(parts: &[(&str, bool)], most: f32, k: &Kit) -> El {
    let mut r = row().gap(8.0).items_center().shrink().min_w(0.0);
    for (i, (p, strong_)) in parts.iter().enumerate() {
        if i > 0 {
            r = r.child(text("/".to_string()).font(k.text(BODY)).color(weak(k)));
        }
        r = r.child(text(p.to_string()).font(k.text(if *strong_ { BODY_STRONG } else { BODY })).color(if *strong_ { strong(k) } else { weak(k) }).truncate().max_w(most).shrink().min_w(0.0));
    }
    r
}

pub fn sessions_block(s: &App, compact: bool, k: &Kit) -> El {
    sessions_part(s, compact, k).el()
}

pub fn sessions_part<'a>(s: &App, compact: bool, k: &'a Kit) -> Part<'a> {
    let needy = feed::derive::needs::needy(&s.ov.needs, None);
    let by = feed::derive::sessions::busy_by_project(&s.ov.d.sessions, &needy);
    let total = s.ov.d.working(&needy);
    let listed = s.ov.d.listed();
    let chips: Vec<Part<'a>> = by
        .into_iter()
        .map(|(key, name, n)| {
            Part::row(format!("chip-{key}"), crate::over::rows::hash(&(&key, &name, n)), move || {
                let pkey = Some(key.clone()).filter(|k| !k.is_empty());
                row()
                    .key(format!("chip-{key}"))
                    .gap(6.0)
                    .items_center()
                    .px(8.0)
                    .py(4.0)
                    .radius(7.0)
                    .fill(k.c.surface_base)
                    .border(1.0, edge())
                    .hover(k.c.surface_raised_hover)
                    .on_press(move |s: &mut App| {
                        s.ov.sessions_project = pkey.clone();
                        s.ov.list.scope = 0;
                        go(s, Screen::Sessions);
                    })
                    .child(avatar(&name, k))
                    .child(text(name.clone()).font(k.text(META)).color(base(k)))
                    .child(text(n.to_string()).font(k.text(META)).color(k.c.text_accent))
            })
        })
        .collect();
    Part::group("sessions-block", crate::over::rows::version((compact, total, listed), &chips), move || {
        let open = Button::new("All sessions").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).icon(&icons::ARROW_RIGHT).shortcut("⌘⇧S").on_press(|s: &mut App| go(s, Screen::Sessions)).build(k);
        let mut row_ = row().gap(6.0).flex_wrap().items_center();
        for c in chips {
            row_ = row_.child(c.el());
        }
        let head = row()
            .w_full()
            .gap(8.0)
            .flex_wrap()
            .items_center()
            .child(text("Sessions".to_string()).font(k.text(TITLE)).color(strong(k)))
            .child(text(format!("{total} working of {listed}")).font(k.text(META)).color(weak(k)).key("sessions-count"))
            .child(spacer())
            .child(open);
        let c = col().w_full().gap(8.0).child(head).child(row_);
        if compact { c } else { card(c.padding(14.0)) }
    })
}

#[cfg(test)]
#[path = "fit_tests.rs"]
mod fit_tests;
