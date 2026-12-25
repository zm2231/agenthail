use std::collections::HashMap;

use feed::catalog::{Session, State as Doing};
use feed::decisions::Own;
use feed::derive::needs::need_of as find_need;
use feed::derive::sessions::live;
use feed::listing::{Choice, SCOPES, STATUSES, TreeCheckout, TreeProject, project_choices, status_label, tree};
use rune::{Color, Cx, El, ScrollSpec, col, el, icon, row, text, text_input};
use agenthail_ui::menu::Select;
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, KitCx, SegmentedControl};
use rune_theme_opencode::icons;

use agenthail_ui::form;
use agenthail_ui::page::Page;
use crate::marks::Mark;
use crate::shell::rows::{self, Second};
use crate::over::ui::{self, BODY, BODY_STRONG, CAPTION, META, PAGE, base, weak};
use agenthail_ui::theme;
use crate::App;
use crate::over::listing::{State, change, state};
use crate::ui::chat_pane;

pub fn need_of<'a>(s: &'a App, x: &Session) -> Option<&'a crate::over::Need> {
    find_need(&s.ov.needs, &x.id, None)
}

fn agent(x: &Session) -> String {
    let mut c = x.surface.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

pub fn status_line(s: &App, x: &Session, k: &Kit) -> (String, Color, bool) {
    if let Some(n) = need_of(s, x) {
        return (format!("{}: {}", n.wanted(), ui::short_title(&crate::over::preview(&n.title), 90)), ui::needs_color(k), false);
    }
    if let Some(m) = &x.moving {
        let label = if x.archived { format!("Archived · {}", m.label()) } else { m.label() };
        return (label, weak(k), true);
    }
    if x.archived {
        let gist = s.ov.d.gist(x);
        return (if gist == x.display.label { "Archived".into() } else { format!("Archived · {gist}") }, weak(k), false);
    }
    let offset = |t: time::OffsetDateTime| crate::ui::session_ops::offset(t).whole_seconds();
    if let Some(note) = feed::snooze::note(x, time::OffsetDateTime::now_utc(), crate::ui::background::clock(), offset) {
        return (note, weak(k), false);
    }
    if live(x, &s.ov.needs) {
        let verb = Some(crate::over::preview(&x.display.detail)).filter(|t| !t.is_empty()).unwrap_or_else(|| "Working".to_string());
        return (verb, weak(k), true);
    }
    (s.ov.d.gist(x), base(k), false)
}

fn mark(s: &App, x: &Session) -> Option<Mark> {
    if need_of(s, x).is_some() { Some(Mark::YourMove) } else { Mark::of(x, live(x, &s.ov.needs)) }
}

/// All a chat's row in the list shows, for it to be drawn without the app at hand.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Shown {
    pub row: rows::ChatRow,
    place: String,
}

impl Shown {
    pub fn el(&self, k: &Kit) -> El {
        let (id, place) = (format!("srow-{}", self.row.id), &self.place);
        agenthail_ui::rows::memo(id.clone(), self, || crate::shell::sidebar::chat_row(&self.row, crate::shell::sidebar::LISTED, k).key(id).help(place.clone()))
    }
}

pub fn session_row(s: &App, x: &Session, depth: u8, computer: Option<String>, k: &Kit) -> Shown {
    let branch = x.checkout.branch.clone().unwrap_or_default();
    let mut place = vec![s.ov.d.role(x).to_string(), agent(x), x.host.name.clone()];
    if !branch.is_empty() {
        place.push(branch);
    }
    let place = place.join(" · ");
    let mut c = rows::chat_row(s, x, depth, s.ov.d.is_lead(&x.id), None);
    c.mark = mark(s, x);
    c.computer = computer;
    if c.second.is_none() {
        let (line, _, _) = status_line(s, x, k);
        c.second = Some(crate::over::preview(&line)).filter(|l| l != "Working").map(Second::Gist);
    }
    c.trailing = if x.archived || !live(x, &s.ov.needs) && x.state(s.ov.d.shown) != Doing::Done {
        Some(s.ov.d.ago(&x.last_active))
    } else if !live(x, &s.ov.needs) {
        Some(format!("done {}", s.ov.d.ago(&x.last_active)))
    } else {
        None
    };
    Shown { row: c, place }
}

