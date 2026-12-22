use super::*;

const A: &str = "http://127.0.0.1:48200/";
const B: &str = "http://127.0.0.1:48300/";

fn session(expires_at: &str) -> WebSession {
    WebSession { name: "agenthail_web".into(), value: "v".into(), path: "/".into(), expires_at: expires_at.into(), scopes: vec![] }
}

fn now() -> OffsetDateTime {
    OffsetDateTime::parse("2026-11-26T10:00:00Z", &Rfc3339).unwrap()
}

fn signed_in() -> Web {
    let mut web = Web::new();
    assert!(web.sign_in_due(now()));
    web.signed(Ok(session("2026-11-26T22:00:00Z")), now());
    web
}

fn open(web: &mut Web, url: &str, shown: bool) {
    let mut page = Page::new(url);
    page.opened = true;
    page.arrived = shown;
    page.ready = shown;
    page.phase = if shown { Phase::Shown } else { Phase::Loading };
    web.pages.insert(url.into(), page);
    web.current = Some(url.into());
}

fn send(web: &Web, url: &str, load: Load) {
    web.pages[url].loads.0.send(load).unwrap();
}

#[test]
fn a_web_session_is_renewed_an_hour_before_it_ends() {
    assert!(!expiring(&session("2026-11-26T12:00:00Z"), now()));
    assert!(expiring(&session("2026-11-26T10:30:00Z"), now()));
    assert!(expiring(&session("soon"), now()));
}

#[test]
fn a_failed_sign_in_waits_for_reload_and_then_tries_again() {
    let mut web = Web::new();
    assert!(web.sign_in_due(now()));
    assert!(!web.sign_in_due(now()), "one request at a time");
    web.signed(Err("refused".into()), now());
    assert!(web.failed());
    assert!(!web.sign_in_due(now()), "no retry loop after a failure");
    web.reload();
    assert_eq!(web.phase(), Phase::SigningIn);
    assert!(web.sign_in_due(now()));
}

#[test]
fn reload_signs_in_afresh_and_opens_the_page_again() {
    let mut web = signed_in();
    open(&mut web, A, true);
    web.reload();
    assert!(web.cookie.is_none());
    assert!(!web.pages[A].opened && !web.pages[A].ready);
    assert!(web.sign_in_due(now()));
}

#[test]
fn a_failed_renewal_keeps_a_page_whose_cookie_still_works() {
    let mut web = Web::new();
    open(&mut web, A, true);
    let soon = (now() + time::Duration::minutes(30)).format(&Rfc3339).unwrap();
    web.cookie = Some(session(&soon));
    assert!(web.sign_in_due(now()));
    web.signed(Err("daemon restarting".into()), now());
    assert_eq!(web.phase(), Phase::Shown);
    assert!(!web.sign_in_due(now()), "waits a minute before trying again");
    web.renew_at = Some(Instant::now());
    assert!(web.sign_in_due(now()));
    web.cookie = Some(session("2026-11-26T09:00:00Z"));
    web.signed(Err("daemon down".into()), now());
    assert!(web.failed(), "an expired cookie can't keep the page");
}

#[test]
fn renewing_the_cookie_keeps_the_open_page() {
    let mut web = signed_in();
    open(&mut web, A, true);
    web.pages.get_mut(A).unwrap().cookie = Cookie::Set("v".into());
    web.signed(Ok(WebSession { value: "v2".into(), ..session("2026-11-27T22:00:00Z") }), now());
    assert!(web.pages[A].opened && web.pages[A].ready);
    assert_eq!(web.pages[A].cookie, Cookie::Set("v".into()), "the new cookie is handed over on the next pump, without loading again");
}

