use feed::ledger::Move;
use rune::{Key, KeyEvent};

use super::*;

const DONT: [&str; 4] = ["Nothing waits on you.", "Nothing in flight.", "Nothing up next.", "Nothing shipped this week."];

fn key() -> WorkKey {
    WorkKey::new(LEDGER, REVIEW)
}

fn words(rt: &Runtime<App>) -> Vec<String> {
    let list = format!("/{}/", list_of(rt));
    rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains(&list)).filter_map(|e| e.text).collect()
}

fn said(rt: &Runtime<App>, words: &str) -> bool {
    self::words(rt).iter().any(|t| t == words)
}

fn holds(rt: &Runtime<App>, part: &str) -> bool {
    words(rt).iter().any(|t| t.contains(part))
}

fn find(rt: &Runtime<App>, words: &str) -> Option<rune::ElementInfo> {
    let list = format!("/{}/", list_of(rt));
    rt.elements().into_iter().find(|e| !e.exiting && e.path.contains(&list) && e.text.as_deref() == Some(words))
}

fn top(rt: &Runtime<App>, words: &str) -> f32 {
    find(rt, words).unwrap_or_else(|| panic!("{words:?} is on the page: {:?}", self::words(rt))).rect[1]
}

fn press(rt: &mut Runtime<App>, key: &str) {
    rt.update({
        let key = key.to_string();
        move |_, tx| tx.scroll_into_view(key)
    });
    frames(rt);
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frames(rt);
}

fn on_phones(test: &str, check: impl Fn(&Dir, Screen) + Send + 'static) {
    if !isolated(&format!("phone_pages::work::states::{test}")) {
        return;
    }
    let roomy = std::thread::Builder::new().stack_size(64 << 20);
    roomy.spawn(move || {
        form::follow_width();
        as_phone();
        let dir = Dir::new("phone-work-states");
        for screen in Screen::ALL {
            check(&dir, screen);
        }
    }).unwrap().join().unwrap();
}

fn on_mac(test: &str, check: impl Fn(&Dir) + Send + 'static) {
    if !isolated(&format!("phone_pages::work::states::{test}")) {
        return;
    }
    let roomy = std::thread::Builder::new().stack_size(64 << 20);
    roomy.spawn(move || check(&Dir::new("mac-work-states"))).unwrap().join().unwrap();
}

fn page(dir: &Dir, screen: Screen, work: Option<Vec<serde_json::Value>>, lane: Option<usize>) -> Runtime<App> {
    page_open(dir, screen.size(), |rt| screen.shape(rt), true, work, lane)
}

fn item(dir: &Dir, screen: Screen, which: Item) -> Runtime<App> {
    item_open(dir, screen, true, which)
}

fn change(rt: &mut Runtime<App>, change: impl FnOnce(&mut feed::derive::Work) + 'static) {
    rt.update(move |s, _| change(feed::shared::own(s.ov.d.work.get_mut(&key()).expect("the item is loaded"))));
    frames(rt);
}

#[test]
fn your_moves_come_first_and_say_what_is_wanted() {
    on_phones("your_moves_come_first_and_say_what_is_wanted", |dir, screen| {
        let rt = page(dir, screen, Some(listed(Item::Review, 8)), None);
        let at = screen.name();
        let heads = [0, 1, 2].map(|i| rt.presented(&format!("lane-head-{i}")).unwrap_or_else(|| panic!("{at}: group {i}")).0[1]);
        assert!(heads[0] < heads[1] && heads[1] < heads[2] && said(&rt, "Your move"), "{at}: {heads:?}");
        assert!(holds(&rt, "Fix or rerun CI"), "{at}: {:?}", words(&rt));
        assert!(!said(&rt, "Waiting on you") && !said(&rt, "You"), "{at}: the project page's words, and no filter for a group that is always first");
    });
}

#[test]
fn a_link_to_your_moves_opens_all_work() {
    on_phones("a_link_to_your_moves_opens_all_work", |dir, screen| {
        let rt = page(dir, screen, Some(listed(Item::Review, 8)), Some(0));
        assert_eq!(crate::over::lanes::shown(&rt.state).and_then(|l| l.lane), None, "{}", screen.name());
        assert!(said(&rt, "Your move") && said(&rt, "Up next"), "{}", screen.name());
    });
}

