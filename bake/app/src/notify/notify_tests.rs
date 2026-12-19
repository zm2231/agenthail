use feed::derive::live::Overview;

use super::*;

#[test]
fn a_refused_reply_stays_with_its_session_until_dismissed() {
    let mut s = crate::empty(Overview::default(), false);
    s.notify.refused.push(("old".into(), "first words".into()));
    s.notify.refused.push(("other".into(), "elsewhere".into()));
    s.notify.refused.push(("old".into(), "second words".into()));
    s.rekeyed.insert("old".into(), "new".into());
    assert_eq!(refused(&s, "new"), vec![(0, "first words".to_string()), (2, "second words".to_string())]);
    assert!(refused(&s, "old").is_empty());
    forget_refused(&mut s, 0);
    assert_eq!(refused(&s, "new"), vec![(1, "second words".to_string())]);
    forget_refused(&mut s, 9);
    assert_eq!(s.notify.refused.len(), 2);
}

#[test]
fn a_click_on_a_renamed_session_acts_on_its_current_id() {
    let mut s = crate::empty(Overview::default(), false);
    s.rekeyed.insert("old".into(), "new".into());
    let reply = current(&s, Route::Reply { session: "old".into(), text: "hi".into() });
    assert_eq!(reply, Route::Reply { session: "new".into(), text: "hi".into() });
    let answer = current(&s, Route::Answer { session: "old".into(), request: "r".into(), choice: "allow".into(), text: None });
    assert!(matches!(answer, Route::Answer { session, .. } if session == "new"));
    assert_eq!(current(&s, Route::Open(Some("old".into()))), Route::Open(Some("new".into())));
}

#[test]
fn a_reply_with_no_daemon_after_the_wait_is_kept_and_shown() {
    let mut s = crate::empty(Overview::default(), false);
    let mut tx = rune::Tx::default();
    act(&mut s, Route::Reply { session: "s1".into(), text: "my words".into() }, Instant::now() - CONNECTING, &mut tx);
    assert_eq!(refused(&s, "s1"), vec![(0, "my words".to_string())]);
    assert_eq!(s.selected(), Some("s1"));
}

#[test]
fn a_waiting_reply_that_times_out_redraws_and_stays_listed() {
    let mut s = crate::empty(Overview::default(), false);
    let mut tx = rune::Tx::default();
    s.notify.waiting.push((Instant::now() - CONNECTING, Route::Reply { session: "s1".into(), text: "kept".into() }));
    assert!(tick(&mut s, &mut tx), "the timeout redraws");
    assert_eq!(every_refused(&s), vec![(0, "kept".to_string())]);
    assert!(!tick(&mut s, &mut tx), "nothing left to do");
}

#[test]
fn a_banner_click_opens_its_session_in_the_main_window_from_any_window() {
    let mut s = crate::empty(Overview::default(), false);
    let mut tx = rune::Tx::default();
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
    let other = crate::ui::window::open(&mut s, "c");
    crate::ui::window::within(&mut s, other, |s| act(s, Route::Open(Some("b".into())), Instant::now(), &mut tx));
    assert_eq!((s.windows.current(), s.selected()), (crate::ui::window::MAIN, Some("b")));
    assert!(s.selected().is_some());
    crate::ui::window::within(&mut s, other, |s| assert_eq!(s.selected(), Some("c"), "the other window keeps its session"));
}

#[test]
fn a_banner_click_for_a_session_in_its_own_window_leaves_the_main_window_alone() {
    let mut s = crate::empty(Overview::default(), false);
    let mut tx = rune::Tx::default();
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
    let held = crate::ui::window::open(&mut s, "b");
    crate::ui::window::take_to_show(&mut s);
    act(&mut s, Route::Open(Some("b".into())), Instant::now(), &mut tx);
    assert_eq!(s.selected(), Some("a"));
    assert_eq!(crate::ui::window::take_to_show(&mut s), vec![(held, false)], "the session's own window is asked to show");
}

#[test]
fn a_banner_click_on_a_renamed_session_opens_its_current_id() {
    let mut s = crate::empty(Overview::default(), false);
    let mut tx = rune::Tx::default();
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
    s.rekeyed.insert("old".into(), "new".into());
    act(&mut s, Route::Open(Some("old".into())), Instant::now(), &mut tx);
    assert_eq!(s.selected(), Some("new"));
}