const ALL_PROJECTS: &str = "All projects";
const ALL_STATUSES: &str = "All statuses";
const ALL_AGENTS: &str = "All agents";

fn checkout_line(c: &TreeCheckout, k: &Kit) -> El {
    let mut line = row().gap(theme::space::S4).items_center().pl(theme::space::S8).pt(theme::space::S8).pb(theme::space::S2).child(icon(&icons::BRANCH, k.text_size(11.0)).color(theme::ink3())).child(text(c.label.clone()).font(k.text(META.mono())).color(theme::ink3()).truncate().shrink());
    if c.dirty {
        line = line.child(el().size(5.0, 5.0).radius(2.5).fill(theme::ink3()).label("Uncommitted changes"));
    }
    if let Some(host) = &c.host {
        line = line.child(text(format!("on {host}")).font(k.text(META)).color(theme::ink3()));
    }
    line.key(format!("checkout-{}", c.id))
}

fn needs_count(n: usize, k: &Kit) -> El {
    text(n.to_string()).font(k.text(CAPTION)).color(theme::you())
}

pub fn shown_in<'a>(s: &App, p: &TreeProject<'a>) -> TreeProject<'a> {
    p.shown(state(s).expanded.contains(&p.id), s.selected())
}

/// What a project's heading says of its chats.
pub struct Facts {
    pub needs: usize,
    pub working: usize,
    pub hosts: Vec<String>,
}

pub fn facts(s: &App, p: &TreeProject) -> Facts {
    let rows: Vec<&Session> = p.checkouts.iter().flat_map(|c| c.families.iter().flat_map(|f| f.rows.iter().filter(|r| !r.context_only).map(|r| r.session))).collect();
    let needy = feed::derive::needs::needy(&s.ov.needs, None);
    let working = rows.iter().filter(|x| feed::derive::sessions::counted_working(x, &needy)).count();
    let needs = if s.ov.own() == Own::Heard { rows.iter().filter(|x| !x.archived && need_of(s, x).is_some()).count() } else { 0 };
    Facts { needs, working, hosts: p.hosts(&crate::pairing::here()) }
}

fn project_group(s: &App, p: &TreeProject, computers: &HashMap<String, String>, k: &Kit) -> El {
    let expanded = state(s).expanded.contains(&p.id);
    let keeping = s.selected();
    let shown = shown_in(s, p);
    let Facts { needs, working, hosts } = facts(s, p);
    let name = text(p.name.clone()).font(k.text(BODY_STRONG)).color(theme::ink()).truncate();
    let name = if form::compact() { name.max_w(k.text_size(200.0)).shrink_by(0.0) } else { name.shrink() };
    let mut head = row()
        .key(format!("group-head-{}", p.id))
        .w_full()
        .h(form::target(k.text_size(30.0)))
        .gap(theme::space::S8)
        .items_center()
        .px(theme::space::S8)
        .radius(theme::radius::CONTROL)
        .child(crate::marks::monogram(&p.name, k))
        .child(name);
    if needs > 0 {
        head = head.child(needs_count(needs, k).help(feed::derive::text::needs_you(needs)));
    }
    let mut facts = vec![p.chats_label()];
    if working > 0 {
        facts.push(format!("{working} working"));
    }
    if !hosts.is_empty() {
        facts.push(format!("on {}", hosts.join(", ")));
    }
    let facts = text(facts.join(" · ")).font(k.text(META)).color(theme::ink3());
    let facts = if form::compact() { facts.truncate().shrink_by(12.0).min_w(0.0) } else { facts };
    head = head.child(ui::spacer()).child(facts);
    if s.ov.d.project(&p.id).is_some() {
        let key = p.id.clone();
        head = head.hover(theme::hover()).help("Open project").on_press(move |s: &mut App| crate::over::nav::go(s, agenthail_ui::nav::Route::project(key.clone())));
    }
    let branches = p.shows_checkouts();
    let mut body = col().w_full().gap(theme::space::S2);
    for c in &shown.checkouts {
        if branches {
            body = body.child(checkout_line(c, k));
        }
        for f in &c.families {
            for r in &f.rows {
                body = body.child(session_row(s, r.session, r.depth, computers.get(&r.session.id).cloned(), k).el(k));
            }
        }
    }
    if let Some(more) = p.more_label(expanded, keeping) {
        let (pane, id) = (s.chat().id, p.id.clone());
        body = body.child(
            row()
                .key(format!("more-{}", p.id))
                .h(form::target(k.text_size(30.0)))
                .items_center()
                .pl(theme::space::S8 + k.text_size(14.0) + theme::space::S8)
                .pr(theme::space::S8)
                .radius(theme::radius::CONTROL)
                .hover(theme::hover())
                .role("button")
                .label(more.clone())
                .focusable(true)
                .on_press(move |s: &mut App| {
                    change(s, pane, |list| {
                        if !list.expanded.remove(&id) {
                            list.expanded.insert(id.clone());
                        }
                    })
                })
                .child(text(more).font(k.text(META)).color(theme::ink2())),
        );
    }
    col().key(format!("group-{}", p.id)).w_full().gap(theme::space::S2).child(head).child(body)
}