#[test]
fn a_long_group_shows_five_and_opens_the_rest_and_comes_back() {
    on_phones("a_long_group_shows_five_and_opens_the_rest_and_comes_back", |dir, screen| {
        let at = screen.name();
        let mut rt = page(dir, screen, Some(listed(Item::Building, 40)), None);
        let queued = |rt: &Runtime<App>| rt.elements().iter().filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("work-row-") && k.contains("-p1-W1") && k.len() == "work-row-shared:p1-p1-W100".len())).count();
        assert_eq!(queued(&rt), 5, "{at}");
        press(&mut rt, "lanes-all-2");
        assert!(queued(&rt) > 5 && said(&rt, "40"), "{at}");
        assert!(rt.scroll_offset_f64("lanes").is_none_or(|o| o.1 < 1.0), "{at}: the longer list starts at its top");
        press(&mut rt, "work-row-shared:p1-p1-W139");
        assert_eq!(rt.state.route(), Some(&Route::Work { key: WorkKey::new(LEDGER, "p1-W139") }), "{at}: the last one is there");
        rt.update(|s, _| {
            crate::over::nav::back(s);
        });
        frames(&mut rt);
        rt.update(|_, tx| tx.scroll_to_bottom("lanes"));
        frames(&mut rt);
        press(&mut rt, "lanes-back");
        assert_eq!((queued(&rt), crate::over::lanes::shown(&rt.state).and_then(|l| l.lane)), (5, None), "{at}");
    });
}

#[test]
fn back_from_an_item_returns_to_the_same_filter_and_row() {
    on_phones("back_from_an_item_returns_to_the_same_filter_and_row", |dir, screen| {
        let at = screen.name();
        let mut rt = page(dir, screen, Some(listed(Item::Building, 40)), Some(2));
        let row = "work-row-shared:p1-p1-W125";
        press(&mut rt, row);
        assert!(matches!(rt.state.route(), Some(Route::Work { .. })), "{at}");
        rt.update(|s, _| {
            crate::over::nav::back(s);
        });
        frames(&mut rt);
        assert_eq!(crate::over::lanes::shown(&rt.state).and_then(|l| l.lane), Some(2), "{at}");
        assert!(row_in_view(&rt, "lanes", row), "{at}: {row} is back on screen");
    });
}

#[test]
fn the_same_row_stays_on_screen_through_a_fold_and_a_turn() {
    on_phones("the_same_row_stays_on_screen_through_a_fold_and_a_turn", |dir, from| {
        for to in Screen::ALL.into_iter().filter(|to| to.name() != from.name()) {
            for arrives in [Arrives::SizeFirst, Arrives::SizeLast] {
                let mut rt = page(dir, from, Some(listed(Item::Building, 40)), Some(2));
                rt.update(|_, tx| tx.scroll_to_y("lanes", 900.0));
                frames(&mut rt);
                let row = keyed_at_middle(&rt, "lanes").unwrap_or_else(|| panic!("{}: a row is in the middle", from.name()));
                reshape_as(&mut rt, to, arrives);
                assert!(row_in_view(&rt, "lanes", &row), "{} -> {} {arrives:?}: {row}", from.name(), to.name());
            }
        }
    });
}

#[test]
fn work_that_has_not_loaded_is_never_called_empty() {
    on_phones("work_that_has_not_loaded_is_never_called_empty", |dir, screen| {
        for state in [Rows::Loading, Rows::Unavailable] {
            let mut rt = page(dir, screen, None, None);
            rows(&mut rt, state);
            assert!(!words(&rt).iter().any(|t| DONT.contains(&t.as_str()) || t.contains("ledger")), "{} {state:?}: {:?}", screen.name(), words(&rt));
            assert_eq!(said(&rt, "Retry"), state == Rows::Unavailable, "{} {state:?}", screen.name());
        }
    });
}

