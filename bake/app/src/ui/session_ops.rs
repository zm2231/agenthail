use std::collections::{HashSet, VecDeque};
use std::sync::mpsc::Receiver;

use feed::adopt::{self, Adopted, Phase};
use feed::catalog::{RespondError, Session};
use feed::create::Host;
use feed::menu::Offer;
use feed::moves::{self, Notice};
use feed::wake::Sender;
use rune::{El, col, el, icon, row, text};
use agenthail_ui::dialog::Dialog;
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use time::{OffsetDateTime, UtcOffset};

use crate::App;
use crate::ui::window::{Id, Kind, may_open, shows};
use agenthail_ui::icons;
use agenthail_ui::theme::{self, BODY, META, fail, ink3, ink2};
use agenthail_ui::wake::channel;

pub enum Done {
    Adopted(String, Result<Adopted, RespondError>),
    Hosts(u64, Result<Vec<Host>, String>),
    Moved(Notice, Id),
}

pub struct Adopting {
    pub session: String,
    pub title: String,
    pub phase: Phase,
}

pub struct Moving {
    pub seq: u64,
    pub session: String,
    pub title: String,
    pub hosts: Option<Result<Vec<Host>, String>>,
    pub picked: Option<String>,
}

pub struct Ops {
    pub adopting: Option<Adopting>,
    pub moving: Option<Moving>,
    pub notices: VecDeque<(Notice, Id)>,
    sent: HashSet<String>,
    here: String,
    seq: u64,
    tx: Sender<Done>,
    rx: Receiver<Done>,
}

impl Ops {
    pub fn new() -> Ops {
        let (tx, rx) = channel();
        Ops { adopting: None, moving: None, notices: VecDeque::new(), sent: HashSet::new(), here: String::new(), seq: 0, tx, rx }
    }
}

pub fn offset(at: OffsetDateTime) -> UtcOffset {
    UtcOffset::from_whole_seconds(rune::time::LocalTime::at(at.unix_timestamp() * 1000).offset).unwrap_or(UtcOffset::UTC)
}

pub fn offer(s: &App, id: &str) -> Offer {
    Offer { paired_hosts: s.ov.d.hosts.iter().any(|h| h.state != "local"), moving: s.menus.ops.sent.contains(id), now: Some(OffsetDateTime::now_utc()), fork_unknown: crate::ui::complete::fork_unknown(s, id, ""), forking: crate::ui::complete::forking(s) }
}

fn spawn(s: &App, job: impl FnOnce(&feed::catalog::Client) -> Done + Send + 'static) {
    let Some(client) = s.hosts.client().cloned() else { return };
    let tx = s.menus.ops.tx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(job(&client));
    });
}

fn title(s: &App, id: &str) -> String {
    super::gone::shown(s, id).map(Session::title).unwrap_or_default()
}

pub fn open_adopt(s: &mut App, id: &str) {
    if super::session_menu::not_sent(s) || !may_open(s, Kind::Adopting) {
        return;
    }
    s.menus.ops.adopting = Some(Adopting { session: id.to_string(), title: title(s, id), phase: Phase::Ready });
}

fn adopt(s: &mut App, stop_terminal: bool) {
    let Some(a) = s.menus.ops.adopting.as_mut() else { return };
    if !matches!(a.phase, Phase::Ready | Phase::Confirm(_)) {
        return;
    }
    a.phase = Phase::Adopting;
    let id = a.session.clone();
    spawn(s, move |c| Done::Adopted(id.clone(), c.session_adopt(&id, stop_terminal)));
}

pub(super) fn close_adopt(s: &mut App) {
    if !matches!(s.menus.ops.adopting.as_ref().map(|a| &a.phase), Some(Phase::Adopting)) {
        s.menus.ops.adopting = None;
    }
}

pub fn open_move(s: &mut App, id: &str) {
    if super::session_menu::not_sent(s) || s.menus.ops.sent.contains(id) || !may_open(s, Kind::Moving) {
        return;
    }
    s.menus.ops.seq += 1;
    let seq = s.menus.ops.seq;
    s.menus.ops.moving = Some(Moving { seq, session: id.to_string(), title: title(s, id), hosts: None, picked: None });
    spawn(s, move |c| Done::Hosts(seq, c.hosts().map_err(|e| e.to_string())));
}

