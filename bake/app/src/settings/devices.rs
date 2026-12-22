use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use feed::catalog::Client;
use feed::devices::{self as dev, Cancel, Device, Host, Pairing, PairingStatus, Progress, RemoteAccess};
use feed::prefs::Failure;
use rune::{El, ImageFilter, Pixels, Tx, col, el, row, text};
use agenthail_ui::dialog::Dialog;
use rune_kit::{ControlSize, Kit};
use time::OffsetDateTime;

use super::parts::{self, line, section};
use super::{Done, Prefs, Read, Section, busy, saving, write};
use agenthail_ui::theme::{self, BODY, META};

const CHECK_EVERY: Duration = Duration::from_millis(1500);
const QR_SHOWN: Duration = Duration::from_secs(60);
const COPIED_SHOWN: Duration = Duration::from_secs(2);
const QR_SIDE: f32 = 128.0;
const BROWSER_LINK: &str = "Each link signs one browser in to this Agenthail, once, within 15 minutes. Share it only with your own devices. On iPhone, open it, tap Share, then Add to Home Screen.";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Use {
    Copy,
    Show,
}

pub enum Got {
    Started(u64, Result<Pairing, Failure>),
    Status(u64, Result<PairingStatus, Failure>),
    Cancelled(bool, u64, Result<Cancel, Failure>),
    Link(u64, Use, Result<String, Failure>),
    Unwanted,
}

#[derive(Default)]
pub struct Devices {
    pub list: Option<Result<Vec<Device>, Failure>>,
    pub own: Option<Device>,
    pairing: Option<(Pairing, Option<Pixels>)>,
    expires: Option<Instant>,
    starting: bool,
    abandoned: bool,
    left: Arc<Mutex<bool>>,
    unchecked: Option<String>,
    attempt: u64,
    checking: bool,
    next_check: Option<Instant>,
    notice: Option<String>,
    problem: Option<Failure>,
    revoking: Option<Device>,
    linking: Option<Use>,
    link_attempt: u64,
    link_qr: Option<(Pixels, Instant)>,
    copied_until: Option<Instant>,
    copy: Option<String>,
    seen: bool,
}

fn picture(value: &str) -> Option<Pixels> {
    let m = dev::qr(value)?;
    let pixels = Pixels::new();
    pixels.set(m.size as u32, m.size as u32, m.rgba());
    Some(pixels)
}

fn spawn(s: &mut Prefs, job: impl FnOnce(&Client) -> Got + Send + 'static) -> bool {
    let Some(client) = s.client.clone() else {
        s.dev.problem = Some(super::unread(s));
        return false;
    };
    s.in_flight += 1;
    let tx = s.tx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(Done::Devices(job(&client)));
    });
    true
}

pub(crate) fn start(s: &mut Prefs) {
    if s.dev.starting || s.dev.abandoned || s.dev.pairing.is_some() || busy(s) {
        return;
    }
    s.dev.attempt += 1;
    s.dev.notice = None;
    s.dev.problem = None;
    let attempt = s.dev.attempt;
    let Some(client) = s.client.clone() else {
        s.dev.problem = Some(super::unread(s));
        return;
    };
    let left = Arc::new(Mutex::new(false));
    s.dev.left = left.clone();
    s.dev.starting = true;
    s.in_flight += 1;
    let tx = s.tx.clone();
    std::thread::spawn(move || {
        let made = client.start_pairing();
        let left = left.lock().unwrap_or_else(PoisonError::into_inner);
        if !*left {
            let _ = tx.send(Done::Devices(Got::Started(attempt, made)));
            return;
        }
        drop(left);
        if let Ok(p) = made {
            let _ = client.cancel_pairing(&p.id);
        }
        let _ = tx.send(Done::Devices(Got::Unwanted));
    });
}

fn cancel(s: &mut Prefs) {
    if s.dev.pairing.is_none() && !s.dev.starting {
        return;
    }
    let shown = s.dev.pairing.as_ref().map(|(p, _)| p.id.clone());
    end(s);
    if let Some(id) = shown {
        end_code(s, id, true);
    }
}

fn end_code(s: &mut Prefs, id: String, said: bool) {
    let attempt = s.dev.attempt;
    spawn(s, move |c| Got::Cancelled(said, attempt, c.cancel_pairing(&id)));
}

fn end(s: &mut Prefs) {
    s.dev.attempt += 1;
    clear(s);
}

pub fn shown(s: &Prefs) -> bool {
    s.tab == super::signin::TAB && s.signin.page != super::signin::PAGE
}

pub fn left(s: &mut Prefs, was: bool) {
    if was && !shown(s) {
        cancel(s);
    }
}

fn clear(s: &mut Prefs) {
    s.dev.unchecked = None;
    s.dev.abandoned |= s.dev.starting;
    s.dev.starting = false;
    s.dev.checking = false;
    s.dev.pairing = None;
    s.dev.expires = None;
    s.dev.next_check = None;
}

fn drop_link(s: &mut Prefs) {
    s.dev.link_attempt += 1;
    s.dev.linking = None;
    s.dev.link_qr = None;
    s.dev.copy = None;
    s.dev.copied_until = None;
}

