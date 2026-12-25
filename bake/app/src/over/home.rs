use std::collections::HashSet;

use rune::{Cx, El, ScrollSpec, Tx, col, el, icon, row};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, KitCx};
use rune_theme_opencode::icons;

use feed::decisions::{Decision, Own};
use feed::derive::overview::digest_rows;

use crate::over::decision_card::{self, MAX_W};
use crate::over::overview::{self, catchup, parts};
use crate::over::ui::{self, Room};
use crate::over::{Need, Project, Target, need_acts};
use agenthail_ui::nav::Route;
use agenthail_ui::theme::{self, BODY, BODY_STRONG, META, PAGE, TITLE, radius, space};
use crate::App;

mod touch;

pub use touch::{Opened, navigated};

const YOUR_MOVE: &str = "home-your-move";
const PROJECTS: &str = "home-projects";
const MORE_MOVES: &str = "home/your-move";
const QUIET: &str = "home/quiet";
const SHOWN_MOVES: usize = 3;
const ACTIVE_HOURS: f64 = 24.0 * 7.0;
const DIGEST_ITEMS: usize = 2;

const VIEW_H: &str = "home-view-h";
const BODY_W: &str = "home-body-w";
const HEADER_H: &str = "home-header-h";
const MOVE_HEAD_H: &str = "home-move-head-h";
const MORE_H: &str = "home-more-h";
const PROJECTS_HEAD_H: &str = "home-projects-head-h";
const CARD_H: &str = "home-card-h-";

const LEADING_START: &str = "home-leading-start";
const LEADING_WIDTH: &str = "home-leading-width";
const TRAILING_END: &str = "home-trailing-end";
const TOOLBAR_TABS_MIN: f32 = 160.0;
const TOOLBAR_GAP: f32 = 12.0;
const TITLE_SHRINK: f32 = 1e-3;

pub enum Move<'a> {
    Decision(&'a Decision),
    Need(&'a Need),
}

impl Move<'_> {
    fn id(&self) -> String {
        match self {
            Move::Decision(d) => d.id(),
            Move::Need(n) => format!("need:{:?}", n.target),
        }
    }
}

pub fn moves(s: &App) -> Vec<Move<'_>> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for n in &s.ov.needs {
        match need_acts::backing(s, n) {
            Some(d) if seen.insert(d.id()) => out.push(Move::Decision(d)),
            Some(_) => {}
            None => out.push(Move::Need(n)),
        }
    }
    let Some(inbox) = &s.ov.inbox.inbox else { return out };
    let settled = |d: &Decision| feed::review::target(d).and_then(|t| s.ov.d.work.get(&crate::over::WorkKey::new(&t.ledger_key, &t.work_item))).is_some_and(|w| feed::derive::needs::moved_on(w, &d.since) || crate::over::inbox::sent_for(&s.ov.inbox, w).is_some());
    let archived = |d: &Decision| s.ov.d.session(&d.session_id).is_some_and(|x| x.archived);
    let mut rest: Vec<&Decision> = inbox.decisions.iter().filter(|d| !seen.contains(&d.id()) && !settled(d) && !archived(d) && !need_acts::stale(s, d)).collect();
    rest.sort_by(|a, b| a.rank().cmp(&b.rank()).then_with(|| a.since.cmp(&b.since)));
    out.extend(rest.into_iter().map(Move::Decision));
    out
}

/// Whether the decision's card is on Home, and not only its row.
pub fn shows_card(s: &App, id: &str) -> bool {
    let moves = moves(s);
    let open = !agenthail_ui::form::touch() || touch::opened(s, &moves).as_deref() == Some(id);
    open && moves.iter().any(|m| matches!(m, Move::Decision(d) if d.id() == id))
}