#[test]
fn a_page_shows_once_its_own_load_finishes_and_a_stall_is_slow() {
    let mut web = Web::new();
    open(&mut web, A, false);
    web.pages.get_mut(A).unwrap().loading_since = Some(Instant::now() - SLOW);
    assert!(web.slow());
    send(&web, A, Load::Finished(A.into()));
    web.pump(None);
    assert_eq!(web.pages[A].phase, Phase::Loading, "a finish before this load commits belongs to an earlier one");
    send(&web, A, Load::Started(format!("{A}report")));
    web.pump(None);
    assert!(!web.pages[A].slow(), "a commit restarts the clock");
    send(&web, A, Load::Finished(format!("{A}report")));
    web.pump(None);
    assert_eq!(web.pages[A].phase, Phase::Shown);
    assert!(web.pages[A].ready && web.pages[A].loading_since.is_none());
}

#[test]
fn one_pages_events_never_touch_another() {
    let mut web = Web::new();
    open(&mut web, A, false);
    open(&mut web, B, false);
    send(&web, B, Load::Started(B.into()));
    send(&web, A, Load::Started(A.into()));
    send(&web, A, Load::Finished(A.into()));
    web.pump(None);
    assert!(web.pages[A].ready);
    assert!(!web.pages[B].ready, "a's finish can't show b");
    assert!(web.pages[B].left.is_none());
}

#[test]
fn leaving_before_and_after_the_page_arrives() {
    let mut web = Web::new();
    open(&mut web, A, false);
    send(&web, A, Load::Started("https://example.com/".into()));
    web.pump(None);
    assert!(web.pages[A].left.is_none(), "before it arrives, an off-site commit isn't treated as leaving");
    send(&web, A, Load::Started(A.into()));
    send(&web, A, Load::Started("https://example.com/".into()));
    assert!(web.pump(None), "leaving redraws at once");
    assert_eq!(web.pages[A].left.as_deref(), Some("https://example.com/"));
    assert!(!web.pages[A].ready);
}

#[test]
fn a_page_on_another_site_never_marks_this_one_ready() {
    let mut web = Web::new();
    open(&mut web, A, true);
    send(&web, A, Load::Started("https://example.com/".into()));
    send(&web, A, Load::Finished("https://example.com/".into()));
    web.pump(None);
    assert_eq!(web.pages[A].left.as_deref(), Some("https://example.com/"));
    assert!(!web.pages[A].ready);
}

#[test]
fn each_page_opens_only_with_a_cookie_its_port_has_just_accepted() {
    let mut web = signed_in();
    assert!(web.check_due(Some(A)).is_none(), "a cookie just minted needs no check");
    web.verified = None;
    open(&mut web, A, true);
    let (port, cookie) = web.check_due(Some(B)).expect("opening another page checks first, whatever the timer says");
    assert_eq!(port, B);
    assert!(web.check_due(Some(B)).is_none(), "one check at a time");
    web.checked(A, &cookie.value, Ok(true));
    assert!(!web.verified_for("v", B), "a check answers only for its own page");
    web.checking = false;
    web.check_due(Some(B)).unwrap();
    web.checked(B, &cookie.value, Ok(true));
    assert!(web.verified_for("v", B));
}

#[test]
fn an_unclear_check_signs_in_afresh_only_for_a_page_waiting_to_open() {
    let mut web = signed_in();
    web.verified = None;
    open(&mut web, A, true);
    let (_, cookie) = web.check_due(Some(B)).unwrap();
    web.checked(B, &cookie.value, Err("the page's port answered 503".into()));
    assert!(web.cookie.is_some(), "the open page keeps its cookie meanwhile");
    assert!(web.sign_in_due(now()), "a fresh sign-in stands in for the unclear check");
    web.signed(Err("daemon down".into()), now());
    assert_eq!(web.pages[A].phase, Phase::Shown, "a failed sign-in with a working cookie keeps the page");
    web.renew_at = None;
    web.remint = false;
    web.checked_at = None;
    web.check_due(Some(A)).unwrap();
    web.checked(A, &cookie.value, Err("connection refused".into()));
    assert!(!web.remint, "an unclear routine check on an open page changes nothing");
}

