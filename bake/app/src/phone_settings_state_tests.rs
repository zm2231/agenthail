use std::sync::atomic::Ordering;

use super::*;
use crate::settings::phone::{ALERTS, COMPUTERS, TEXT_SIZE};

pub fn at(name: &str) -> bool {
    isolated(&format!("settings_touch::state::{name}"))
}

pub fn begin(size: (f32, f32)) -> Runtime<Prefs> {
    sample_computer();
    form::follow_width();
    MAY_WRITE.store(true, Ordering::Relaxed);
    crate::pairing::answers_as("studio");
    let mut rt = rune::App::new(crate::settings::app()).headless_runtime(size, Env { system_dark: true, scale: 1.0 });
    rt.frame(DT);
    rt
}

pub fn read(rt: &mut Runtime<Prefs>) {
    rt.update(|s, _| crate::settings::reload(s));
    until(rt, "every answer", |rt| rt.state.settings.is_some() && rt.state.base.is_some() && rt.state.preferences.is_some() && rt.state.dev.list.is_some() && crate::settings::quiet(&rt.state));
}

pub fn goto(rt: &mut Runtime<Prefs>, page: usize) {
    rt.update(move |s, _| crate::settings::touch::opened(s, Some(page)));
    settle(rt);
}

pub fn times(rt: &Runtime<Prefs>, words: &str) -> usize {
    rt.elements().iter().filter(|e| !e.exiting && e.path.contains("settings-front") && e.text.as_deref().is_some_and(|t| t.contains(words))).count()
}

fn control(rt: &Runtime<Prefs>, label: &str) -> rune::ElementInfo {
    rt.elements().into_iter().find(|e| !e.exiting && e.role == "switch" && e.label.as_deref() == Some(label)).unwrap_or_else(|| panic!("{label} is on screen"))
}

