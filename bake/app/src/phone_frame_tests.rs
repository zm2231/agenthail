use agenthail_ui::form;
use agenthail_ui::nav::{ProjectView, Route};

use super::phone::*;
use super::phone_pages::{Chat, Data, chat_open, opened, opened_from};
use super::*;
use crate::over::nav;

const KEYBOARD: f32 = 340.0;

fn pages() -> Vec<(&'static str, &'static str, Route)> {
    vec![
        ("home", "home-page", Route::Home),
        ("project", "board", Route::project("p1")),
        ("decisions", "decisions-page", Route::Project { key: "p1".into(), view: ProjectView::Decisions }),
        ("work", "lanes", Route::Project { key: "p1".into(), view: ProjectView::Work }),
        ("chats", "sessions", Route::Sessions { filter: Default::default(), project: None }),
        ("apps", "extensions", Route::Apps),
        ("new-chat", "new-session", Route::NewSession { project: None }),
        ("chat", "transcript-a", Route::session("a")),
    ]
}

fn go(rt: &mut Runtime<App>, route: Route) {
    if let Route::NewSession { .. } = route {
        rt.update(|s, tx| crate::ui::new_session::open(s, Default::default(), tx));
    } else {
        rt.update(move |s, _| nav::go(s, route));
    }
    frames(rt);
}

fn shown(rt: &mut Runtime<App>) {
    for _ in 0..3 {
        frames(rt);
        settle_poll(rt);
    }
}

fn at(dir: &Dir, screen: Screen, data: Data, dark: bool, route: Route) -> Runtime<App> {
    let mut rt = opened(dir, screen.size(), |rt| screen.shape(rt), data, dark);
    go(&mut rt, route);
    rt
}

fn with_a_panel(dir: &Dir, screen: Screen, dark: bool, tab: &'static str) -> Runtime<App> {
    let mut rt = at(dir, screen, Data::Busy, dark, Route::session("a"));
    super::panel_card::with_an_edit(&mut rt, "a");
    rt.update(move |s, _| {
        let lines: String = (0..200).map(|i| format!("let row_{i} = the_width_of_the_page(i) - the_clock_column;\n")).collect();
        s.diff.set_files(vec![rune_kit::diff::FileDiff::from_texts("bake/app/src/page.rs", "", &lines)]);
        s.ov.inspector.set_open(true);
        crate::ui::panel::select(s, tab);
    });
    frames(&mut rt);
    rt
}

fn shots(test: &str) -> Option<Shots> {
    if std::env::var_os("AGENTHAIL_SHOT_DIR").is_none() || !isolated(&format!("phone_frame::{test}")) {
        return None;
    }
    form::follow_width();
    as_phone();
    Shots::new()
}

const LOOKS: [(&str, bool); 2] = [("dark", true), ("light", false)];

fn shoot_pages(test: &str, screen: Screen) {
    let Some(mut shots) = shots(test) else { return };
    let dir = Dir::new(test);
    for (look, dark) in LOOKS {
        for (name, list, route) in pages() {
            let mut rt = at(&dir, screen, Data::Busy, dark, route);
            let tag = format!("{name}-{}-{look}", screen.name());
            shots.take(&mut rt, screen.size(), &format!("frame-{tag}"));
            rt.update(move |_, tx| tx.scroll_to_y(list, 120.0));
            shots.take(&mut rt, screen.size(), &format!("frame-scrolled-{tag}"));
        }
        for (name, tab) in [("overview", crate::ui::panel::OVERVIEW), ("changes", crate::ui::panel::CHANGES), ("decisions", crate::ui::panel_decisions::DECISIONS)] {
            let mut rt = with_a_panel(&dir, screen, dark, tab);
            shots.take(&mut rt, screen.size(), &format!("frame-panel-{name}-{}-{look}", screen.name()));
        }
        let mut rt = at(&dir, screen, Data::Busy, dark, Route::Home);
        rt.update(|s, _| s.ov.drawer.open = true);
        frames(&mut rt);
        shots.take(&mut rt, screen.size(), &format!("frame-sidebar-{}-{look}", screen.name()));
    }
}

#[test]
fn shot_cover() {
    shoot_pages("shot_cover", Screen::Cover);
}

#[test]
fn shot_phone() {
    shoot_pages("shot_phone", Screen::Phone);
}

#[test]
fn shot_upright() {
    shoot_pages("shot_upright", Screen::Upright);
}

#[test]
fn shot_sideways() {
    shoot_pages("shot_sideways", Screen::Sideways);
}

#[test]
fn shot_states() {
    let Some(mut shots) = shots("shot_states") else { return };
    let dir = Dir::new("shot-states");
    for (look, dark) in LOOKS {
        for (name, _, route) in pages() {
            crate::look::hold_text_scale(Some(1.6));
            let mut rt = at(&dir, Screen::Cover, Data::LongName, dark, route.clone());
            shots.take(&mut rt, COVER, &format!("frame-largest-text-{name}-cover-{look}"));
            crate::look::hold_text_scale(Some(1.0));
            crate::look::release_text_scale();
            let mut rt = at(&dir, Screen::Cover, Data::Busy, dark, route);
            rt.set_keyboard_inset(KEYBOARD);
            shots.take(&mut rt, COVER, &format!("frame-keyboard-{name}-cover-{look}"));
            rt.set_keyboard_inset(0.0);
            daemon_down(&mut rt);
            frames(&mut rt);
            shots.take(&mut rt, COVER, &format!("frame-unreachable-{name}-cover-{look}"));
        }
    }
}

const TEXTS: [(&str, f32); 2] = [("", 1.0), ("-largest-text", 1.6)];
const SHAPES: [Screen; 4] = [Screen::Cover, Screen::Phone, Screen::Upright, Screen::Sideways];

fn paired_with(name: Option<&str>) {
    let list = name.map(|name| feed::computers::Computer::new("h1", name, "http://127.0.0.1:1", "a-test-key")).into_iter().collect();
    feed::computers::open(list, name.map(|_| "h1"));
}

fn polled(rt: &mut Runtime<App>) {
    rt.frame(DT);
    rt.update(|s, tx| _ = crate::poll(s, 0.0, tx));
    rt.frame(DT);
}

fn cut_off(rt: &mut Runtime<App>, data: bool, why: feed::connect::Problem) {
    rt.update(move |s, _| {
        s.fixtures = None;
        s.snapshots = if data { 3 } else { 0 };
        if data {
            crate::ui::connect::answered_ago(s, std::time::Duration::from_secs(5 * 60));
        }
        crate::ui::connect::down(s, why);
    });
    polled(rt);
    frames(rt);
}