fn send_move(s: &mut App, session: &str, title: &str, host: &str, host_name: &str, stop_terminal: bool) {
    if !s.menus.ops.sent.insert(session.to_string()) {
        return;
    }
    let asker = s.windows.current();
    let here = if s.menus.ops.here.is_empty() { crate::pairing::here() } else { s.menus.ops.here.clone() };
    let (session, title, host, host_name) = (session.to_string(), title.to_string(), host.to_string(), host_name.to_string());
    spawn(s, move |c| Done::Moved(c.move_session(&session, &host, &host_name, stop_terminal).notice(&session, &title, &host, &host_name, &here), asker));
}

fn confirm_move(s: &mut App) {
    let Some(m) = s.menus.ops.moving.take() else { return };
    let Some(host) = targets(&m).into_iter().find(|h| Some(&h.id) == m.picked.as_ref() && h.available()) else {
        s.menus.ops.moving = Some(m);
        return;
    };
    send_move(s, &m.session, &m.title, &host.id, &host.name, false);
}

fn front_to_its_window(s: &mut App) {
    if let Some((session, asker)) = s.menus.ops.notices.front().map(|(n, w)| (n.session.clone(), *w))
        && let Some(w) = super::window::asker_or_showing(s, asker, &session)
    {
        super::window::give(s, Kind::Notices, w);
    }
}

fn retry(s: &mut App) {
    let Some((n, _)) = s.menus.ops.notices.pop_front() else { return };
    front_to_its_window(s);
    let title = title(s, &n.session);
    send_move(s, &n.session, if title.is_empty() { &n.session } else { &title }, &n.host, &n.host_name, true);
}

fn paired(hosts: &[Host]) -> Vec<Host> {
    hosts.iter().filter(|h| !h.is_local()).cloned().collect()
}

fn targets(m: &Moving) -> Vec<Host> {
    match &m.hosts {
        Some(Ok(hosts)) => paired(hosts),
        _ => Vec::new(),
    }
}

pub fn drain(s: &mut App) -> bool {
    let mut changed = false;
    while let Ok(done) = s.menus.ops.rx.try_recv() {
        changed = true;
        match done {
            Done::Adopted(id, result) => {
                let reopen = match &result {
                    Ok(Adopted::Opened { session: Some(new), .. }) if *new != id => Some(new.clone()),
                    _ => None,
                };
                if let Some(a) = s.menus.ops.adopting.as_mut().filter(|a| a.session == id) {
                    a.phase = Phase::after(result);
                } else if let Err(error) = &result {
                    crate::over::say_on(s, &id, format!("Opening it in Agenthail didn't work: {}", error.message));
                }
                super::gone::recheck(s, &id);
                if let Some(new) = reopen.filter(|_| crate::over::nav::session_of(&s.nav) == Some(id.as_str())) {
                    crate::over::nav::go(s, agenthail_ui::nav::Route::session(&new));
                }
            }
            Done::Hosts(seq, result) => {
                if let Ok(hosts) = &result
                    && let Some(local) = hosts.iter().find(|h| h.is_local())
                {
                    s.menus.ops.here = local.name.clone();
                }
                if let Some(m) = s.menus.ops.moving.as_mut().filter(|m| m.seq == seq) {
                    m.hosts = Some(result);
                }
            }
            Done::Moved(notice, asker) => {
                s.menus.ops.sent.remove(&notice.session);
                super::gone::recheck(s, &notice.session);
                let now = feed::composer::current(&s.rekeyed, &notice.session).to_string();
                if s.windows.open.iter().any(|o| o.id != asker && feed::composer::current(&s.rekeyed, &o.session) == now) {
                    let said = if notice.message.is_empty() { notice.title.clone() } else { format!("{}: {}", notice.title, notice.message) };
                    crate::over::tell_window(s, &notice.session, said);
                }
                s.menus.ops.notices.push_back((notice, asker));
                if s.menus.ops.notices.len() == 1 {
                    front_to_its_window(s);
                }
            }
        }
    }
    changed
}

fn small(label: &str, variant: ButtonVariant) -> Button {
    Button::new(label).variant(variant).control_size(ControlSize::Small)
}

fn buttons(children: Vec<El>) -> El {
    let mut r = row().w_full().gap(8.0).child(el().grow(1.0));
    for c in children {
        r = r.child(c);
    }
    r
}

