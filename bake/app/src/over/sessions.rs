use feed::catalog::{Session, State};
use feed::derive::needs::need_of as find_need;
use feed::derive::sessions::live;
use feed::listing::{Choice, SCOPES, STATUSES, TreeCheckout, TreeProject, project_choices, status_label, tree};
use rune::{Color, Cx, El, ScrollSpec, col, el, icon, row, text, text_input};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, KitCx, SegmentedControl, Select};
use rune_theme_opencode::icons;

use crate::marks::Mark;
use crate::over::chat_row::{self, ChatRow};
use crate::over::ui::{self, BODY, BODY_STRONG, CAPTION, META, PAGE, base, weak};
use crate::theme;
use crate::over::go;
use crate::{App, Screen};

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

#[derive(Hash)]
enum Trailing {
    Live,
    Done(String),
    Idle(String),
    Archived(String),
}

fn paged(s: &App, id: &str) -> Option<Session> {
    if s.ov.d.session(id).is_some() {
        return None;
    }
    s.ov.list.listing.as_ref().and_then(|l| l.rows.get(id)).cloned()
}

pub fn session_row(s: &App, x: &Session, depth: u8, selected: bool, k: &Kit) -> El {
    let branch = x.checkout.branch.clone().unwrap_or_default();
    let mut place = vec![s.ov.d.role(x).to_string(), agent(x), x.host.name.clone()];
    if !branch.is_empty() {
        place.push(branch);
    }
    let place = place.join(" · ");
    let (line, _, _) = status_line(s, x, k);
    let trailing = if x.archived {
        Trailing::Archived(s.ov.d.ago(&x.last_active))
    } else if live(x, &s.ov.needs) {
        Trailing::Live
    } else if x.state(s.ov.d.shown) == State::Done {
        Trailing::Done(s.ov.d.ago(&x.last_active))
    } else {
        Trailing::Idle(s.ov.d.ago(&x.last_active))
    };
    let title = s.ov.d.title(x);
    let marks = crate::ui::session_menu::Marks::of(x);
    let dot = mark(s, x);
    let lead = s.ov.d.is_lead(&x.id);
    let color = if need_of(s, x).is_some() || x.waits_on_person() {
        theme::you()
    } else if dot == Some(Mark::Failed) {
        theme::fail()
    } else {
        theme::ink2()
    };
    let shows = (&x.id, depth, selected, &place, &line, color, &trailing, &title, marks, dot, lead, &x.surface);
    crate::over::rows::memo(format!("srow-{}", x.id), shows, || {
        let id = x.id.clone();
        let menu_id = x.id.clone();
        let trailing = match &trailing {
            Trailing::Live => None,
            Trailing::Done(ago) => Some(format!("done {ago}")),
            Trailing::Idle(ago) => Some(ago.clone()),
            Trailing::Archived(ago) => Some(ago.clone()),
        };
        let row = ChatRow {
            mark: dot,
            title: title.clone(),
            lead,
            surface: x.surface.clone(),
            second: Some((crate::over::preview(&line), color)),
            trailing,
            marks: Some(crate::ui::session_menu::drawn_marks(marks, k)),
            depth,
            selected,
        };
        chat_row::view(row, k)
            .key(format!("srow-{}", x.id))
            .help(place.clone())
            .on_press(move |s: &mut App| {
                if let Some(row) = paged(s, &id) {
                    crate::over::search::pin_read(s, row);
                }
                crate::over::open_session(s, &id)
            })
            .on_secondary_press(move |s: &mut App, p, _: &mut rune::Tx| {
                if let Some(row) = paged(s, &menu_id) {
                    crate::over::search::pin_read(s, row);
                }
                crate::ui::session_menu::open_at(s, &menu_id, p)
            })
    })
}

const ALL_PROJECTS: &str = "All projects";
const ALL_STATUSES: &str = "All statuses";
const ALL_SURFACES: &str = "All surfaces";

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

fn needs_pill(n: usize, k: &Kit) -> El {
    row().h(k.text_size(16.0)).px(5.0).radius(theme::radius::PILL).items_center().fill(theme::paint().you_fill).child(text(n.to_string()).font(k.text(CAPTION)).color(theme::on_you()))
}