#[test]
fn shot_sidebar() {
    let Some(mut shots) = shots("shot_sidebar") else { return };
    paired_with(Some("Studio"));
    let dir = Dir::new("shot-sidebar");
    for (look, dark) in LOOKS {
        for screen in SHAPES {
            for (size, scale) in TEXTS {
                crate::look::hold_text_scale(Some(scale));
                let mut rt = at(&dir, screen, Data::Busy, dark, Route::session("a"));
                rt.update(|s, _| {
                    crate::shell::go::toggle(s, "p1", false);
                    s.ov.drawer.open = !matches!(screen, Screen::Sideways);
                });
                shots.take(&mut rt, screen.size(), &format!("sidebar-open-project{size}-{}-{look}", screen.name()));
            }
        }
    }
}

#[test]
fn shot_connection() {
    use feed::connect::Problem;
    let Some(mut shots) = shots("shot_connection") else { return };
    paired_with(Some("Studio"));
    let dir = Dir::new("shot-connection");
    let gone = || Problem::Failed("timed out".into());
    let states: [(&str, bool, Problem); 6] = [
        ("nothing-unreachable", false, gone()),
        ("nothing-slow", false, Problem::Slow),
        ("nothing-old-version", false, Problem::Incompatible(1)),
        ("older-data-unreachable", true, gone()),
        ("older-data-slow", true, Problem::Slow),
        ("older-data-old-version", true, Problem::Incompatible(1)),
    ];
    for (look, dark) in LOOKS {
        for screen in SHAPES {
            for (size, scale) in TEXTS {
                crate::look::hold_text_scale(Some(scale));
                let mut rt = first_open(screen, scale, dark);
                shots.take(&mut rt, screen.size(), &format!("link-first-open{size}-{}-{look}", screen.name()));
                let mut rt = kept_from_before(&dir, screen, dark);
                shots.take(&mut rt, screen.size(), &format!("link-older-data-connecting{size}-{}-{look}", screen.name()));
                let mut rt = at(&dir, screen, Data::Busy, dark, Route::Home);
                cut_off(&mut rt, true, away());
                let again = rt.presented("connect-retry").unwrap().0;
                tap(&mut rt, again);
                shots.take_as_is(&mut rt, screen.size(), &format!("link-trying{size}-{}-{look}", screen.name()));
                three_computers();
                let mut rt = sidebar_at_in(&dir, screen, scale, dark);
                cut_off(&mut rt, true, away());
                shots.take(&mut rt, screen.size(), &format!("link-several-sidebar{size}-{}-{look}", screen.name()));
                rt.update(|s, _| s.ov.drawer.open = false);
                frames(&mut rt);
                shots.take(&mut rt, screen.size(), &format!("link-several-page{size}-{}-{look}", screen.name()));
                for (name, answers) in [("moved", false), ("back", true)] {
                    let mut rt = at(&dir, screen, Data::Busy, dark, Route::Home);
                    moved(&mut rt, answers);
                    shots.take(&mut rt, screen.size(), &format!("link-{name}{size}-{}-{look}", screen.name()));
                }
                paired_with(Some("Studio"));
                for (name, data, why) in &states {
                    let mut rt = at(&dir, screen, Data::Busy, dark, Route::Home);
                    cut_off(&mut rt, *data, why.clone());
                    shots.take(&mut rt, screen.size(), &format!("link-{name}{size}-{}-{look}", screen.name()));
                }
            }
        }
    }
}

#[test]
fn shot_pairing() {
    let Some(mut shots) = shots("shot_pairing") else { return };
    let dir = Dir::new("shot-pairing");
    for (look, dark) in LOOKS {
        for screen in SHAPES {
            for (size, scale) in TEXTS {
                crate::look::hold_text_scale(Some(scale));
                paired_with(None);
                let mut rt = at(&dir, screen, Data::Busy, dark, Route::Home);
                shots.take(&mut rt, screen.size(), &format!("pairing-first{size}-{}-{look}", screen.name()));
                rt.update(|s, _| crate::pairing::offered(s, "agenthail://pair?endpoint=https%3A%2F%2Fstudio.example.ts.net&secret=not-a-real-pairing-code&host=h1&name=Studio"));
                shots.take(&mut rt, screen.size(), &format!("pairing-confirm{size}-{}-{look}", screen.name()));
                paired_with(Some("Studio"));
                let mut rt = at(&dir, screen, Data::Busy, dark, Route::Home);
                rt.update(|s, _| {
                    let studio = feed::computers::current().unwrap();
                    crate::pairing::take(s, crate::pairing::Done::Checked(vec![(studio, feed::computers::Standing::Removed)]));
                });
                shots.take(&mut rt, screen.size(), &format!("pairing-lost{size}-{}-{look}", screen.name()));
            }
        }
    }
}