#[test]
fn a_forgotten_cookie_signs_in_again_and_reopens_every_page() {
    let mut web = signed_in();
    open(&mut web, B, true);
    open(&mut web, A, true);
    web.checked_at = None;
    let (_, cookie) = web.check_due(Some(A)).unwrap();
    web.checked(A, "someone-else", Ok(false));
    assert!(web.cookie.is_some(), "an answer about an older cookie changes nothing");
    web.checked_at = None;
    web.check_due(Some(A)).unwrap();
    web.checked(A, &cookie.value, Ok(false));
    assert!(web.cookie.is_none());
    assert!(!web.pages[A].opened && !web.pages[B].opened);
    assert_eq!(web.phase(), Phase::SigningIn);
    assert!(web.check_due(Some(A)).is_none(), "no check while there is no cookie");
    assert!(web.sign_in_due(now()));
    web.signed(Ok(session("2026-11-26T23:00:00Z")), now());
    assert!(web.verified_for("v", A), "the fresh cookie opens the page");
}

#[test]
fn the_slow_note_redraws_when_it_appears() {
    let mut web = Web::new();
    open(&mut web, A, false);
    web.pages.get_mut(A).unwrap().loading_since = Some(Instant::now() - SLOW);
    assert!(web.pump(None));
    assert!(!web.pump(None));
}

#[test]
fn only_the_most_recent_pages_are_kept() {
    let mut web = Web::new();
    for port in 0..KEPT + 2 {
        web.pump(Some(&format!("http://127.0.0.1:{}/", 48000 + port)));
    }
    assert_eq!(web.pages.len(), KEPT);
    assert!(!web.pages.contains_key("http://127.0.0.1:48000/"));
    assert!(web.pages.contains_key(&format!("http://127.0.0.1:{}/", 48000 + KEPT + 1)));
}

#[test]
fn a_failed_page_is_tried_again_only_when_opened_again() {
    let mut web = signed_in();
    open(&mut web, A, true);
    web.pages.get_mut(A).unwrap().phase = Phase::Failed("no web view".into());
    web.pump(Some(A));
    assert!(matches!(web.phase(), Phase::Failed(_)), "it stays failed on its own");
    assert!(!web.sign_in_due(now()));
    web.retry(B);
    assert!(matches!(web.pages[A].phase, Phase::Failed(_)));
    web.retry(A);
    assert_eq!(web.pages[A].phase, Phase::Loading);
    assert!(web.cookie.is_some(), "a page failure needs no new sign-in");
}

#[test]
fn a_page_that_never_answers_fails_but_one_that_arrived_only_turns_slow() {
    let mut web = Web::new();
    open(&mut web, A, false);
    web.pages.get_mut(A).unwrap().loading_since = Some(Instant::now() - UNREACHED);
    assert!(web.pump(None));
    assert!(matches!(web.pages[A].phase, Phase::Failed(_)));
    open(&mut web, B, false);
    web.pages.get_mut(B).unwrap().arrived = true;
    web.pages.get_mut(B).unwrap().loading_since = Some(Instant::now() - UNREACHED);
    web.pump(None);
    assert_eq!(web.pages[B].phase, Phase::Loading);
    assert!(web.pages[B].slow());
}

#[test]
fn an_open_page_checks_its_cookie_again_only_after_the_daemon_comes_back() {
    let mut web = signed_in();
    open(&mut web, A, true);
    assert!(web.check_due(Some(A)).is_none());
    web.checked_at = Some(Instant::now() - Duration::from_secs(3600));
    assert!(web.check_due(Some(A)).is_none(), "time alone doesn't ask again");
    web.recheck();
    let (_, cookie) = web.check_due(Some(A)).expect("a reconnect checks the cookie");
    web.checked(A, &cookie.value, Ok(true));
    assert!(web.check_due(Some(A)).is_none());
}

