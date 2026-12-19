use std::collections::HashSet;

use rune::{Cx, El, ScrollSpec, Tx, col, icon, row};
use rune_kit::shell::Toolbar;
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, KitCx};
use rune_theme_opencode::icons;

use feed::decisions::Decision;
use feed::derive::overview::digest_rows;

use crate::over::decision_card::{self, MAX_W};
use crate::over::overview::{self, catchup, parts};
use crate::over::ui::{self, Room};
use crate::over::{Need, Project, need_acts};
use crate::theme::{self, BODY, BODY_STRONG, META, PAGE, TITLE, radius, space};
use crate::{App, Screen};

const YOUR_MOVE: &str = "home-your-move";
const PROJECTS: &str = "home-projects";
const MORE_MOVES: &str = "home/your-move";
const QUIET: &str = "home/quiet";
const SHOWN_MOVES: usize = 3;
const ACTIVE_HOURS: f64 = 24.0 * 7.0;
const DIGEST_ITEMS: usize = 2;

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
    let mut rest: Vec<&Decision> = inbox.decisions.iter().filter(|d| !seen.contains(&d.id()) && !need_acts::stale(s, d)).collect();
    rest.sort_by(|a, b| a.rank().cmp(&b.rank()).then_with(|| a.since.cmp(&b.since)));
    out.extend(rest.into_iter().map(Move::Decision));
    out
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
    row().key(key.to_string()).radius(radius::PILL).hover(theme::hover()).on_press(on).child(parts::words(label, META, color, k))
}

fn working(s: &App) -> usize {
    s.ov.d.working(&feed::derive::needs::needy(&s.ov.needs, None))
}

fn sentence(s: &App, mine: Option<usize>, projects: usize, k: &Kit) -> El {
    let needs = match mine {
        Some(n) => clause(format!("{n} need{} you", if n == 1 { "s" } else { "" }), if n > 0 { theme::you() } else { theme::ink2() }, "home-count-needs", scroll_to(YOUR_MOVE), k),
        None => parts::words("Looking for what needs you", META, theme::ink2(), k),
    };
    let working = clause(
        format!("{} working", working(s)),
        theme::ink2(),
        "home-count-working",
        |s: &mut App, _: &mut Tx| {
            s.ov.list.status = Some("working".into());
            crate::over::go(s, Screen::Sessions);
        },
        k,
    );
    let across = (projects > 0).then(|| clause(format!("across {}", plural(projects, "project", "projects")), theme::ink2(), "home-count-projects", scroll_to(PROJECTS), k));
    let dot = || parts::words("·", META, theme::ink3(), k);
    let mut r = row().key("home-sentence").gap(space::S4).items_center().flex_wrap().child(needs);
    if crate::ui::connect::catalog_shown(s) {
        r = r.child(dot()).child(working);
    }
    if let Some(across) = across {
        r = r.child(dot()).child(across);
    }
    r
}

fn header(s: &App, mine: Option<usize>, projects: usize, k: &Kit) -> El {
    col().key("home-header").w_full().gap(space::S4).child(parts::words("Home", PAGE, theme::ink(), k)).child(sentence(s, mine, projects, k))
}

fn more_button(key: &str, label: String, fold: &'static str, k: &Kit) -> El {
    parts::text_button(&label, key.to_string(), k).on_press(move |s: &mut App| toggle(s, fold))
}

fn looking(s: &App, moves: &[Move]) -> bool {
    s.ov.inbox.inbox.is_none() && moves.is_empty() && s.client.is_some()
}

