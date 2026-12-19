use rune::{Color, Cx, El, Icon, Spring, TextStyle, col, el, icon, row, text};
use rune_kit::shell::{PaneMotion, PaneState, RowStatus, Sidebar, SidebarRow, SidebarSection, SidebarToggle, SplitView, Toolbar};
use rune_kit::{Badge, BadgeVariant, Button, ButtonVariant, ControlSize, Keybind, KeybindVariant, Kit, KitCx};
use feed::derive::sessions::live;
use rune_theme_opencode::icons;

use feed::derive::needs::is_new;

use crate::over::rows::Part;
use crate::over::{Group, Need, PHASES, Target};
use crate::over::{go, next_need};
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

pub fn ghost_keys(keys: &[&str], k: &Kit) -> El {
    Keybind::new(keys).variant(KeybindVariant::Ghost).build(k)
}

pub fn needs_color(_k: &Kit) -> Color {
    crate::theme::you()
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

pub fn id_label(id: &str, k: &Kit) -> El {
    text(id.to_string()).font(k.text(META)).color(weak(k))
}

pub fn stepper(w: &feed::derive::Work, yours: bool, k: &Kit) -> El {
    match feed::derive::phase::shown_step(&w.phase, &w.state) {
        Some(phase) => steps(phase, yours, &w.steps, k),
        None => step_word(w, k),
    }
}

pub fn step_word(w: &feed::derive::Work, k: &Kit) -> El {
    text(feed::derive::phase::step_word(&w.phase, &w.state, &w.steps)).font(k.text(META)).color(weak(k))
}

fn steps(phase: usize, yours: bool, names: &feed::derive::phase::Steps, k: &Kit) -> El {
    let mut r = row().w_full().items_start();
    let dot_size = k.text_size(16.0);
    for (i, name) in names.names().enumerate() {
        let done = i < phase;
        let current = i == phase;
        let now = if yours { crate::theme::you() } else { crate::theme::ink() };
        let dot = if done {
            row().size(dot_size, dot_size).radius(dot_size / 2.0).center().fill(crate::theme::selected()).child(icon(&icons::CHECK_SMALL, k.text_size(12.0)).color(crate::theme::ink2()))
        } else if current {
            row().size(dot_size, dot_size).radius(dot_size / 2.0).center().border(1.5, now).child(el().size(6.0, 6.0).radius(3.0).fill(now))
        } else {
            row().size(dot_size, dot_size).radius(dot_size / 2.0).center().border(1.0, crate::theme::line())
        };
        let line_l = el().h(1.0).grow(1.0).fill(if i == 0 { Color::TRANSPARENT } else if done || current { crate::theme::ink3() } else { crate::theme::line() });
        let line_r = el().h(1.0).grow(1.0).fill(if i + 1 == PHASES.len() { Color::TRANSPARENT } else if done { crate::theme::ink3() } else { crate::theme::line() });
        let step = col()
            .grow(1.0)
            .w(1.0)
            .items_center()
            .gap(8.0)
            .child(row().w_full().items_center().child(line_l).child(dot).child(line_r))
            .child(text(name.to_string()).font(k.text(if current { BODY_STRONG } else { META })).color(if current { if yours { crate::theme::you() } else { crate::theme::ink() } } else if done { crate::theme::ink2() } else { crate::theme::ink3() }));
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
    Need(&'a Need),
    Divider,
}

pub fn need_slots<'a>(needs: &'a [Need], looked: Option<&str>, per_group: usize) -> Vec<Slot<'a>> {
    let mut out = Vec::new();
    for g in crate::over::GROUPS {
        let rows: Vec<&Need> = needs.iter().filter(|n| n.group == g).take(per_group).collect();
        if rows.is_empty() {
            continue;
        }
        out.push(Slot::Head(g, needs.iter().filter(|n| n.group == g).count()));
        let fresh = rows.iter().take_while(|n| is_new(&n.at, looked)).count();
        for (j, n) in rows.into_iter().enumerate() {
            out.push(Slot::Need(n));
            if j + 1 == fresh {
                out.push(Slot::Divider);
            }
        }
    }
    out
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

pub use feed::derive::text::short_title;

fn with_menu(row_: El, id: &str) -> El {
    let id = id.to_string();
    row_.on_secondary_press(move |s: &mut App, p, _: &mut rune::Tx| crate::ui::session_menu::open_at(s, &id, p))
}

fn session_row<'a>(s: &App, x: &'a feed::catalog::Session, depth: u8, lead: bool, selected: Option<&str>, k: &'a Kit) -> Part<'a> {
    let title = s.ov.d.title(x);
    let waiting = x.waits_on_person();
    let subtitle = if x.display.label.starts_with("Waiting on") { crate::over::preview(&x.display.label) } else if lead { format!("Lead · {}", short_title(&s.ov.d.gist(x), 40)) } else { short_title(&s.ov.d.gist(x), 48) };
    let on = selected == Some(x.id.as_str());
    let marks = crate::ui::session_menu::Marks::of(x);
    let busy = live(x, &s.ov.needs);
    let key = session_key(&x.id);
    let shows = crate::over::rows::hash(&(&x.id, &title, depth, &subtitle, waiting, on, marks, crate::marks::Mark::of(x, busy), &x.surface));
    Part::row(key.clone(), shows, move || {
        let id = x.id.clone();
        let mut r = SidebarRow::new(short_title(&title, 40))
            .height(k.text_size(44.0))
            .depth(depth)
            .avatar(crate::marks::kind(&x.surface, k))
            .subtitle(crate::over::preview(&subtitle))
            .selected(on)
            .on_select(move |s: &mut App, _| crate::over::open_session(s, &id));
        if marks.any() {
            r = r.trailing(crate::ui::session_menu::drawn_marks(marks, k));
        }
        if let Some(mark) = crate::marks::Mark::of(x, busy) {
            r = r.status(RowStatus::Other(crate::marks::glyph(mark, k)));
            r = match mark {
                crate::marks::Mark::YourMove if waiting => r.subtitle_color(crate::theme::you()),
                crate::marks::Mark::OnAgent => r.subtitle_color(crate::theme::ink2()),
                _ => r,
            };
        }
        with_menu(r.build(k).key(key), &x.id)
    })
}

pub fn project_for(s: &App, x: &feed::catalog::Session) -> Option<String> {
    Some(x.project_key()).filter(|k| s.ov.d.project(k).is_some())
}

pub fn sidebar_order(s: &App, current_project: Option<&str>, selected: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let per_group = if matches!(s.screen, Screen::Now) { usize::MAX } else { 4 };
    for slot in need_slots(&s.ov.needs, s.ov.looked_now.as_deref(), per_group) {
        if let Slot::Need(n) = slot
            && let Target::Session(id) = &n.target
        {
            out.push(id.clone());
        }
    }
    if let Some(p) = current_project.and_then(|k| s.ov.d.project(k)) {
        out.extend(s.ov.d.project_rows(p).into_iter().map(|(id, _)| id));
    }
    if let Some(id) = selected.filter(|id| !out.iter().any(|x| x == id)) {
        out.push(id.to_string());
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|id| seen.insert(id.clone()));
    out
}

pub fn session_key(id: &str) -> String {
    format!("s-{id}")
}

pub fn sidebar(s: &App, current_project: Option<&str>, selected: Option<&str>, k: &Kit) -> El {
    sidebar_part(s, current_project, selected, k).el()
}

fn now_keys() -> Option<&'static str> {
    crate::ui::bindings::read(|sc| sc.command_on(feed::shortcuts::NOW)).is_none().then_some("⌘⇧N")
}

fn nav_row<'a>(id: &'static str, label: &'static str, glyph: &'static Icon, detail: Option<&'static str>, on: bool, k: &'a Kit, pick: fn(&mut App, &mut rune::Tx)) -> Part<'a> {
    Part::row(id, (on, detail), move || {
        let mut r = SidebarRow::new(label).icon(glyph).height(k.text_size(32.0)).selected(on).on_select(move |s: &mut App, tx: &mut rune::Tx| pick(s, tx));
        if let Some(d) = detail {
            r = r.detail(d);
        }
        r.build(k).key(id)
    })
}