#[test]
fn an_unclear_check_on_an_open_page_is_tried_again_a_minute_later() {
    let mut web = signed_in();
    open(&mut web, A, true);
    web.recheck();
    let (_, cookie) = web.check_due(Some(A)).unwrap();
    web.checked(A, &cookie.value, Err("connection refused".into()));
    assert!(web.check_due(Some(A)).is_none(), "not straight away");
    web.checked_at = Some(Instant::now() - Duration::from_secs(61));
    let (_, cookie) = web.check_due(Some(A)).expect("a minute later");
    web.checked(A, &cookie.value, Ok(true));
    web.checked_at = Some(Instant::now() - Duration::from_secs(3600));
    assert!(web.check_due(Some(A)).is_none(), "a clear answer needs no more checks");
}

#[test]
fn a_page_waiting_to_open_waits_a_minute_after_an_unclear_check_before_checking_again() {
    let mut web = signed_in();
    web.verified = None;
    open(&mut web, A, true);
    let (_, cookie) = web.check_due(Some(B)).unwrap();
    web.checked(B, &cookie.value, Err("the page's port answered 503".into()));
    web.signed(Err("daemon down".into()), now());
    assert!(web.check_due(Some(B)).is_none(), "no second check straight after an unclear one, even for a page still opening");
    web.recheck();
    assert!(web.check_due(Some(B)).is_none(), "a reconnect doesn't cut the wait short");
    web.checked_at = Some(Instant::now() - CHECK_RETRY);
    assert!(web.check_due(Some(B)).is_some(), "a minute later it checks again");
}

#[test]
fn the_wait_after_an_unclear_check_runs_from_its_answer() {
    let mut web = signed_in();
    web.verified = None;
    open(&mut web, A, true);
    let (_, cookie) = web.check_due(Some(B)).unwrap();
    web.checked_at = Some(Instant::now() - CHECK_RETRY);
    web.checked(B, &cookie.value, Err("timed out".into()));
    web.signed(Err("daemon down".into()), now());
    assert!(web.check_due(Some(B)).is_none(), "a check that took long to fail still waits a full minute from its answer");
}

#[test]
fn a_page_that_is_loading_wakes_for_its_slow_note_and_its_unreached_failure() {
    let mut web = Web::new();
    open(&mut web, A, false);
    let since = Instant::now();
    web.pages.get_mut(A).unwrap().loading_since = Some(since);
    agenthail_ui::wake::begin(agenthail_ui::wake::Window::Main);
    web.pump(None);
    let armed = agenthail_ui::wake::pending(agenthail_ui::wake::Window::Main);
    assert!(armed.contains(&(since + SLOW)), "{armed:?}");
    assert!(armed.contains(&(since + UNREACHED)), "{armed:?}");
}

#[test]
fn a_load_that_starts_during_the_pump_is_woken_for_in_the_same_poll() {
    let mut web = Web::new();
    open(&mut web, A, true);
    web.pages.get_mut(A).unwrap().loading_since = None;
    send(&web, A, Load::Started(format!("{A}report")));
    agenthail_ui::wake::begin(agenthail_ui::wake::Window::Main);
    let before = Instant::now();
    web.pump(None);
    let after = Instant::now();
    let armed = agenthail_ui::wake::pending(agenthail_ui::wake::Window::Main);
    assert!(armed.iter().any(|at| *at >= before + SLOW && *at <= after + SLOW), "the slow note's wake comes from this poll's load: {armed:?}");
}

#[test]
#[cfg(target_os = "macos")]
fn a_page_whose_window_draws_nothing_still_turns_slow_and_fails_into_reload() {
    let mut web = signed_in();
    web.pump(Some(A));
    agenthail_ui::wake::begin(agenthail_ui::wake::Window::Main);
    let before = Instant::now();
    web.pump(Some(A));
    assert!(!web.pages[A].opened, "no window hosts the slot off the main thread");
    let armed = agenthail_ui::wake::pending(agenthail_ui::wake::Window::Main);
    assert!(armed.iter().any(|at| *at >= before + SLOW), "the slow note is timed from when the page was wanted: {armed:?}");
    web.pages.get_mut(A).unwrap().loading_since = Some(Instant::now() - SLOW);
    web.pump(Some(A));
    assert!(web.slow());
    web.pages.get_mut(A).unwrap().loading_since = Some(Instant::now() - UNREACHED);
    assert!(web.pump(Some(A)));
    assert!(matches!(web.phase(), Phase::Failed(_)));
    web.reload();
    assert_eq!(web.phase(), Phase::SigningIn);
}

