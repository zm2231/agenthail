use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use feed::catalog::Client;
use feed::connect::{self, Problem};
use feed::watch::{Catalog, SAFETY};
use rune::{Cx, El, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, KitCx, KitTheme};

use agenthail_ui::icons;
use crate::pairing::Left;
use crate::ui::watch::{self, Feed};
use agenthail_ui::theme::{BODY, BODY_STRONG, PAGE, META, fail, ink, ink3, ink2};
use crate::{App, Bg};
use agenthail_ui::form::{self, TARGET};
use agenthail_ui::wake::{self, to_thread};

const RECONNECT: Duration = Duration::from_secs(5);
const SETTLE: Duration = Duration::from_secs(2);
const RECHECK: Duration = Duration::from_secs(30);
const GAP: Duration = Duration::from_secs(1);
const TRYING_LEAST: Duration = Duration::from_millis(700);
const COLUMN: f32 = 460.0;

#[derive(Default)]
pub struct Link {
    pub problem: Option<Problem>,
    pub starting: bool,
    poke: Option<Sender<Feed>>,
    as_of: Option<Instant>,
    answered: bool,
    opening: bool,
    tried: Option<Instant>,
    asking: bool,
    tall: f32,
    room: f32,
}

impl Link {
    pub fn opening(&self) -> bool {
        self.opening
    }
}

pub fn start(s: &mut App) {
    match s.hosts.endpoint().ok_or(Problem::NoToken).and_then(connect::open) {
        Ok(client) => attach(s, client),
        Err(problem) => unopened(s, problem),
    }
}

pub(crate) fn unopened(s: &mut App, problem: Problem) {
    s.ov.inbox.unreached = true;
    down(s, problem);
    open_later(s);
}

fn open_later(s: &mut App) {
    if s.link.opening || s.hosts.endpoint().is_none() {
        return;
    }
    s.link.opening = true;
    let tx = s.outbox.clone();
    std::thread::spawn(move || {
        std::thread::sleep(RECONNECT);
        let _ = tx.send(Bg::OpenAgain);
    });
}

pub fn open_again(s: &mut App) {
    s.link.opening = false;
    if s.hosts.client().is_some() {
        return;
    }
    match s.hosts.endpoint().map(connect::open) {
        Some(Ok(client)) => attach(s, client),
        Some(Err(_)) => open_later(s),
        None => {}
    }
}

fn attach(s: &mut App, client: Client) {
    let (poke, poked) = to_thread();
    s.link.poke = Some(poke.clone());
    let generation = Arc::new(AtomicU64::new(0));
    sessions(client.clone(), s.outbox.clone(), poke, poked, generation.clone());
    let stream = feed::watch::Stream::default();
    watch::ledgers(client.clone(), s.outbox.clone(), stream.clone(), generation);
    let (poke, poked) = to_thread();
    crate::watch_overview(client.clone(), s.outbox.clone(), poked, stream);
    s.overview_poke = Some(poke);
    crate::watch_names(s, client.clone());
    s.ledger_screen = Default::default();
    crate::over::inbox::start(&mut s.ov.inbox, &client);
    crate::pairing::connected(s, &client);
    s.hosts.connected(client);
    if s.ov.live.kept() {
        crate::fetch_tails(s);
    }
}

pub(crate) fn sessions(c: Client, tx: feed::wake::Sender<Bg>, poke: Sender<Feed>, poked: Receiver<Feed>, generation: Arc<AtomicU64>) {
    std::thread::spawn(move || {
        let _ends = watch::EndsStreams(generation.clone());
        let mut catalog = Catalog::default();
        let mut cursor = Arc::new(AtomicU64::new(0));
        let (mut resume, resumed) = to_thread();
        let mut resumed = Some(resumed);
        let (mut checked, mut last): (Option<Instant>, Option<Instant>) = (None, None);
        let (mut due, mut down, mut gap, mut confirm) = (true, false, false, 0u8);
        loop {
            if due && last.is_none_or(|at| at.elapsed() >= GAP) {
                last = Some(Instant::now());
                let probed = if checked.is_some_and(|at| at.elapsed() < RECHECK) { Ok(()) } else { c.probe().map(|_| checked = Some(Instant::now())) };
                let message = match probed.and_then(|()| c.snapshot().map_err(|e| c.probe().err().unwrap_or_else(|| Problem::of(&e.to_string())))) {
                    Err(problem) => {
                        checked = None;
                        down = true;
                        Bg::Down(problem)
                    }
                    Ok(snap) => {
                        down = false;
                        due = confirm > 0;
                        confirm = confirm.saturating_sub(1);
                        let applied = catalog.adopt(snap.sessions, &snap.host_epoch, snap.catalog_seq);
                        let rev = applied.rev.unwrap_or(snap.decisions_rev);
                        if tx.send(Bg::SendSettings(snap.busy_delivery, snap.rekeyed, snap.queue)).is_err() || tx.send(Bg::DecisionsRev(rev)).is_err() || tx.send(Bg::LeadReplacements(snap.lead_replacements)).is_err() {
                            return;
                        }
                        if let Some(resumed) = resumed.take() {
                            cursor.store(catalog.seq(), Ordering::Release);
                            watch::catalog(c.clone(), cursor.clone(), resumed, poke.clone(), generation.clone(), 0);
                            watch::events(c.clone(), snap.event_cursor, tx.clone(), generation.clone(), 0);
                        } else if applied.restart {
                            gap = false;
                            let mine = generation.fetch_add(1, Ordering::AcqRel) + 1;
                            cursor = Arc::new(AtomicU64::new(catalog.seq()));
                            let (fresh, resumed) = to_thread();
                            resume = fresh;
                            watch::catalog(c.clone(), cursor.clone(), resumed, poke.clone(), generation.clone(), mine);
                            watch::events(c.clone(), snap.event_cursor, tx.clone(), generation.clone(), mine);
                            if tx.send(Bg::Reopened).is_err() {
                                return;
                            }
                        } else if std::mem::take(&mut gap) {
                            cursor.store(catalog.seq(), Ordering::Release);
                            let _ = resume.send(());
                            if tx.send(Bg::SessionsMoved).is_err() {
                                return;
                            }
                        }
                        Bg::Snapshot(snap.updated_at, catalog.epoch().to_string(), catalog.seq(), catalog.sessions().to_vec(), None)
                    }
                };
                if tx.send(message).is_err() {
                    return;
                }
            }
            let since = last.map(|at| at.elapsed()).unwrap_or_default();
            let wait = if down { RECONNECT } else if due { GAP.saturating_sub(since) } else { SAFETY.saturating_sub(since) };
            let mut batch = Vec::new();
            match poked.recv_timeout(wait) {
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => due = true,
                Ok(first) => {
                    let mut next = Some(first);
                    let opened = Instant::now();
                    let mut settle = opened + feed::watch::SETTLE;
                    while let Some(feed) = next.take() {
                        match feed {
                            Feed::Poke => {
                                due = true;
                                last = None;
                            }
                            Feed::Changed => {
                                due = true;
                                last = None;
                                settle = (Instant::now() + feed::watch::SETTLE).min(opened + GAP);
                            }
                            Feed::Confirm => {
                                due = true;
                                last = None;
                                confirm = 1;
                            }
                            Feed::Gap(from) if from != generation.load(Ordering::Acquire) => {}
                            Feed::Gap(_) => {
                                due = true;
                                gap = true;
                            }
                            Feed::Catalog(from, event) => {
                                if from == generation.load(Ordering::Acquire) {
                                    batch.push(event);
                                }
                            }
                        }
                        next = poked.recv_timeout(settle.saturating_duration_since(Instant::now())).ok();
                    }
                }
            }
            due |= last.is_none_or(|at| at.elapsed() >= if down { RECONNECT } else { SAFETY });
            if batch.is_empty() {
                if gap {
                    catalog.forget();
                }
                continue;
            }
            let applied = catalog.apply(batch);
            if gap {
                catalog.forget();
            }
            due |= applied.reread;
            if let Some(rev) = applied.rev
                && tx.send(Bg::DecisionsRev(rev)).is_err()
            {
                return;
            }
            if applied.news && tx.send(Bg::SessionNews).is_err() {
                return;
            }
            if applied.placed && !applied.news && tx.send(Bg::SessionsMoved).is_err() {
                return;
            }
            if !applied.removed.is_empty() && tx.send(Bg::Removed(applied.removed)).is_err() {
                return;
            }
            let sent = if applied.changed {
                tx.send(Bg::Snapshot(feed::watch::stamp(), catalog.epoch().to_string(), catalog.seq(), catalog.sessions().to_vec(), Some(applied.touched)))
            } else if !applied.touched.is_empty() {
                tx.send(Bg::Touched(applied.touched))
            } else {
                Ok(())
            };
            if sent.is_err() {
                return;
            }
        }
    });
}