pub fn active(s: &App) -> (Vec<&Project>, Vec<&Project>) {
    let mut all: Vec<(&Project, f64)> = s.ov.d.projects.iter().map(|p| (p, if p.last_active.is_empty() { f64::INFINITY } else { s.ov.d.hours(&p.last_active) })).collect();
    all.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.name.cmp(&b.0.name)));
    let (active, quiet): (Vec<_>, Vec<_>) = all.into_iter().partition(|(_, h)| *h <= ACTIVE_HOURS);
    (active.into_iter().map(|(p, _)| p).collect(), quiet.into_iter().map(|(p, _)| p).collect())
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn toggle(s: &mut App, fold: &str) {
    catchup::toggle(s, fold);
}

fn scroll_to(to: &'static str) -> impl Fn(&mut App, &mut Tx) + 'static {
    move |_: &mut App, tx: &mut Tx| tx.scroll_into_view(to.to_string())
}

fn clause(label: String, color: rune::Color, key: &str, on: impl Fn(&mut App, &mut Tx) + 'static, k: &Kit) -> El {
    row().key(key.to_string()).items_center().radius(radius::PILL).hover(theme::hover()).on_press(on).child(parts::words(label, META, color, k))
}

pub fn listed(s: &App) -> bool {
    !s.ov.d.projects.is_empty() || s.ov.live.reads() > 0 || s.ov.live.kept() || s.fixtures.is_some()
}

pub fn working(s: &App) -> usize {
    s.ov.d.working(&feed::derive::needs::needy(&s.ov.needs, None))
}

fn sentence(s: &App, mine: Option<usize>, projects: usize, k: &Kit) -> El {
    let mut said = Vec::new();
    match mine {
        Some(0) => {}
        Some(n) => said.push(clause(feed::derive::text::needs_you(n), theme::you(), "home-count-needs", scroll_to(YOUR_MOVE), k)),
        None => said.push(parts::words(if s.ov.own() == Own::Failed { "Couldn't read what needs you" } else { "Looking for what needs you" }, META, theme::ink2(), k)),
    }
    let working = clause(
        format!("{} working", working(s)),
        theme::ink2(),
        "home-count-working",
        |s: &mut App, _: &mut Tx| {
            crate::over::sessions::open(s, |list| list.status = Some("working".into()));
        },
        k,
    );
    let across = clause(format!("across {}", plural(projects, "project", "projects")), theme::ink2(), "home-count-projects", scroll_to(PROJECTS), k);
    if crate::ui::connect::catalog_shown(s) {
        said.push(working);
    }
    if listed(s) {
        said.push(across);
    }
    let mut r = row().key("home-sentence").gap(space::S4).items_center().flex_wrap();
    for (i, clause) in said.into_iter().enumerate() {
        if i > 0 {
            r = r.child(parts::words("·", META, theme::ink3(), k));
        }
        r = r.child(clause);
    }
    r
}

fn header(s: &App, mine: Option<usize>, projects: usize, k: &Kit) -> El {
    col().key("home-header").w_full().gap(space::S4).child(parts::words("Home", PAGE, theme::ink(), k)).child(sentence(s, mine, projects, k)).on_layout_tx(height(s, HEADER_H.into()))
}

fn more_button(key: &str, label: String, fold: &'static str, k: &Kit) -> El {
    parts::text_button(&label, key.to_string(), k).on_press(move |s: &mut App| toggle(s, fold))
}

// Only heights are measured: positions change on every scroll frame, and a layout report that
// changes state reruns the view.
fn fitting(s: &App, moves: &[Move]) -> usize {
    let cap = moves.len().min(SHOWN_MOVES);
    let m = |key: &str| ui::fit_width(s, key);
    let (Some(view), Some(header), Some(head)) = (m(VIEW_H), m(HEADER_H), m(MOVE_HEAD_H)) else { return cap };
    let mut bottom = space::S24 + header + space::S32 + head + space::S12;
    for (i, mv) in moves[..cap].iter().enumerate() {
        let Some(h) = m(&format!("{CARD_H}{}", mv.id())) else { return cap };
        bottom += if i > 0 { space::S12 } else { 0.0 } + h;
        let more = if moves.len() > i + 1 { space::S12 + m(MORE_H).unwrap_or(0.0) } else { 0.0 };
        if i > 0 && bottom + more + space::S32 + m(PROJECTS_HEAD_H).unwrap_or(0.0) > view {
            return i;
        }
    }
    cap
}

fn height(s: &App, key: String) -> impl Fn(&mut App, [f32; 4], &mut Tx) + 'static {
    let pane = s.chat().id;
    move |s: &mut App, r: [f32; 4], tx: &mut Tx| {
        if !ui::keep_width(s, pane, &key, r[3]) {
            tx.live_only();
        }
    }
}