#[test]
fn a_page_waiting_on_its_cookie_check_or_left_unopened_has_no_clock() {
    let mut web = signed_in();
    web.verified = None;
    web.pump(Some(A));
    web.pump(Some(A));
    assert!(web.pages[A].loading_since.is_none(), "an unchecked cookie keeps its own minute-long retry");
    web.verified = Some(("v".into(), None));
    web.pump(Some(A));
    assert!(web.pages[A].loading_since.is_some());
    web.pump(Some(B));
    assert!(web.pages[A].loading_since.is_none(), "a page left before it opened stops its clock");
}

#[test]
fn a_failed_page_shows_no_slow_note() {
    let mut web = signed_in();
    open(&mut web, A, false);
    let page = web.pages.get_mut(A).unwrap();
    page.loading_since = Some(Instant::now() - SLOW);
    page.phase = Phase::Failed("No web view".into());
    assert!(!web.slow());
    web.pages.get_mut(A).unwrap().phase = Phase::Loading;
    web.failure = Some("Couldn't sign in".into());
    assert!(!web.slow());
}

struct Handed(String, String, Box<dyn Fn()>);

#[derive(Default)]
struct Store {
    handed: Vec<Handed>,
    loaded: Vec<String>,
    refuse: Option<String>,
}

struct Fake(std::rc::Rc<std::cell::RefCell<Store>>);

impl Surface for Fake {
    fn hand(&self, cookie: &WebSession, page: &str, done: Box<dyn Fn()>) -> Result<(), String> {
        let mut store = self.0.borrow_mut();
        if let Some(error) = &store.refuse {
            return Err(error.clone());
        }
        store.handed.push(Handed(page.to_string(), cookie.value.clone(), done));
        Ok(())
    }

    fn load(&self, url: &str) -> Result<(), String> {
        self.0.borrow_mut().loaded.push(url.to_string());
        Ok(())
    }

    fn run(&self, _: &str) {}
}

fn faked() -> (Web, std::rc::Rc<std::cell::RefCell<Store>>) {
    let store = std::rc::Rc::new(std::cell::RefCell::new(Store::default()));
    let mut web = signed_in();
    let shared = store.clone();
    web.make = Box::new(move |_, _, _, _| Ok(Some(Box::new(Fake(shared.clone())) as Box<dyn Surface>)));
    (web, store)
}

fn answer(store: &std::rc::Rc<std::cell::RefCell<Store>>, at: usize) {
    (store.borrow().handed[at].2)();
}

fn age_hand(web: &mut Web, url: &str) {
    let page = web.pages.get_mut(url).unwrap();
    let Cookie::Setting(_, _, since) = &mut page.cookie else { panic!("no cookie is being stored: {:?}", page.cookie) };
    *since = Instant::now() - UNREACHED;
}

fn sign(web: &mut Web, value: &str) {
    web.signed(Ok(WebSession { value: value.into(), ..session("2026-11-27T22:00:00Z") }), now());
}

#[test]
fn a_page_loads_only_once_its_cookie_is_stored_however_late_the_answer() {
    let (mut web, store) = faked();
    web.pump(Some(A));
    web.pump(Some(A));
    assert_eq!(store.borrow().handed.len(), 1);
    web.pump(Some(A));
    web.pump(Some(A));
    assert_eq!(store.borrow().handed.len(), 1, "a cookie being stored is handed over once");
    assert!(store.borrow().loaded.is_empty(), "nothing loads before the cookie store answers");
    assert_eq!(web.phase(), Phase::Loading);
    answer(&store, 0);
    assert!(web.pump(Some(A)));
    assert_eq!(store.borrow().loaded, vec![A.to_string()]);
    assert!(web.pages[A].opened);
}