pub fn down(s: &mut App, problem: Problem) {
    s.link.asking = false;
    let problem = crate::pairing::problem(problem);
    crate::pairing::down(s);
    let answered_since = std::mem::take(&mut s.link.answered);
    if !matches!(s.link.problem, Some(Problem::StartFailed(_))) {
        s.status = problem.status();
        s.link.problem = Some(problem);
    }
    if answered_since {
        reread(s);
    }
}

pub fn up(s: &mut App) {
    s.link.asking = false;
    crate::pairing::up(s);
    s.link.as_of = Some(Instant::now());
    s.link.answered = false;
    if !matches!(s.link.problem, Some(Problem::StartFailed(_))) {
        s.link.problem = None;
    }
}

pub fn answered(s: &mut App) {
    s.link.answered = true;
    reread(s);
}

fn reread(s: &App) {
    if s.link.problem.as_ref().is_some_and(|p| !matches!(p, Problem::StartFailed(_)))
        && let Some(poke) = &s.link.poke
    {
        let _ = poke.send(Feed::Poke);
    }
}

pub fn poke(s: &App) {
    if let Some(poke) = s.link.poke.as_ref().filter(|_| s.link.problem.is_some()) {
        let _ = poke.send(Feed::Poke);
    }
}

pub fn confirm(s: &App) {
    if let Some(poke) = &s.link.poke {
        let _ = poke.send(Feed::Confirm);
    }
}

pub fn changed(s: &App) {
    if let Some(poke) = &s.link.poke {
        let _ = poke.send(Feed::Changed);
    }
}

fn try_again(s: &mut App) {
    if s.link.tried.is_none() {
        s.link.tried = Some(Instant::now());
        s.link.asking = s.link.poke.is_some();
        retry(s);
    }
}

pub fn tick(s: &mut App) -> bool {
    let tall = if form::touch() && line_shown(s) { s.link.tall } else { 0.0 };
    let moved = std::mem::replace(&mut s.link.room, tall) != tall;
    let over = !s.link.asking && s.link.tried.is_some_and(|at| wake::due_after(at, TRYING_LEAST));
    if over {
        s.link.tried = None;
    }
    over || moved
}

pub fn room(s: &App) -> f32 {
    s.link.room
}

pub fn retry(s: &mut App) {
    if matches!(s.link.problem, Some(Problem::StartFailed(_))) {
        s.link.problem = None;
    }
    if s.hosts.client().is_none() {
        return start(s);
    }
    if let Some(poke) = &s.link.poke {
        let _ = poke.send(Feed::Poke);
    }
}

pub fn start_daemon(s: &mut App) {
    if s.link.starting || s.fixtures.is_some() {
        return;
    }
    s.link.starting = true;
    let tx = s.outbox.clone();
    std::thread::spawn(move || {
        let result = feed::platform::current().restart_daemon();
        if result.is_ok() {
            std::thread::sleep(SETTLE);
        }
        let _ = tx.send(Bg::Started(result));
    });
}

pub fn started(s: &mut App, result: Result<(), Problem>) {
    s.link.starting = false;
    let failed = result.is_err();
    match result {
        Ok(()) => {
            if matches!(s.link.problem, Some(Problem::StartFailed(_))) {
                s.link.problem = None;
            }
            retry(s);
        }
        Err(Problem::StartFailed(why)) if s.snapshots > 0 => {
            s.ov.notice = Some(format!("Agenthail couldn't restart: {why}"));
            if let Some(poke) = &s.link.poke {
                let _ = poke.send(Feed::Poke);
            }
        }
        Err(problem) => {
            s.link.problem = None;
            down(s, problem);
        }
    }
    if failed {
        crate::menubar::front(s);
    }
}