struct Section<'a> {
    title: String,
    key: String,
    count: Option<usize>,
    rows: Vec<Part<'a>>,
}

impl<'a> Section<'a> {
    fn new(title: impl Into<String>, key: impl Into<String>, count: Option<usize>) -> Section<'a> {
        Section { title: title.into(), key: key.into(), count, rows: Vec::new() }
    }

    fn v(&self) -> Option<u64> {
        crate::over::rows::version((&self.title, &self.key, self.count), &self.rows)
    }

    fn build(self) -> SidebarSection {
        let mut sec = SidebarSection::new(self.title).key(self.key);
        if let Some(n) = self.count {
            sec = sec.count(n);
        }
        for r in self.rows {
            sec = sec.row(r.el());
        }
        sec
    }
}

pub fn sidebar_part<'a>(s: &'a App, current_project: Option<&str>, selected: Option<&str>, k: &'a Kit) -> Part<'a> {
    let mut heads = vec![
        nav_row("home", "Home", &icons::DOT_GRID, now_keys(), matches!(s.screen, Screen::Now), k, |s, _| go(s, Screen::Now)),
        nav_row("jump", "Jump to", &icons::MAGNIFYING_GLASS, Some("⌘K"), false, k, crate::over::open_jump),
        nav_row("sessions", "Sessions", &icons::BULLET_LIST, Some("⌘⇧S"), matches!(s.screen, Screen::Sessions), k, |s, _| go(s, Screen::Sessions)),
        nav_row("apps", "Apps", &icons::EXTENSIONS, None, matches!(s.screen, Screen::Extensions | Screen::Extension(_)), k, |s, _| go(s, Screen::Extensions)),
    ];
    for entry in crate::over::extensions::pinned(s) {
        let id = entry.id();
        let on = matches!(&s.screen, Screen::Extension(open) if *open == id);
        heads.push(Part::row(format!("pin-{id}"), (format!("{entry:?}"), on), move || {
            let badge = entry.badge.clone();
            let mut pin = SidebarRow::new(entry.label.clone())
                .icon(crate::over::extensions::entry_icon(&entry))
                .height(k.text_size(32.0))
                .selected(on)
                .on_select(move |s: &mut App, _| crate::over::extensions::open(s, &entry));
            if let Some(badge) = badge {
                pin = pin.detail(badge);
            }
            pin.build(k).key(format!("pin-{id}"))
        }));
    }
    let mut sections: Vec<Section<'a>> = Vec::new();
    if !matches!(s.screen, Screen::Now) {
        let mut needs = Section::new("Needs you", "sec-needs", s.ov.needs_count());
        for (si, slot) in need_slots(&s.ov.needs, s.ov.looked_now.as_deref(), 4).into_iter().enumerate() {
            let n = match slot {
                Slot::Head(g, count) => {
                    let count = s.ov.needs_count().map(|_| count);
                    needs.rows.push(Part::row(format!("need-group-{si}"), (g, count), move || group_head(g, count, k)));
                    continue;
                }
                Slot::Divider => {
                    needs.rows.push(Part::row(format!("need-new-{si}"), (), move || new_divider(format!("need-new-{si}"), k)));
                    continue;
                }
                Slot::Need(n) => n,
            };
            let sel = match &n.target {
                Target::Session(id) => selected == Some(id.as_str()),
                Target::Work(key) => matches!(&s.screen, Screen::Work(open) if open == key),
                Target::Project(_) => false,
            };
            let marks = match &n.target {
                Target::Session(id) => s.ov.d.session(id).map(crate::ui::session_menu::Marks::of).unwrap_or_default(),
                _ => Default::default(),
            };
            let shows = (&n.target, &n.title, &n.project, n.avatar_name(), n.kind, n.questions, sel, marks);
            let row_id = format!("need-{}", crate::over::rows::target_id(&n.target));
            needs.rows.push(Part::row(row_id.clone(), shows, move || {
                let t = n.target.clone();
                let mut need = SidebarRow::new(short_title(&crate::over::preview(&n.title), 60))
                    .height(k.text_size(44.0))
                    .avatar(avatar(n.avatar_name(), k))
                    .status(RowStatus::Other(crate::marks::glyph(crate::marks::Mark::YourMove, k)))
                    .subtitle(n.wanted())
                    .subtitle_color(needs_color(k))
                    .selected(sel)
                    .on_select(move |s: &mut App, tx: &mut rune::Tx| crate::over::open_need(s, &t, tx));
                if marks.any() {
                    need = need.trailing(crate::ui::session_menu::drawn_marks(marks, k));
                }
                let mut need = need.build(k).key(row_id);
                if let Target::Session(id) = &n.target {
                    need = with_menu(need, id);
                }
                need
            }));
        }
        sections.push(needs);
    }
    let mut order = crate::over::projects::listed(s);
    if let Some(cp) = current_project {
        order.sort_by_key(|p| p.key != cp);
    }
    let mut shown = false;
    for (pi, p) in order.iter().take(if current_project.is_some() { 1 } else { 0 }).enumerate() {
        let mut sec = Section::new(p.name.clone(), format!("sec-p{pi}"), Some(p.sessions.len()));
        for (_, (id, depth)) in s.ov.d.project_rows(p).iter().enumerate().filter(|(n, (id, _))| *n < 8 || selected == Some(id.as_str())) {
            let Some(x) = s.ov.d.session(id) else { continue };
            shown |= selected == Some(id.as_str());
            sec.rows.push(session_row(s, x, *depth, p.lead.as_deref() == Some(id.as_str()), selected, k));
        }
        let (pkey, count) = (p.key.clone(), p.sessions.len());
        sec.rows.push(Part::row(format!("all-{}", p.key), crate::over::rows::hash(&(&pkey, count)), move || {
            let key = format!("all-{pkey}");
            SidebarRow::new("All sessions")
                .icon(&icons::ARROW_RIGHT)
                .height(k.text_size(30.0))
                .detail(format!("{count}"))
                .on_select(move |s: &mut App, _| {
                    s.ov.sessions_project = Some(pkey.clone());
                    go(s, Screen::Sessions);
                })
                .build(k)
                .key(key)
        }));
        sections.push(sec);
    }
    if !shown
        && matches!(s.screen, Screen::Session)
        && let Some(x) = selected.and_then(|id| s.ov.d.session(id).or_else(|| crate::ui::gone::shown(s, id)))
    {
        let mut sec = Section::new(x.project_name(), "sec-open", None);
        sec.rows.push(session_row(s, x, 0, false, selected, k));
        sections.push(sec);
    }
    let mut others = Section::new("Projects", "sec-projects", Some(s.ov.d.projects.len()));
    let current = order.first().filter(|_| current_project.is_some()).map(|p| p.key.as_str());
    let shelf = crate::over::projects::shelf(s, current, |key| s.ov.needs.iter().any(|n| n.project_key == key));
    for p in shelf.pinned.iter().chain(&shelf.recent).filter_map(|key| s.ov.d.project(key)) {
        let waiting = s.ov.needs_count().map(|_| s.ov.needs.iter().filter(|n| n.project_key == p.key).count());
        let ago = s.ov.d.ago(&p.last_active);
        let on = matches!(&s.screen, Screen::Project(k2) if *k2 == p.key);
        let (key, name) = (p.key.clone(), p.name.clone());
        let shows = crate::over::rows::hash(&(&key, &name, &ago, on, waiting));
        others.rows.push(Part::row(format!("p-{key}"), shows, move || {
            let id = format!("p-{key}");
            let menu_key = key.clone();
            let mut r = SidebarRow::new(name.clone())
                .height(k.text_size(32.0))
                .avatar(avatar(&name, k))
                .detail(ago)
                .selected(on)
                .on_select(move |s: &mut App, _| go(s, Screen::Project(key.clone())));
            if let Some(n) = waiting.filter(|n| *n > 0) {
                r = r.badge(n.to_string());
            }
            r.build(k).key(id).on_secondary_press(move |s: &mut App, at, _: &mut rune::Tx| crate::over::projects::open_menu(s, &menu_key, Some(at)))
        }));
    }
    let hidden = shelf.more;
    if s.earlier.activity_missing {
        others.rows.push(Part::row("activity-unread", (), move || crate::over::earlier::activity_note(s, k).unwrap_or_else(col)));
    }
    others.rows.extend(crate::over::projects::sidebar_parts(s, hidden, k));
    sections.push(others);
    let v = crate::over::rows::version(sections.iter().map(Section::v).collect::<Vec<_>>(), &heads);
    Part::group("sidebar", v, move || {
        let mut sb = Sidebar::new().label("Navigation").inset(0.0).header_gap(2.0).header_padding(0.0, 12.0).row_gap(2.0).row_height(k.text_size(44.0));
        for h in heads {
            sb = sb.header(h.el());
        }
        for sec in sections {
            sb = sb.section(sec.build());
        }
        sb.build(k)
    })
}