pub fn settled(s: &mut Prefs) {
    let on = matches!(&s.settings, Some(Ok(st)) if st.remote_access.as_ref().is_some_and(|r| r.enabled));
    if !on {
        cancel(s);
        drop_link(s);
    }
}

fn set_phone(s: &mut Prefs, on: bool) {
    cancel(s);
    drop_link(s);
    write(s, "phone-access", Section::Devices, &[Read::Settings], move |c| c.set_phone_access(on));
}

fn revoke(s: &mut Prefs) {
    let Some(d) = s.dev.revoking.take() else { return };
    let id = d.id;
    write(s, format!("revoke-{id}"), Section::Devices, &[Read::Devices], move |c| c.revoke_device(&id));
}

fn expire(s: &mut Prefs, now: Instant) -> bool {
    if !s.dev.expires.is_some_and(|at| now >= at) {
        return false;
    }
    let id = s.dev.pairing.as_ref().map(|(p, _)| p.id.clone()).unwrap_or_default();
    clear(s);
    s.dev.notice = Progress::Expired.notice();
    let attempt = s.dev.attempt;
    spawn(s, move |c| Got::Status(attempt, c.pairing_status(&id)));
    true
}

fn link(s: &mut Prefs, purpose: Use) {
    if s.dev.linking.is_some() || busy(s) {
        return;
    }
    s.dev.link_attempt += 1;
    s.dev.problem = None;
    let attempt = s.dev.link_attempt;
    if spawn(s, move |c| Got::Link(attempt, purpose, c.login_link())) {
        s.dev.linking = Some(purpose);
    }
}

pub fn hide_link(s: &mut Prefs) {
    if s.dev.linking == Some(Use::Show) {
        s.dev.link_attempt += 1;
        s.dev.linking = None;
    }
    s.dev.link_qr = None;
}

pub fn opened(s: &mut Prefs) {
    hide_link(s);
    s.dev.copied_until = None;
}

fn reported(result: &Result<PairingStatus, Failure>) -> Progress {
    match result {
        Ok(status) => Progress::of(status),
        Err(_) => Progress::Waiting,
    }
}

pub fn take(s: &mut Prefs, got: Got) {
    let now = Instant::now();
    match got {
        Got::Started(attempt, result) => {
            if attempt != s.dev.attempt {
                s.dev.abandoned = false;
                if let Ok(p) = result {
                    end_code(s, p.id, false);
                }
                return;
            }
            s.dev.starting = false;
            match result {
                Ok(p) => {
                    let left = feed::catalog::parse_time(&p.expires_at).map(|at| at - OffsetDateTime::now_utc());
                    s.dev.expires = left.map(|d| now + Duration::try_from(d).unwrap_or_default());
                    let pixels = picture(&p.pairing_url);
                    s.dev.pairing = Some((p, pixels));
                    s.dev.next_check = Some(now + CHECK_EVERY);
                }
                Err(f) => {
                    let denied = f.denied;
                    s.dev.problem = Some(f);
                    super::refused(s, None, denied);
                }
            }
        }
        Got::Unwanted => s.dev.abandoned = false,
        Got::Status(attempt, result) => {
            if attempt != s.dev.attempt {
                return;
            }
            s.dev.checking = false;
            if let Some(f) = result.as_ref().err().filter(|f| f.denied) {
                let f = f.clone();
                let shown = s.dev.pairing.is_some();
                end(s);
                if shown {
                    s.dev.notice = Some(dev::STILL_WORKS.into());
                }
                s.dev.problem = Some(f);
                super::refused(s, None, true);
                return;
            }
            if s.dev.pairing.is_none() {
                if let Progress::Paired(name) = reported(&result) {
                    s.dev.notice = Progress::Paired(name).notice();
                    super::fetch(s, Read::Devices);
                }
                return;
            }
            s.dev.unchecked = result.as_ref().err().map(|f| dev::unchecked(&f.message));
            match reported(&result) {
                Progress::Waiting => s.dev.next_check = Some(now + CHECK_EVERY),
                progress => {
                    s.dev.notice = progress.notice();
                    end(s);
                    if matches!(progress, Progress::Paired(_)) {
                        super::fetch(s, Read::Devices);
                    }
                }
            }
        }
        Got::Cancelled(said, attempt, result) => {
            let current = attempt == s.dev.attempt && s.dev.pairing.is_none() && !s.dev.starting;
            match result {
                Ok(ended) => {
                    if said && current {
                        s.dev.notice = ended.notice().map(str::to_string);
                    }
                    if ended == Cancel::AlreadyUsed {
                        super::fetch(s, Read::Devices);
                    }
                }
                Err(f) => {
                    let denied = f.denied;
                    if current {
                        if denied {
                            s.dev.notice = Some(dev::STILL_WORKS.into());
                        }
                        s.dev.problem = Some(f);
                    }
                    super::refused(s, None, denied);
                }
            }
        }
        Got::Link(attempt, purpose, result) => {
            if attempt != s.dev.link_attempt {
                return;
            }
            s.dev.linking = None;
            match (result, purpose) {
                (Ok(url), Use::Copy) => {
                    s.dev.copy = Some(url);
                    s.dev.copied_until = Some(now + COPIED_SHOWN);
                }
                (Ok(url), Use::Show) => s.dev.link_qr = picture(&url).map(|p| (p, now + QR_SHOWN)),
                (Err(f), _) => {
                    let denied = f.denied;
                    s.dev.problem = Some(f);
                    super::refused(s, None, denied);
                }
            }
        }
    }
}