pub(super) fn with_rows(rt: &mut Runtime<App>, page: &str) {
    match page {
        "chats" => rt.update(|s, _| {
            let names = ["Keep the sidebar width when the window is resized", "Release notes for the phone", "Why does the upload retry twice", "Move billing to the new ledger", "Folding phone pictures", "Dock badge count", "Plan the settings page", "Read the crash report from last night"];
            let sessions: Vec<Session> = (0..24).map(|i| session(&format!("r{i}"), i * 2, json!({"name": names[i as usize % names.len()], "gist": "Checked the folded cover, the open phone and the phone on its side"}))).collect();
            let half = |p: usize| sessions.iter().skip(p * 12).take(12).map(|x| x.id.clone()).collect::<Vec<_>>();
            let families: Vec<_> = (0..2).flat_map(|p| half(p).into_iter().map(move |id| json!({"id": id, "rootId": id, "projectId": format!("p{}", p + 1), "members": [{"id": id}]}))).collect();
            let projects: Vec<_> = ["Agenthail Phone", "Website"].iter().enumerate().map(|(p, name)| json!({"id": format!("p{}", p + 1), "name": name, "counts": {"families": 12, "sessions": 12}, "collapsedFamilyIds": half(p)})).collect();
            let view = serde_json::from_value(json!({"projects": projects, "families": families})).unwrap();
            crate::over::listing::show(s, feed::listing::Listing::first(feed::listing::Page { sessions, view, next: None }));
        }),
        "decisions" => rt.update(|s, _| {
            s.ov.inbox.inbox = Some(feed::decisions::Inbox { decisions: super::decisions_page::every_state(), read: vec![String::new()], ..Default::default() });
            crate::rebuild(s);
        }),
        "apps" => {
            let app = |id: &str, label: &str, said: &str, port: u16| json!({"id": id, "label": label, "description": said, "state": "loaded", "capabilities": ["sessions.read"], "page": {"port": port, "entry": "/"}});
            let (client, _) = super::project_page::serving(|port| {
                json!([app("notes", "Notes", "Keeps notes beside each chat", port), app("board", "Release board", "Shows what ships next and who holds it", port), app("usage", "Usage", "Charts what each account has left this week", port), app("pictures", "Pictures", "Collects the pictures agents take", port)])
            });
            rt.update(|s, _| s.hosts.connected(client));
            let started = std::time::Instant::now();
            while !rt.elements().iter().any(|e| e.text.as_deref() == Some("Pictures")) {
                assert!(started.elapsed() < WAIT, "the apps never came");
                rt.frame(DT);
                rt.update(|s, tx| _ = crate::poll(s, 0.0, tx));
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        _ => {}
    }
    frames(rt);
}

#[test]
fn shot_rows() {
    let Some(mut shots) = shots("shot_rows") else { return };
    let dir = Dir::new("shot-rows");
    for (look, dark) in LOOKS {
        for screen in SHAPES {
            for (size, scale) in TEXTS {
                crate::look::hold_text_scale(Some(scale));
                for (name, list, route) in pages().into_iter().filter(|p| matches!(p.0, "chats" | "decisions" | "apps")) {
                    let mut rt = at(&dir, screen, Data::Busy, dark, route);
                    with_rows(&mut rt, name);
                    shots.take(&mut rt, screen.size(), &format!("rows-{name}{size}-{}-{look}", screen.name()));
                    rt.update(move |_, tx| tx.scroll_to_y(list, 180.0));
                    shots.take(&mut rt, screen.size(), &format!("rows-{name}{size}-{}-{look}-scrolled", screen.name()));
                }
            }
        }
    }
}

#[test]
fn shot_ended() {
    use crate::ui::gone::{Look, tests::missing};
    let Some(mut shots) = shots("shot_ended") else { return };
    let dir = Dir::new("shot-ended");
    for (look, dark) in LOOKS {
        for screen in SHAPES {
            let mut rt = at(&dir, screen, Data::Busy, dark, Route::Home);
            let row: Session = serde_json::from_value(json!({"id": "old", "surface": "claude", "name": "Release notes", "status": "idle", "archived": true})).unwrap();
            let exchange = |i: usize| feed::gone::Exchange { from: "You".into(), user: format!("Question {i}: check the release notes and say which of them still need a picture"), assistant: "Three of them do. The rest already have one from the last release, taken on the folded cover and on the open phone.".into() };
            let gone = feed::gone::Gone { row: row.clone(), why: feed::gone::Why::Archived, fix: Some(feed::gone::Fix::Unarchive), exchanges: (0..12).map(exchange).collect(), read_error: None, history: Default::default(), incomplete: false };
            rt.update(move |s, _| {
                let mut all = s.sessions.to_vec();
                all.push(row);
                s.sessions = all.into();
                nav::go(s, Route::session("old"));
                let mut m = missing(Look::Found(Box::new(gone)), 0.0);
                m.id = "old".into();
                s.missing.insert("old".into(), m);
            });
            frames(&mut rt);
            shots.take(&mut rt, screen.size(), &format!("ended-end-{}-{look}", screen.name()));
            rt.update(|_, tx| tx.scroll_to_y("gone-exchanges", 0.0));
            shots.take(&mut rt, screen.size(), &format!("ended-start-{}-{look}", screen.name()));
        }
    }
}

#[test]
fn shot_folds() {
    let Some(mut shots) = shots("shot_folds") else { return };
    let dir = Dir::new("shot-folds");
    for (look, dark) in LOOKS {
        for (name, list, route) in pages().into_iter().filter(|p| p.0 != "chat") {
            for (from, to) in [(Screen::Upright, Screen::Cover), (Screen::Cover, Screen::Upright)] {
                let mut rt = at(&dir, from, Data::Busy, dark, route.clone());
                shots.scrolled_to(&mut rt, from.size(), list, 260.0);
                shots.take(&mut rt, from.size(), &format!("frame-fold-{name}-{}-to-{}-1-{look}", from.name(), to.name()));
                reshape_as(&mut rt, to, Arrives::SizeFirst);
                shots.take(&mut rt, to.size(), &format!("frame-fold-{name}-{}-to-{}-2-{look}", from.name(), to.name()));
            }
        }
    }
}

fn three_computers() {
    feed::computers::open([("h1", "Studio"), ("h2", "Forge"), ("h3", "Laptop")].map(|(id, name)| feed::computers::Computer::new(id, name, "http://127.0.0.1:1", "a-test-key")).into(), Some("h1"));
}

fn kept_from_before(dir: &Dir, screen: Screen, dark: bool) -> Runtime<App> {
    let mut rt = opened_from(dir, screen.size(), |rt| screen.shape(rt), Data::Busy, dark, true);
    go(&mut rt, Route::Home);
    rt.update(|s, _| s.fixtures = None);
    polled(&mut rt);
    rt
}

fn sidebar_at(dir: &Dir, screen: Screen, scale: f32) -> Runtime<App> {
    sidebar_at_in(dir, screen, scale, false)
}

fn sidebar_at_in(dir: &Dir, screen: Screen, scale: f32, dark: bool) -> Runtime<App> {
    crate::look::hold_text_scale(Some(scale));
    let mut rt = at(dir, screen, Data::Busy, dark, Route::Home);
    rt.update(move |s, _| {
        crate::shell::go::toggle(s, "p1", false);
        s.ov.drawer.open = screen != Screen::Sideways;
    });
    frames(&mut rt);
    rt
}

fn keyed(rt: &Runtime<App>, key: &str) -> Vec<rune::ElementInfo> {
    rt.elements().into_iter().filter(|e| !e.exiting && e.key.as_deref() == Some(key)).collect()
}

fn tap(rt: &mut Runtime<App>, r: [f32; 4]) {
    let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frames(rt);
}

#[test]
fn every_project_and_chat_in_the_sidebar_has_a_button_for_its_actions_that_never_opens_it() {
    if !isolated("phone_frame::every_project_and_chat_in_the_sidebar_has_a_button_for_its_actions_that_never_opens_it") {
        return;
    }
    form::follow_width();
    let dir = Dir::new("frame-row-actions");
    for screen in SHAPES {
        for scale in if screen == Screen::Cover { vec![1.0, 1.6] } else { vec![1.0] } {
            let mut rt = sidebar_at(&dir, screen, scale);
            let when = format!("{} at {scale}", screen.name());
            for (key, menu) in [("project-more", "project-menu-sheet"), ("chat-more", "session-menu-sheet")] {
                let view = rt.presented("sidebar-scroll").expect("the sidebar's list is on screen").0;
                let buttons = keyed(&rt, key);
                assert!(!buttons.is_empty(), "{when}: no {key}");
                for b in &buttons {
                    let name = b.label.clone().unwrap_or_default();
                    let row = name.strip_prefix("Actions for ").unwrap_or_else(|| panic!("{when}: {name:?} says whose actions it opens"));
                    assert!(!row.is_empty() && b.rect[2] >= form::TARGET - 0.5 && b.rect[3] >= form::TARGET - 0.5, "{when}: {name} is {:?}", b.rect);
                }
                let b = buttons.into_iter().find(|b| b.rect[1] >= view[1].max(form::clock_bottom()) && b.rect[1] + b.rect[3] <= view[1] + view[3] - 20.0).unwrap_or_else(|| panic!("{when}: a {key} is in view"));
                for at in [b.rect[0] + 2.0, b.rect[0] + b.rect[2] - 2.0] {
                    tap(&mut rt, [at, b.rect[1], 0.0, b.rect[3]]);
                    assert!(rt.presented(menu).is_some(), "{when}: {key} opens {menu} from {at}");
                    assert_eq!(rt.state.route(), Some(&Route::Home), "{when}: {key} left the page alone");
                    rt.key(rune::KeyEvent { key: rune::Key::Escape, mods: rune::Mods::default() });
                    frames(&mut rt);
                }
            }
        }
    }
}

#[test]
fn a_projects_name_keeps_clear_of_its_count() {
    if !isolated("phone_frame::a_projects_name_keeps_clear_of_its_count") {
        return;
    }
    form::follow_width();
    let dir = Dir::new("frame-count");
    for screen in SHAPES {
        for (_, scale) in TEXTS {
            let rt = sidebar_at(&dir, screen, scale);
            let part = |key: &str| rt.elements().into_iter().find(|e| !e.exiting && e.path.contains("/p-p1/") && e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("{key} on the {}", screen.name())).rect;
            let (name, count) = (part("name"), part("needs"));
            assert!(name[2] > 0.0 && count[0] - name[0] - name[2] >= 8.0 - 0.5, "{} at {scale}: {name:?} then {count:?}", screen.name());
        }
    }
}

#[test]
fn the_sidebars_foot_names_settings_and_keeps_it_whole_beside_or_under_the_computer() {
    if !isolated("phone_frame::the_sidebars_foot_names_settings_and_keeps_it_whole_beside_or_under_the_computer") {
        return;
    }
    form::follow_width();
    let dir = Dir::new("frame-foot");
    for (name, scales) in [("Studio", &[1.0, 1.6][..]), ("The long computer name in the back room upstairs", &[1.6][..])] {
        paired_with(Some(name));
        for screen in SHAPES {
            for &scale in scales {
                let mut rt = sidebar_at(&dir, screen, scale);
                let when = format!("{name}, {} at {scale}", screen.name());
                let (foot, settings, computer) = (rt.presented("sidebar-foot").unwrap().0, rt.presented("open-settings").unwrap().0, rt.presented("computers-entry").unwrap().0);
                assert!(settings[3] >= form::TARGET - 0.5 && computer[3] >= form::TARGET - 0.5, "{when}");
                assert!(settings[0] + settings[2] <= foot[0] + foot[2] + 0.5 && computer[0] + computer[2] <= foot[0] + foot[2] + 0.5, "{when}: {settings:?} and {computer:?} stay in {foot:?}");
                let apart = computer[0] + computer[2] <= settings[0] + 0.5 || computer[1] + computer[3] <= settings[1] + 0.5;
                assert!(apart, "{when}: {computer:?} and {settings:?} don't overlap");
                if screen == Screen::Cover {
                    assert!(foot[0] + foot[2] > COVER.0 - 12.0, "{when}: the foot uses the width below the clock: {foot:?}");
                }
                assert!(rt.elements().iter().any(|e| !e.exiting && e.text.as_deref() == Some("Settings")), "{when}: Settings is named");
                tap(&mut rt, computer);
                assert!(rt.presented("computers-list").is_some(), "{when}: the computer opens the list of computers");
            }
        }
    }
}

#[test]
fn a_page_with_nothing_to_go_back_to_offers_the_sidebar_and_no_arrow() {
    if !isolated("phone_frame::a_page_with_nothing_to_go_back_to_offers_the_sidebar_and_no_arrow") {
        return;
    }
    form::follow_width();
    let dir = Dir::new("frame-roots");
    for screen in SHAPES {
        let mut rt = opened(&dir, screen.size(), |rt| screen.shape(rt), Data::Busy, false);
        rt.update(|s, _| {
            while nav::can_back(s) {
                nav::back(s);
            }
            crate::shell::narrow::launched(s);
        });
        frames(&mut rt);
        let arrow = if screen == Screen::Sideways { "nav-back" } else { "page-back" };
        let sidebar = |rt: &Runtime<App>| rt.presented("show-sidebar").is_some();
        assert!(rt.presented(arrow).is_none(), "{}: Home has nothing to go back to", screen.name());
        assert_eq!(sidebar(&rt), screen != Screen::Sideways, "{}", screen.name());
        go(&mut rt, Route::session("a"));
        assert!(rt.presented(arrow).is_some(), "{}: a chat opened from Home goes back to it", screen.name());
        assert_eq!(sidebar(&rt), screen == Screen::Upright, "{}", screen.name());
        let back = rt.presented(arrow).unwrap().0;
        tap(&mut rt, back);
        assert_eq!(rt.state.route(), Some(&Route::Home), "{}", screen.name());
    }
}

#[test]
fn the_count_of_working_chats_gives_way_before_the_word_chats_is_cut() {
    if !isolated("phone_frame::the_count_of_working_chats_gives_way_before_the_word_chats_is_cut") {
        return;
    }
    form::follow_width();
    let dir = Dir::new("frame-working");
    let (mut fits, mut gives_way) = (false, false);
    for screen in SHAPES {
        for (_, scale) in TEXTS {
            let rt = sidebar_at(&dir, screen, scale);
            let when = format!("{} at {scale}", screen.name());
            let row = rt.presented("chats").expect("Chats is listed").0;
            let words = |said: &str| rt.elements().into_iter().find(|e| !e.exiting && e.path.contains("/chats/") && e.text.as_deref() == Some(said)).unwrap_or_else(|| panic!("{when}: {said}")).rect;
            let (name, count) = (words("Chats"), words("1 working"));
            let k = rune_kit::Kit::neutral(false).with_text_scale(scale * form::text_scale());
            let whole = rune::text::advance("Chats", k.text(agenthail_ui::theme::BODY)).ceil();
            assert!(name[2] >= whole - 1.0, "{when}: Chats needs {whole} and has {name:?}");
            let beside = count[1] < row[1] + row[3];
            assert!(!beside || count[0] >= name[0] + whole && count[0] + count[2] <= row[0] + row[2], "{when}: {count:?} beside {name:?} in {row:?}");
            (fits, gives_way) = (fits || beside, gives_way || !beside);
        }
    }
    assert!(fits && gives_way, "the shapes cover both: {fits} {gives_way}");
}

fn moved(rt: &mut Runtime<App>, answers: bool) {
    feed::computers::with(|b| b.choose("h2"));
    rt.update(move |s, _| {
        crate::pairing::moved_from(s, "h1", answers);
        (s.fixtures, s.snapshots) = (None, 3);
    });
    polled(rt);
    frames(rt);
}

fn away() -> feed::connect::Problem {
    feed::connect::Problem::Away("Studio".into())
}

fn first_open(screen: Screen, scale: f32, dark: bool) -> Runtime<App> {
    crate::look::hold_text_scale(Some(scale));
    let mut rt = runtime(crate::empty(Overview::default(), false), screen.size());
    rt.set_system_dark(dark);
    screen.shape(&mut rt);
    frames(&mut rt);
    rt.update(|s, _| crate::shell::narrow::launched(s));
    frames(&mut rt);
    rt
}

fn texts(rt: &Runtime<App>) -> Vec<(String, [f32; 4])> {
    rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text.map(|t| (t, e.rect))).filter(|(t, _)| !t.trim().is_empty()).collect()
}

fn says(rt: &Runtime<App>, words: &str) -> bool {
    texts(rt).iter().any(|(t, _)| t.contains(words))
}

#[test]
fn before_a_computer_has_answered_no_page_shows_anything_but_the_connection() {
    if !isolated("phone_frame::before_a_computer_has_answered_no_page_shows_anything_but_the_connection") {
        return;
    }
    use feed::connect::Problem;
    form::follow_width();
    paired_with(Some("Studio"));
    for screen in SHAPES {
        let mut rt = first_open(screen, 1.0, false);
        for (problem, title) in [
            (None, "Connecting to Studio…"),
            (Some(away()), "Can't reach Studio"),
            (Some(Problem::Slow), "Studio is slow to answer"),
            (Some(Problem::Refused), "Studio turned this phone down"),
            (Some(Problem::Incompatible(0)), "Studio needs an update"),
            (Some(Problem::Incompatible(9)), "This app needs an update"),
        ] {
            rt.update(move |s, _| s.link.problem = problem);
            for (page, _, route) in pages() {
                go(&mut rt, route);
                let when = format!("{page} on the {}", screen.name());
                assert!(says(&rt, title), "{when} says {title}: {:?}", texts(&rt));
                let other: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting && e.text.as_deref().is_some_and(|t| !t.trim().is_empty()) && !e.path.contains("/connect/")).map(|e| (e.path, e.text)).collect();
                assert!(other.is_empty(), "{when} says something else: {other:?}");
            }
        }
    }
}