#[test]
fn an_answer_after_the_tab_changed_opens_the_page_on_return_and_one_for_a_dropped_page_is_ignored() {
    let (mut web, store) = faked();
    web.pump(Some(A));
    web.pump(Some(A));
    web.pump(Some(B));
    answer(&store, 0);
    web.pump(Some(B));
    web.pump(Some(B));
    assert!(!store.borrow().loaded.contains(&A.to_string()), "a page in a tab left behind doesn't load");
    assert_eq!(web.pages[A].cookie, Cookie::Set("v".into()));
    web.pump(Some(A));
    assert!(store.borrow().loaded.contains(&A.to_string()));
    assert_eq!(store.borrow().handed.iter().filter(|Handed(page, ..)| page == A).count(), 1, "a stored cookie isn't handed over again");
    let b = store.borrow().handed.iter().position(|Handed(page, ..)| page == B).expect("B was handed its cookie");
    web.pages.remove(B);
    answer(&store, b);
    web.pump(Some(A));
    assert_eq!(store.borrow().loaded, vec![A.to_string()], "an answer for a dropped page changes nothing");
}

#[test]
fn a_cookie_the_store_refuses_fails_that_page_alone_and_reload_tries_again() {
    let (mut web, store) = faked();
    store.borrow_mut().refuse = Some("Couldn't hand the page its sign-in: refused".into());
    web.pump(Some(A));
    assert!(web.pump(Some(A)));
    assert_eq!(web.phase(), Phase::Failed("Couldn't hand the page its sign-in: refused".into()));
    assert!(store.borrow().loaded.is_empty());
    store.borrow_mut().refuse = None;
    web.pump(Some(B));
    web.pump(Some(B));
    assert_eq!(store.borrow().handed.len(), 1, "another page still signs in");
    web.retry(A);
    web.pump(Some(A));
    assert_eq!(store.borrow().handed.iter().filter(|Handed(page, ..)| page == A).count(), 1, "Reload hands the cookie over again");
}

fn handed_values(store: &std::rc::Rc<std::cell::RefCell<Store>>) -> Vec<String> {
    store.borrow().handed.iter().map(|Handed(_, value, _)| value.clone()).collect()
}

#[test]
fn one_cookie_hand_over_at_a_time_and_the_wanted_one_goes_next() {
    let (mut web, store) = faked();
    web.pump(Some(A));
    web.pump(Some(A));
    sign(&mut web, "v2");
    web.pump(Some(A));
    assert_eq!(handed_values(&store), ["v"], "a newer cookie waits while one is being stored");
    answer(&store, 0);
    web.pump(Some(A));
    assert_eq!(handed_values(&store), ["v", "v2"], "the wanted cookie goes once the older one is stored");
    assert!(store.borrow().loaded.is_empty(), "nothing loads before the wanted cookie is stored");
    answer(&store, 1);
    web.pump(Some(A));
    assert_eq!(store.borrow().loaded, [A]);

    sign(&mut web, "v3");
    web.pump(Some(A));
    sign(&mut web, "v4");
    web.pump(Some(A));
    assert_eq!(handed_values(&store), ["v", "v2", "v3"], "a renewal waits for the one before it");
    web.pages[A].follow.0.send(OTHER.into()).unwrap();
    web.pump(Some(A));
    answer(&store, 2);
    web.pump(Some(A));
    assert_eq!(handed_values(&store), ["v", "v2", "v3", "v4"]);
    assert!(matches!(&web.pages[A].cookie, Cookie::Setting(_, v, _) if v == "v4"));
    assert_eq!(store.borrow().loaded, [A], "nothing loads with a cookie that is no longer wanted");
    answer(&store, 3);
    web.pump(Some(A));
    assert_eq!(web.pages[A].cookie, Cookie::Set("v4".into()));
    assert_eq!(store.borrow().loaded, [A, OTHER], "the waiting link loads once the wanted cookie is stored, and the page never reloads");
}