fn measured_card(s: &App, card: El, id: String) -> El {
    col().key(format!("home-move-{id}")).w_full().child(card).on_layout_tx(height(s, format!("{CARD_H}{id}")))
}

fn looking(s: &App, moves: &[Move]) -> bool {
    s.ov.own() == Own::Looking && moves.is_empty() && s.hosts.client().is_some()
}

fn notes(s: &App, k: &Kit) -> Vec<El> {
    said_beside(s).into_iter().enumerate().map(|(i, note)| parts::words(note, META, theme::ink2(), k).wrap().key(format!("home-note-{i}"))).collect()
}

fn problem(s: &App, k: &Kit) -> Option<El> {
    trouble(s).map(|said| crate::over::decisions_page::problem(said, k))
}

pub fn nothing(s: &App) -> &'static str {
    let partial = s.ov.inbox.inbox.as_ref().is_some_and(|found| !found.notes.is_empty() || found.pending);
    if partial || agenthail_ui::form::touch() && !crate::pairing::covered(s) { "Nothing needs you on the computers that answered." } else { "Nothing needs you." }
}

fn your_move(s: &App, moves: &[Move], k: &Kit, main_kit: &Kit) -> El {
    let mut c = col().key(YOUR_MOVE).w_full().gap(space::S12);
    if looking(s, moves) {
        return c.child(parts::heading("Your move", None, k)).child(crate::over::decisions_page::skeleton(k)).child(crate::over::decisions_page::skeleton(k));
    }
    let unread = s.ov.own() == Own::Failed;
    let (notes, problem) = (notes(s, k), problem(s, k));
    if moves.is_empty() && unread {
        return c.child(parts::heading("Your move", None, k)).children(problem).children(notes);
    }
    if moves.is_empty() {
        let (n, nothing) = (working(s), nothing(s));
        let said = if n == 0 { nothing.to_string() } else { format!("{nothing} {} working.", plural(n, "agent is", "agents are")) };
        return c.child(parts::words(said, BODY, theme::ink2(), k).key("home-nothing")).children(notes);
    }
    let heading = row().w_full().gap(space::S8).items_center().child(parts::words("Your move", TITLE, theme::ink(), k)).children(crate::over::needs_count(s).map(|n| parts::words(n.to_string(), META, theme::you(), k).key("home-move-count")));
    c = c.child(col().key("home-move-head").w_full().gap(space::S12).child(heading).children(problem).children(notes).on_layout_tx(height(s, MOVE_HEAD_H.into())));
    let open = s.ov.open_lanes.contains(MORE_MOVES);
    let fit = fitting(s, moves);
    let shown = if open { moves.len() } else { fit };
    let cards = moves[..shown].iter().map(|m| {
        measured_card(s, card(s, m, k, main_kit), m.id())
    });
    c = c.child(col().key("home-cards").w_full().gap(space::S12).children(cards));
    if moves.len() > fit {
        let label = if open { "Show fewer".to_string() } else { format!("Show {} more", moves.len() - fit) };
        c = c.child(more_button("home-more-moves", label, MORE_MOVES, k).on_layout_tx(height(s, MORE_H.into())));
    }
    c
}

pub fn digest_line(s: &App, p: &Project) -> Vec<(String, Target)> {
    let lines = s.ov.d.digest(p, s.ov.d.window(s.ov.looked.get(&p.key).map(String::as_str)));
    let rows = digest_rows(&lines, false);
    rows.shown.iter().take(DIGEST_ITEMS).map(|l| (format!("{} \u{201c}{}\u{201d}", catchup::verb(l), ui::short_title(&l.text, 60)), l.target.clone())).collect()
}