#[test]
fn the_connection_line_coming_and_going_leaves_the_row_being_read_where_it_is() {
    if !isolated("phone_frame::the_connection_line_coming_and_going_leaves_the_row_being_read_where_it_is") {
        return;
    }
    form::follow_width();
    paired_with(Some("Studio"));
    let dir = Dir::new("frame-line-moves");
    for screen in SHAPES {
        for (page, list, route) in pages().into_iter().filter(|p| p.0 != "new-chat" && (p.0, screen) != ("work", Screen::Sideways)) {
            let mut rt = if page == "chat" { chat_open(&dir, screen, Data::Busy, false, "a", Chat::Long) } else { at(&dir, screen, Data::Busy, false, route) };
            with_rows(&mut rt, page);
            if page == "home" {
                with_rows(&mut rt, "decisions");
            }
            rt.update(|s, _| (s.fixtures, s.snapshots) = (None, 3));
            let most = rt.scroll_max_f64(list).unwrap().1 as f32;
            if most < 100.0 {
                continue;
            }
            for from in if page == "chat" { vec![most / 2.0, most] } else { vec![(most / 2.0).max(60.0)] } {
                rt.update(move |_, tx| tx.scroll_to_y(list, from));
                frames(&mut rt);
                let view = rt.presented(list).unwrap().0;
                let (from_y, to_y) = (view[1].max(form::clock_bottom()) + 60.0, view[1] + view[3] - 60.0);
                let (words, path, was) = rt
                    .elements()
                    .into_iter()
                    .filter(|e| !e.exiting && e.path.contains(&format!("/{list}/")) && e.rect[1] >= from_y && e.rect[1] + e.rect[3] <= to_y)
                    .find_map(|e| e.text.filter(|t| t.len() > 3).map(|t| (t, e.path, e.rect[1])))
                    .unwrap_or_else(|| panic!("{page} on the {}: words are in view", screen.name()));
                let y = |rt: &Runtime<App>| rt.elements().into_iter().find(|e| !e.exiting && e.path == path && e.text.as_deref() == Some(words.as_str())).map_or(f32::NAN, |e| e.rect[1]);
                let still = |rt: &mut Runtime<App>, when: &str| {
                    for n in 0..8 {
                        rt.update(|s, tx| _ = crate::poll(s, 0.0, tx));
                        rt.frame(DT);
                        assert!((y(rt) - was).abs() < 1.0, "{page} on the {} from {from} of {most}, frame {n} after the line {when}: {words:?} was at {was} and is at {}", screen.name(), y(rt));
                    }
                };
                {
                    rt.update(|s, tx| {
                        crate::ui::connect::down(s, away());
                        crate::poll(s, 0.0, tx);
                    });
                    still(&mut rt, "came");
                    assert!(rt.presented("connect-bar").is_some(), "{page} on the {}: the line shows", screen.name());
                    rt.update(|s, tx| {
                        crate::ui::connect::up(s);
                        crate::poll(s, 0.0, tx);
                    });
                    still(&mut rt, "went");
                    assert!(rt.presented("connect-bar").is_none(), "{page} on the {}: the line is gone", screen.name());
                }
            }
        }
    }
}