#[test]
fn a_mac_never_calls_work_that_has_not_loaded_empty() {
    on_mac("a_mac_never_calls_work_that_has_not_loaded_empty", |dir| {
        for state in [Rows::Loading, Rows::Unavailable] {
            let mut rt = page_open(dir, (1440.0, 900.0), |_| {}, true, None, None);
            rows(&mut rt, state);
            assert!(!words(&rt).iter().any(|t| DONT.contains(&t.as_str())), "{state:?}: {:?}", words(&rt));
            assert_eq!(said(&rt, "Retry"), state == Rows::Unavailable, "{state:?}");
        }
    });
}

#[test]
fn an_empty_project_says_who_to_tell() {
    on_phones("an_empty_project_says_who_to_tell", |dir, screen| {
        let rt = page(dir, screen, Some(Vec::new()), None);
        assert!(holds(&rt, "Tell Product lead what you want done"), "{}: {:?}", screen.name(), words(&rt));
        assert!(rt.presented("lanes-filter").is_none(), "{}", screen.name());
    });
}

#[test]
fn offline_is_said_once_by_the_bar() {
    on_phones("offline_is_said_once_by_the_bar", |dir, screen| {
        let mut rt = page(dir, screen, Some(listed(Item::Review, 8)), None);
        offline(&mut rt, Rows::Stale);
        assert!(!holds(&rt, "Couldn't refresh"), "{}: {:?}", screen.name(), words(&rt));
    });
}

#[test]
fn a_review_shows_what_changed_and_what_failed_before_it_asks() {
    on_phones("a_review_shows_what_changed_and_what_failed_before_it_asks", |dir, screen| {
        let at = screen.name();
        let mut rt = item(dir, screen, Item::Review);
        let approve = top(&rt, "Approve");
        assert!(top(&rt, "A question from another computer opens on the phone with its choices, and you can answer it there.") < approve, "{at}");
        assert!(top(&rt, "Failed: A half-typed answer is still there after folding the phone") < approve, "{at}");
        assert!(top(&rt, "The field also empties when a call comes in, not only when the phone folds.") < approve, "{at}");
        let summary: String = ["2 of 4 passed", "1 failed", "1 not run"].iter().map(|part| words(&rt).into_iter().find(|t| t.contains(part)).unwrap_or_else(|| panic!("{at}: {part}: {:?}", words(&rt)))).collect();
        assert!(!summary.is_empty());
        change(&mut rt, |w| w.proof[3].stale = true);
        assert!(holds(&rt, "1 out of date") && !holds(&rt, "not run"), "{at}: {:?}", words(&rt));
        assert!(!words(&rt).iter().any(|t| t.contains(REVIEW) || t.contains("W20")), "{at}: no id on a phone");
    });
}

#[test]
fn a_review_names_the_pull_request_whose_ci_is_failing_before_it_asks() {
    on_phones("a_review_names_the_pull_request_whose_ci_is_failing_before_it_asks", |dir, screen| {
        for which in [Item::Review, Item::ReviewBare] {
            let at = screen.name();
            let mut rt = item(dir, screen, which);
            let ci = "CI is failing on PR #1481";
            assert!(top(&rt, ci) < top(&rt, "Approve"), "{at}");
            rt.update(|s, _| {
                for x in feed::shared::own(&mut s.ov.d.sessions).iter_mut() {
                    x.prs.iter_mut().for_each(|p| p.checks = "passing".into());
                }
            });
            frames(&mut rt);
            assert!(!said(&rt, ci), "{at}: CI passes now");
        }
    });
}

#[test]
fn a_failing_pull_request_with_no_link_is_still_the_one_named() {
    on_phones("a_failing_pull_request_with_no_link_is_still_the_one_named", |dir, screen| {
        let mut rt = item(dir, screen, Item::Review);
        rt.update(|s, _| {
            for x in feed::shared::own(&mut s.ov.d.sessions).iter_mut().filter(|x| !x.prs.is_empty()) {
                let failing = feed::catalog::Pr { number: 1490, url: String::new(), ..x.prs[0].clone() };
                x.prs[0].checks = "passing".into();
                x.prs.push(failing);
            }
        });
        frames(&mut rt);
        let at = screen.name();
        assert!(said(&rt, "CI is failing on PR #1490") && !said(&rt, "CI is failing on PR #1481"), "{at}: {:?}", words(&rt));
        assert!(said(&rt, "PR #1481") && said(&rt, "CI passed"), "{at}: the row still opens the one with a link: {:?}", words(&rt));
    });
}