#[test]
fn a_cookie_store_that_never_answers_fails_the_page_and_its_late_answer_is_ignored() {
    let (mut web, store) = faked();
    web.pump(Some(A));
    web.pump(Some(A));
    age_hand(&mut web, A);
    assert!(web.pump(Some(A)));
    assert!(matches!(web.phase(), Phase::Failed(m) if m.contains("sign-in wasn't stored")));
    web.retry(A);
    web.pump(Some(A));
    assert_eq!(store.borrow().handed.len(), 2, "Reload hands the cookie over again");
    answer(&store, 0);
    web.pump(Some(A));
    assert!(store.borrow().loaded.is_empty(), "the first, abandoned answer doesn't open the page");
    answer(&store, 1);
    web.pump(Some(A));
    assert_eq!(store.borrow().loaded, vec![A.to_string()]);
}

#[test]
fn a_renewal_the_store_never_answers_fails_the_open_page_and_reload_hands_the_new_cookie_over() {
    let (mut web, store) = faked();
    web.pump(Some(A));
    web.pump(Some(A));
    answer(&store, 0);
    web.pump(Some(A));
    let page = web.pages.get_mut(A).unwrap();
    page.arrived = true;
    page.ready = true;
    page.phase = Phase::Shown;
    sign(&mut web, "v2");
    web.pump(Some(A));
    assert_eq!(store.borrow().handed.len(), 2);
    age_hand(&mut web, A);
    assert!(web.pump(Some(A)));
    assert!(matches!(web.phase(), Phase::Failed(m) if m.contains("sign-in wasn't stored")));
    assert_eq!(web.pages[A].cookie, Cookie::Unset);
    web.retry(A);
    web.pump(Some(A));
    let values: Vec<String> = store.borrow().handed.iter().map(|Handed(_, value, _)| value.clone()).collect();
    assert_eq!(values, ["v", "v2", "v2"], "Reload hands the renewed cookie over again");
    answer(&store, 1);
    web.pump(Some(A));
    assert!(matches!(&web.pages[A].cookie, Cookie::Setting(_, v, _) if v == "v2"), "the abandoned answer is ignored");
    answer(&store, 2);
    web.pump(Some(A));
    assert_eq!(store.borrow().loaded.len(), 2, "the page loads again once the renewed cookie is stored");
}

const OTHER: &str = "http://127.0.0.1:48200/other";
const NEXT: &str = "http://127.0.0.1:48200/next";
const OUTSIDE: &str = "https://example.com/docs";

fn renewing() -> (Web, std::rc::Rc<std::cell::RefCell<Store>>) {
    let (mut web, store) = faked();
    web.pump(Some(A));
    web.pump(Some(A));
    answer(&store, 0);
    web.pump(Some(A));
    let page = web.pages.get_mut(A).unwrap();
    page.arrived = true;
    page.committed = true;
    page.ready = true;
    page.phase = Phase::Shown;
    page.loading_since = None;
    sign(&mut web, "v2");
    web.pump(Some(A));
    assert_eq!(store.borrow().handed.len(), 2, "the renewed cookie is being stored");
    assert_eq!(store.borrow().loaded, [A], "only the first load so far");
    (web, store)
}

fn opened_links() -> Vec<String> {
    crate::OPENED_LINKS.with(|o| std::mem::take(&mut *o.borrow_mut()))
}

#[test]
fn links_the_page_opens_while_its_renewed_cookie_is_stored_wait_and_load_in_order() {
    let (mut web, store) = renewing();
    web.pages[A].follow.0.send(OTHER.into()).unwrap();
    web.pump(Some(A));
    web.pages[A].follow.0.send(NEXT.into()).unwrap();
    web.pump(Some(A));
    assert_eq!(store.borrow().loaded, [A], "nothing loads with the old sign-in");
    answer(&store, 1);
    web.pump(Some(A));
    web.pump(Some(A));
    assert_eq!(store.borrow().loaded, [A, OTHER, NEXT], "each link loads once, in order, after the new cookie is stored");
}