#[test]
fn the_connection_line_sits_under_the_page_bar_and_keeps_its_words_and_button_whole() {
    if !isolated("phone_frame::the_connection_line_sits_under_the_page_bar_and_keeps_its_words_and_button_whole") {
        return;
    }
    form::follow_width();
    let dir = Dir::new("frame-line");
    let mut own_line = false;
    for name in ["Studio", "The long computer name in the back room upstairs"] {
        paired_with(Some(name));
        for screen in SHAPES {
            for (_, scale) in TEXTS {
                crate::look::hold_text_scale(Some(scale));
                let mut rt = at(&dir, screen, Data::Busy, false, Route::Home);
                cut_off(&mut rt, true, away());
                let when = format!("{name}, {} at {scale}", screen.name());
                let (link, body) = (rt.presented("page-link").unwrap_or_else(|| panic!("{when}: the line shows")).0, rt.presented("page-body").unwrap().0);
                assert!((link[1] - body[1]).abs() < 0.5, "{when}: the line {link:?} is at the top of the page {body:?}");
                let most = if name == "Studio" { 2.0 } else { 3.5 } * form::TARGET;
                assert!(link[3] <= most, "{when}: the line {link:?} leaves the page its room {body:?}");
                let (words, again) = (rt.presented("connect-line").unwrap().0, rt.presented("connect-retry").unwrap().0);
                assert!(says(&rt, &format!("Can't reach {name} · from 5m ago")), "{when}: {:?}", texts(&rt));
                assert!(again[3] >= form::TARGET - 0.5 && again[0] + again[2] <= link[0] + link[2] + 0.5 && words[0] + words[2] <= link[0] + link[2] + 0.5, "{when}: {words:?} and {again:?} stay in {link:?}");
                assert!(words[0] + words[2] <= again[0] + 0.5 || words[1] + words[3] <= again[1] + 0.5, "{when}: {words:?} and {again:?} don't overlap");
                own_line |= words[1] + words[3] <= again[1] + 0.5;
                assert!(says(&rt, "Which layout should the folded cover use?"), "{when}: the question that was waiting can still be read");
                rt.set_keyboard_inset(KEYBOARD.min(screen.size().1 / 2.0));
                frames(&mut rt);
                assert!(rt.presented("connect-line").is_some(), "{when}: the line stays while the keyboard is up");
            }
        }
    }
    assert!(own_line, "Try again takes its own line where it doesn't fit beside the words");
}