fn drawn(s: &App) -> bool {
    s.snapshots > 0 || s.ov.live.reads() > 0 || s.ov.live.kept()
}

pub(crate) fn catalog_shown(s: &App) -> bool {
    drawn(s) || s.fixtures.is_some()
}

fn kept_for(s: &App) -> Option<Duration> {
    if !s.ov.live.kept() {
        return None;
    }
    let now = time::OffsetDateTime::now_utc();
    Some(Duration::try_from(now - s.ov.live.kept_at().unwrap_or(now)).unwrap_or_default())
}

pub fn says_it(s: &App, notice: &str) -> bool {
    notice.starts_with(crate::OVERVIEW_FAILED) && unreached(s) && s.fixtures.is_none() && (bar_shown(s) || !catalog_shown(s))
}

pub fn unreached(s: &App) -> bool {
    s.link.problem.as_ref().is_some_and(Problem::unreached)
}

pub fn bar_shown(s: &App) -> bool {
    drawn(s) && s.fixtures.is_none() && (s.ov.live.kept() || s.link.problem.is_some())
}

pub fn whole_shown(s: &App) -> Option<&'static str> {
    if crate::pairing::unpaired() { Some("pairing") } else { (!catalog_shown(s)).then_some("connect") }
}

pub fn screen(s: &App, cx: &mut Cx<App>, chrome: &KitTheme) -> Option<El> {
    let k = cx.kit();
    if catalog_shown(s) {
        return None;
    }
    let problem = s.link.problem.as_ref();
    let panel = if form::touch() { whole(s, problem, &k) } else { panel(s, problem?, &k) };
    Some(cx.with_kit(chrome, |cx| crate::over::ui::frame(cx, s, None, agenthail_ui::page::Page::new(panel), &k)))
}

pub fn phrase(problem: Option<&Problem>) -> String {
    let name = crate::pairing::here();
    match problem {
        None => format!("Connecting to {name}…"),
        Some(Problem::Slow) => format!("{name} is slow to answer"),
        Some(Problem::Refused) => format!("{name} turned this phone down"),
        Some(Problem::Incompatible(theirs)) if *theirs > connect::PROTOCOL => "This app needs an update".into(),
        Some(Problem::Incompatible(_)) => format!("{name} needs an update"),
        Some(_) => format!("Can't reach {name}"),
    }
}

fn what_to_do(problem: &Problem) -> String {
    let name = crate::pairing::here();
    match problem {
        Problem::Slow => format!("{name} is on but took too long to answer. Trying again."),
        Problem::Refused => format!("In Agenthail's settings on {name}, choose Devices and check that this phone is listed."),
        Problem::Incompatible(theirs) if *theirs > connect::PROTOCOL => format!("{name} runs a newer Agenthail than this phone. Update the app on this phone."),
        Problem::Incompatible(_) => format!("{name} runs an older Agenthail than this phone. Update Agenthail on {name}."),
        _ => format!("Check that Tailscale is on for this phone and that {name} is awake and online."),
    }
}

fn retry_button(s: &App, k: &Kit) -> El {
    let trying = s.link.tried.is_some();
    Button::new(if trying { "Trying…" } else { "Try again" }).variant(ButtonVariant::Ghost).control_size(ControlSize::Large).disabled(trying).on_press(try_again).build(k).key("connect-retry").min_h(TARGET).shrink_by(0.0)
}

fn line_shown(s: &App) -> bool {
    bar_shown(s) || catalog_shown(s) && crate::pairing::left_behind(s).is_some()
}

fn said(s: &App) -> String {
    let away = crate::pairing::left(s).map(crate::pairing::named);
    match (&s.link.problem, away) {
        (Some(problem), Some(away)) if problem.unreached() => format!("Can't reach {away} or {}", crate::pairing::here()),
        (None, Some(away)) => format!("Can't reach {away} · connecting to {}…", crate::pairing::here()),
        (problem, _) => phrase(problem.as_ref()),
    }
}

fn moved_line(s: &App, k: &Kit) -> Option<(String, Option<El>)> {
    match crate::pairing::left_behind(s)? {
        Left::Away(host) => Some((format!("Can't reach {} · showing {}", crate::pairing::named(&host), crate::pairing::here()), None)),
        Left::Back(host) => {
            let name = crate::pairing::named(&host);
            Some((format!("{name} is back"), Some(line_button("connect-switch", &format!("Switch to {name}"), true, k).on_press(crate::pairing::go_back))))
        }
    }
}

fn line_button(key: &str, said: &str, works: bool, k: &Kit) -> El {
    row().key(key.to_string()).h(TARGET).min_w(TARGET).shrink_by(0.0).items_center().role("button").label(said.to_string()).child(text(said.to_string()).font(k.text(BODY_STRONG)).color(if works { ink() } else { ink3() }).a11y_hidden())
}

fn laid(words: String, button: Option<El>, k: &Kit) -> El {
    let measured = |s: &mut App, r: [f32; 4]| s.link.tall = r[3];
    let words = text(words).key("connect-line").font(k.text(META)).color(ink2()).wrap().shrink().min_w(0.0).role("status");
    row().key("connect-bar").on_layout(measured).w_full().min_h(TARGET).items_center().justify_between().flex_wrap().gap(8.0).child(words).children(button)
}

pub fn line(s: &App, k: &Kit) -> Option<El> {
    if !form::touch() || !line_shown(s) {
        return None;
    }
    if !bar_shown(s) {
        return moved_line(s, k).map(|(words, button)| laid(words, button, k));
    }
    let problem = s.link.problem.as_ref();
    let since = if problem == Some(&Problem::Slow) { None } else { s.link.as_of.map(|at| at.elapsed()) };
    let from = kept_for(s).or(since).map(|for_| match connect::age(for_).as_str() {
        "now" => " · from just now".to_string(),
        age => format!(" · from {age} ago"),
    });
    let trying = s.link.tried.is_some();
    let again = problem.filter(|p| p.retries()).map(|_| match trying {
        true => line_button("connect-retry", "Trying…", false, k).disabled(true),
        false => line_button("connect-retry", "Try again", true, k).on_press(try_again),
    });
    Some(laid(format!("{}{}", said(s), from.unwrap_or_default()), again, k))
}