fn digest_links(project: &str, digest: &[(String, Target)], k: &Kit) -> El {
    let mut line = row().w_full().gap(space::S2).items_center().min_w(0.0);
    for (i, (said, target)) in digest.iter().enumerate() {
        if i > 0 {
            line = line.child(parts::words("·", META, theme::ink3(), k));
        }
        let t = target.clone();
        let link = parts::words(said.clone(), META, theme::ink2(), k)
            .truncate()
            .shrink()
            .min_w(0.0)
            .px(space::S2)
            .radius(radius::CONTROL)
            .hover(theme::hover())
            .key(format!("home-digest-{project}-{i}"))
            .on_press(move |s: &mut App| crate::over::open_target(s, &t));
        line = line.child(link);
    }
    line
}

fn since(what: &str, ago: &str) -> String {
    match ago {
        "" => what.to_string(),
        "now" => format!("{what} now"),
        ago => format!("{what} {ago} ago"),
    }
}

fn status(s: &App, p: &Project) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let needs = s.ov.needs_in(&p.key).unwrap_or_default();
    if needs > 0 {
        out.push((format!("{needs} need{} you", if needs == 1 { "s" } else { "" }), true));
    }
    let working = overview::working(s, p);
    if working > 0 {
        out.push((format!("{working} working"), false));
    }
    match s.ov.d.last_shipped(&p.key).filter(|at| s.ov.d.hours(at) < ACTIVE_HOURS) {
        Some(at) => out.push((since("shipped", &s.ov.d.ago(&at)), false)),
        None if out.is_empty() && !p.last_active.is_empty() => out.push((since("active", &s.ov.d.ago(&p.last_active)), false)),
        None => {}
    }
    out
}

fn project_row(s: &App, p: &Project, k: &Kit) -> El {
    let key = format!("home-project-{}", p.key);
    let status = status(s, p);
    let digest = digest_line(s, p);
    let shows = (&p.key, &p.name, &status, &digest, k.text_size(1.0).to_bits());
    agenthail_ui::rows::memo(key.clone(), shows, || {
        let open = p.key.clone();
        let mut line = row().gap(space::S4).items_center().shrink().min_w(0.0);
        for (i, (said, you)) in status.iter().enumerate() {
            if i > 0 {
                line = line.child(parts::words("·", META, theme::ink3(), k));
            }
            line = line.child(parts::words(said.clone(), META, if *you { theme::you() } else { theme::ink3() }, k));
        }
        let head = row().w_full().gap(space::S8).items_center().child(parts::words(p.name.clone(), BODY_STRONG, theme::ink(), k).truncate().shrink().min_w(0.0));
        let mut about = col().grow(1.0).shrink().min_w(0.0).gap(space::S2).child(head.child(line));
        if !digest.is_empty() {
            about = about.child(digest_links(&p.key, &digest, k));
        }
        let route = Route::project(&open);
        let r = row()
            .key(key)
            .w_full()
            .min_h(k.text_size(52.0))
            .gap(space::S12)
            .px(space::S8)
            .py(space::S8)
            .radius(radius::CONTROL)
            .items_center()
            .hover(theme::hover())
            .on_press(move |s: &mut App| crate::over::nav::go(s, Route::project(&open)))
            .child(crate::marks::monogram(&p.name, k))
            .child(about)
            .child(icon(&icons::CHEVRON_RIGHT, k.text_size(14.0)).color(theme::ink3()));
        crate::over::nav::opens_tabs(r, route)
    })
}

fn no_projects(k: &Kit) -> El {
    let add = crate::ui::quiet_button(Button::new("Add project"), k).control_size(ControlSize::Small).icon(&icons::PLUS).on_press(crate::over::projects::add).build(k).key("home-add-project");
    col().key("home-no-projects").w_full().gap(space::S12).items_start().child(parts::words("Add a project to start", BODY, theme::ink2(), k)).child(add)
}