fn adopt_dialog(a: &Adopting, layer: &mut Vec<El>, k: &Kit) {
    let mut body = col().w_full().gap(10.0).px(16.0).pb(16.0);
    let line = |t: &str| text(t.to_string()).font(k.text(META)).color(ink2()).wrap().w_full();
    match &a.phase {
        Phase::Ready | Phase::Adopting => {}
        Phase::Confirm(question) => body = body.child(text(question.clone()).font(k.text(META)).color(theme::ink()).wrap().w_full()).child(line(adopt::STOPPING)),
        Phase::Done(message) => body = body.child(line(message)),
        Phase::Failed(message) => body = body.child(text(message.clone()).font(k.text(META)).color(fail()).wrap().w_full()),
    }
    let cancel = small("Cancel", ButtonVariant::Ghost).on_press(close_adopt).build(k).key("adopt-cancel");
    let actions = match &a.phase {
        Phase::Done(_) => vec![small("Done", ButtonVariant::Contrast).on_press(|s: &mut App| s.menus.ops.adopting = None).build(k).key("adopt-done")],
        Phase::Confirm(_) => vec![
            small("Cancel", ButtonVariant::Ghost)
                .on_press(|s: &mut App| {
                    if let Some(a) = s.menus.ops.adopting.as_mut() {
                        a.phase = Phase::Ready;
                    }
                })
                .build(k)
                .key("adopt-cancel"),
            small("Stop Terminal and Open", ButtonVariant::Danger).on_press(|s: &mut App| adopt(s, true)).build(k).key("adopt-stop-terminal"),
        ],
        phase => vec![
            cancel,
            small(if *phase == Phase::Adopting { "Opening…" } else { "Open" }, ButtonVariant::Contrast)
                .disabled(*phase != Phase::Ready)
                .on_press(|s: &mut App| adopt(s, false))
                .build(k)
                .key("adopt-open"),
        ],
    };
    Dialog::new("adopt", format!("Open {} in Agenthail", a.title)).description(adopt::ABOUT).open(true).width(460.0).on_close(close_adopt).child(body.child(buttons(actions))).build(k, layer);
}

fn host_row(h: &Host, picked: bool, k: &Kit) -> El {
    let id = h.id.clone();
    let up = h.available();
    let mut r = row()
        .key(format!("move-target-{}", h.name))
        .w_full()
        .gap(8.0)
        .items_center()
        .px(10.0)
        .py(7.0)
        .radius(8.0)
        .label(h.name.clone())
        .child(el().size(12.0, 12.0).radius(6.0).border(if picked { 4.0 } else { 1.5 }, if picked { theme::ink() } else { ink3() }))
        .child(icon(&icons::SERVER, k.text_size(13.0)).color(if up { ink2() } else { ink3() }))
        .child(text(h.name.clone()).font(k.text(BODY)).color(if up { theme::ink() } else { ink3() }).truncate().shrink())
        .child(el().grow(1.0));
    if up {
        r = r.hover(theme::tone(0.06)).on_press(move |s: &mut App| {
            if let Some(m) = s.menus.ops.moving.as_mut() {
                m.picked = Some(id.clone());
            }
        });
    } else {
        r = r.child(text(feed::devices::Host { state: h.state.clone(), ..Default::default() }.state_label()).font(k.text(META)).color(ink3()));
    }
    if picked {
        r = r.fill(theme::hover());
    }
    r
}

fn move_dialog(m: &Moving, layer: &mut Vec<El>, k: &Kit) {
    let mut body = col().w_full().gap(4.0).px(16.0).pb(16.0);
    match &m.hosts {
        None => body = body.child(text("Looking for your other computers…".to_string()).font(k.text(META)).color(ink2())),
        Some(Err(error)) => body = body.child(text(format!("Couldn't list your other computers: {error}")).font(k.text(META)).color(fail()).wrap().w_full()),
        Some(Ok(_)) => {
            let hosts = targets(m);
            if hosts.is_empty() {
                body = body.child(text(feed::devices::no_hosts(agenthail_ui::form::touch()).to_string()).font(k.text(META)).color(ink2()).wrap().w_full());
            }
            for h in &hosts {
                body = body.child(host_row(h, m.picked.as_deref() == Some(h.id.as_str()), k));
            }
        }
    }
    let ready = targets(m).iter().any(|h| Some(&h.id) == m.picked.as_ref() && h.available());
    let actions = vec![
        small("Cancel", ButtonVariant::Ghost).on_press(|s: &mut App| s.menus.ops.moving = None).build(k).key("move-cancel"),
        small("Move", ButtonVariant::Contrast).disabled(!ready).on_press(confirm_move).build(k).key("move-confirm"),
    ];
    Dialog::new("move", format!("Move {}", m.title))
        .description(moves::ABOUT)
        .open(true)
        .width(380.0)
        .on_close(|s: &mut App| s.menus.ops.moving = None)
        .child(body.child(col().w_full().pt(8.0).child(buttons(actions))))
        .build(k, layer);
}