#[test]
fn coming_back_from_an_outside_link_waits_for_the_renewed_cookie() {
    opened_links();
    let (mut web, store) = renewing();
    send(&web, A, Load::Started(OUTSIDE.into()));
    web.pump(Some(A));
    web.pump(Some(A));
    assert_eq!(opened_links(), [OUTSIDE], "the outside link goes to the browser at once, once");
    assert_eq!(store.borrow().loaded, [A], "the page itself waits for its new sign-in");
    assert!(web.pages[A].loading_since.is_none(), "no load clock runs while the cookie is stored");
    answer(&store, 1);
    web.pump(Some(A));
    web.pump(Some(A));
    assert_eq!(store.borrow().loaded, [A, A], "the page loads once after the cookie is stored");
    assert!(web.pages[A].loading_since.is_some(), "the clock starts with the load");
    assert!(opened_links().is_empty());
}

#[test]
fn reload_after_a_stuck_renewal_opens_the_page_cleanly_without_its_queued_links() {
    opened_links();
    let (mut web, store) = renewing();
    web.pages[A].follow.0.send(OTHER.into()).unwrap();
    send(&web, A, Load::Started(OUTSIDE.into()));
    web.pump(Some(A));
    age_hand(&mut web, A);
    assert!(web.pump(Some(A)));
    assert!(matches!(web.phase(), Phase::Failed(m) if m.contains("sign-in wasn't stored")));
    web.retry(A);
    web.pump(Some(A));
    assert_eq!(store.borrow().handed.len(), 3, "Reload hands the cookie over again");
    answer(&store, 2);
    web.pump(Some(A));
    web.pump(Some(A));
    assert_eq!(store.borrow().loaded, [A, A], "Reload opens the page itself, and nothing queued before it");
    assert_eq!(opened_links(), [OUTSIDE]);
}

struct Quick;

thread_local! {
    static RAN: std::cell::RefCell<Vec<String>> = std::cell::RefCell::default();
}

pub(crate) fn ran() -> Vec<String> {
    RAN.take()
}

impl Surface for Quick {
    fn hand(&self, _: &WebSession, _: &str, done: Box<dyn Fn()>) -> Result<(), String> {
        done();
        Ok(())
    }

    fn load(&self, _: &str) -> Result<(), String> {
        Ok(())
    }

    fn run(&self, script: &str) {
        RAN.with_borrow_mut(|ran| ran.push(script.rsplit("})").next().unwrap_or_default().to_string()));
    }
}

pub(crate) fn instant_pages(web: &mut Web) {
    web.make = Box::new(|_, _, _, _| Ok(Some(Box::new(Quick) as Box<dyn Surface>)));
    let until = (OffsetDateTime::now_utc() + time::Duration::days(1)).format(&Rfc3339).unwrap();
    web.signed(Ok(session(&until)), OffsetDateTime::now_utc());
}

fn current(web: &Web) -> &Page {
    web.page().expect("a page is wanted")
}

pub(crate) fn opened_current(web: &Web) -> bool {
    web.page().is_some_and(|p| p.opened)
}

pub(crate) fn current_starts(web: &Web, at: Option<&str>) {
    let page = current(web);
    page.loads.0.send(Load::Started(at.unwrap_or(&page.url).to_string())).unwrap();
}

pub(crate) fn current_finishes(web: &Web) {
    let page = current(web);
    page.loads.0.send(Load::Finished(page.url.clone())).unwrap();
}

pub(crate) fn current_stalls(web: &mut Web) {
    let url = web.current.clone().expect("a page is wanted");
    let page = web.pages.get_mut(&url).unwrap();
    page.loading_since = page.loading_since.map(|at| at - SLOW);
}