pub fn put_away(s: &mut Prefs) {
    hide_link(s);
    let mut waiting = Vec::new();
    if s.dev.starting || s.dev.abandoned {
        *s.dev.left.lock().unwrap_or_else(PoisonError::into_inner) = true;
        waiting = s.rx.try_iter().collect();
    }
    let (made, others): (Vec<_>, Vec<_>) = waiting.into_iter().partition(|done| matches!(done, Done::Devices(Got::Started(..))));
    for done in made {
        super::take_one(s, done);
    }
    if s.dev.pairing.is_some() || s.dev.starting {
        cancel(s);
    }
    for done in others {
        super::take(s, done);
    }
}

pub fn poll(s: &mut Prefs, tx: &mut Tx) -> bool {
    let now = Instant::now();
    let mut changed = false;
    if let Some(url) = s.dev.copy.take() {
        tx.copy(url);
    }
    if s.dev.copied_until.is_some_and(|at| now >= at) {
        s.dev.copied_until = None;
        changed = true;
    }
    let shown = super::visible();
    let closed = s.dev.seen && !shown;
    s.dev.seen = shown;
    if (s.dev.link_qr.as_ref().is_some_and(|(_, at)| now >= *at) || closed) && (s.dev.link_qr.is_some() || s.dev.linking == Some(Use::Show)) {
        hide_link(s);
        changed = true;
    }
    if closed && (s.dev.pairing.is_some() || s.dev.starting) {
        cancel(s);
        changed = true;
    }
    changed |= expire(s, now);
    if !s.dev.checking
        && s.dev.next_check.is_some_and(|at| now >= at)
        && let Some((p, _)) = &s.dev.pairing
    {
        let id = p.id.clone();
        let attempt = s.dev.attempt;
        s.dev.next_check = None;
        s.dev.checking = spawn(s, move |c| Got::Status(attempt, c.pairing_status(&id)));
    }
    let next = [s.dev.next_check, s.dev.expires, s.dev.copied_until, s.dev.link_qr.as_ref().map(|(_, at)| *at)].into_iter().flatten().min();
    if let Some(at) = next {
        agenthail_ui::wake::by(at.max(now + Duration::from_millis(16)));
    }
    changed
}

fn qr(pixels: &Pixels) -> El {
    el().size(QR_SIDE, QR_SIDE).radius(4.0).pixels(pixels).image_filter(ImageFilter::Nearest).label("QR code")
}

fn note(s: &Prefs, f: &Failure, k: &Kit) -> El {
    row().w_full().px(12.0).py(12.0).child(parts::failure(s, f, k).grow(1.0))
}

const THROUGH_IT: &str = "This phone reaches this computer through phone access, so turn it off on the computer.";

fn phone(s: &Prefs, r: &RemoteAccess, k: &Kit) -> El {
    let on = r.enabled;
    let through = on && agenthail_ui::form::touch();
    let switch = parts::switch("phone-access", "Phone access", on, busy(s) || through, move |s| set_phone(s, !on), k);
    let saving = saving(s, "phone-access");
    let detail = if saving {
        if on { "Turning phone access off…".to_string() } else { "Turning phone access on…".to_string() }
    } else if through {
        THROUGH_IT.to_string()
    } else {
        r.detail()
    };
    let problem = r.problem().is_some() && !saving;
    let mut rows = vec![line("Phone access", (!problem).then_some(detail), switch, k)];
    if problem {
        rows.push(parts::problem(r.detail(), k));
    }
    section("", rows, None, k)
}

fn browser(s: &Prefs, r: &RemoteAccess, k: &Kit) -> El {
    let shown = s.dev.link_qr.as_ref().map(|(p, _)| p);
    let title = match shown {
        Some(_) => r.dns_name.clone().filter(|d| !d.is_empty()).unwrap_or_else(|| "Browser link".into()),
        None => "Browser link hidden".into(),
    };
    let copy_label = if s.dev.copied_until.is_some() { "Copied" } else { "Copy browser link" };
    let copy = parts::button(copy_label).control_size(ControlSize::Small).disabled(s.dev.linking.is_some() || busy(s)).on_press(|s: &mut Prefs| link(s, Use::Copy)).build(k).key("settings-browser-copy");
    let show_label = if shown.is_some() { "Hide QR code" } else { "Show QR code" };
    let showing = shown.is_some();
    let show = parts::button(show_label)
        .control_size(ControlSize::Small)
        .disabled(!showing && (s.dev.linking.is_some() || busy(s)))
        .on_press(move |s: &mut Prefs| if showing { hide_link(s) } else { link(s, Use::Show) })
        .build(k)
        .key("settings-browser-qr");
    let words = parts::lead(col().gap(8.0))
        .child(text(title).font(k.text(BODY)).color(theme::ink()).wrap())
        .child(text(BROWSER_LINK).font(k.text(META)).color(theme::ink2()).wrap())
        .child(parts::spread(row().gap(8.0).items_center().pt(2.0)).child(copy).child(show));
    let body = parts::spread(row().w_full().gap(12.0).items_start().px(16.0).py(12.0)).children(shown.map(qr)).child(words);
    section("Open in a browser", vec![body], None, k)
}