fn your_move(s: &App, moves: &[Move], k: &Kit, main_kit: &Kit) -> El {
    let mut c = col().key(YOUR_MOVE).w_full().gap(space::S12);
    if looking(s, moves) {
        return c.child(parts::heading("Your move", None, k)).child(crate::over::decisions_page::skeleton(k)).child(crate::over::decisions_page::skeleton(k));
    }
    let notes = s.ov.inbox.inbox.iter().flat_map(|found| found.notes.iter()).enumerate().map(|(i, note)| parts::words(note.clone(), META, theme::ink2(), k).wrap().key(format!("home-note-{i}")));
    if moves.is_empty() {
        let n = working(s);
        let said = if n == 0 { "Nothing needs you.".to_string() } else { format!("Nothing needs you. {} working.", plural(n, "agent is", "agents are")) };
        return c.child(parts::words(said, BODY, theme::ink2(), k).key("home-nothing")).children(notes);
    }
    c = c.child(row().w_full().gap(space::S8).items_center().child(parts::words("Your move", TITLE, theme::ink(), k)).child(parts::words(moves.len().to_string(), META, theme::you(), k)));
    c = c.children(notes);
    let open = s.ov.open_lanes.contains(MORE_MOVES);
    let shown = if open { moves.len() } else { moves.len().min(SHOWN_MOVES) };
    for m in &moves[..shown] {
        c = c.child(match m {
            Move::Decision(d) => decision_card::card(s, d, k, main_kit),
            Move::Need(n) => overview::need_card(n, k),
        });
    }
    if moves.len() > SHOWN_MOVES {
        let label = if open { "Show fewer".to_string() } else { format!("Show {} more", moves.len() - SHOWN_MOVES) };
        c = c.child(more_button("home-more-moves", label, MORE_MOVES, k));
    }
    c
}

fn digest_line(s: &App, p: &Project) -> String {
    let lines = s.ov.d.digest(p, s.ov.d.window(s.ov.looked.get(&p.key).map(String::as_str)));
    let rows = digest_rows(&lines, false);
    rows.shown.iter().take(DIGEST_ITEMS).map(|l| format!("{} \u{201c}{}\u{201d}", catchup::verb(l), ui::short_title(&l.text, 60))).collect::<Vec<_>>().join(" · ")
}

fn status(s: &App, p: &Project) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let needs = s.ov.needs.iter().filter(|n| n.project_key == p.key).count();
    if needs > 0 {
        out.push((format!("{needs} need{} you", if needs == 1 { "s" } else { "" }), true));
    }
    let working = overview::working(s, p);
    if working > 0 {
        out.push((format!("{working} working"), false));
    }
    match s.ov.d.last_shipped(&p.key).filter(|at| s.ov.d.hours(at) < ACTIVE_HOURS) {
        Some(at) => out.push((format!("shipped {} ago", s.ov.d.ago(&at)), false)),
        None if out.is_empty() && !p.last_active.is_empty() => out.push((format!("active {} ago", s.ov.d.ago(&p.last_active)), false)),
        None => {}
    }
    out
}

fn project_row(s: &App, p: &Project, k: &Kit) -> El {
    let key = format!("home-project-{}", p.key);
    let status = status(s, p);
    let digest = digest_line(s, p);
    let shows = (&p.key, &p.name, &status, &digest, k.text_size(1.0).to_bits());
    crate::over::rows::memo(key.clone(), shows, || {
        let open = p.key.clone();
        let mut line = row().gap(space::S4).items_center().shrink().min_w(0.0);
        for (i, (said, you)) in status.iter().enumerate() {
            if i > 0 {
                line = line.child(parts::words("·", META, theme::ink3(), k));
            }
            line = line.child(parts::words(said.clone(), META, if *you { theme::you() } else { theme::ink3() }, k));
        }
        let head = row().w_full().gap(space::S8).items_center().child(parts::words(p.name.clone(), BODY_STRONG, theme::ink(), k).truncate().shrink().min_w(0.0)).child(line);
        let mut about = col().grow(1.0).min_w(0.0).gap(space::S2).child(head);
        if !digest.is_empty() {
            about = about.child(parts::words(digest.clone(), META, theme::ink2(), k).truncate());
        }
        row()
            .key(key)
            .w_full()
            .min_h(k.text_size(52.0))
            .gap(space::S12)
            .px(space::S8)
            .py(space::S8)
            .radius(radius::CONTROL)
            .items_center()
            .hover(theme::hover())
            .on_press(move |s: &mut App| {
                s.ov.boards.insert(open.clone(), true);
                crate::over::go(s, Screen::Project(open.clone()));
            })
            .child(crate::marks::monogram(&p.name, k))
            .child(about)
            .child(icon(&icons::CHEVRON_RIGHT, k.text_size(14.0)).color(theme::ink3()))
    })
}

fn no_projects(k: &Kit) -> El {
    let add = crate::ui::quiet_button(Button::new("Add project"), k).control_size(ControlSize::Small).icon(&icons::PLUS).on_press(crate::over::projects::add).build(k).key("home-add-project");
    col().key("home-no-projects").w_full().gap(space::S12).items_start().child(parts::words("Add a project to start", BODY, theme::ink2(), k)).child(add)
}