#[test]
fn the_way_back_to_a_computer_is_whole_on_every_shape() {
    if !isolated("phone_frame::the_way_back_to_a_computer_is_whole_on_every_shape") {
        return;
    }
    form::follow_width();
    three_computers();
    let dir = Dir::new("frame-back");
    for screen in SHAPES {
        for (_, scale) in TEXTS {
            crate::look::hold_text_scale(Some(scale));
            let mut rt = at(&dir, screen, Data::Busy, false, Route::Home);
            moved(&mut rt, true);
            let when = format!("{} at {scale}", screen.name());
            let (link, words, button) = (rt.presented("page-link").unwrap().0, rt.presented("connect-line").unwrap().0, rt.presented("connect-switch").unwrap().0);
            assert!(says(&rt, "Studio is back") && says(&rt, "Switch to Studio"), "{when}: {:?}", texts(&rt));
            assert!(button[2] >= form::TARGET && button[3] >= form::TARGET - 0.5 && button[0] + button[2] <= link[0] + link[2] + 0.5, "{when}: {button:?} in {link:?}");
            assert!(words[0] + words[2] <= button[0] + 0.5 || words[1] + words[3] <= button[1] + 0.5, "{when}: {words:?} and {button:?} don't overlap");
        }
    }
}

#[test]
fn nothing_a_page_starts_with_is_behind_the_connection_line() {
    if !isolated("phone_frame::nothing_a_page_starts_with_is_behind_the_connection_line") {
        return;
    }
    form::follow_width();
    paired_with(Some("Studio"));
    let dir = Dir::new("frame-line-covers");
    for screen in SHAPES {
        for (_, scale) in TEXTS {
            crate::look::hold_text_scale(Some(scale));
            let mut rt = at(&dir, screen, Data::Busy, false, Route::Home);
            cut_off(&mut rt, true, away());
            for (page, list, route) in pages() {
                go(&mut rt, route);
                polled(&mut rt);
                rt.update(move |_, tx| tx.scroll_to_y(list, 0.0));
                frames(&mut rt);
                let line = rt.presented("page-link").unwrap_or_else(|| panic!("{page} on the {}: the line shows", screen.name())).0;
                let behind: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains("/page-body/") && e.rect[1] < line[1] + line[3] - 0.5 && e.rect[1] + e.rect[3] > line[1] + 0.5 && e.rect[0] < line[0] + line[2]).filter_map(|e| e.text.filter(|t| !t.trim().is_empty())).collect();
                assert!(behind.is_empty(), "{page} on the {} at {scale}: {behind:?} behind {line:?}", screen.name());
            }
        }
    }
}

#[test]
fn what_the_app_showed_last_time_can_be_read_while_it_connects() {
    if !isolated("phone_frame::what_the_app_showed_last_time_can_be_read_while_it_connects") {
        return;
    }
    form::follow_width();
    paired_with(Some("Studio"));
    let dir = Dir::new("frame-kept");
    for screen in SHAPES {
        let rt = kept_from_before(&dir, screen, false);
        assert!(says(&rt, "Connecting to Studio… · from ") && says(&rt, "Which layout should the folded cover use?"), "{}: {:?}", screen.name(), texts(&rt));
        assert!(rt.presented("connect-retry").is_none(), "{}: there is nothing to try again yet", screen.name());
    }
}

#[test]
fn one_computer_that_cannot_be_reached_is_the_only_one_named() {
    if !isolated("phone_frame::one_computer_that_cannot_be_reached_is_the_only_one_named") {
        return;
    }
    form::follow_width();
    let dir = Dir::new("frame-several");
    for (several, foot) in [(false, "Can't reach Studio"), (true, "3 computers · 1 not connected")] {
        if several { three_computers() } else { paired_with(Some("Studio")) }
        let mut rt = sidebar_at(&dir, Screen::Phone, 1.0);
        cut_off(&mut rt, true, away());
        let entry = rt.elements().into_iter().find(|e| !e.exiting && e.path.contains("/computers-entry/") && e.text.is_some()).and_then(|e| e.text);
        assert_eq!(entry.as_deref(), Some(foot));
        rt.update(|s, _| s.ov.drawer.open = false);
        frames(&mut rt);
        assert!(says(&rt, "Can't reach Studio") && !says(&rt, "Can't reach your") && !says(&rt, "Forge"), "{:?}", texts(&rt));
    }
}

#[test]
fn everything_on_the_pairing_page_can_be_scrolled_into_view() {
    if !isolated("phone_frame::everything_on_the_pairing_page_can_be_scrolled_into_view") {
        return;
    }
    form::follow_width();
    let dir = Dir::new("frame-pairing");
    for screen in SHAPES {
        for (_, scale) in TEXTS {
            crate::look::hold_text_scale(Some(scale));
            paired_with(None);
            let mut rt = at(&dir, screen, Data::Busy, false, Route::Home);
            let when = format!("{} at {scale}", screen.name());
            let title = rt.elements().into_iter().find(|e| e.text.as_deref() == Some("Connect to your computer")).unwrap_or_else(|| panic!("{when}: the page has its title")).rect;
            assert!(title[1] >= form::clock_bottom(), "{when}: {title:?} starts below the clock");
            rt.update(|_, tx| tx.scroll_to_bottom("pairing"));
            frames(&mut rt);
            let link = rt.presented("pairing-link").unwrap_or_else(|| panic!("{when}: the link's field")).0;
            assert!(link[1] >= form::clock_bottom() && link[1] + link[3] <= screen.size().1, "{when}: {link:?}");
        }
    }
}

const CLOCK_LEFT: f32 = COVER.0 - CLOCK;

fn under_the_clock(r: [f32; 4]) -> bool {
    r[2] > 0.0 && r[3] > 0.0 && r[0] + r[2] > CLOCK_LEFT + 0.5 && r[1] < form::clock_bottom() - 0.5 && r[1] + r[3] > 0.5
}

fn words_in(rt: &Runtime<App>, list: &str) -> Vec<(String, [f32; 4])> {
    let inside = format!("/{list}/");
    rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains(&inside) && !e.path.contains("/lanes-filter-scroll/")).filter_map(|e| e.text.map(|t| (t, e.rect))).filter(|(t, _)| !t.trim().is_empty()).collect()
}