fn pair(s: &Prefs, enabled: bool, k: &Kit) -> El {
    let mut rows = Vec::new();
    if let Some((p, pixels)) = &s.dev.pairing {
        let cancel = parts::button("Cancel").control_size(ControlSize::Small).on_press(cancel).build(k).key("settings-pair-cancel");
        let words = parts::lead(col().gap(8.0))
            .child(text("Waiting for the iPhone").font(k.text(BODY)).color(theme::ink()))
            .child(text(format!("Scan with the iPhone's camera, or with Scan pairing code in Agenthail. {}", p.deadline(OffsetDateTime::now_utc()))).font(k.text(META)).color(theme::ink2()).wrap())
            .child(text(p.endpoint.clone()).font(k.text(META)).color(theme::ink2()).wrap())
            .children(s.dev.unchecked.clone().map(|u| text(u).font(k.text(META)).color(theme::fail()).wrap()))
            .child(row().pt(2.0).child(cancel));
        rows.push(parts::spread(row().w_full().gap(12.0).items_start().px(16.0).py(12.0)).children(pixels.as_ref().map(qr)).child(words));
    } else {
        let label = if s.dev.starting { "Starting…" } else { "Show pairing code" };
        let button = parts::button(label).control_size(ControlSize::Small).disabled(!enabled || s.dev.starting || s.dev.abandoned || busy(s) || s.client.is_none()).on_press(start).build(k).key("settings-pair");
        rows.push(row().w_full().px(16.0).py(12.0).child(button));
    }
    if let Some(n) = &s.dev.notice {
        rows.push(parts::words(n.clone(), k));
    }
    if let Some(f) = &s.dev.problem {
        rows.push(note(s, f, k));
    }
    section("Pair an iPhone", rows, None, k)
}

fn devices(s: &Prefs, k: &Kit) -> El {
    let rows = match &s.dev.list {
        None => vec![parts::words("Reading paired devices…", k)],
        Some(Err(f)) => vec![note(s, f, k)],
        Some(Ok(list)) if list.is_empty() => vec![parts::words("No devices are paired.", k)],
        Some(Ok(list)) => {
            let now = OffsetDateTime::now_utc();
            list.iter()
                .map(|d| {
                    let target = d.clone();
                    let revoke = parts::button("Revoke")
                        .skin_with(parts::danger)
                        .control_size(ControlSize::Small)
                        .disabled(busy(s))
                        .on_press(move |s: &mut Prefs| s.dev.revoking = Some(target.clone()))
                        .build(k)
                        .key(format!("settings-revoke-{}", d.id));
                    line(d.title(), Some(d.detail(now)), revoke, k)
                })
                .collect()
        }
    };
    section("Paired devices", rows, None, k)
}

fn own(s: &Prefs, k: &Kit) -> Option<El> {
    let d = s.dev.own.as_ref()?;
    Some(section("Paired devices", vec![line(d.title(), Some(d.detail(OffsetDateTime::now_utc())), el(), k).key("settings-own-device")], None, k))
}

fn confirm(s: &Prefs, layer: &mut Vec<El>, k: &Kit) {
    let Some(d) = &s.dev.revoking else { return };
    let close = |s: &mut Prefs| s.dev.revoking = None;
    let buttons = row()
        .w_full()
        .gap(8.0)
        .px(16.0)
        .py(12.0)
        .child(el().grow(1.0))
        .child(parts::button("Cancel").control_size(ControlSize::Small).on_press(close).build(k).key("revoke-cancel"))
        .child(
            parts::button("Disconnect")
                .skin_with(parts::danger)
                .control_size(ControlSize::Small)
                .disabled(busy(s))
                .on_press(revoke)
                .build(k)
                .key("revoke-confirm"),
        );
    let whose = if d.this { "this phone" } else { &d.name };
    let after = if d.this { "This phone signs out of this computer until you pair it again." } else { "It stops reaching this computer until you pair it again." };
    Dialog::new("revoke-device", format!("Disconnect {whose} from {}?", parts::here("this computer")))
        .description(parts::here(after))
        .open(true)
        .width(420.0)
        .on_close(close)
        .child(buttons)
        .build(k, layer);
}