fn projects(s: &App, active: &[&Project], quiet: &[&Project], k: &Kit) -> El {
    let mut c = col().key(PROJECTS).w_full().gap(space::S4).child(parts::heading("Projects", None, k).pb(space::S8));
    if !crate::ui::connect::catalog_shown(s) {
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

fn trailing_key(room: Room, needs: Option<usize>, k: &Kit) -> String {
    format!("home-trailing-{room:?}-{needs:?}-{}", k.text_size(1.0).to_bits())
}

fn room(s: &App, needs: Option<usize>, tabs: bool, k: &Kit) -> Room {
    let (Some(start), Some(end)) = (ui::fit_width(s, LEADING_START), ui::fit_width(s, TRAILING_END)) else { return Room::Labels };
    let title = crate::over::nav::width(s) + rune::text::advance("Home", k.text(BODY_STRONG));
    let lead = if tabs {
        let strip = if s.tabs.tabs.tabs().is_empty() { 0.0 } else { k.text_size(TOOLBAR_TABS_MIN) };
        ui::fit_width(s, LEADING_WIDTH).unwrap_or(title) + TOOLBAR_GAP + strip + crate::ui::tabs::notice_room(s, k)
    } else {
        title
    };
    let free = end - start - lead.max(k.text_size(ui::TOOLBAR_TITLE_MIN)) - ui::toolbar_fade(k);
    ui::room(s, free, |room| trailing_key(room, needs, k))
}

fn talk(room: Room, k: &Kit) -> El {
    let open = |_: &mut App| crate::voice::open("", "");
    if room == Room::Labels {
        return Button::new("Talk").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).icon(&icons::WAVEFORM).help("Talk to the orchestrator").on_press(open).build(k).key("talk");
    }
    rune_kit::IconButton::new(&icons::WAVEFORM).variant(rune_kit::IconButtonVariant::Ghost).control_size(ControlSize::Small).label("Talk").help("Talk to the orchestrator").on_press(open).build(k).key("talk")
}

fn toolbar(s: &App, k: &Kit) -> Toolbar {
    let leading = crate::over::nav::lead(s, k, ui::crumb(&[("Home", true)], k)).key("home-leading").on_layout(|s: &mut App, r: [f32; 4]| {
        ui::keep_width(s, LEADING_START, r[0]);
        ui::keep_width(s, LEADING_WIDTH, r[2]);
    });
    let tabs = crate::ui::tabs::strip_part(s, k, false);
    let needs = s.ov.needs_count();
    let room = room(s, needs, tabs.is_some(), k);
    let leading = match tabs {
        None => leading,
        Some(tabs) => row().key("home-leading-tabs").w_full().gap(TOOLBAR_GAP).items_center().child(row().shrink_by(TITLE_SHRINK).child(leading)).child(row().grow(1.0).shrink().min_w(0.0).child(tabs.el())),
    };
    let measure = trailing_key(room, needs, k);
    let new = if room == Room::Labels { ui::new_session_button(None, k) } else { ui::new_session_icon(None, k) };
    let trailing = row().key("home-trailing").gap(10.0).items_center().child(talk(room, k)).child(new).on_layout(move |s: &mut App, b: [f32; 4]| {
        ui::keep_width(s, &measure, b[2]);
        ui::keep_width(s, TRAILING_END, b[0] + b[2]);
    });
    Toolbar::new().leading(leading).trailing(trailing)
}

pub fn page(s: &App, cx: &mut Cx<App>, main_kit: &Kit) -> El {
    let k = cx.kit();
    let moves = moves(s);
    let mine = if looking(s, &moves) { None } else { s.ov.counted(moves.len()) };
    let (active, quiet) = active(s);
    let body = col()
        .key("home-body")
        .w_full()
        .max_w(MAX_W + 2.0 * space::S32)
        .gap(space::S32)
        .px(space::S32)
        .pt(space::S24)
        .pb(space::S48)
        .child(header(s, mine, active.len(), &k))
        .child(your_move(s, &moves, &k, main_kit))
        .child(projects(s, &active, &quiet, &k));
    let main = col().key("home-page").w_full().h_full().items_center().scroll(ScrollSpec { stick_bottom: false }).child(body);
    ui::frame(cx, s, Some(ui::sidebar(s, None, None, &k)), main, None, toolbar(s, &k), main_kit)
}