fn project_choice(s: &App, id: &str, name: &str) -> Choice {
    let mut c = Choice::of_id(id, name);
    if let Some(r) = s.ov.d.record(id) {
        c.lead = r.coordinators.first().map(|l| format!("@{}", l.name)).filter(|n| n.len() > 1);
        if let Some(at) = r.checkouts.iter().find(|x| !x.archived && !x.root_path.is_empty()) {
            c.folder = Some(at.root_path.clone());
            c.host = (!at.host.local()).then(|| at.host.name.clone()).filter(|n| !n.is_empty());
        }
    }
    c
}

/// The projects to choose from, by id, with those of one name told apart.
pub fn known_projects(s: &App) -> Vec<(String, String)> {
    let known: Vec<Choice> = s.ov.d.projects.iter().map(|p| (p.key.as_str(), p.name.as_str())).chain(state(s).projects().iter().map(|(id, name)| (id.as_str(), name.as_str()))).map(|(id, name)| project_choice(s, id, name)).collect();
    project_choices(&known)
}

fn bar(s: &App, layer: &mut Vec<El>, k: &Kit) -> El {
    let pane = s.chat().id;
    let view = state(s).listing.as_ref().filter(|_| crate::over::listing::current(s)).map(|l| &l.view);
    let compact = form::compact();
    let labels: Vec<String> = SCOPES.iter().map(|(label, scope)| view.filter(|_| !compact).and_then(|v| v.count(scope)).map_or(label.to_string(), |n| format!("{label} {n}"))).collect();
    let scopes = SegmentedControl::new(&labels, Some(state(s).scope)).label("Show");
    let scopes = ui::filter_wide(scopes).on_pick(move |s: &mut App, i, _| change(s, pane, |list| list.scope = i)).build(k).key("chats-scope");

    let mut statuses: Vec<String> = vec![ALL_STATUSES.into()];
    statuses.extend(STATUSES.iter().map(|(_, label)| label.to_string()));
    let status = state(s).status.as_deref().map_or(ALL_STATUSES.to_string(), status_label);
    let status = Select::new(s.chat().key("status-filter"), &statuses)
        .title("Status")
        .current(Some(&status))
        .open(state(s).status_open)
        .on_toggle(move |s: &mut App| change(s, pane, |list| list.status_open = !list.status_open))
        .on_close(move |s: &mut App| change(s, pane, |list| list.status_open = false))
        .on_choose(move |s: &mut App, v: &str, _| {
            change(s, pane, |list| {
                list.status = STATUSES.iter().find(|(_, label)| *label == v).map(|(kind, _)| kind.to_string());
                list.status_open = false;
            })
        })
        .build(k, layer);

    let mut surfaces: Vec<String> = vec![ALL_AGENTS.into()];
    surfaces.extend(state(s).surfaces().iter().map(|x| feed::projects::surface_label(x)));
    let surface = state(s).surface.as_deref().map_or(ALL_AGENTS.to_string(), feed::projects::surface_label);
    let surface = Select::new(s.chat().key("surface-filter"), &surfaces)
        .title("Agent")
        .current(Some(&surface))
        .open(state(s).surface_open)
        .on_toggle(move |s: &mut App| change(s, pane, |list| list.surface_open = !list.surface_open))
        .on_close(move |s: &mut App| change(s, pane, |list| list.surface_open = false))
        .on_choose(move |s: &mut App, v: &str, _| {
            change(s, pane, |list| {
                list.surface = list.surfaces().iter().find(|x| feed::projects::surface_label(x) == v).cloned();
                list.surface_open = false;
            })
        })
        .build(k, layer);

    let choices = known_projects(s);
    let mut names: Vec<String> = vec![ALL_PROJECTS.into()];
    names.extend(choices.iter().map(|(_, label)| label.clone()));
    let current = state(s).project.as_deref().and_then(|key| choices.iter().find(|(id, _)| id == key)).map_or(ALL_PROJECTS.to_string(), |(_, label)| label.clone());
    let project = Select::new(s.chat().key("project-filter"), &names)
        .title("Project")
        .current(Some(&current))
        .open(state(s).project_open)
        .on_toggle(move |s: &mut App| change(s, pane, |list| list.project_open = !list.project_open))
        .on_close(move |s: &mut App| change(s, pane, |list| list.project_open = false))
        .on_choose(move |s: &mut App, v: &str, _| {
            change(s, pane, |list| {
                list.project = choices.iter().find(|(_, label)| label == v).map(|(id, _)| id.clone());
                list.project_open = false;
            })
        })
        .build(k, layer);

    let search = row()
        .w(240.0)
        .shrink()
        .min_w(120.0)
        .gap(theme::space::S8)
        .items_center()
        .px(theme::space::S8)
        .py(theme::space::S4)
        .min_h(form::target(0.0))
        .radius(theme::radius::CONTROL)
        .fill(theme::raised())
        .child(icon(&icons::MAGNIFYING_GLASS, k.text_size(14.0)).color(theme::ink3()))
        .child(
            text_input(&state(s).query, k.text(BODY))
                .single_line()
                .key(s.chat().key("sessions-search"))
                .label("Search chats")
                .grow(1.0)
                .shrink()
                .color(theme::ink())
                .placeholder("Search chats".to_string(), theme::ink3())
                .on_edit(move |s: &mut App| s.chats.edit(pane, |p| Some(&mut p.page_mut::<State>().query))),
        );
    let refined = state(s).status.is_some() || state(s).surface.is_some();
    let clear = || Button::new("Clear filters").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(move |s: &mut App| change(s, pane, State::clear_refinement)).build(k);
    if compact {
        let filters = row().w_full().gap(theme::space::S8).items_center().flex_wrap().child(status).child(surface).child(project).children(refined.then(clear));
        let found = col().w_full().gap(theme::space::S12).child(search.w_full()).child(scopes);
        return col().w_full().gap(theme::space::S12).child(crate::shell::beside::head("sessions", form::gutter(theme::space::S24), found)).child(filters);
    }
    let head = row().w_full().gap(theme::space::S12).items_center().child(text("Chats".to_string()).font(k.text(PAGE)).color(theme::ink())).child(ui::spacer()).child(search);
    let mut bar = row().w_full().gap(theme::space::S8).items_center().flex_wrap().child(scopes).child(ui::spacer()).child(status).child(surface);
    if refined {
        bar = bar.child(clear());
    }
    col().w_full().gap(theme::space::S16).child(head).child(bar.child(project))
}