pub fn whole_page(key: &str, inside: El) -> El {
    if !form::touch() {
        return col().key(key.to_string()).w_full().h_full().items_center().justify_center().px(16.0).child(inside);
    }
    let form::Shape { size: (_, tall), safe: [top, _, bottom, _], keyboard, fold, .. } = form::shape();
    let room = if fold.is_some() { 0.0 } else { tall - top.max(form::clock_bottom()) - TARGET - bottom.max(keyboard) };
    let page = col().w_full().min_h(room.max(0.0)).shrink_by(0.0).px(16.0).pt(16.0).pb(16.0 + if keyboard > 0.0 { 0.0 } else { bottom }).items_center().justify_center().child(inside);
    crate::shell::beside::scrolls(key, col().w_full().h_full().scroll(rune::ScrollSpec { stick_bottom: false }), 0.0).child(page)
}

fn whole(s: &App, problem: Option<&Problem>, k: &Kit) -> El {
    let centred = |words: String| text(words).wrap().align(rune::Align::Center);
    let waits = problem.is_none_or(|p| *p == Problem::Slow);
    let mut inside = col().w_full().max_w(COLUMN).items_center().gap(12.0);
    inside = inside.child(centred(said(s)).key("connect-title").font(k.text(PAGE)).color(ink2()).role("status"));
    if let Some(problem) = problem {
        inside = inside.child(centred(what_to_do(problem)).key("connect-detail").font(k.text(BODY)).color(ink3()));
    }
    if waits {
        inside = inside.child(rune_kit::Loader::new().size(k.text_size(16.0)).color(ink3()).build(k).key("connect-waits"));
    }
    if let Some(problem) = problem {
        let retry = problem.retries().then(|| retry_button(s, k));
        let computers = crate::pairing::on().then(|| Button::new("Computers").variant(ButtonVariant::Ghost).control_size(ControlSize::Large).on_press(crate::pairing::open).build(k).key("connect-computers").min_h(TARGET));
        inside = inside.child(row().key("connect-actions").gap(8.0).items_center().justify_center().flex_wrap().children(retry).children(computers));
    }
    whole_page("connect", inside)
}

fn actions(s: &App, problem: &Problem, size: ControlSize, k: &Kit) -> El {
    let mut r = row().gap(8.0).items_center();
    if s.link.starting {
        return r.child(rune_kit::Loader::new().size(k.text_size(12.0)).color(ink3()).build(k)).child(text("Starting Agenthail…").font(k.text(META)).color(ink2()));
    }
    if let Some(label) = problem.start().filter(|_| !crate::pairing::on() && feed::platform::current().starts_daemon()) {
        r = r.child(Button::new(label).variant(ButtonVariant::Contrast).control_size(size).on_press(start_daemon).build(k).key("connect-start"));
    }
    if problem.retries() {
        r = r.child(Button::new("Try again").variant(ButtonVariant::Ghost).control_size(size).on_press(retry).build(k).key("connect-retry"));
    }
    r
}

fn panel(s: &App, problem: &Problem, k: &Kit) -> El {
    let glyph = if *problem == Problem::Slow { &icons::CLOCK } else { &icons::BOLT };
    let mut c = col().key("connect").w_full().h_full().px(16.0).items_center().justify_center().gap(12.0).child(icon(glyph, 28.0).color(ink3())).child(text(problem.title()).font(k.text(PAGE)).color(ink2()));
    c = c.child(text(problem.detail()).font(k.text(BODY)).color(ink3()).wrap().max_w(460.0).align(rune::Align::Center));
    if *problem == Problem::Slow {
        c = c.child(rune_kit::Loader::new().size(k.text_size(16.0)).color(ink3()).build(k));
    }
    c.child(actions(s, problem, ControlSize::Regular, k)).child(el().h(80.0))
}

pub fn bar(s: &App, k: &Kit) -> Option<El> {
    if !bar_shown(s) {
        return None;
    }
    let problem = s.link.problem.as_ref();
    let line = match (kept_for(s), problem) {
        (Some(age), problem) => connect::last_seen(problem, age),
        (None, Some(problem)) => problem.bar(s.link.as_of.map(|at| at.elapsed())),
        (None, None) => return None,
    };
    let r = row().key("connect-bar").gap(6.0).items_center();
    let r = match problem {
        Some(_) => r.child(el().size(6.0, 6.0).radius(3.0).fill(fail())),
        None => r.child(rune_kit::Loader::new().size(k.text_size(10.0)).color(ink3()).build(k)),
    };
    let r = r.child(text(line).font(k.text(META)).color(ink2()));
    Some(match problem {
        Some(problem) => r.child(actions(s, problem, ControlSize::Small, k)).help(problem.detail()),
        None => r.help("Agenthail hasn't answered yet. This is what it showed when the app last read it."),
    })
}

#[cfg(test)]
pub fn answered_ago(s: &mut App, ago: Duration) {
    s.link.as_of = Instant::now().checked_sub(ago);
}

#[cfg(test)]
mod tests {
    use rune::{AppSpec, Env, Runtime};

    use crate::App;

    // Outside the ephemeral range, so a parallel test's port-0 listener can never be handed this address.
    const CLOSED: &str = "http://127.0.0.1:1";

    #[test]
    fn a_restart_that_fails_while_connected_says_why_and_keeps_the_connection() {
        let mut s = crate::empty(feed::derive::live::Overview::default(), false);
        (s.snapshots, s.status, s.link.starting) = (3, "live".into(), true);
        super::started(&mut s, Err(feed::connect::Problem::StartFailed("launchctl kickstart failed".into())));
        assert_eq!(s.ov.notice.as_deref(), Some("Agenthail couldn't restart: launchctl kickstart failed"));
        assert!(s.link.problem.is_none() && s.status == "live" && !s.link.starting, "a running daemon isn't shown as one that didn't start");
        let mut down = crate::empty(feed::derive::live::Overview::default(), false);
        down.snapshots = 3;
        super::down(&mut down, feed::connect::Problem::NotRunning("http://127.0.0.1:7412".into()));
        super::started(&mut down, Err(feed::connect::Problem::StartFailed("launchctl kickstart failed".into())));
        assert_eq!(down.ov.notice.as_deref(), Some("Agenthail couldn't restart: launchctl kickstart failed"));
        assert!(matches!(down.link.problem, Some(feed::connect::Problem::NotRunning(_))), "a daemon that went away while it restarted still shows as not running");
        let mut cold = crate::empty(feed::derive::live::Overview::default(), false);
        super::started(&mut cold, Err(feed::connect::Problem::StartFailed("no daemon".into())));
        assert!(matches!(cold.link.problem, Some(feed::connect::Problem::StartFailed(_))), "starting from the can't-connect screen still shows its failure there");
    }