fn notice_dialog(n: &Notice, layer: &mut Vec<El>, k: &Kit) {
    let dismiss = |s: &mut App| {
        s.menus.ops.notices.pop_front();
        front_to_its_window(s);
    };
    let actions = if n.retry {
        vec![small("Cancel", ButtonVariant::Ghost).on_press(dismiss).build(k).key("move-notice-cancel"), small("Stop and Move", ButtonVariant::Danger).on_press(retry).build(k).key("move-notice-retry")]
    } else {
        vec![small("OK", ButtonVariant::Contrast).on_press(dismiss).build(k).key("move-notice-ok")]
    };
    let mut body = col().w_full().gap(10.0).px(16.0).pb(16.0);
    if !n.message.is_empty() {
        body = body.child(text(n.message.clone()).font(k.text(META)).color(ink2()).wrap().w_full());
    }
    Dialog::new("move-notice", n.title.clone()).open(true).width(420.0).on_close(dismiss).child(body.child(buttons(actions))).build(k, layer);
}

pub fn overlays(s: &App, layer: &mut Vec<El>, k: &Kit) {
    if let Some(a) = s.menus.ops.adopting.as_ref().filter(|_| shows(s, Kind::Adopting)) {
        adopt_dialog(a, layer, k);
    }
    if let Some(m) = s.menus.ops.moving.as_ref().filter(|_| shows(s, Kind::Moving)) {
        move_dialog(m, layer, k);
    }
    if let Some((n, _)) = s.menus.ops.notices.front().filter(|_| shows(s, Kind::Notices)) {
        notice_dialog(n, layer, k);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::window::{self, MAIN};

    fn notice(session: &str) -> Notice {
        Notice { session: session.into(), host: "h".into(), host_name: "Other".into(), title: session.into(), message: "Moved".into(), retry: false }
    }

    #[test]
    fn each_move_notice_shows_in_the_window_that_asked_for_its_move() {
        let mut s = crate::empty(feed::derive::live::Overview::default(), false);
        crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
        let w = window::open(&mut s, "b");
        let _ = s.menus.ops.tx.send(Done::Moved(notice("a"), MAIN));
        let _ = s.menus.ops.tx.send(Done::Moved(notice("a"), w));
        drain(&mut s);
        assert!(window::shows(&s, Kind::Notices), "the first notice is in front, in main");
        s.menus.ops.notices.pop_front();
        front_to_its_window(&mut s);
        assert!(!window::shows(&s, Kind::Notices), "the second notice for the same session goes to the window that asked for that move");
        window::enter(&mut s, w);
        assert!(window::shows(&s, Kind::Notices));
    }

    #[test]
    fn a_move_asked_from_main_also_tells_the_session_s_own_window() {
        let mut s = crate::empty(feed::derive::live::Overview::default(), false);
        crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
        let w = window::open(&mut s, "b");
        let _ = s.menus.ops.tx.send(Done::Moved(Notice { message: "the host refused".into(), ..notice("b") }, MAIN));
        drain(&mut s);
        window::within(&mut s, w, |s| assert_eq!(crate::over::window_notice(s, "b"), Some("b: the host refused")));
        s.rekeyed.insert("b".into(), "hb::b".into());
        window::rekeyed(&mut s, "b", "hb::b");
        let _ = s.menus.ops.tx.send(Done::Moved(Notice { message: "moved on".into(), ..notice("b") }, MAIN));
        drain(&mut s);
        window::within(&mut s, w, |s| assert_eq!(crate::over::window_notice(s, "hb::b"), Some("b: moved on"), "a result naming its old id still reaches the window"));
    }
}