pub fn empty_note(s: &App) -> &'static str {
    if s.hosts.client().is_none() {
        "Connect to Agenthail to list chats."
    } else if state(s).loading() || !crate::over::listing::current(s) && state(s).error.is_none() {
        "Loading…"
    } else if state(s).error.is_some() {
        ""
    } else if SCOPES[state(s).scope.min(SCOPES.len() - 1)].1 == "archived" {
        "No archived chats."
    } else if state(s).status.as_deref() == Some("waiting") {
        "No chats need you."
    } else if SCOPES[state(s).scope.min(SCOPES.len() - 1)].1 == "running" {
        "No chats are working."
    } else {
        "No chats match."
    }
}

pub fn lists_rows(s: &App) -> bool {
    !groups(s).is_empty()
}

/// What was read, if it's what's asked for now.
pub fn listed(s: &App) -> Option<&feed::listing::Listing> {
    state(s).listing.as_ref().filter(|_| crate::over::listing::current(s))
}

pub fn groups(s: &App) -> Vec<TreeProject<'_>> {
    listed(s).map(|l| tree(&l.view, |id| s.ov.d.session(id).or_else(|| l.rows.get(id)))).unwrap_or_default()
}

/// The computers of chats that would otherwise look alike, by the chats' ids.
pub fn computers(s: &App, visible: &[TreeProject]) -> HashMap<String, String> {
    rows::alike(s, visible.iter().flat_map(|p| &p.checkouts).flat_map(|c| &c.families).flat_map(|f| &f.rows).map(|r| r.session))
}