#[test]
fn a_review_with_no_checks_says_so_beside_approve() {
    on_phones("a_review_with_no_checks_says_so_beside_approve", |dir, screen| {
        let rt = item(dir, screen, Item::ReviewBare);
        assert!(top(&rt, "No checks were recorded.") < top(&rt, "Approve"), "{}", screen.name());
        assert_eq!(words(&rt).iter().filter(|t| t.contains("hecks")).count(), 1, "{}: {:?}", screen.name(), words(&rt));
    });
}

#[test]
fn a_long_request_is_folded_and_opens_and_a_long_note_is_not() {
    on_phones("a_long_request_is_folded_and_opens_and_a_long_note_is_not", |dir, screen| {
        let at = screen.name();
        let mut rt = item(dir, screen, Item::Review);
        let long: &'static str = "Tapping the notification opens the question with every choice it offers. ".repeat(40).leak();
        change(&mut rt, move |w| w.acceptance = long.into());
        let folded = find(&rt, long).unwrap_or_else(|| panic!("{at}: the request is there")).rect[3];
        assert!(folded < 160.0, "{at}: about six lines: {folded}");
        press(&mut rt, "work-show-asked");
        assert!(find(&rt, long).unwrap().rect[3] > folded * 2.0, "{at}");
        change(&mut rt, move |w| w.timeline.last_mut().unwrap().text = Some(long.into()));
        assert!(find(&rt, long.trim_end()).or_else(|| find(&rt, long)).is_some_and(|e| e.rect[3] > 160.0), "{at}: what was raised is never cut");
    });
}

fn enabled(rt: &Runtime<App>, key: &str) -> bool {
    rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).is_some_and(|e| !e.disabled)
}

#[test]
fn approve_is_off_when_the_page_shows_another_version() {
    on_phones("approve_is_off_when_the_page_shows_another_version", |dir, screen| {
        let mut rt = item(dir, screen, Item::Review);
        assert!(enabled(&rt, "work-approve"), "{}", screen.name());
        rt.update(|s, _| s.ov.inbox.inbox.as_mut().unwrap().decisions[0].since = when(20));
        frames(&mut rt);
        assert!(!enabled(&rt, "work-approve") && !enabled(&rt, "work-changes"), "{}", screen.name());
        assert!(holds(&rt, "newer version"), "{}: it says why: {:?}", screen.name(), words(&rt));
    });
}

#[test]
fn work_the_lead_has_first_is_quiet_and_offers_nothing() {
    on_phones("work_the_lead_has_first_is_quiet_and_offers_nothing", |dir, screen| {
        let rt = item(dir, screen, Item::LeadFirst);
        assert!(rt.presented("work-approve").is_none() && !said(&rt, "Your move"), "{}", screen.name());
        assert!(holds(&rt, "is handling this first"), "{}: {:?}", screen.name(), words(&rt));
        let amber = agenthail_ui::theme::you();
        let loud: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains(&format!("/{}/", list_of(&rt))) && e.text_color == Some(amber)).filter_map(|e| e.text).collect();
        assert!(loud.is_empty(), "{}: {loud:?}", screen.name());
    });
}

#[test]
fn work_that_came_back_or_stopped_says_why_at_the_top() {
    on_phones("work_that_came_back_or_stopped_says_why_at_the_top", |dir, screen| {
        for (which, line) in [
            (Item::SentBack, "Sent back 10m ago: The half-typed answer still disappears when the phone folds; try a call too"),
            (Item::Closed, "Closed 6m ago: Covered by the new answer sheet"),
            (Item::Parked, "Parked: waits for the new answer sheet"),
            (Item::Done, "Done 6m ago"),
            (Item::Queued, "Nobody has it yet"),
        ] {
            let rt = item(dir, screen, which);
            let y = top(&rt, line);
            assert!(y < screen.size().1 * 0.6, "{}: {line} at {y}", screen.name());
        }
        let mut rt = item(dir, screen, Item::SentBack);
        change(&mut rt, |w| w.timeline.last_mut().unwrap().text = Some("reviewed by x".into()));
        assert!(said(&rt, "Sent back 10m ago"), "{}: no reason is guessed: {:?}", screen.name(), words(&rt));
    });
}