fn rows(rt: &Runtime<App>, list: &str) -> Vec<(String, String, [f32; 4])> {
    let inside = format!("/{list}/");
    rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains(&inside)).filter_map(|e| e.text.filter(|t| t.starts_with("Queued follow-up")).map(|t| (t.split_whitespace().take(3).collect::<Vec<_>>().join(" "), e.path, e.rect))).collect()
}

fn lists(dir: &Dir) -> Vec<(&'static str, Runtime<App>)> {
    let mut all: Vec<_> = pages().into_iter().filter(|p| p.0 != "chat").map(|(_, list, route)| (list, at(dir, Screen::Cover, Data::Busy, false, route))).collect();
    let mut sidebar = at(dir, Screen::Cover, Data::Busy, false, Route::Home);
    sidebar.update(|s, _| s.ov.drawer.open = true);
    frames(&mut sidebar);
    all.push(("sidebar-scroll", sidebar));
    all.push(("rail", with_a_panel(dir, Screen::Cover, false, crate::ui::panel::OVERVIEW)));
    all
}

#[test]
fn every_page_on_the_folded_cover_uses_the_full_width_and_can_be_read_clear_of_the_clock() {
    if !isolated("phone_frame::every_page_on_the_folded_cover_uses_the_full_width_and_can_be_read_clear_of_the_clock") {
        return;
    }
    form::follow_width();
    let dir = Dir::new("frame-full-width");
    for (list, mut rt) in lists(&dir) {
        assert_eq!(rt.presented(list).map(|p| p.0[0] + p.0[2]), Some(COVER.0), "{list} reaches the screen's edge");
        let hidden: Vec<_> = words_in(&rt, list).into_iter().filter(|(_, r)| under_the_clock(*r)).collect();
        assert!(hidden.is_empty(), "{list} at rest has words under the clock: {hidden:?}");
        let cover = rt.presented("clock-band").unwrap_or_else(|| panic!("{list}: the clock's corner is covered")).0;
        assert!((cover[0] - CLOCK_LEFT).abs() < 0.5 && (cover[1] + cover[3] - form::clock_bottom()).abs() < 0.5, "{list}: {cover:?}");
        rt.update(move |_, tx| tx.scroll_to_bottom(list));
        frames(&mut rt);
        let last = words_in(&rt, list).into_iter().max_by(|a, b| a.1[1].total_cmp(&b.1[1])).unwrap_or_else(|| panic!("{list} has words"));
        assert!(!under_the_clock(last.1), "{list}: its last words end clear of the clock: {last:?}");
    }
}

#[test]
fn words_on_the_folded_cover_end_before_its_edge_at_every_text_size() {
    if !isolated("phone_frame::words_on_the_folded_cover_end_before_its_edge_at_every_text_size") {
        return;
    }
    form::follow_width();
    let dir = Dir::new("frame-text-sizes");
    for scale in [1.0, 1.06, 1.2, 1.6] {
        crate::look::hold_text_scale(Some(scale));
        for (list, rt) in lists(&dir) {
            let cut: Vec<_> = words_in(&rt, list).into_iter().filter(|(_, r)| r[0] + r[2] > COVER.0 - 8.0).collect();
            assert!(cut.is_empty(), "{list} at {scale}: words run to the edge: {cut:?}");
        }
    }
}

#[test]
fn the_keyboard_never_changes_a_pages_width() {
    if !isolated("phone_frame::the_keyboard_never_changes_a_pages_width") {
        return;
    }
    form::follow_width();
    let dir = Dir::new("frame-keyboard");
    for (name, list, route) in pages().into_iter().filter(|p| p.0 != "chat") {
        let mut rt = at(&dir, Screen::Cover, Data::Busy, false, route);
        let wide = |rt: &Runtime<App>| rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains(&format!("/{list}/"))).map(|e| (e.path, e.rect[2])).collect::<HashMap<_, _>>();
        let before = wide(&rt);
        rt.set_keyboard_inset(KEYBOARD);
        frames(&mut rt);
        let after = wide(&rt);
        let moved: Vec<_> = before.iter().filter(|(path, w)| after.get(*path).is_some_and(|now| now != *w)).collect();
        assert!(!after.is_empty() && moved.is_empty(), "{name}: the keyboard changed these widths: {moved:?}");
    }
}

#[test]
fn a_field_being_typed_in_stays_above_the_keyboard_and_below_the_clock_on_every_shape() {
    if !isolated("phone_frame::a_field_being_typed_in_stays_above_the_keyboard_and_below_the_clock_on_every_shape") {
        return;
    }
    form::follow_width();
    let dir = Dir::new("frame-typing");
    for (screen, keyboard) in [(Screen::Cover, 300.0), (Screen::Cover, KEYBOARD), (Screen::Cover, 400.0), (Screen::Phone, 335.0), (Screen::Upright, 380.0), (Screen::Sideways, 335.0)] {
        let mut rt = at(&dir, screen, Data::Busy, false, Route::NewSession { project: None });
        rt.set_keyboard_inset(keyboard);
        shown(&mut rt);
        for lines in [1, 30] {
            rt.update(|_, tx| tx.focus("new-session-message", false));
            shown(&mut rt);
            rt.paste(&"a line of the first message\n".repeat(lines));
            shown(&mut rt);
            for y in [0.0, 4000.0] {
                rt.update(move |_, tx| tx.scroll_to_y("new-session", y));
                shown(&mut rt);
                rt.ime(rune::Ime::Commit("x".into()));
                shown(&mut rt);
                let when = format!("{}, keyboard {keyboard}, {lines} lines, from {y}", screen.name());
                let field = rt.presented("new-session-message").expect("the field is on the page").0;
                let view = rt.presented("new-session").expect("the page is on screen").0;
                let (from, to) = (view[1].max(form::clock_bottom()), (view[1] + view[3]).min(screen.size().1 - keyboard));
                let seen = if field[3] <= to - from { field } else { crate::shell::beside::caret_now().expect("the field has a caret") };
                let clear = ((to - from - seen[3]) / 2.0).clamp(0.0, 16.0);
                assert!(seen[1] >= from + clear - 1.0 && seen[1] + seen[3] <= to - clear + 1.0, "{when}: {seen:?} is {clear} clear of {from} and {to}");
            }
        }
    }
}