pub const CENTRE_MIN: f32 = 640.0;
const COMPUTERS_NAMED: usize = 3;
const WINDOW_WIDTH: &str = "window-width";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fit {
    chosen: Option<f32>,
    fitted: Option<f32>,
}

impl Fit {
    pub fn chosen(&self) -> Option<f32> {
        self.chosen
    }

    fn take(&mut self, p: &PaneState) -> f32 {
        let expected = self.fitted.or(self.chosen);
        if p.is_resizing() || expected.is_none_or(|w| (w - p.width()).abs() > 0.5) {
            self.chosen = Some(p.width());
        }
        self.chosen.unwrap_or(p.width())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Chosen {
    pub sidebar: Fit,
    pub inspector: Fit,
}

fn apart_from_default(p: &PaneState, chosen: f32, target: f32) -> f32 {
    let default = p.default_width();
    if (target - default).abs() > 0.5 || (chosen - default).abs() <= 0.5 {
        return target;
    }
    if target - 1.0 >= p.min_width() { target - 1.0 } else { target + 1.0 }
}

pub fn fit_panes(window: f32, side: Option<(&mut PaneState, &mut Fit)>, rail: Option<(&mut PaneState, &mut Fit)>) {
    let mut panes: Vec<(&mut PaneState, &mut Fit, f32)> = [rail, side]
        .into_iter()
        .flatten()
        .map(|(p, fit)| {
            let w = fit.take(p);
            (p, fit, w)
        })
        .collect();
    let mut over = panes.iter().filter(|(p, _, _)| p.is_open()).map(|(_, _, w)| *w).sum::<f32>() + CENTRE_MIN - window;
    for (p, fit, w) in panes.iter_mut() {
        if p.is_resizing() {
            continue;
        }
        let give = if p.is_open() { over.min(*w - p.min_width()).max(0.0) } else { 0.0 };
        over -= give;
        let target = apart_from_default(p, w.round(), (*w - give.ceil()).round().max(p.min_width()));
        if (p.width() - target).abs() > 0.5 {
            p.set_width(target);
        }
        fit.fitted = Some(p.width());
    }
}

// Rune reports a layout only when an element first lays out or moves, and the window keeps its
// rect when a screen adds or drops a pane, so the probe is keyed by the panes shown.
fn window_measured(e: El, has_side: bool, has_rail: bool) -> El {
    let probe = el().key(format!("window-fit-{has_side}-{has_rail}")).absolute(0.0, 0.0).w_full().h(0.0).on_layout(move |s: &mut App, r: [f32; 4]| {
        if fit_width(s, WINDOW_WIDTH).is_none_or(|w| (w - r[2]).abs() > 0.5) {
            s.ov.widths.insert(WINDOW_WIDTH.to_string(), r[2]);
        }
        let ov = &mut s.ov;
        fit_panes(r[2], has_side.then_some((&mut ov.sidebar, &mut ov.chosen.sidebar)), has_rail.then_some((&mut ov.inspector, &mut ov.chosen.inspector)));
    });
    e.child(probe)
}

pub fn frame(cx: &mut Cx<App>, s: &App, sidebar: Option<El>, main: El, inspector: Option<El>, toolbar: Toolbar, main_kit: &Kit) -> El {
    let k = cx.kit();
    let (has_side, has_rail) = (sidebar.is_some(), inspector.is_some());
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
    window_measured(col().w_full().h_full().child(col().w_full().grow(1.0).min_h(0.0).child(split)).child(status_bar(s, &k, main_kit)), has_side, has_rail)
}

#[derive(Hash)]
struct MeterShown {
    who: String,
    tier: u8,
    fill: u32,
    pct: String,
    until: String,
}

pub fn status_bar(s: &App, k: &Kit, main_kit: &Kit) -> El {
    status_part(s, k, main_kit).el()
}

pub fn status_part<'a>(s: &'a App, k: &'a Kit, main_kit: &'a Kit) -> Part<'a> {
    let meters: Vec<MeterShown> = feed::derive::meter::shown(&s.ov.d.usage, s.now)
        .into_iter()
        .map(|m| {
            let pct = m.percent;
            MeterShown { who: m.who, tier: if pct >= 80.0 { 2 } else if pct >= 60.0 { 1 } else { 0 }, fill: ((28.0 * pct / 100.0).clamp(2.0, 28.0) as f32).to_bits(), pct: format!("{pct:.0}%"), until: m.until }
        })
        .collect();
    let working = s.ov.d.working(&feed::derive::needs::needy(&s.ov.needs, None));
    let named = feed::projects::host_labels(s.ov.d.hosts.iter().map(|h| (h.id.as_str(), h.name.as_str())));
    let hosts: Vec<(String, String, String, bool)> = s
        .ov
        .d
        .hosts
        .iter()
        .map(|h| {
            let label = named.get(&h.id).cloned().unwrap_or_else(|| h.name.clone());
            let full = if label.starts_with(&h.name) { label.clone() } else { h.name.clone() };
            (h.id.clone(), label, full, matches!(h.state.as_str(), "local" | "connected"))
        })
        .collect();
    let down = crate::ui::connect::bar(s, main_kit);
    let shows = crate::over::rows::hash(&(&meters, working, &s.ov.inbox.version, s.link.starting, &hosts));
    let build = move |down: Option<El>| {
        let mut row_ = row().key("usage-meters").h_full().shrink().min_w(0.0).clip_soft(12.0).gap(12.0).px(6.0).radius(6.0).items_center().hover(k.c.surface_raised_hover).label("Usage by account").on_press(crate::ui::accounts::open).child(text("Used".to_string()).font(k.text(META)).color(weak(k)));
        for m in &meters {
            let color = match m.tier {
                2 => k.c.danger.icon,
                1 => k.c.warning.icon,
                _ => base(k),
            };
            let bar = row().w(28.0).h(4.0).radius(2.0).fill(k.c.border_base).child(el().w(f32::from_bits(m.fill)).h(4.0).radius(2.0).fill(color));
            row_ = row_.child(
                row()
                    .gap(6.0)
                    .items_center()
                    .child(text(m.who.clone()).font(k.text(META)).color(weak(k)))
                    .child(bar)
                    .child(text(m.pct.clone()).font(k.text(META)).color(color))
                    .child(text(m.until.clone()).font(k.text(META)).color(weak(k))),
            );
        }
        let mut r = row().key("status-bar").w_full().h(k.text_size(30.0)).px(10.0).gap(12.0).items_center().fill(k.c.bg_deep).child(row_);
        r = r.child(spacer());
        if let Some(down) = down {
            r = r.child(down);
        } else if let Some(v) = &s.ov.inbox.version {
            let restart = Button::new(if s.link.starting { "Restarting…" } else { "Restart for this version" }).variant(ButtonVariant::GhostMuted).control_size(ControlSize::Small).disabled(s.link.starting).on_press(crate::ui::connect::start_daemon).build(k).key("version-restart");
            r = r.child(row().gap(6.0).items_center().shrink().min_w(0.0).child(icon(&rune_theme_opencode::icons::INFO, k.text_size(12.0)).color(k.c.warning.icon)).child(text(v.clone()).font(k.text(META)).color(k.c.warning.icon).truncate().shrink()).child(restart));
        }
        r = r.child(row().key("status-working").gap(6.0).items_center().child(crate::marks::glyph(crate::marks::Mark::Working, k)).child(text(format!("{working} working")).font(k.text(META)).color(base(k))));
        let dot = |up: bool| el().size(7.0, 7.0).radius(3.5).fill(if up { k.c.success.icon } else { k.c.text_weak });
        if hosts.len() > COMPUTERS_NAMED {
            let down = hosts.iter().filter(|(_, _, _, up)| !up).count();
            let said = if down == 0 { format!("{} computers", hosts.len()) } else { format!("{} computers · {down} not connected", hosts.len()) };
            let each = hosts.iter().map(|(_, _, name, up)| format!("{name}: {}", if *up { "connected" } else { "not connected" })).collect::<Vec<_>>().join("\n");
            return r.child(row().key("status-computers").gap(6.0).items_center().help(each).label(said.clone()).child(dot(down == 0)).child(text(said).font(k.text(META)).color(base(k))));
        }
        let mut computers = row().key("status-computers").gap(12.0).items_center();
        for (id, label, full, up) in &hosts {
            computers = computers.child(row().key(format!("status-computer-{id}")).gap(6.0).items_center().help(format!("{full}: {}", if *up { "connected" } else { "not connected" })).child(dot(*up)).child(text(label.to_string()).font(k.text(META)).color(if *up { base(k) } else { weak(k) }).truncate().max_w(160.0)));
        }
        r.child(computers)
    };
    if down.is_some() {
        return Part::always("status-bar", move || build(down));
    }
    Part::group("status-bar", Some(shows), move || build(None))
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

#[cfg(test)]
#[path = "fit_tests.rs"]
mod fit_tests;