pub fn view(s: &App, cx: &mut Cx<App>, layer: &mut Vec<El>, main_kit: &Kit) -> El {
    let k = cx.kit();
    let mut list = col().w_full().max_w(880.0).gap(theme::space::S24).px(form::gutter(theme::space::S32)).pt(form::gutter(theme::space::S24)).pb(theme::space::S32).child(bar(s, layer, &k));
    let (listing, projects) = (listed(s), groups(s));
    if projects.is_empty() {
        let note = empty_note(s);
        if !note.is_empty() {
            list = list.child(text(note.to_string()).font(k.text(BODY)).color(theme::ink2()).pt(theme::space::S8));
        }
    }
    let visible: Vec<TreeProject> = projects.iter().map(|p| shown_in(s, p)).collect();
    let computers = computers(s, &visible);
    for p in &projects {
        list = list.child(project_group(s, p, &computers, &k));
    }
    if let Some(error) = &state(s).error {
        list = list.child(
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .child(text(error.clone()).font(k.text(META)).color(theme::fail()).wrap().shrink())
                .child(Button::new("Try again").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(chat_pane::act(s.chat().id, |s, _| crate::over::listing::retry(s))).build(&k).key("sessions-retry")),
        );
    } else if state(s).loading_more() {
        list = list.child(text("Loading…".to_string()).font(k.text(META)).color(theme::ink3()));
    } else if listing.is_some_and(|l| l.next.is_some()) {
        list = list.child(Button::new("Show more").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(chat_pane::act(s.chat().id, |s, _| crate::over::listing::more(s))).build(&k).key("sessions-more"));
    }
    let main = crate::shell::beside::scrolls_headed("sessions", col().w_full().h_full().items_center().scroll(ScrollSpec { stick_bottom: false }), 0.0).child(list);
    let page = Page::new(main).title(crate::over::nav::title(s, &k, ui::crumb(&[("Chats", true)], &k))).actions(ui::needs_button(s, &k));
    ui::frame(cx, s, Some(crate::shell::sidebar::sidebar(s, None, None, &k)), page, main_kit)
}

pub fn route() -> agenthail_ui::nav::Route {
    agenthail_ui::nav::Route::chats()
}

/// Goes to the list of chats, wherever it's open, and narrows it.
pub fn open(s: &mut App, narrow: impl FnOnce(&mut State)) {
    crate::over::nav::go(s, route());
    change(s, s.chats.active(), narrow);
}

pub fn show_surface(s: &mut App, surface: &str) {
    crate::menubar::front(s);
    open(s, |list| {
        list.query = rune::TextEdit::new("");
        list.scope = SCOPES.iter().position(|(_, scope)| *scope == "all").unwrap_or_default();
        list.surface = Some(surface.to_string());
    });
}