#[test]
fn filing_an_item_is_not_working_on_it() {
    on_phones("filing_an_item_is_not_working_on_it", |dir, screen| {
        let rt = item(dir, screen, Item::Queued);
        assert!(!said(&rt, "Also worked on it"), "{}: {:?}", screen.name(), words(&rt));
        let rt = item(dir, screen, Item::Review);
        assert!(said(&rt, "Also worked on it") && said(&rt, "phone-swipe-back"), "{}", screen.name());
    });
}

#[test]
fn a_chat_that_is_gone_or_archived_says_so() {
    on_phones("a_chat_that_is_gone_or_archived_says_so", |dir, screen| {
        let at = screen.name();
        let mut rt = item(dir, screen, Item::Building);
        press(&mut rt, "work-holder");
        assert_eq!(rt.state.selected(), Some("a"), "{at}: the row opens the chat");
        let mut rt = item(dir, screen, Item::Building);
        rt.update(|s, _| {
            for x in feed::shared::own(&mut s.sessions).iter_mut().filter(|x| x.id == "a") {
                x.archived = true;
            }
            s.ov.d.sessions = s.sessions.clone();
        });
        frames(&mut rt);
        assert!(holds(&rt, "Archived"), "{at}: {:?}", words(&rt));
        change(&mut rt, |w| w.assignee = Some("someone-elsewhere".into()));
        assert!(holds(&rt, "Can't reach this chat"), "{at}: {:?}", words(&rt));
        assert!(rt.presented("work-holder").is_none(), "{at}: nothing to tap");
    });
}

fn hanging_up() -> feed::catalog::Client {
    use std::io::Read;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let _ = stream.read(&mut [0; 4096]);
        }
    });
    feed::catalog::Client::new(&base, "t")
}

fn send(rt: &mut Runtime<App>, m: Move, client: feed::catalog::Client) {
    rt.update(move |s, _| {
        s.hosts.connected(client);
        crate::over::work::start(s, &key(), m);
        if m.needs_words() {
            s.ov.work.words.as_mut().expect("the box is open").text = rune::TextEdit::new("Waits for the new sheet");
            crate::over::work::send_words(s);
        }
    });
    for _ in 0..80 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        rt.frame(DT);
    }
}

#[test]
fn a_send_in_doubt_stays_on_the_page_wherever_its_action_lives() {
    on_phones("a_send_in_doubt_stays_on_the_page_wherever_its_action_lives", |dir, screen| {
        for (which, m) in [(Item::Queued, Move::Park), (Item::Queued, Move::Comment), (Item::Review, Move::Comment), (Item::Done, Move::Reopen), (Item::Closed, Move::Reopen)] {
            let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let mut rt = item(dir, screen, which);
            send(&mut rt, m, feed::catalog::Client::new(&format!("http://{}", silent.local_addr().unwrap()), "t"));
            assert!(said(&rt, "Sending…"), "{} {m:?}: {:?}", screen.name(), words(&rt));
            let mut rt = item(dir, screen, which);
            send(&mut rt, m, hanging_up());
            assert!(said(&rt, "Send as new"), "{} {m:?}: {:?}", screen.name(), words(&rt));
        }
    });
}

#[test]
fn every_action_is_on_the_page_or_in_its_menu() {
    on_phones("every_action_is_on_the_page_or_in_its_menu", |dir, screen| {
        for which in [Item::Review, Item::Building, Item::Queued, Item::Done, Item::Closed, Item::Parked] {
            let mut rt = item(dir, screen, which);
            let offered = feed::ledger::offered(&rt.state.ov.d.work[&key()]);
            let on_page: Vec<_> = offered.iter().filter(|m| rt.presented(&format!("work-move-{m:?}")).is_some()).copied().collect();
            if on_page.len() < offered.len() {
                press_bar(&mut rt, "work-more-trigger");
            }
            for m in offered {
                assert!(on_page.contains(&m) || rt.elements().iter().any(|e| !e.exiting && e.key.as_deref() == Some(&format!("work-menu-{m:?}"))), "{} {m:?}", screen.name());
            }
        }
    });
}