fn host_row(s: &Prefs, h: &Host, k: &Kit) -> El {
    let (dot, words) = if h.healthy() { (theme::pass(), theme::ink2()) } else { (theme::fail(), theme::fail()) };
    let state = row().key("host-state").gap(6.0).items_center().child(el().size(7.0, 7.0).radius(3.5).fill(dot)).child(text(h.state_label()).font(k.text(BODY)).color(words));
    let mut c = col().w_full().gap(2.0).px(16.0).py(12.0).child(row().w_full().gap(16.0).items_center().child(parts::told(text(h.name.clone()).font(k.text(BODY)).color(theme::ink())).grow(1.0)).child(state.shrink_by(0.0)));
    if let Some(detail) = h.detail.clone().filter(|d| !d.is_empty()) {
        c = if agenthail_ui::form::touch() { c.children(super::overview::details(s, &format!("host-{}", h.id), &[detail], k)) } else { c.child(text(detail).font(k.text(META)).color(theme::ink2()).wrap()) };
    }
    if let Some(build) = &h.build {
        c = c.child(text(build.label()).font(k.text(META)).color(theme::ink2()));
    }
    if let Some(notice) = h.notice.clone().filter(|n| !n.is_empty()) {
        c = c.child(text(notice).font(k.text(META)).color(theme::fail()).wrap());
    }
    c
}

fn hosts(s: &Prefs, k: &Kit) -> Option<El> {
    let daemon = &s.base.as_ref()?.as_ref().ok()?.daemon;
    if daemon.host.is_none() && daemon.hosts.is_none() {
        return None;
    }
    let mut rows = Vec::new();
    if let Some(h) = &daemon.host {
        rows.push(parts::fact(if agenthail_ui::form::touch() { "Connected computer" } else { "This computer" }, h.name.clone(), k));
    }
    let paired = daemon.hosts.as_deref().unwrap_or_default();
    if paired.is_empty() {
        rows.push(parts::words(dev::no_hosts(agenthail_ui::form::touch()), k));
    }
    rows.extend(paired.iter().map(|h| host_row(s, h, k)));
    Some(section("Computers", rows, None, k))
}