#[test]
fn a_page_scrolled_away_from_the_field_being_typed_in_stays_there_until_the_next_letter() {
    if !isolated("phone_frame::a_page_scrolled_away_from_the_field_being_typed_in_stays_there_until_the_next_letter") {
        return;
    }
    form::follow_width();
    let dir = Dir::new("frame-scrolled-away");
    for screen in [Screen::Cover, Screen::Phone, Screen::Sideways] {
        let mut rt = at(&dir, screen, Data::Busy, false, Route::NewSession { project: None });
        rt.set_keyboard_inset(KEYBOARD.min(screen.size().1 / 2.0));
        rt.update(|_, tx| tx.focus("new-session-message", false));
        shown(&mut rt);
        rt.paste(&"a line of the first message\n".repeat(30));
        shown(&mut rt);
        let typed_at = rt.scroll_offset_f64("new-session").unwrap().1;
        let view = rt.presented("new-session").unwrap().0;
        let poll = |rt: &mut Runtime<App>| rt.update(|s, tx| _ = crate::poll(s, 0.0, tx));
        for step in [8.0, 40.0, 200.0] {
            let before = rt.scroll_offset_f64("new-session").unwrap().1;
            rt.wheel(view[0] + 40.0, view[1] + view[3] - 4.0, step);
            for _ in 0..60 {
                poll(&mut rt);
                rt.frame(DT);
                poll(&mut rt);
            }
            assert!(crate::shell::beside::caret_now().is_some(), "{}: the field keeps its caret", screen.name());
            let after = rt.scroll_offset_f64("new-session").unwrap().1;
            assert!((before - after - f64::from(step).min(before)).abs() < 1.0, "{} by {step}: the page went from {before} to {after}", screen.name());
        }
        rt.ime(rune::Ime::Commit("x".into()));
        shown(&mut rt);
        let again = rt.scroll_offset_f64("new-session").unwrap().1;
        assert!((again - typed_at).abs() < 40.0, "{}: typing brings the line back: {typed_at} then {again}", screen.name());
    }
}

#[test]
fn what_a_page_scrolls_to_on_purpose_lands_below_the_clock() {
    if !isolated("phone_frame::what_a_page_scrolls_to_on_purpose_lands_below_the_clock") {
        return;
    }
    form::follow_width();
    let dir = Dir::new("frame-landing");
    let mut rt = at(&dir, Screen::Cover, Data::Busy, false, Route::Project { key: "p1".into(), view: ProjectView::Work });
    rt.update(|s, _| {
        s.ov.lanes.insert("p1".into(), Some(2));
    });
    frames(&mut rt);
    let all = rows(&rt, "lanes");
    assert!(all.len() > 6, "the Work page lists its items: {all:?}");
    for from in [0.0, 5000.0] {
        for (row, path, _) in &all {
            let to = path.clone();
            rt.update(move |_, tx| tx.scroll_to_y("lanes", from));
            frames(&mut rt);
            rt.update(move |_, tx| tx.scroll_into_view(to));
            frames(&mut rt);
            let r = rows(&rt, "lanes").into_iter().find(|r| &r.0 == row).unwrap_or_else(|| panic!("{row} is on the page")).2;
            assert!(r[1] >= form::clock_bottom() - 0.5 && r[1] + r[3] <= COVER.1 + 0.5, "{row} from {from}: {r:?}");
        }
    }
}

#[test]
fn folding_part_way_down_a_page_keeps_the_same_row_at_its_top() {
    if !isolated("phone_frame::folding_part_way_down_a_page_keeps_the_same_row_at_its_top") {
        return;
    }
    form::follow_width();
    let dir = Dir::new("frame-fold");
    for (list, view) in [("lanes", ProjectView::Work), ("board", ProjectView::Overview)] {
        for (from, to) in [(Screen::Upright, Screen::Cover), (Screen::Cover, Screen::Upright), (Screen::Phone, Screen::Cover)] {
            let mut rt = at(&dir, from, Data::Busy, false, Route::Project { key: "p1".into(), view: view.clone() });
            let top = |rt: &Runtime<App>, row: &str| rows(rt, list).into_iter().find(|r| r.0 == row).map(|r| r.2[1] - rt.presented(list).unwrap().0[1]);
            rt.update(move |_, tx| tx.scroll_to_y(list, 420.0));
            frames(&mut rt);
            let view_top = rt.presented(list).unwrap().0[1];
            let row = rows(&rt, list).into_iter().filter(|r| r.2[1] >= view_top).min_by(|a, b| a.2[1].total_cmp(&b.2[1])).unwrap_or_else(|| panic!("{list} on the {}: a row is in view", from.name())).0;
            let before = top(&rt, &row).unwrap();
            for (screen, arrives) in [(to, Arrives::SizeFirst), (from, Arrives::SizeFirst), (to, Arrives::SizeLast), (from, Arrives::SizeLast)] {
                reshape_as(&mut rt, screen, arrives);
                let after = top(&rt, &row).unwrap_or_else(|| panic!("{list}: {row} is still on the page"));
                assert!((after - before).abs() < 60.0, "{list}, {} to {}, {arrives:?}: {row} was {before} below the top and is now {after}", from.name(), screen.name());
            }
        }
    }
}

#[test]
fn a_tap_beside_the_clock_reaches_nothing_and_a_drag_there_scrolls_the_page() {
    if !isolated("phone_frame::a_tap_beside_the_clock_reaches_nothing_and_a_drag_there_scrolls_the_page") {
        return;
    }
    form::follow_width();
    let dir = Dir::new("frame-tap");
    let mut rt = at(&dir, Screen::Cover, Data::Busy, false, Route::Project { key: "p1".into(), view: ProjectView::Work });
    let row = |rt: &Runtime<App>| rows(rt, "lanes").into_iter().map(|r| r.2).find(|r| r[0] + r[2] > CLOCK_LEFT + 20.0 && r[1] > 60.0 && r[1] + r[3] < form::clock_bottom());
    let mut under = None;
    for y in (0..1200).step_by(20) {
        rt.update(move |_, tx| tx.scroll_to_y("lanes", y as f32));
        frames(&mut rt);
        under = row(&rt);
        if under.is_some() {
            break;
        }
    }
    let r = under.expect("a row can be scrolled under the clock");
    let (x, y) = (CLOCK_LEFT + 10.0, r[1] + r[3] / 2.0);
    let route = rt.state.route().cloned();
    rt.touch(3, rune::TouchPhase::Started, x, y, 1.0);
    rt.touch(3, rune::TouchPhase::Ended, x, y, 1.05);
    frames(&mut rt);
    assert_eq!(rt.state.route().cloned(), route, "a row hidden under the clock can't be opened");
    rt.touch(4, rune::TouchPhase::Started, 100.0, y, 2.0);
    rt.touch(4, rune::TouchPhase::Ended, 100.0, y, 2.05);
    frames(&mut rt);
    assert_ne!(rt.state.route().cloned(), route, "the part of the row in sight opens it");
    go(&mut rt, Route::Project { key: "p1".into(), view: ProjectView::Work });
    let was = rt.scroll_offset_f64("lanes").unwrap().1;
    rt.touch(5, rune::TouchPhase::Started, x, 150.0, 3.0);
    for i in 1..=10 {
        rt.touch(5, rune::TouchPhase::Moved, x, 150.0 - 12.0 * i as f32, 3.0 + 0.03 * i as f64);
        rt.frame(DT);
    }
    rt.touch(5, rune::TouchPhase::Ended, x, 30.0, 3.4);
    frames(&mut rt);
    assert!(rt.scroll_offset_f64("lanes").unwrap().1 > was + 60.0, "a drag beside the clock scrolls the page");
}