fn press_bar(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frames(rt);
}

fn enter(rt: &mut Runtime<App>) {
    rt.key(KeyEvent { key: Key::Text("One".into()), mods: Default::default() });
    rt.key(KeyEvent { key: Key::Enter, mods: Default::default() });
    rt.key(KeyEvent { key: Key::Text("two".into()), mods: Default::default() });
    frames(rt);
}

fn ask_changes(rt: &mut Runtime<App>) {
    rt.update(|s, _| {
        let d = crate::over::work_review(s, &key()).expect("the review is listed");
        crate::over::inbox::ask_changes(s, &d);
    });
    frames(rt);
}

#[test]
fn return_adds_a_line_in_every_box_on_a_phone() {
    on_phones("return_adds_a_line_in_every_box_on_a_phone", |dir, screen| {
        for m in [Move::Comment, Move::Park] {
            let mut rt = item(dir, screen, Item::Queued);
            rt.update(move |s, _| crate::over::work::start(s, &key(), m));
            frames(&mut rt);
            enter(&mut rt);
            assert_eq!(rt.state.ov.work.words.as_ref().map(|n| n.text.text.as_str()), Some("One\ntwo"), "{} {m:?}", screen.name());
        }
        let mut rt = item(dir, screen, Item::Review);
        ask_changes(&mut rt);
        enter(&mut rt);
        assert_eq!(rt.state.ov.inbox.note.as_ref().map(|n| n.text.text.as_str()), Some("One\ntwo"), "{}", screen.name());
    });
}

#[test]
fn a_box_is_headed_by_what_it_does_with_the_item_on_one_line() {
    on_phones("a_box_is_headed_by_what_it_does_with_the_item_on_one_line", |dir, screen| {
        let heading = |rt: &Runtime<App>, box_: &str, heading: &str| {
            let inside: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains(&format!("/{box_}/"))).collect();
            assert!(inside.iter().any(|e| e.text.as_deref() == Some(heading)), "{} {heading}: {:?}", screen.name(), inside.iter().filter_map(|e| e.text.clone()).collect::<Vec<_>>());
            let title = inside.iter().find(|e| e.text.as_deref() == Some(TITLE)).unwrap_or_else(|| panic!("{} {heading}: the item is named", screen.name()));
            assert!(title.rect[3] < 30.0, "{} {heading}: on one line: {:?}", screen.name(), title.rect);
        };
        let mut rt = item(dir, screen, Item::Building);
        rt.update(|s, _| crate::over::work::start(s, &key(), Move::Comment));
        frames(&mut rt);
        heading(&rt, "work-words", "Comment");
        let mut rt = item(dir, screen, Item::Review);
        ask_changes(&mut rt);
        heading(&rt, "review-note", "Ask for changes");
    });
}