fn projects(s: &App, active: &[&Project], quiet: &[&Project], k: &Kit) -> El {
    let mut c = col().key(PROJECTS).w_full().gap(space::S4).child(parts::heading("Projects", None, k).pb(space::S8).on_layout_tx(height(s, PROJECTS_HEAD_H.into())));
    if !listed(s) {
        return c.child(parts::skeleton_rows("home-projects", 4, k));
    }
    if active.is_empty() && quiet.is_empty() {
        return c.child(no_projects(k));
    }
    if active.is_empty() {
        c = c.child(parts::words("No project has moved in the last week.", BODY, theme::ink2(), k).pb(space::S8).key("home-all-quiet"));
    }
    c = c.children(active.iter().map(|p| project_row(s, p, k)));
    if !quiet.is_empty() {
        let open = s.ov.open_lanes.contains(QUIET);
        let fold = row()
            .key("home-quiet")
            .gap(space::S8)
            .items_center()
            .px(space::S8)
            .py(space::S8)
            .radius(radius::CONTROL)
            .hover(theme::hover())
            .on_press(|s: &mut App| toggle(s, QUIET))
            .child(icon(if open { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, k.text_size(12.0)).color(theme::ink3()))
            .child(parts::words(format!("Quiet projects ({})", quiet.len()), META, theme::ink2(), k));
        c = c.child(fold);
        if open {
            c = c.children(quiet.iter().map(|p| project_row(s, p, k)));
        }
    }
    c
}

fn trailing_key(room: Room, k: &Kit) -> String {
    format!("home-trailing-{room:?}-{}", k.text_size(1.0).to_bits())
}

fn room(s: &App, k: &Kit) -> Room {
    if agenthail_ui::form::compact() {
        return Room::Icons;
    }
    let (Some(start), Some(end)) = (ui::fit_width(s, LEADING_START), ui::fit_width(s, TRAILING_END)) else { return Room::Labels };
    let title = crate::over::nav::width(s);
    let lead = if crate::ui::tabs::shown(s) { ui::fit_width(s, LEADING_WIDTH).unwrap_or(title) + TOOLBAR_GAP + k.text_size(TOOLBAR_TABS_MIN) + crate::ui::tabs::notice_room(s, k) } else { title };
    let free = end - start - lead.max(k.text_size(ui::TOOLBAR_TITLE_MIN)) - ui::toolbar_fade(k);
    ui::room(s, free, |room| trailing_key(room, k))
}

fn talk(room: Room, k: &Kit) -> El {
    let open = |_: &mut App| crate::voice::open("", "");
    if room == Room::Labels {
        return Button::new("Talk").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).icon(&icons::WAVEFORM).help("Talk to the orchestrator").on_press(open).build(k).key("talk");
    }
    rune_kit::IconButton::new(&icons::WAVEFORM).variant(rune_kit::IconButtonVariant::Ghost).control_size(ControlSize::Small).label("Talk").help("Talk to the orchestrator").on_press(open).build(k).key("talk")
}

fn title(s: &App, k: &Kit) -> El {
    let pane = s.chat().id;
    let leading = crate::over::nav::lead(s, k, el()).key("home-leading").on_layout(move |s: &mut App, r: [f32; 4]| {
        ui::keep_width(s, pane, LEADING_START, r[0]);
        ui::keep_width(s, pane, LEADING_WIDTH, r[2]);
    });
    match crate::ui::tabs::strip_part(s, k) {
        None => leading,
        Some(tabs) => row().key("home-leading-tabs").w_full().gap(TOOLBAR_GAP).items_center().child(row().shrink_by(TITLE_SHRINK).child(leading)).child(row().grow(1.0).shrink().min_w(0.0).child(tabs.el())),
    }
}

fn actions(s: &App, k: &Kit) -> El {
    let room = room(s, k);
    let (pane, measure) = (s.chat().id, trailing_key(room, k));
    let new = if room == Room::Labels { ui::new_session_button(None, k) } else { ui::new_session_icon(None, k) };
    row().key("home-trailing").gap(10.0).items_center().child(talk(room, k)).child(new).on_layout(move |s: &mut App, b: [f32; 4]| {
        ui::keep_width(s, pane, &measure, b[2]);
        ui::keep_width(s, pane, TRAILING_END, b[0] + b[2]);
    })
}