fn project_group(s: &App, p: &TreeProject, k: &Kit) -> El {
    let expanded = s.ov.list.expanded.contains(&p.id);
    let keeping = s.selected.as_deref();
    let shown = p.shown(expanded, keeping);
    let rows: Vec<&Session> = p.checkouts.iter().flat_map(|c| c.families.iter().flat_map(|f| f.rows.iter().filter(|r| !r.context_only).map(|r| r.session))).collect();
    let needy = feed::derive::needs::needy(&s.ov.needs, None);
    let needed = |x: &Session| !x.archived && (need_of(s, x).is_some() || x.waits_on_person());
    let working = rows.iter().filter(|x| feed::derive::sessions::counted_working(x, &needy)).count();
    let needs = rows.iter().filter(|x| needed(x)).count();
    let mut head = row()
        .key(format!("group-head-{}", p.id))
        .w_full()
        .h(k.text_size(30.0))
        .gap(theme::space::S8)
        .items_center()
        .px(theme::space::S8)
        .radius(theme::radius::CONTROL)
        .child(crate::marks::monogram(&p.name, k))
        .child(text(p.name.clone()).font(k.text(BODY_STRONG)).color(theme::ink()).truncate().shrink());
    if needs > 0 {
        head = head.child(needs_pill(needs, k).help(format!("{needs} need you{}", if s.ov.needs_count().is_some() { "" } else { " so far" })));
    }
    let mut facts = vec![p.chats_label()];
    if working > 0 {
        facts.push(format!("{working} working"));
    }
    let hosts = p.hosts();
    if !hosts.is_empty() {
        facts.push(format!("on {}", hosts.join(", ")));
    }
    head = head.child(ui::spacer()).child(text(facts.join(" · ")).font(k.text(META)).color(theme::ink3()));
    if s.ov.d.project(&p.id).is_some() {
        let key = p.id.clone();
        head = head.hover(theme::hover()).help("Open project").on_press(move |s: &mut App| go(s, Screen::Project(key.clone())));
    }
    let branches = p.shows_checkouts();
    let mut body = col().w_full().gap(theme::space::S2);
    for c in &shown.checkouts {
        if branches {
            body = body.child(checkout_line(c, k));
        }
        for f in &c.families {
            for r in &f.rows {
                body = body.child(session_row(s, r.session, r.depth, false, k));
            }
        }
    }
    if let Some(more) = p.more_label(expanded, keeping) {
        let id = p.id.clone();
        body = body.child(
            row()
                .key(format!("more-{}", p.id))
                .h(k.text_size(30.0))
                .items_center()
                .pl(theme::space::S8 + k.text_size(14.0) + theme::space::S8)
                .pr(theme::space::S8)
                .radius(theme::radius::CONTROL)
                .hover(theme::hover())
                .role("button")
                .label(more.clone())
                .focusable(true)
                .on_press(move |s: &mut App| {
                    if !s.ov.list.expanded.remove(&id) {
                        s.ov.list.expanded.insert(id.clone());
                    }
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

fn bar(s: &App, layer: &mut Vec<El>, k: &Kit) -> El {
    let view = s.ov.list.listing.as_ref().filter(|_| crate::over::listing::current(s)).map(|l| &l.view);
    let labels: Vec<String> = SCOPES.iter().map(|(label, scope)| view.and_then(|v| v.count(scope)).map_or(label.to_string(), |n| format!("{label} {n}"))).collect();
    let scopes = SegmentedControl::new(&labels, Some(s.ov.list.scope)).label("Show").fit().on_pick(|s: &mut App, i, _| s.ov.list.scope = i).build(k);

    let mut statuses: Vec<String> = vec![ALL_STATUSES.into()];
    statuses.extend(STATUSES.iter().map(|(_, label)| label.to_string()));
    let status = s.ov.list.status.as_deref().map_or(ALL_STATUSES.to_string(), status_label);
    let status = Select::new("status-filter", &statuses)
        .current(Some(&status))
        .open(s.ov.list.status_open)
        .on_toggle(|s: &mut App| s.ov.list.status_open = !s.ov.list.status_open)
        .on_close(|s: &mut App| s.ov.list.status_open = false)
        .on_choose(|s: &mut App, v: &str, _| {
            s.ov.list.status = STATUSES.iter().find(|(_, label)| *label == v).map(|(kind, _)| kind.to_string());
            s.ov.list.status_open = false;
        })
        .build(k, layer);

    let mut surfaces: Vec<String> = vec![ALL_SURFACES.into()];
    surfaces.extend(s.ov.list.surfaces().iter().map(|x| feed::projects::surface_label(x)));
    let surface = s.ov.list.surface.as_deref().map_or(ALL_SURFACES.to_string(), feed::projects::surface_label);
    let surface = Select::new("surface-filter", &surfaces)
        .current(Some(&surface))
        .open(s.ov.list.surface_open)
        .on_toggle(|s: &mut App| s.ov.list.surface_open = !s.ov.list.surface_open)
        .on_close(|s: &mut App| s.ov.list.surface_open = false)
        .on_choose(|s: &mut App, v: &str, _| {
            s.ov.list.surface = s.ov.list.surfaces().iter().find(|x| feed::projects::surface_label(x) == v).cloned();
            s.ov.list.surface_open = false;
        })
        .build(k, layer);

    let known: Vec<Choice> = s.ov.d.projects.iter().map(|p| (p.key.as_str(), p.name.as_str())).chain(s.ov.list.projects().iter().map(|(id, name)| (id.as_str(), name.as_str()))).map(|(id, name)| project_choice(s, id, name)).collect();
    let choices = project_choices(&known);
    let mut names: Vec<String> = vec![ALL_PROJECTS.into()];
    names.extend(choices.iter().map(|(_, label)| label.clone()));
    let current = s.ov.sessions_project.as_deref().and_then(|key| choices.iter().find(|(id, _)| id == key)).map_or(ALL_PROJECTS.to_string(), |(_, label)| label.clone());
    let project = Select::new("project-filter", &names)
        .current(Some(&current))
        .open(s.ov.sessions_project_open)
        .on_toggle(|s: &mut App| s.ov.sessions_project_open = !s.ov.sessions_project_open)
        .on_close(|s: &mut App| s.ov.sessions_project_open = false)
        .on_choose(move |s: &mut App, v: &str, _| {
            s.ov.sessions_project = choices.iter().find(|(_, label)| label == v).map(|(id, _)| id.clone());
            s.ov.sessions_project_open = false;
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
        .radius(theme::radius::CONTROL)
        .fill(theme::raised())
        .child(icon(&icons::MAGNIFYING_GLASS, k.text_size(14.0)).color(theme::ink3()))
        .child(
            text_input(&s.ov.sessions_query, k.text(BODY))
                .single_line()
                .key("sessions-search")
                .label("Search chats")
                .grow(1.0)
                .shrink()
                .color(theme::ink())
                .placeholder("Search chats".to_string(), theme::ink3())
                .on_edit(|s: &mut App| &mut s.ov.sessions_query),
        );
    let head = row().w_full().gap(theme::space::S12).items_center().child(text("Chats".to_string()).font(k.text(PAGE)).color(theme::ink())).child(ui::spacer()).child(search);
    let mut bar = row().w_full().gap(theme::space::S8).items_center().flex_wrap().child(scopes).child(ui::spacer()).child(status).child(surface);
    if s.ov.list.status.is_some() || s.ov.list.surface.is_some() {
        bar = bar.child(Button::new("Clear filters").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(|s: &mut App| s.ov.list.clear_refinement()).build(k));
    }
    col().w_full().gap(theme::space::S16).child(head).child(bar.child(project))
}

fn empty_note(s: &App) -> &'static str {
    if s.client.is_none() {
        "Connect to Agenthail to list chats."
    } else if s.ov.list.loading() || !crate::over::listing::current(s) && s.ov.list.error.is_none() {
        "Loading…"
    } else if s.ov.list.error.is_some() {
        ""
    } else if SCOPES[s.ov.list.scope.min(SCOPES.len() - 1)].1 == "archived" {
        "No archived chats."
    } else if s.ov.list.status.as_deref() == Some("waiting") {
        "No chats need you."
    } else if SCOPES[s.ov.list.scope.min(SCOPES.len() - 1)].1 == "running" {
        "No chats are working."
    } else {
        "No chats match."
    }
}

pub fn view(s: &App, cx: &mut Cx<App>, layer: &mut Vec<El>, main_kit: &Kit) -> El {
    let k = cx.kit();
    let mut list = col().w_full().max_w(880.0).gap(theme::space::S24).px(theme::space::S32).pt(theme::space::S24).pb(theme::space::S32).child(bar(s, layer, &k));
    let listing = s.ov.list.listing.as_ref().filter(|_| crate::over::listing::current(s));
    let projects = listing.map(|l| tree(&l.view, |id| s.ov.d.session(id).or_else(|| l.rows.get(id)))).unwrap_or_default();
    if projects.is_empty() {
        let note = empty_note(s);
        if !note.is_empty() {
            list = list.child(text(note.to_string()).font(k.text(BODY)).color(theme::ink2()).pt(theme::space::S8));
        }
    }
    for p in &projects {
        list = list.child(project_group(s, p, &k));
    }
    if let Some(error) = &s.ov.list.error {
        list = list.child(
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .child(text(error.clone()).font(k.text(META)).color(theme::fail()).wrap().shrink())
                .child(Button::new("Try again").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(crate::over::listing::retry).build(&k).key("sessions-retry")),
        );
    } else if s.ov.list.loading_more() {
        list = list.child(text("Loading…".to_string()).font(k.text(META)).color(theme::ink3()));
    } else if listing.is_some_and(|l| l.next.is_some()) {
        list = list.child(Button::new("Show more").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(crate::over::listing::more).build(&k).key("sessions-more"));
    }
    let main = col().key("sessions").w_full().h_full().items_center().fill(theme::ground()).scroll(ScrollSpec { stick_bottom: false }).child(list);
    let toolbar = crate::over::nav::toolbar(s, &k).leading(ui::crumb(&[("Chats", true)], &k)).trailing(ui::needs_button(s, &k));
    ui::frame(cx, s, Some(crate::shell::sidebar::sidebar(s, None, None, &k)), main, None, toolbar, main_kit)
}

pub fn show_surface(s: &mut App, surface: &str) {
    s.ov.sessions_query = rune::TextEdit::new("");
    s.ov.list.scope = SCOPES.iter().position(|(_, scope)| *scope == "all").unwrap_or_default();
    s.ov.list.surface = Some(surface.to_string());
    crate::menubar::front(s);
    go(s, Screen::Sessions);
}