#[test]
fn an_item_that_is_gone_offers_all_work_and_one_that_failed_offers_retry() {
    on_phones("an_item_that_is_gone_offers_all_work_and_one_that_failed_offers_retry", |dir, screen| {
        let at = screen.name();
        let (mut rt, _) = unread_item(dir, screen, true, false);
        assert!(said(&rt, "This item isn't here any more.") && !holds(&rt, "p1-W404"), "{at}: {:?}", words(&rt));
        press(&mut rt, "work-all");
        assert!(matches!(rt.state.route(), Some(Route::Project { view: ProjectView::Work, .. })), "{at}");
        let mut rt = started(dir, screen.size(), |rt| screen.shape(rt), true, Item::Building, Some(listed(Item::Building, 8)));
        rt.update(|s, _| s.hosts.connected(answering("503 Busy", r#"{"error":{"code":"busy","message":"the work store is busy"}}"#)));
        rt.update(|s, _| crate::over::nav::go(s, Route::Work { key: WorkKey::new(LEDGER, "p1-W404") }));
        for _ in 0..60 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            rt.frame(DT);
        }
        assert!(said(&rt, "Retry") && holds(&rt, "the work store is busy"), "{at}: {:?}", words(&rt));
    });
}

const STATES: [Item; 9] = [Item::Review, Item::ReviewBare, Item::LeadFirst, Item::SentBack, Item::Building, Item::Queued, Item::Done, Item::Closed, Item::Parked];

#[test]
fn everything_tapped_is_a_finger_tall_and_nothing_runs_off_the_page() {
    on_phones("everything_tapped_is_a_finger_tall_and_nothing_runs_off_the_page", |dir, screen| {
        for scale in [1.0, 1.6] {
            crate::look::hold_text_scale(Some(scale));
            let mut pages: Vec<(String, Runtime<App>)> = STATES.iter().enumerate().map(|(i, which)| (format!("item {i}"), item(dir, screen, *which))).collect();
            pages.push(("list".into(), page(dir, screen, Some(listed(Item::Review, 40)), None)));
            pages.push(("up next".into(), page(dir, screen, Some(listed(Item::Review, 40)), Some(2))));
            for (what, rt) in &pages {
                let list = list_of(rt);
                let view = rt.presented(&list).expect("the page is shown").0;
                let inside = |e: &rune::ElementInfo| !e.exiting && e.path.contains(&format!("/{list}/")) && e.rect[2] > 0.0 && e.rect[3] > 0.0;
                let short: Vec<_> = rt.elements().into_iter().filter(|e| inside(e) && ["button", "link", "tab", "radio"].contains(&&*e.role) && e.rect[3] < form::TARGET - 0.5).map(|e| (e.path, e.rect)).collect();
                assert!(short.is_empty(), "{} {scale} {what}: under a finger: {short:?}", screen.name());
                let wide: Vec<_> = rt.elements().into_iter().filter(|e| inside(e) && !e.path.contains("lanes-filter") && e.text.is_some() && e.rect[0] + e.rect[2] > view[0] + view[2] + 0.5).map(|e| (e.text, e.rect)).collect();
                assert!(wide.is_empty(), "{} {scale} {what}: past the edge: {wide:?}", screen.name());
            }
        }
        crate::look::hold_text_scale(Some(1.0));
        crate::look::release_text_scale();
    });
}

#[test]
fn the_first_block_sits_beside_the_clock_and_the_next_starts_below_it_at_full_width() {
    on_phones("the_first_block_sits_beside_the_clock_and_the_next_starts_below_it_at_full_width", |dir, screen| {
        for from in Screen::ALL.into_iter().filter(|_| screen.name() == Screen::Cover.name()) {
            let pages = [
                ("list", page(dir, from, Some(listed(Item::Review, 40)), None), "lanes-rows"),
                ("filtered", page(dir, from, Some(listed(Item::Building, 40)), Some(2)), "lanes-rows"),
                ("review", item(dir, from, Item::Review), "work-rows"),
                ("building", item(dir, from, Item::Building), "work-rows"),
                ("done", item(dir, from, Item::Done), "work-rows"),
            ];
            for (what, mut rt, rows) in pages {
                let what = format!("{what} from {}", from.name());
                if from.name() != screen.name() {
                    reshape_as(&mut rt, screen, Arrives::SizeLast);
                }
                let list = list_of(&rt);
                assert_eq!(rt.scroll_offset_f64(&list).unwrap().1, 0.0, "{what}: the page stays at its top");
                let (left, bottom) = (screen.size().0 - form::beside_clock(), form::clock_bottom());
                assert!(bottom > 0.0, "{what}: there is a clock");
                let under: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains(&format!("/{list}/")) && e.text.is_some() && e.rect[1] < bottom && e.rect[0] + e.rect[2] > left + 0.5).map(|e| (e.text, e.rect)).collect();
                assert!(under.is_empty(), "{what}: under the clock: {under:?}");
                let first = rt.presented("beside-clock").unwrap_or_else(|| panic!("{what}: a first block")).0;
                assert!((bottom - 0.5..bottom + 60.0).contains(&(first[1] + first[3])), "{what}: the first block ends at the clock's foot, not {first:?}");
                let whole = rt.presented(rows).unwrap().0;
                assert!(whole[2] >= form::column() - 2.0 * form::gutter(0.0) - 1.0, "{what}: the rest is as wide as the page: {whole:?}");
            }
        }
    });
}