    #[test]
    fn a_failed_refresh_is_left_out_where_the_screen_or_its_bar_says_the_computer_cannot_be_reached() {
        let failed = format!("{}Agenthail didn't answer", crate::OVERVIEW_FAILED);
        let mut s = crate::empty(feed::derive::live::Overview::default(), false);
        assert!(!super::says_it(&s, &failed), "nothing else says why yet");
        super::down(&mut s, feed::connect::Problem::NotRunning("http://127.0.0.1:7412".into()));
        assert!(super::says_it(&s, &failed), "the page already says it");
        assert!(!super::says_it(&s, "Agenthail couldn't restart: no daemon"), "any other notice stays");
        use feed::connect::Problem;
        for (problem, said) in [(Problem::Away("studio".into()), true), (Problem::Failed("timed out".into()), true), (Problem::NoToken, true), (Problem::Refused, false), (Problem::StartFailed("no daemon".into()), false), (Problem::Incompatible(1), false), (Problem::Slow, false)] {
            s.link.problem = Some(problem.clone());
            assert_eq!(super::says_it(&s, &failed), said, "{problem:?}");
        }
        s.link.problem = Some(Problem::NotRunning("http://127.0.0.1:7412".into()));
        s.snapshots = 3;
        assert!(super::bar_shown(&s) && super::says_it(&s, &failed), "a page with chats on it says it in the bar at its top");
        (s.snapshots, s.link.problem) = (0, None);
        assert!(!super::says_it(&s, &failed));
    }

    #[test]
    fn try_again_asks_once_and_says_it_is_trying_until_the_computer_answers() {
        if in_child("try_again_asks_once_and_says_it_is_trying_until_the_computer_answers", CLOSED, Some("t")).is_none() {
            return;
        }
        agenthail_ui::form::follow_width();
        let spec = AppSpec::<App> { poll: Some(crate::poll), fonts: rune_theme_opencode::FONTS, families: rune_theme_opencode::FAMILIES, ..AppSpec::new("Agenthail", (402.0, 874.0), crate::init, crate::ui::view) };
        let mut rt = rune::App::new(spec).headless_runtime((402.0, 874.0), Env { system_dark: true, scale: 1.0 });
        let (poke, asked) = agenthail_ui::wake::to_thread();
        rt.update(move |s, _| {
            s.link.poke = Some(poke);
            s.snapshots = 3;
        });
        let away = || feed::connect::Problem::NotRunning(CLOSED.into());
        rt.update(move |s, _| super::down(s, away()));
        while asked.try_recv().is_ok() {}
        settle(&mut rt, "Try again");
        press(&mut rt, "connect-retry");
        assert!(settle(&mut rt, "Trying…").contains("Trying…"));
        press(&mut rt, "connect-retry");
        press(&mut rt, "connect-retry");
        assert_eq!(asked.try_iter().count(), 1, "one press asks once");
        std::thread::sleep(super::TRYING_LEAST);
        rt.frame(1.0 / 60.0);
        assert!(shown(&rt).contains("Trying…"), "it says so for as long as the computer hasn't answered");
        rt.update(move |s, _| super::down(s, away()));
        assert!(settle(&mut rt, "Try again").contains("Try again"));
        press(&mut rt, "connect-retry");
        rt.update(move |s, _| super::down(s, away()));
        rt.frame(1.0 / 60.0);
        assert!(shown(&rt).contains("Trying…"), "an answer that comes at once still leaves time to read it");
        assert_eq!(asked.try_iter().count(), 1);
    }

    fn shown(rt: &Runtime<App>) -> String {
        rt.elements().into_iter().filter_map(|e| e.text).collect::<Vec<_>>().join("\n")
    }