fn body(s: &App, k: &Kit, main_kit: &Kit) -> El {
    let moves = moves(s);
    let mine = crate::over::needs_count(s);
    let (active, quiet) = active(s);
    let pane = s.chat().id;
    let body = col()
        .key("home-body")
        .w_full()
        .max_w(MAX_W + 2.0 * space::S32)
        .gap(space::S32)
        .px(space::S32)
        .pt(space::S24)
        .pb(space::S48)
        .on_layout_tx(move |s: &mut App, r: [f32; 4], tx: &mut Tx| {
            let known = s.chats.get(pane).is_some_and(|p| p.sizes.contains_key(BODY_W));
            if !ui::keep_width(s, pane, BODY_W, r[2]) {
                tx.live_only();
            } else if let Some(p) = s.chats.get_mut(pane).filter(|_| known) {
                p.sizes.retain(|key, _| !key.starts_with(CARD_H));
            }
        })
        .child(header(s, mine, active.len(), k))
        .child(your_move(s, &moves, k, main_kit))
        .child(projects(s, &active, &quiet, k));
    col().key("home-page").w_full().h_full().items_center().scroll(ScrollSpec { stick_bottom: false }).chain_on_layout_tx(height(s, VIEW_H.into())).child(body)
}

pub fn toolbar(s: &App, k: &Kit) -> (El, El) {
    (title(s, k), actions(s, k))
}

/// What other computers said about what needs the person there.
pub fn said_beside(s: &App) -> Vec<String> {
    let here = agenthail_ui::form::touch().then(crate::pairing::here);
    s.ov.inbox.inbox.iter().flat_map(|found| found.notes_beside(s.ov.own() == Own::Failed, here.as_deref())).collect()
}

/// That this computer's couldn't be read, if so.
pub fn trouble(s: &App) -> Option<String> {
    let again = if s.ov.inbox.reading() || s.link.opening() { " Trying again." } else { "" };
    (s.ov.own() == Own::Failed).then(|| format!("Couldn't read what needs you on {}.{again}", crate::pairing::here()))
}

/// A move as a plugin reads it.
pub fn about(s: &App, m: &Move) -> serde_json::Value {
    match m {
        Move::Decision(d) => serde_json::json!({ "id": m.id(), "title": decision_card::title_of(&s.ov.d, d), "who": decision_card::who(&s.ov.d, d), "project": decision_card::project_name(&s.ov.d, d), "since": d.since, "ago": s.ov.d.ago(&d.since) }),
        Move::Need(n) => serde_json::json!({ "id": m.id(), "title": crate::over::preview(&n.title), "who": n.who, "project": n.project, "since": n.at, "ago": s.ov.d.ago(&n.at) }),
    }
}

/// The card for the move with this id.
pub fn card_of(s: &App, id: &str, k: &Kit, main_kit: &Kit) -> Option<El> {
    moves(s).iter().find(|m| m.id() == id).map(|m| card(s, m, k, main_kit))
}

fn card(s: &App, m: &Move, k: &Kit, main_kit: &Kit) -> El {
    match m {
        Move::Decision(d) => decision_card::card(s, d, Some(crate::ui::waiting::QUESTIONS_MAX), k, main_kit),
        Move::Need(n) => overview::need_card(n, k),
    }
}

pub fn page(s: &App, cx: &mut Cx<App>, main_kit: &Kit) -> El {
    let k = cx.kit();
    let (main, title) = if agenthail_ui::form::touch() { (touch::body(s, &k, main_kit), touch::title(s, &k)) } else { (body(s, &k, main_kit), title(s, &k)) };
    let page = agenthail_ui::page::Page::new(main).title(title).actions(actions(s, &k));
    ui::frame(cx, s, Some(crate::shell::sidebar::sidebar(s, None, None, &k)), page, main_kit)
}