fn tap(rt: &mut Runtime<Prefs>, label: &str) {
    let e = control(rt, label);
    let (x, y) = (e.rect[0] + e.rect[2] / 2.0, e.rect[1] + e.rect[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

pub fn written() -> Vec<String> {
    WRITTEN.lock().unwrap().clone()
}

const EVERY: [usize; 6] = [ALERTS, TEXT_SIZE, usage::TAB, 4, 0, COMPUTERS];
const LEAD: &str = "Only the lead, in projects with one";

#[test]
fn a_computer_that_never_answered_is_said_once_and_the_macs_pages_stay_away() {
    if !at("a_computer_that_never_answered_is_said_once_and_the_macs_pages_stay_away") {
        return;
    }
    TROUBLE.store(GONE, Ordering::Relaxed);
    let mut rt = begin((PHONE.0, 3000.0));
    read(&mut rt);
    for page in EVERY {
        goto(&mut rt, page);
        assert_eq!(times(&rt, "Can't reach studio."), 1, "page {page}");
        for words in ["didn't answer", "Couldn't", "Pair an iPhone", "Accent", "Compaction", "this computer"] {
            assert_eq!(times(&rt, words), 0, "page {page} says {words:?}");
        }
    }
}

#[test]
fn a_computer_that_stops_answering_keeps_what_was_read_and_turns_its_controls_off() {
    if !at("a_computer_that_stops_answering_keeps_what_was_read_and_turns_its_controls_off") {
        return;
    }
    VIEW_ONLY.store(true, Ordering::Relaxed);
    let mut rt = begin((PHONE.0, 3000.0));
    read(&mut rt);
    goto(&mut rt, ALERTS);
    TROUBLE.store(GONE, Ordering::Relaxed);
    read(&mut rt);
    assert_eq!(times(&rt, "What shows may be out of date."), 1);
    tap(&mut rt, LEAD);
    assert!(written().is_empty(), "a choice the computer can't hear isn't sent: {:?}", written());
    goto(&mut rt, COMPUTERS);
    assert_eq!((times(&rt, "laptop"), times(&rt, "Can't reach studio.")), (0, 1), "this sample has no other computers when paired");
    goto(&mut rt, 0);
    assert!(rt.state.base.as_ref().is_some_and(|b| b.is_ok()));
    TROUBLE.store(0, Ordering::Relaxed);
    rt.update(|s, _| crate::settings::retry_now(s));
    until(&mut rt, "the computer again", |rt| times(rt, "Can't reach studio.") == 0 && crate::settings::quiet(&rt.state));
    goto(&mut rt, ALERTS);
    tap(&mut rt, LEAD);
    until(&mut rt, "the choice", |_| written().iter().any(|w| w.starts_with("PUT /api/v1/notification-preferences")));
}

#[test]
fn a_server_error_is_said_once_with_its_cause_behind_a_tap() {
    if !at("a_server_error_is_said_once_with_its_cause_behind_a_tap") {
        return;
    }
    TROUBLE.store(FAILS, Ordering::Relaxed);
    let mut rt = begin((PHONE.0, 3000.0));
    read(&mut rt);
    for page in [ALERTS, 0, 4] {
        goto(&mut rt, page);
        assert_eq!((times(&rt, "Couldn't read this from studio."), times(&rt, "database is locked"), times(&rt, "Can't reach")), (1, 0, 0), "page {page}");
    }
    press(&mut rt, "settings-unread-why");
    assert_eq!(times(&rt, "database is locked"), 1);
    goto(&mut rt, usage::TAB);
    rt.update(|s, _| crate::settings::usage::opened(s));
    until(&mut rt, "the usage error", |rt| times(rt, "Couldn't read") > 0);
    assert_eq!((times(&rt, "Couldn't read"), times(&rt, "Couldn't read usage from studio."), times(&rt, "database is locked")), (1, 1, 0));
    press(&mut rt, "usage-details-refresh");
    assert_eq!(times(&rt, "database is locked"), 1);
}

#[test]
fn an_accounts_rare_actions_are_behind_more_and_its_state_stays_on_the_row() {
    if !at("an_accounts_rare_actions_are_behind_more_and_its_state_stays_on_the_row") {
        return;
    }
    let mut rt = begin((PHONE.0, 3000.0));
    read(&mut rt);
    goto(&mut rt, usage::TAB);
    rt.update(|s, _| crate::settings::usage::opened(s));
    until(&mut rt, "the usage", |rt| says(rt, "one@example.com"));
    assert!(says(&rt, "the only one preferred") && !says(&rt, "Prefer only this") && !says(&rt, "Disable"));
    press(&mut rt, "usage-more-x-two");
    assert!(says(&rt, "Prefer only this") && says(&rt, "Disable"));
    press(&mut rt, "status-x-two");
    assert!(says(&rt, "Disable two@example.com?") && !says(&rt, "Prefer only this"), "it still asks before changing anything");
    press(&mut rt, "prefer-cancel");
    rt.update(|s, _| {
        if let Some(Ok(sets)) = &mut crate::ui::accounts::Reads::accounts_mut(s).sets {
            sets.iter_mut().flat_map(|set| &mut set.accounts).filter(|a| a.id == "two").for_each(|a| a.status = "disabled".into());
        }
    });
    settle(&mut rt);
    assert!(says(&rt, "disabled"));
    press(&mut rt, "usage-more-x-two");
    assert!(says(&rt, "Enable"));
}

fn paired(id: &str) -> feed::computers::Computer {
    feed::computers::Computer::new(id, id, &std::env::var("AGENTHAIL_API_URL").unwrap(), "sample")
}

#[test]
fn what_a_phone_may_change_is_remembered_for_each_computer_and_a_fresh_answer_wins() {
    if !at("what_a_phone_may_change_is_remembered_for_each_computer_and_a_fresh_answer_wins") {
        return;
    }
    let mut rt = begin((PHONE.0, 3000.0));
    feed::computers::open(vec![paired("desk"), paired("attic")], Some("desk"));
    let layout = |rt: &Runtime<Prefs>| crate::settings::phone::listed(&rt.state, 5);
    assert!(!layout(&rt), "nothing known draws the pages of a phone that may only look");
    read(&mut rt);
    assert!(layout(&rt));
    TROUBLE.store(GONE, Ordering::Relaxed);
    rt.update(|s, _| crate::settings::touch::restart(s));
    read(&mut rt);
    assert!(layout(&rt), "the pages stay while the computer is away");
    goto(&mut rt, 1);
    assert!(rt.elements().iter().all(|e| e.exiting || !e.path.contains("settings-scroll") || e.role != "switch"), "and none of its controls is offered from memory");
    feed::computers::with(|b| b.choose("attic"));
    rt.update(|s, _| crate::settings::touch::restart(s));
    read(&mut rt);
    assert!(!layout(&rt), "another computer starts from nothing");
    feed::computers::with(|b| b.choose("desk"));
    TROUBLE.store(0, Ordering::Relaxed);
    VIEW_ONLY.store(true, Ordering::Relaxed);
    rt.update(|s, _| crate::settings::touch::restart(s));
    assert!(layout(&rt));
    read(&mut rt);
    assert!(!layout(&rt), "a fresh no replaces the yes");
    VIEW_ONLY.store(false, Ordering::Relaxed);
    read(&mut rt);
    assert!(layout(&rt), "and a fresh yes replaces the no");
}

#[test]
fn a_change_with_no_answer_stays_on_the_page_as_neither_done_nor_failed() {
    if !at("a_change_with_no_answer_stays_on_the_page_as_neither_done_nor_failed") {
        return;
    }
    VIEW_ONLY.store(true, Ordering::Relaxed);
    let mut rt = begin((PHONE.0, 3000.0));
    read(&mut rt);
    goto(&mut rt, ALERTS);
    TROUBLE.store(UNSURE, Ordering::Relaxed);
    tap(&mut rt, LEAD);
    until(&mut rt, "the note", |rt| times(rt, "didn't confirm") == 1 && crate::settings::quiet(&rt.state));
    read(&mut rt);
    assert_eq!(times(&rt, "studio didn't confirm this change, so it may or may not have been made."), 1, "reading again doesn't clear it");
    assert_eq!(times(&rt, "Can't reach"), 0);
}

#[test]
fn a_text_size_picked_while_the_computer_is_away_applies_at_once_and_is_saved_later() {
    if !at("a_text_size_picked_while_the_computer_is_away_applies_at_once_and_is_saved_later") {
        return;
    }
    VIEW_ONLY.store(true, Ordering::Relaxed);
    let mut rt = begin((PHONE.0, 3000.0));
    TROUBLE.store(GONE, Ordering::Relaxed);
    let dir = Dir::new("text-size-away");
    let mut main = runtime(app(sessions(&["a"]), &dir), PHONE);
    main.update(|s, _| s.hosts = feed::host::Hosts::local());
    main.update(|s, _| s.hosts.connected(feed::host::Endpoint::local().unwrap().client().unwrap()));
    read(&mut rt);
    goto(&mut rt, TEXT_SIZE);
    crate::ui::text_size::choose(1.3);
    let turn = |main: &mut Runtime<App>, rt: &mut Runtime<Prefs>| {
        main.frame(DT);
        rt.frame(DT);
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    let started = std::time::Instant::now();
    while !crate::ui::text_size::unsaved() {
        assert!(started.elapsed() < WAIT, "the save never failed");
        turn(&mut main, &mut rt);
    }
    settle(&mut rt);
    assert_eq!(crate::ui::text_size::now(), 1.3);
    assert_eq!(times(&rt, "studio hasn't saved it yet"), 1);
    TROUBLE.store(0, Ordering::Relaxed);
    rt.update(|s, _| crate::settings::retry_now(s));
    let started = std::time::Instant::now();
    while crate::ui::text_size::unsaved() {
        assert!(started.elapsed() < WAIT, "it was never saved");
        turn(&mut main, &mut rt);
    }
    assert!(written().iter().any(|w| w.starts_with("POST /api/v1/ui") && w.contains("= 1.3")), "{:?}", written());
}

struct Window(std::rc::Rc<std::cell::RefCell<Vec<&'static str>>>);

impl crate::settings::place::Place for Window {
    fn show(&self) {
        self.0.borrow_mut().push("shown");
    }
    fn hide(&self) {
        self.0.borrow_mut().push("hidden");
    }
}

#[test]
fn closing_the_computers_sheet_comes_back_to_the_page_it_was_opened_from() {
    if !at("closing_the_computers_sheet_comes_back_to_the_page_it_was_opened_from") {
        return;
    }
    let mut rt = begin((PHONE.0, 3000.0));
    feed::computers::open(vec![paired("desk"), paired("attic")], Some("desk"));
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    crate::settings::keep(rune::App::new(crate::settings::app()).handle(), Window(seen.clone()));
    let dir = Dir::new("computers-sheet");
    let mut main = runtime(app(sessions(&["a"]), &dir), PHONE);
    main.frame(DT);
    read(&mut rt);
    goto(&mut rt, COMPUTERS);
    press(&mut rt, "settings-add-computer");
    assert_eq!(*seen.borrow(), ["hidden"]);
    main.update(|s, _| assert!(crate::ui::delivery::poll(s)));
    main.update(|s, _| crate::pairing::close(s));
    assert_eq!(*seen.borrow(), ["hidden", "shown"]);
    assert!(rt.state.tab == COMPUTERS && shown(&rt, "settings-front"), "the page is where it was");
    main.update(|s, _| {
        crate::pairing::open(s);
        crate::pairing::close(s);
    });
    assert_eq!(seen.borrow().len(), 2, "a sheet opened from the chats closes to the chats");
}

#[test]
fn nothing_on_an_allowed_phones_pages_is_sent_while_the_computer_is_away() {
    if !at("nothing_on_an_allowed_phones_pages_is_sent_while_the_computer_is_away") {
        return;
    }
    let mut rt = begin((PHONE.0, 5000.0));
    read(&mut rt);
    let inner = |rt: &mut Runtime<Prefs>, page: usize, name: &str| {
        goto(rt, page);
        let e = rt.elements().into_iter().find(|e| !e.exiting && e.role == "radio" && e.label.as_deref() == Some(name)).unwrap_or_else(|| panic!("{name} is offered"));
        let (x, y) = (e.rect[0] + e.rect[2] / 2.0, e.rect[1] + e.rect[3] / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        settle(rt);
    };
    inner(&mut rt, 6, "Roles");
    until(&mut rt, "the roles", |rt| says(rt, "reviewer"));
    TROUBLE.store(GONE, Ordering::Relaxed);
    read(&mut rt);
    let mut tried = 0;
    for (page, name) in [(1, ""), (2, ""), (3, ""), (5, ""), (6, "Roles"), (6, "Assignments")] {
        if name.is_empty() { goto(&mut rt, page) } else { inner(&mut rt, page, name) }
        let spots: Vec<[f32; 4]> = rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains("settings-scroll/") && ["switch", "button", "radio"].contains(&&*e.role)).filter(|e| !["Devices", "Browser sign-in", "Installed", "Roles", "Assignments"].contains(&e.label.as_deref().unwrap_or_default())).map(|e| e.rect).collect();
        for r in spots {
            tried += 1;
            rt.pointer_down(r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
            rt.pointer_up(r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
            rt.frame(DT);
        }
        settle(&mut rt);
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(written().is_empty(), "page {page} {name} sent {:?}", written());
    }
    assert!(tried > 40, "{tried}");
}