    fn settle(rt: &mut Runtime<App>, until: &str) -> String {
        let started = std::time::Instant::now();
        loop {
            rt.frame(1.0 / 60.0);
            let text = shown(rt);
            if text.contains(until) || started.elapsed() > std::time::Duration::from_secs(10) {
                return text;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    fn press(rt: &mut Runtime<App>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(1.0 / 60.0);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
    }

    fn runtime() -> Runtime<App> {
        let spec = AppSpec::<App> {
            poll: Some(crate::poll),
            on_key: Some(crate::on_key),
            fonts: rune_theme_opencode::FONTS,
            families: rune_theme_opencode::FAMILIES,
            ..AppSpec::new("Agenthail", (1440.0, 900.0), crate::init, crate::ui::view)
        };
        rune::App::new(spec).headless_runtime((1440.0, 900.0), Env { system_dark: true, scale: 1.0 })
    }

    fn in_child(test: &str, url: &str, key: Option<&str>) -> Option<std::path::PathBuf> {
        if let Ok(home) = std::env::var("AGENTHAIL_CONNECT_HOME") {
            return Some(home.into());
        }
        let home = std::env::temp_dir().join(format!("agenthail-connect-{}-{test}", std::process::id()));
        std::fs::create_dir_all(home.join(".agenthail")).unwrap();
        if let Some(key) = key {
            std::fs::write(home.join(".agenthail/dashboard.token"), key).unwrap();
        }
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([&format!("ui::connect::tests::{test}"), "--exact", "--nocapture", "--test-threads=1"])
            .env("AGENTHAIL_CONNECT_HOME", &home)
            .env("HOME", &home)
            .env("AGENTHAIL_API_URL", url)
            .env_remove("AGENTHAIL_API_TOKEN")
            .env_remove("AGENTHAIL_FIXTURES")
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(&home);
        let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success() && said.contains("1 passed"), "{said}");
        None
    }

    fn snapshot_reads(unanswered: usize) -> (feed::catalog::Client, std::sync::mpsc::Receiver<std::time::Instant>) {
        use std::io::{BufRead, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (heard, reads) = std::sync::mpsc::channel();
        let left = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(unanswered));
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (heard, left) = (heard.clone(), left.clone());
                std::thread::spawn(move || {
                    let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap_or_default();
                    loop {
                        let mut header = String::new();
                        if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                            break;
                        }
                    }
                    if line.split_whitespace().nth(1).is_some_and(|p| p.starts_with("/api/v1/snapshot")) {
                        let _ = heard.send(std::time::Instant::now());
                        if left.try_update(std::sync::atomic::Ordering::AcqRel, std::sync::atomic::Ordering::Acquire, |n| n.checked_sub(1)).is_ok() {
                            return;
                        }
                    }
                    let mut stream = stream;
                    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}");
                });
            }
        });
        (feed::catalog::Client::new(&base, "t"), reads)
    }

    #[test]
    fn a_change_rereads_the_session_list_once_things_go_quiet_not_a_second_later() {
        use std::time::{Duration, Instant};
        let (client, reads) = snapshot_reads(0);
        let (outbox, _inbox) = agenthail_ui::wake::channel();
        let (poke, poked) = std::sync::mpsc::channel();
        super::sessions(client, outbox, poke.clone(), poked, std::sync::Arc::default());
        reads.recv_timeout(Duration::from_secs(10)).expect("the first read never came");
        std::thread::sleep(Duration::from_millis(1200));
        reads.try_iter().for_each(drop);

        let wait = Duration::from_secs(10);
        let started = Instant::now();
        let mut quiet = None;
        while quiet.is_none() {
            assert!(started.elapsed() < wait, "every burst was read before it went quiet");
            poke.send(super::Feed::Changed).unwrap();
            std::thread::sleep(Duration::from_millis(100));
            poke.send(super::Feed::Changed).unwrap();
            let burst = Instant::now();
            let read = reads.recv_timeout(wait).expect("no reread");
            if read >= burst + Duration::from_millis(150) && read < burst + feed::watch::SETTLE * 2 {
                quiet = Some(read);
            } else {
                let _ = reads.recv_timeout(super::GAP * 2);
            }
        }

        let owed = super::GAP + feed::watch::SETTLE * 2;
        let quiet_for = |span: Duration| reads.recv_timeout(span).is_err();
        let read_after = |sent: Instant| reads.recv_timeout(wait).ok().filter(|read| *read >= sent && *read < sent + feed::watch::SETTLE * 2);
        let started = Instant::now();
        loop {
            assert!(started.elapsed() < wait, "every change left a read outstanding or the next change waited out the gap after the read before it");
            if !quiet_for(owed) {
                continue;
            }
            poke.send(super::Feed::Changed).unwrap();
            if read_after(Instant::now()).is_none() || !quiet_for(owed) {
                continue;
            }
            poke.send(super::Feed::Changed).unwrap();
            let Some(last) = read_after(Instant::now()) else { continue };
            poke.send(super::Feed::Changed).unwrap();
            let next = Instant::now();
            if next + feed::watch::SETTLE * 2 < last + super::GAP && read_after(next).is_some() {
                break;
            }
        }
    }

    #[test]
    fn without_a_key_or_a_daemon_the_window_says_what_is_wrong_and_offers_to_start() {
        let url = std::env::var("AGENTHAIL_API_URL").ok().filter(|_| std::env::var("AGENTHAIL_CONNECT_HOME").is_ok()).unwrap_or(CLOSED.into());
        let Some(home) = in_child("without_a_key_or_a_daemon_the_window_says_what_is_wrong_and_offers_to_start", &url, None) else { return };
        let mut rt = runtime();
        let text = settle(&mut rt, "no Agenthail key");
        assert!(text.contains("Agenthail isn't running"), "{text}");
        assert!(text.contains("no Agenthail key yet"), "{text}");
        assert!(rt.find("connect-start").is_some());
        assert!(rt.find("connect-retry").is_some());

        std::fs::write(home.join(".agenthail/dashboard.token"), "t\n").unwrap();
        press(&mut rt, "connect-retry");
        let text = settle(&mut rt, "Nothing is answering");
        assert!(text.contains(&format!("Nothing is answering at {url}")), "{text}");
        assert!(rt.find("connect-start").is_some());
    }

    fn daemon(snapshot: Option<String>) -> String {
        daemon_heard(snapshot).0
    }

    fn daemon_heard(snapshot: Option<String>) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use std::io::{BufRead, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let heard = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let paths = heard.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (snapshot, paths) = (snapshot.clone(), paths.clone());
                std::thread::spawn(move || {
                    let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap_or_default();
                    loop {
                        let mut header = String::new();
                        if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                            break;
                        }
                    }
                    let path = line.split_whitespace().nth(1).unwrap_or_default().to_string();
                    paths.lock().unwrap().push(path.clone());
                    if path.starts_with("/api/v1/ledger/events") {
                        let mut stream = stream;
                        let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n");
                        let _ = stream.flush();
                        std::thread::sleep(std::time::Duration::from_secs(120));
                        return;
                    }
                    let body = if path.starts_with("/api/v1/version") {
                        r#"{"protocol":1,"minimumProtocol":1,"maximumProtocol":1}"#
                    } else if path.starts_with("/api/v1/decisions") {
                        r#"{"decisions":[{"group":"waiting","sessionId":"s1"}],"leadHandling":[]}"#
                    } else if path.starts_with("/api/v1/hosts") {
                        r#"{"host":{"id":"h1","name":"studio","state":"local"},"hosts":[]}"#
                    } else if path.starts_with("/api/v1/snapshot") {
                        match &snapshot {
                            Some(body) => body.as_str(),
                            None => {
                                std::thread::sleep(std::time::Duration::from_secs(120));
                                return;
                            }
                        }
                    } else {
                        "{}"
                    };
                    let mut stream = stream;
                    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                });
            }
        });
        (url, heard)
    }

    fn listed(ago: i64) -> String {
        let at = |minutes: i64| (time::OffsetDateTime::now_utc() - time::Duration::minutes(minutes)).format(&time::format_description::well_known::Rfc3339).unwrap();
        serde_json::json!({"updatedAt": at(ago), "hostEpoch": "e1", "catalogSeq": 4, "projects": [{"id": "p", "displayName": "Pancake"}, {"id": "q", "displayName": "Quiet"}], "sessions": [{"id": "s1", "name": "Fix the login page", "status": "idle", "lastActive": at(ago + 1), "project": {"id": "p", "name": "Pancake"}, "attention": {"kind": "ask", "reason": "Which branch should the release go on?"}}]}).to_string()
    }

    #[test]
    fn with_a_last_run_kept_the_window_draws_it_at_once_while_the_daemon_is_slow() {
        let url = std::env::var("AGENTHAIL_API_URL").ok().filter(|_| std::env::var("AGENTHAIL_CONNECT_HOME").is_ok()).unwrap_or_else(|| daemon(None));
        let Some(home) = in_child("with_a_last_run_kept_the_window_draws_it_at_once_while_the_daemon_is_slow", &url, Some("t")) else { return };
        let mut kept: serde_json::Value = serde_json::from_str(&listed(12)).unwrap();
        kept["version"] = serde_json::json!(1);
        kept["daemon"] = serde_json::json!(url);
        let path = feed::derive::kept::path(&home);
        feed::derive::kept::write(&path, &serde_json::to_vec(&kept).unwrap()).unwrap();
        let started = std::time::Instant::now();
        let mut rt = runtime();
        rt.frame(1.0 / 60.0);
        let text = shown(&rt);
        assert!(started.elapsed() < std::time::Duration::from_secs(10), "the first frame waited on the stalled snapshot: {:?}", started.elapsed());
        assert!(!text.contains("Waiting for Agenthail"), "{text}");
        assert!(text.contains("Pancake") && text.contains("Fix the login page"), "the kept project and session are shown: {text}");
        assert!(text.contains("Updating · as of 12m"), "the window says it is showing kept state and how old it is: {text}");
        assert!(rt.state.ov.live.kept() && rt.state.snapshots == 0);
    }

    #[test]
    fn hands_on_shows_from_the_kept_state_and_its_transcripts_are_read_at_once() {
        let test = "hands_on_shows_from_the_kept_state_and_its_transcripts_are_read_at_once";
        let child = std::env::var("AGENTHAIL_CONNECT_HOME").is_ok();
        let (url, heard) = match std::env::var("AGENTHAIL_API_URL").ok().filter(|_| child) {
            Some(url) => (url, Default::default()),
            None => daemon_heard(None),
        };
        let Some(home) = in_child(test, &url, Some("t")) else {
            let heard = heard.lock().unwrap();
            assert!(heard.iter().any(|p| p.starts_with("/api/v1/session-stream?id=s1")), "the kept session's transcript is read while the snapshot is held: {heard:?}");
            return;
        };
        let mut kept: serde_json::Value = serde_json::from_str(&listed(3)).unwrap();
        kept["version"] = serde_json::json!(1);
        kept["daemon"] = serde_json::json!(url);
        let said = (time::OffsetDateTime::now_utc() - time::Duration::minutes(5)).format(&time::format_description::well_known::Rfc3339).unwrap();
        kept["said"] = serde_json::json!({"s1": said});
        feed::derive::kept::write(&feed::derive::kept::path(&home), &serde_json::to_vec(&kept).unwrap()).unwrap();
        let mut rt = runtime();
        rt.frame(1.0 / 60.0);
        let first: Vec<String> = rt.state.ov.d.hands_on(&[]).iter().map(|x| x.id.clone()).collect();
        assert_eq!(first, ["s1"], "the first frame's Hands-on matches the kept session list");
        assert!(shown(&rt).contains("Updating · as of"));
        let started = std::time::Instant::now();
        while rt.state.ov.live.kept() && started.elapsed() < std::time::Duration::from_secs(3) {
            rt.frame(1.0 / 60.0);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    #[test]
    fn without_a_key_the_kept_state_still_shows_and_says_what_is_wrong() {
        let url = std::env::var("AGENTHAIL_API_URL").ok().filter(|_| std::env::var("AGENTHAIL_CONNECT_HOME").is_ok()).unwrap_or(CLOSED.into());
        let Some(home) = in_child("without_a_key_the_kept_state_still_shows_and_says_what_is_wrong", &url, None) else { return };
        let mut kept: serde_json::Value = serde_json::from_str(&listed(90)).unwrap();
        kept["version"] = serde_json::json!(1);
        kept["daemon"] = serde_json::json!(url);
        feed::derive::kept::write(&feed::derive::kept::path(&home), &serde_json::to_vec(&kept).unwrap()).unwrap();
        let mut rt = runtime();
        rt.frame(1.0 / 60.0);
        let text = shown(&rt);
        assert!(text.contains("Pancake") && !text.contains("no Agenthail key yet"), "the kept state is drawn, not the can't-connect screen: {text}");
        assert!(text.contains("Agenthail isn't running · as of 1h"), "{text}");
        assert!(rt.find("connect-start").is_some(), "Start is still offered");
    }

    #[test]
    fn a_live_read_is_kept_for_the_next_launch() {
        let url = std::env::var("AGENTHAIL_API_URL").ok().filter(|_| std::env::var("AGENTHAIL_CONNECT_HOME").is_ok()).unwrap_or_else(|| daemon(Some(listed(0))));
        let Some(home) = in_child("a_live_read_is_kept_for_the_next_launch", &url, Some("t")) else { return };
        let path = feed::derive::kept::path(&home);
        let mut rt = runtime();
        let started = std::time::Instant::now();
        let back = loop {
            rt.frame(1.0 / 60.0);
            if let Some(back) = feed::derive::kept::load(&path, &url) {
                break back;
            }
            assert!(started.elapsed() < std::time::Duration::from_secs(10), "nothing was kept at {}", path.display());
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        assert_eq!(back.sessions().iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Fix the login page"]);
        let row: feed::derive::Work = serde_json::from_value(serde_json::json!({"id": "W7", "text": "Ship the notes page", "state": "in_review"})).unwrap();
        let read = feed::derive::live::Ledger { rows: vec![std::sync::Arc::new(row)], steps: Default::default() };
        rt.state.outbox.send(crate::Bg::Ledger("q".into(), std::time::Instant::now(), Ok(read))).unwrap();
        let started = std::time::Instant::now();
        loop {
            rt.frame(1.0 / 60.0);
            crate::kept::leaving(&rt.state);
            if feed::derive::kept::load(&path, &url).is_some_and(|mut o| o.world(&[]).work.keys().any(|k| k.id == "W7")) {
                break;
            }
            assert!(started.elapsed() < std::time::Duration::from_secs(10), "a ledger read after the overview never reached the kept state");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let text = settle(&mut rt, "Pancake");
        assert!(!rt.state.ov.live.kept() && text.contains("Pancake"), "{text}");
        assert!(!text.contains("Updating · as of"), "live state isn't marked as kept: {text}");
    }

    #[test]
    fn what_waits_to_be_kept_is_dropped_when_another_computer_is_chosen() {
        let url = std::env::var("AGENTHAIL_API_URL").ok().filter(|_| std::env::var("AGENTHAIL_CONNECT_HOME").is_ok()).unwrap_or_else(|| daemon(Some(listed(0))));
        let Some(home) = in_child("what_waits_to_be_kept_is_dropped_when_another_computer_is_chosen", &url, Some("t")) else { return };
        let path = feed::derive::kept::path(&home);
        let mut rt = runtime();
        let started = std::time::Instant::now();
        while rt.state.ov.live.reads() == 0 {
            rt.frame(1.0 / 60.0);
            assert!(started.elapsed() < std::time::Duration::from_secs(10), "no overview");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        crate::kept::switched();
        let _ = std::fs::remove_file(&path);
        std::thread::sleep(std::time::Duration::from_millis(1500));
        assert!(!path.exists(), "the last computer's news doesn't replace what is kept for this one");
        crate::kept::leaving(&rt.state);
        let started = std::time::Instant::now();
        while feed::derive::kept::load(&path, &url).is_none() {
            assert!(started.elapsed() < std::time::Duration::from_secs(10), "leaving keeps what is there now");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    #[test]
    fn quitting_keeps_the_latest_state_at_once() {
        let url = std::env::var("AGENTHAIL_API_URL").ok().filter(|_| std::env::var("AGENTHAIL_CONNECT_HOME").is_ok()).unwrap_or_else(|| daemon(Some(listed(0))));
        let Some(home) = in_child("quitting_keeps_the_latest_state_at_once", &url, Some("t")) else { return };
        let path = feed::derive::kept::path(&home);
        let mut rt = runtime();
        settle(&mut rt, "Pancake");
        let started = std::time::Instant::now();
        while rt.state.ov.live.reads() == 0 {
            rt.frame(1.0 / 60.0);
            assert!(started.elapsed() < std::time::Duration::from_secs(10), "no overview");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let row: feed::derive::Work = serde_json::from_value(serde_json::json!({"id": "W8", "text": "Quit right after", "state": "in_review"})).unwrap();
        let read = feed::derive::live::Ledger { rows: vec![std::sync::Arc::new(row)], steps: Default::default() };
        rt.state.outbox.send(crate::Bg::Ledger("q".into(), std::time::Instant::now(), Ok(read))).unwrap();
        rt.frame(1.0 / 60.0);
        crate::kept::save_now(&rt.state);
        let mut back = feed::derive::kept::load(&path, &url).expect("kept on quit");
        assert!(back.world(&[]).work.keys().any(|k| k.id == "W8"), "the read that landed just before quitting is kept without waiting");
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let mut after = feed::derive::kept::load(&path, &url).expect("still kept");
        assert!(after.world(&[]).work.keys().any(|k| k.id == "W8"), "a save queued before quitting doesn't overwrite it later");
    }

    #[test]
    fn a_daemon_on_another_protocol_asks_for_a_restart() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut stream = stream;
                let _ = stream.read(&mut [0; 4096]);
                let body = r#"{"protocol":5,"minimumProtocol":5,"maximumProtocol":5}"#;
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        let url = std::env::var("AGENTHAIL_API_URL").ok().filter(|_| std::env::var("AGENTHAIL_CONNECT_HOME").is_ok()).unwrap_or(url);
        if in_child("a_daemon_on_another_protocol_asks_for_a_restart", &url, Some("t")).is_none() {
            return;
        }
        let mut rt = runtime();
        let text = settle(&mut rt, "protocol 5");
        assert!(text.contains("Agenthail needs an update"), "{text}");
        assert!(text.contains("speaks protocol 5; this app needs protocol 1"), "{text}");
        assert!(rt.find("connect-start").is_some());
    }

    #[test]
    fn an_answered_overview_rereads_the_session_list_at_once_after_a_failed_read() {
        use std::time::{Duration, Instant};
        let (client, reads) = snapshot_reads(1);
        let (outbox, _inbox) = agenthail_ui::wake::channel();
        let (poke, poked) = std::sync::mpsc::channel();
        super::sessions(client, outbox, poke.clone(), poked, std::sync::Arc::default());
        reads.recv_timeout(Duration::from_secs(10)).expect("the first read never came");
        std::thread::sleep(Duration::from_millis(300));
        assert!(reads.try_recv().is_err(), "the failed read is retried only after the reconnect wait");

        let mut early = crate::empty(feed::derive::live::Overview::default(), false);
        let (idle, poked_early) = std::sync::mpsc::channel();
        early.link.poke = Some(idle);
        super::up(&mut early);
        super::answered(&mut early);
        assert!(poked_early.try_recv().is_err(), "a healthy link isn't read again for every overview");
        super::down(&mut early, feed::connect::Problem::Slow);
        assert!(matches!(poked_early.try_recv(), Ok(super::Feed::Poke)), "a read that times out after the overview answered is tried again at once");
        super::down(&mut early, feed::connect::Problem::Slow);
        assert!(poked_early.try_recv().is_err(), "a second timeout with no answer in between waits as before");

        let mut s = crate::empty(feed::derive::live::Overview::default(), false);
        s.link.poke = Some(poke);
        super::down(&mut s, feed::connect::Problem::Slow);
        let answered = Instant::now();
        super::answered(&mut s);
        let again = reads.recv_timeout(super::RECONNECT * 2).expect("no reread");
        assert!(again.duration_since(answered) < super::RECONNECT / 2, "the chat list waited {:?} after Agenthail answered", again.duration_since(answered));
    }
}