pub fn page(s: &Prefs, layer: &mut Vec<El>, k: &Kit) -> El {
    let mut out = parts::page();
    if super::view_only(s) {
        return out.child(parts::elsewhere("Phone access, pairing codes and paired devices are", k)).children(own(s, k)).children(hosts(s, k));
    }
    if let Some(f) = s.notes.get(&Section::Devices) {
        out = out.child(parts::failure(s, f, k));
    }
    let remote = match &s.settings {
        None => {
            out = out.child(parts::reading("phone access", k));
            None
        }
        Some(Err(f)) => {
            out = out.child(parts::failure(s, f, k));
            None
        }
        Some(Ok(st)) => st.remote_access.as_ref(),
    };
    if let Some(r) = remote {
        out = out.child(phone(s, r, k));
        if r.enabled {
            out = out.child(browser(s, r, k));
        }
    }
    out = out.child(pair(s, remote.is_some_and(|r| r.enabled), k)).child(devices(s, k));
    if let Some(h) = hosts(s, k) {
        out = out.child(h);
    }
    confirm(s, layer, k);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use feed::prefs::Settings;

    fn prefs() -> Prefs {
        let mut s = super::super::init();
        s.client = Some(Client::new("http://127.0.0.1:9", "t"));
        s
    }

    fn pairing(id: &str, minutes: i64) -> Pairing {
        let at = OffsetDateTime::now_utc() + time::Duration::minutes(minutes);
        Pairing { id: id.into(), expires_at: at.format(&time::format_description::well_known::Rfc3339).unwrap(), pairing_url: "agenthail://pair?secret=s".into(), endpoint: "https://studio:7412".into() }
    }

    fn cancelled(s: &mut Prefs, said: bool, result: Result<Cancel, Failure>) {
        let attempt = s.dev.attempt;
        take(s, Got::Cancelled(said, attempt, result));
    }

    fn started(s: &mut Prefs, id: &str, minutes: i64) {
        start(s);
        take(s, Got::Started(s.dev.attempt, Ok(pairing(id, minutes))));
    }

    #[test]
    fn a_start_that_returns_after_cancel_shows_nothing() {
        let mut s = prefs();
        start(&mut s);
        let first = s.dev.attempt;
        cancel(&mut s);
        take(&mut s, Got::Started(first, Ok(pairing("p1", 5))));
        assert!(s.dev.pairing.is_none() && !s.dev.starting);
    }

    #[test]
    fn a_cancelled_check_neither_blocks_nor_ends_the_next_pairing() {
        let mut s = prefs();
        started(&mut s, "p1", 5);
        let old = s.dev.attempt;
        s.dev.checking = true;
        cancel(&mut s);
        assert!(!s.dev.checking);
        started(&mut s, "p2", 5);
        take(&mut s, Got::Status(old, Ok(PairingStatus { state: "expired".into(), device: None })));
        assert_eq!(s.dev.pairing.as_ref().map(|(p, _)| p.id.as_str()), Some("p2"));
        assert!(s.dev.next_check.is_some() && s.dev.expires.is_some());
    }

    #[test]
    fn a_refused_check_stops_pairing_and_says_why() {
        let mut s = prefs();
        started(&mut s, "p1", 5);
        let refused = Failure { denied: true, scope: "settings", ..Failure::new("refused") };
        let current = s.dev.attempt;
        take(&mut s, Got::Status(current, Err(refused)));
        assert!(s.dev.pairing.is_none());
        assert_eq!(s.dev.notice.as_deref(), Some(dev::STILL_WORKS));
        assert!(s.dev.problem.as_ref().is_some_and(|f| f.denied));
    }

    #[test]
    fn a_failed_check_keeps_waiting_and_pairing_ends_at_its_deadline() {
        let mut s = prefs();
        started(&mut s, "p1", 5);
        let current = s.dev.attempt;
        take(&mut s, Got::Status(current, Err(Failure::new("Agenthail timed out"))));
        assert!(s.dev.pairing.is_some() && s.dev.next_check.is_some());
        assert_eq!(s.dev.unchecked.as_deref(), Some(dev::unchecked("Agenthail timed out").as_str()));
        take(&mut s, Got::Status(current, Ok(PairingStatus { state: "pending".into(), device: None })));
        assert!(s.dev.unchecked.is_none(), "a check that answers clears the warning");
        take(&mut s, Got::Status(current, Err(Failure::new("Agenthail timed out"))));
        assert!(!expire(&mut s, Instant::now()));
        assert!(expire(&mut s, Instant::now() + Duration::from_secs(301)));
        assert!(s.dev.pairing.is_none());
        assert_eq!(s.dev.notice.as_deref(), Some(dev::EXPIRED));
    }

    #[test]
    fn a_phone_that_pairs_just_before_the_deadline_is_reported_paired() {
        let mut s = prefs();
        started(&mut s, "p1", 5);
        assert!(expire(&mut s, Instant::now() + Duration::from_secs(301)));
        assert_eq!(s.dev.notice.as_deref(), Some(dev::EXPIRED));
        let last = s.dev.attempt;
        take(&mut s, Got::Status(last, Ok(PairingStatus { state: "paired".into(), device: Some(dev::PairedName { name: "Ada's iPhone".into() }) })));
        assert_eq!(s.dev.notice.as_deref(), Some("Paired Ada's iPhone."));
        assert!(s.dev.pairing.is_none());
        take(&mut s, Got::Status(last, Ok(PairingStatus { state: "expired".into(), device: None })));
        assert_eq!(s.dev.notice.as_deref(), Some("Paired Ada's iPhone."));
        start(&mut s);
        take(&mut s, Got::Status(last, Ok(PairingStatus { state: "paired".into(), device: None })));
        assert_eq!(s.dev.notice, None);
    }

    #[test]
    fn a_pending_reply_read_after_the_deadline_leaves_the_end_to_the_final_check() {
        let mut s = prefs();
        started(&mut s, "p1", 5);
        let current = s.dev.attempt;
        s.dev.expires = Some(Instant::now() - Duration::from_secs(1));
        take(&mut s, Got::Status(current, Ok(PairingStatus { state: "pending".into(), device: None })));
        assert!(s.dev.pairing.is_some() && s.dev.notice.is_none());
        take(&mut s, Got::Status(current, Err(Failure::new("timed out"))));
        assert!(s.dev.pairing.is_some());
        assert!(expire(&mut s, Instant::now()));
        let last = s.dev.attempt;
        take(&mut s, Got::Status(last, Ok(PairingStatus { state: "paired".into(), device: Some(dev::PairedName { name: "Ada's iPhone".into() }) })));
        assert_eq!(s.dev.notice.as_deref(), Some("Paired Ada's iPhone."));
    }

    #[test]
    fn a_paired_reply_already_on_its_way_at_the_deadline_still_counts() {
        let mut s = prefs();
        started(&mut s, "p1", 5);
        let inflight = s.dev.attempt;
        s.dev.checking = true;
        assert!(expire(&mut s, Instant::now() + Duration::from_secs(301)));
        take(&mut s, Got::Status(inflight, Ok(PairingStatus { state: "paired".into(), device: Some(dev::PairedName { name: "Ada's iPhone".into() }) })));
        assert_eq!(s.dev.notice.as_deref(), Some("Paired Ada's iPhone."));
        take(&mut s, Got::Status(inflight, Err(Failure::new("timed out"))));
        assert_eq!(s.dev.notice.as_deref(), Some("Paired Ada's iPhone."));
    }

    #[test]
    fn the_daemon_saying_expired_ends_pairing() {
        let mut s = prefs();
        started(&mut s, "p1", 5);
        let current = s.dev.attempt;
        take(&mut s, Got::Status(current, Ok(PairingStatus { state: "expired".into(), device: None })));
        assert!(s.dev.pairing.is_none());
        assert_eq!(s.dev.notice.as_deref(), Some(dev::EXPIRED));
    }

    #[test]
    fn a_paired_phone_ends_pairing_with_its_name() {
        let mut s = prefs();
        started(&mut s, "p1", 5);
        let current = s.dev.attempt;
        take(&mut s, Got::Status(current, Ok(PairingStatus { state: "paired".into(), device: Some(dev::PairedName { name: "Ada's iPhone".into() }) })));
        assert!(s.dev.pairing.is_none());
        assert_eq!(s.dev.notice.as_deref(), Some("Paired Ada's iPhone."));
    }

    #[test]
    fn nothing_starts_while_a_setting_saves() {
        let mut s = prefs();
        s.writing = Some("phone-access".into());
        start(&mut s);
        link(&mut s, Use::Copy);
        assert!(!s.dev.starting && s.dev.linking.is_none());
    }

    #[test]
    fn turning_phone_access_off_drops_the_code_and_the_browser_link() {
        let mut s = prefs();
        started(&mut s, "p1", 5);
        link(&mut s, Use::Show);
        let shown = s.dev.link_attempt;
        set_phone(&mut s, false);
        assert!(s.dev.pairing.is_none() && s.dev.linking.is_none());
        take(&mut s, Got::Link(shown, Use::Show, Ok("https://studio/login?t=1".into())));
        assert!(s.dev.link_qr.is_none());
        assert!(saving(&s, "phone-access"));
    }

    #[test]
    fn a_copy_still_out_when_phone_access_goes_off_never_reaches_the_clipboard() {
        let mut s = prefs();
        link(&mut s, Use::Copy);
        let pending = s.dev.link_attempt;
        set_phone(&mut s, false);
        take(&mut s, Got::Link(pending, Use::Copy, Ok("https://studio/login?t=1".into())));
        assert!(s.dev.copy.is_none() && s.dev.copied_until.is_none());
    }

    #[test]
    fn phone_access_turned_off_elsewhere_ends_pairing_and_drops_links() {
        let mut s = prefs();
        let access = |on: bool| Settings { remote_access: Some(RemoteAccess { enabled: on, ..Default::default() }), ..Default::default() };
        s.settings = Some(Ok(access(true)));
        started(&mut s, "p1", 5);
        link(&mut s, Use::Show);
        let shown = s.dev.link_attempt;
        take(&mut s, Got::Link(shown, Use::Show, Ok("https://studio/login?t=1".into())));
        settled(&mut s);
        assert!(s.dev.pairing.is_some() && s.dev.link_qr.is_some());
        link(&mut s, Use::Copy);
        let pending = s.dev.link_attempt;
        s.settings = Some(Ok(access(false)));
        settled(&mut s);
        assert!(s.dev.pairing.is_none() && s.dev.link_qr.is_none());
        take(&mut s, Got::Link(pending, Use::Copy, Ok("https://studio/login?t=2".into())));
        s.settings = Some(Ok(access(true)));
        settled(&mut s);
        assert!(s.dev.link_qr.is_none() && s.dev.copy.is_none());
    }

    #[test]
    fn a_shown_link_hides_and_a_late_one_never_appears() {
        let mut s = prefs();
        link(&mut s, Use::Show);
        let current = s.dev.link_attempt;
        take(&mut s, Got::Link(current, Use::Show, Ok("https://studio/login?t=1".into())));
        assert!(s.dev.link_qr.is_some());
        hide_link(&mut s);
        assert!(s.dev.link_qr.is_none());
        link(&mut s, Use::Show);
        let late = s.dev.link_attempt;
        hide_link(&mut s);
        take(&mut s, Got::Link(late, Use::Show, Ok("https://studio/login?t=2".into())));
        assert!(s.dev.link_qr.is_none());
    }

    #[test]
    fn cancel_ends_the_shown_code_on_the_daemon_and_a_late_start_is_ended_too() {
        let mut s = prefs();
        started(&mut s, "p1", 5);
        let before = s.in_flight;
        cancel(&mut s);
        assert!(s.dev.pairing.is_none());
        assert_eq!(s.in_flight, before + 1);
        start(&mut s);
        let late = s.dev.attempt;
        cancel(&mut s);
        let quiet = s.in_flight;
        take(&mut s, Got::Started(late, Ok(pairing("p2", 5))));
        assert!(s.dev.pairing.is_none());
        assert_eq!(s.in_flight, quiet + 1);
        take(&mut s, Got::Started(late, Err(Failure::new("refused"))));
        assert_eq!(s.in_flight, quiet + 1);
    }

    #[test]
    fn a_new_code_waits_for_an_abandoned_start_so_it_cannot_replace_the_new_one() {
        let mut s = prefs();
        start(&mut s);
        let abandoned = s.dev.attempt;
        cancel(&mut s);
        start(&mut s);
        assert!(!s.dev.starting && s.dev.attempt == abandoned + 1, "no second start while the first is still out");
        take(&mut s, Got::Started(abandoned, Ok(pairing("p1", 5))));
        assert!(s.dev.pairing.is_none());
        started(&mut s, "p2", 5);
        assert_eq!(s.dev.pairing.as_ref().map(|(p, _)| p.id.as_str()), Some("p2"));
    }

    #[test]
    fn leaving_the_page_after_cancel_keeps_the_cancels_answer() {
        let mut s = prefs();
        s.tab = super::super::signin::TAB;
        s.signin.page = 0;
        started(&mut s, "p1", 5);
        cancel(&mut s);
        let sent = s.dev.attempt;
        super::super::signin::show(&mut s);
        assert_eq!(s.dev.attempt, sent, "nothing left to end, so nothing changes");
        take(&mut s, Got::Cancelled(true, sent, Err(Failure::new("The pairing code wasn't cancelled and still works until it expires: locked"))));
        assert!(s.dev.problem.as_ref().is_some_and(|f| f.message.ends_with("locked")));
    }

    #[test]
    fn a_late_cancel_reply_leaves_a_newer_codes_result_alone() {
        let mut s = prefs();
        started(&mut s, "p1", 5);
        cancel(&mut s);
        let then = s.dev.attempt;
        started(&mut s, "p2", 5);
        let current = s.dev.attempt;
        take(&mut s, Got::Status(current, Ok(PairingStatus { state: "paired".into(), device: Some(dev::PairedName { name: "Ada's iPhone".into() }) })));
        take(&mut s, Got::Cancelled(true, then, Ok(Cancel::AlreadyEnded)));
        take(&mut s, Got::Cancelled(true, then, Err(Failure::new("locked"))));
        assert_eq!(s.dev.notice.as_deref(), Some("Paired Ada's iPhone."));
        assert!(s.dev.problem.is_none());
    }

    #[test]
    fn a_late_cancel_reply_leaves_a_newer_code_alone() {
        let mut s = prefs();
        started(&mut s, "p1", 5);
        cancel(&mut s);
        started(&mut s, "p2", 5);
        cancelled(&mut s, true, Ok(Cancel::AlreadyEnded));
        cancelled(&mut s, true, Err(Failure::new("The pairing code wasn't cancelled and still works until it expires: locked")));
        assert!(s.dev.notice.is_none() && s.dev.problem.is_none());
        assert_eq!(s.dev.pairing.as_ref().map(|(p, _)| p.id.as_str()), Some("p2"));
        cancel(&mut s);
        start(&mut s);
        cancelled(&mut s, true, Ok(Cancel::AlreadyEnded));
        assert!(s.dev.notice.is_none(), "a code being made is newer than the cancel");
    }

    #[test]
    fn a_code_the_daemon_ended_is_not_cancelled_again() {
        let mut s = prefs();
        started(&mut s, "p1", 5);
        let before = s.in_flight;
        let current = s.dev.attempt;
        take(&mut s, Got::Status(current, Ok(PairingStatus { state: "cancelled".into(), device: None })));
        assert!(s.dev.pairing.is_none());
        assert_eq!(s.dev.notice.as_deref(), Some(dev::CANCELLED));
        assert_eq!(s.in_flight, before);
    }

    #[test]
    fn leaving_the_devices_page_or_closing_settings_ends_the_code() {
        let mut s = prefs();
        s.tab = super::super::signin::TAB;
        s.signin.page = 0;
        started(&mut s, "p1", 5);
        super::super::signin::show(&mut s);
        assert!(s.dev.pairing.is_none());
        s.signin.page = 0;
        started(&mut s, "p2", 5);
        let was = shown(&s);
        s.tab = 0;
        left(&mut s, was);
        assert!(s.dev.pairing.is_none());
        started(&mut s, "p3", 5);
        left(&mut s, false);
        assert!(s.dev.pairing.is_some());
    }

    #[test]
    fn an_ended_cancel_says_so_plainly_and_a_failed_one_says_the_code_still_works() {
        let mut s = prefs();
        cancelled(&mut s, true, Ok(Cancel::AlreadyEnded));
        assert_eq!(s.dev.notice.as_deref(), Some(dev::ALREADY_ENDED));
        cancelled(&mut s, true, Ok(Cancel::Ended));
        assert_eq!(s.dev.notice, None);
        let before = s.in_flight;
        cancelled(&mut s, true, Ok(Cancel::AlreadyUsed));
        assert_eq!(s.dev.notice.as_deref(), Some(dev::ALREADY_USED));
        assert_eq!(s.in_flight, before + 1);
        cancelled(&mut s, false, Ok(Cancel::AlreadyEnded));
        assert_eq!(s.dev.notice.as_deref(), Some(dev::ALREADY_USED));
        cancelled(&mut s, false, Err(Failure::new("The pairing code wasn't cancelled and still works until it expires: locked")));
        assert!(s.dev.problem.as_ref().is_some_and(|f| f.message.ends_with("locked")));
        let refused = Failure { denied: true, scope: "settings", ..Failure::new("refused") };
        cancelled(&mut s, true, Err(refused));
        assert_eq!(s.dev.notice.as_deref(), Some(dev::STILL_WORKS), "the permission explanation replaces the problem, so the code's state is its own line");
        assert!(s.dev.problem.as_ref().is_some_and(|f| f.denied));
    }

    #[test]
    fn revoke_writes_only_after_the_confirm() {
        let mut s = prefs();
        revoke(&mut s);
        assert!(s.writing.is_none());
        s.dev.revoking = Some(Device { id: "d1".into(), name: "Sam's iPhone".into(), ..Default::default() });
        revoke(&mut s);
        assert!(s.dev.revoking.is_none() && saving(&s, "revoke-d1"));
    }
}
