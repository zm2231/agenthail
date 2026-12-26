use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use feed::extensions::WebSession;
use feed::wake::Sender;
use rune::NativeView;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use agenthail_ui::wake::channel;

use crate::shell::beside::Slide;

const RENEW_BEFORE: time::Duration = time::Duration::hours(1);
const RENEW_RETRY: Duration = Duration::from_secs(60);
const CHECK_RETRY: Duration = Duration::from_secs(60);
const SLOW: Duration = Duration::from_secs(10);
const KEPT: usize = 6;
const UNREACHED: Duration = Duration::from_secs(20);

#[cfg_attr(not(target_vendor = "apple"), allow(dead_code))]
enum Load {
    Started(String),
    Finished(String),
}

#[derive(Clone, Debug, PartialEq)]
enum Cookie {
    Unset,
    Setting(u64, String, Instant),
    Set(String),
}

impl Cookie {
    fn forget(&mut self) {
        match self {
            Cookie::Setting(_, value, _) => value.clear(),
            _ => *self = Cookie::Unset,
        }
    }
}

trait Surface {
    fn hand(&self, cookie: &WebSession, page: &str, done: Box<dyn Fn()>) -> Result<(), String>;
    fn load(&self, url: &str) -> Result<(), String>;
    fn slide(&self, by: Slide);
}

type Make = Box<dyn Fn(&NativeView, &str, Sender<Load>, Sender<String>) -> Result<Option<Box<dyn Surface>>, String>>;

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    SigningIn,
    Loading,
    Shown,
    Failed(String),
}

struct Page {
    url: String,
    slot: Option<NativeView>,
    view: Option<Box<dyn Surface>>,
    phase: Phase,
    cookie: Cookie,
    handed: u64,
    opened: bool,
    ready: bool,
    committed: bool,
    arrived: bool,
    loading_since: Option<Instant>,
    slow_shown: bool,
    left: Option<String>,
    returning: bool,
    queued: VecDeque<String>,
    loads: (Sender<Load>, Receiver<Load>),
    follow: (Sender<String>, Receiver<String>),
    taken: (Sender<u64>, Receiver<u64>),
}

impl Page {
    fn new(url: &str) -> Page {
        Page {
            url: url.to_string(),
            slot: None,
            view: None,
            phase: Phase::Loading,
            cookie: Cookie::Unset,
            handed: 0,
            opened: false,
            ready: false,
            committed: false,
            arrived: false,
            loading_since: None,
            slow_shown: false,
            left: None,
            returning: false,
            queued: VecDeque::new(),
            loads: channel(),
            follow: channel(),
            taken: channel(),
        }
    }

    fn slow(&self) -> bool {
        self.loading_since.is_some_and(|at| agenthail_ui::wake::due_after(at, SLOW))
    }

    fn reopen(&mut self) {
        self.opened = false;
        self.ready = false;
        self.committed = false;
        self.arrived = false;
        self.loading_since = None;
        self.left = None;
        self.returning = false;
        self.queued.clear();
        self.phase = Phase::Loading;
    }

    fn take_loads(&mut self) -> bool {
        let mut changed = false;
        while let Ok(load) = self.loads.1.try_recv() {
            if !self.opened {
                continue;
            }
            let home = |url: &str| feed::extensions::same_origin(url, &self.url);
            match load {
                Load::Started(url) if !self.arrived && !home(&url) => {}
                Load::Started(url) if leaves(&url, &self.url) => {
                    self.left = Some(url);
                    self.committed = false;
                    self.ready = false;
                    changed = true;
                }
                Load::Started(_) => {
                    self.committed = true;
                    self.arrived = true;
                    self.loading_since = Some(Instant::now());
                }
                Load::Finished(url) if self.committed && self.left.is_none() && home(&url) => {
                    self.loading_since = None;
                    if self.phase == Phase::Loading {
                        self.phase = Phase::Shown;
                        self.ready = true;
                    }
                    changed = true;
                }
                Load::Finished(_) => {}
            }
        }
        changed
    }

    fn take_cookies(&mut self) -> bool {
        let mut changed = false;
        while let Ok(handed) = self.taken.1.try_recv() {
            if let Cookie::Setting(at, value, _) = &self.cookie
                && *at == handed
            {
                self.cookie = Cookie::Set(value.clone());
                changed = true;
            }
        }
        changed
    }

    fn timeouts(&mut self) -> bool {
        let mut changed = false;
        let waited = UNREACHED.as_secs();
        if let Cookie::Setting(_, _, since) = self.cookie
            && !matches!(self.phase, Phase::Failed(_))
            && agenthail_ui::wake::due_after(since, UNREACHED)
        {
            self.phase = Phase::Failed(format!("The page's sign-in wasn't stored in {waited} seconds. Reload to try again."));
            self.cookie = Cookie::Unset;
            self.loading_since = None;
            changed = true;
        }
        if !self.arrived && self.phase == Phase::Loading && self.loading_since.is_some_and(|at| agenthail_ui::wake::due_after(at, UNREACHED)) {
            self.phase = Phase::Failed(format!("Nothing came back from the page in {waited} seconds. Check that it is serving, then Reload."));
            self.loading_since = None;
            changed = true;
        }
        if self.slow() != self.slow_shown {
            self.slow_shown = self.slow();
            changed = true;
        }
        changed
    }

    fn show(&mut self, cookie: &WebSession, may_open: bool, make: &Make) -> Result<bool, String> {
        if self.view.is_none() {
            let Some(slot) = self.slot.as_ref() else { return Ok(false) };
            if !may_open {
                return Ok(false);
            }
            let Some(view) = make(slot, &self.url, self.loads.0.clone(), self.follow.0.clone())? else { return Ok(false) };
            self.view = Some(view);
        }
        let Some(view) = &self.view else { return Ok(false) };
        if !matches!(self.cookie, Cookie::Setting(..)) && self.cookie != Cookie::Set(cookie.value.clone()) {
            let (handed, taken) = (self.handed + 1, self.taken.0.clone());
            view.hand(cookie, &self.url, Box::new(move || taken.send(handed).unwrap_or(())))?;
            self.handed = handed;
            self.cookie = Cookie::Setting(handed, cookie.value.clone(), Instant::now());
        }
        if let Some(url) = self.left.take() {
            crate::open_link(&url);
            self.returning = true;
            self.ready = false;
            self.committed = false;
            self.arrived = false;
            self.phase = Phase::Loading;
            self.loading_since = None;
        }
        while let Ok(url) = self.follow.1.try_recv() {
            if self.opened {
                self.queued.push_back(url);
            }
        }
        if self.cookie != Cookie::Set(cookie.value.clone()) {
            return Ok(false);
        }
        if self.returning {
            self.returning = false;
            view.load(&self.url)?;
            self.loading_since = Some(Instant::now());
        }
        while let Some(url) = self.queued.pop_front() {
            view.load(&url)?;
        }
        if !self.opened {
            if !may_open {
                return Ok(false);
            }
            view.load(&self.url)?;
            self.opened = true;
            self.ready = false;
            self.committed = false;
            self.arrived = false;
            self.loading_since = Some(Instant::now());
            self.phase = Phase::Loading;
            return Ok(true);
        }
        Ok(false)
    }
}

pub struct Web {
    pages: HashMap<String, Page>,
    recent: Vec<String>,
    current: Option<String>,
    failure: Option<String>,
    cookie: Option<WebSession>,
    signing: bool,
    renew_at: Option<Instant>,
    checking: bool,
    opening: bool,
    checked_at: Option<Instant>,
    unclear: bool,
    verified: Option<(String, Option<String>)>,
    remint: bool,
    make: Make,
}

impl Web {
    pub fn new() -> Web {
        Web { pages: HashMap::new(), recent: Vec::new(), current: None, failure: None, cookie: None, signing: false, renew_at: None, checking: false, opening: false, checked_at: None, unclear: false, verified: None, remint: false, make: Box::new(build) }
    }

    fn page(&self) -> Option<&Page> {
        self.current.as_ref().and_then(|url| self.pages.get(url))
    }

    pub fn phase(&self) -> Phase {
        if let Some(failure) = &self.failure {
            return Phase::Failed(failure.clone());
        }
        match self.page() {
            Some(page) if page.opened || matches!(page.phase, Phase::Failed(_)) => page.phase.clone(),
            _ if self.cookie.is_none() || self.signing => Phase::SigningIn,
            _ => Phase::Loading,
        }
    }

    pub fn slot(&self) -> Option<&NativeView> {
        self.page().and_then(|p| p.slot.as_ref())
    }

    pub fn slot_for(&self, url: &str) -> Option<&NativeView> {
        self.pages.get(url).and_then(|p| p.slot.as_ref())
    }

    pub fn slide(&self, by: Slide) {
        if let Some(view) = self.page().filter(|p| p.ready).and_then(|p| p.view.as_ref()) {
            view.slide(by);
        }
    }

    pub fn slow(&self) -> bool {
        !self.failed() && self.page().is_some_and(Page::slow)
    }

    pub fn shows(&self, want: &str) -> bool {
        self.pages.get(want).is_some_and(|page| page.view.is_none() || page.ready)
    }

    fn failed(&self) -> bool {
        matches!(self.phase(), Phase::Failed(_))
    }

    pub fn sign_in_due(&mut self, now: OffsetDateTime) -> bool {
        let waiting = self.renew_at.is_some_and(|at| !agenthail_ui::wake::due(at));
        let renew = self.cookie.as_ref().is_none_or(|c| expiring(c, now));
        if !renew && let Some(at) = self.cookie.as_ref().and_then(|c| OffsetDateTime::parse(&c.expires_at, &Rfc3339).ok()) {
            agenthail_ui::wake::when(at - RENEW_BEFORE);
        }
        let due = self.failure.is_none() && !self.signing && !waiting && (self.remint || renew);
        self.signing |= due;
        due
    }

    pub fn signed(&mut self, result: Result<WebSession, String>, now: OffsetDateTime) {
        self.signing = false;
        match result {
            Ok(cookie) => {
                self.verified = Some((cookie.value.clone(), None));
                self.remint = false;
                self.checked_at = Some(Instant::now());
                self.cookie = Some(cookie);
                self.renew_at = None;
            }
            Err(_) if self.cookie.as_ref().is_some_and(|c| !expired(c, now)) => self.renew_at = Some(Instant::now() + RENEW_RETRY),
            Err(error) => self.failure = Some(format!("Couldn't sign in to the page: {error}")),
        }
    }

    fn verified_for(&self, value: &str, page: &str) -> bool {
        self.verified.as_ref().is_some_and(|(v, p)| v == value && p.as_deref().is_none_or(|p| p == page))
    }

    pub fn recheck(&mut self) {
        if !self.unclear {
            self.checked_at = None;
        }
    }

    pub fn check_due(&mut self, want: Option<&str>) -> Option<(String, WebSession)> {
        let want = want?;
        if self.failed() || self.signing || self.checking {
            return None;
        }
        let cookie = self.cookie.clone()?;
        let opening = !self.pages.get(want).is_some_and(|p| p.opened) && !self.verified_for(&cookie.value, want);
        if self.checked_at.is_some_and(|at| if self.unclear { !agenthail_ui::wake::due_after(at, CHECK_RETRY) } else { !opening }) {
            return None;
        }
        self.checking = true;
        self.opening = opening;
        self.checked_at = Some(Instant::now());
        Some((want.to_string(), cookie))
    }

    pub fn checked(&mut self, page: &str, value: &str, known: Result<bool, String>) {
        self.checking = false;
        if self.cookie.as_ref().is_none_or(|c| c.value != value) {
            return;
        }
        self.unclear = known.is_err();
        if self.unclear {
            self.checked_at = Some(Instant::now());
        }
        match known {
            Ok(true) => self.verified = Some((value.to_string(), Some(page.to_string()))),
            Ok(false) => {
                self.cookie = None;
                self.renew_at = None;
                self.verified = None;
                self.pages.values_mut().for_each(Page::reopen);
            }
            Err(_) if self.opening => self.remint = true,
            Err(_) => {}
        }
    }

    #[cfg(test)]
    pub fn fail_for_test(&mut self, why: &str) {
        self.failure = Some(why.into());
    }

    pub fn retry(&mut self, url: &str) {
        if self.failure.is_some() {
            self.reload();
        }
        if let Some(page) = self.pages.get_mut(url).filter(|p| matches!(p.phase, Phase::Failed(_))) {
            page.reopen();
        }
    }

    pub fn reload(&mut self) {
        self.failure = None;
        self.cookie = None;
        self.renew_at = None;
        self.verified = None;
        self.remint = false;
        if let Some(page) = self.current.as_ref().and_then(|url| self.pages.get_mut(url)) {
            page.reopen();
        }
    }

    pub fn pump(&mut self, want: Option<&str>) -> bool {
        let mut changed = self.open_wanted(want);
        for page in self.pages.values_mut() {
            changed |= page.timeouts();
        }
        changed
    }

    fn open_wanted(&mut self, want: Option<&str>) -> bool {
        let mut changed = false;
        for page in self.pages.values_mut() {
            changed |= page.take_cookies();
            changed |= page.take_loads();
            if !page.opened && want != Some(page.url.as_str()) {
                page.loading_since = None;
            }
        }
        self.current = want.map(str::to_string);
        let Some(want) = want else { return changed };
        self.recent.retain(|u| u != want);
        self.recent.push(want.to_string());
        if !self.pages.contains_key(want) {
            self.pages.insert(want.to_string(), Page::new(want));
            while self.recent.len() > KEPT {
                let old = self.recent.remove(0);
                self.pages.remove(&old);
            }
        }
        if self.failure.is_some() {
            return changed;
        }
        let cookie = self.cookie.clone();
        let may_open = cookie.as_ref().is_some_and(|c| !self.checking && self.verified_for(&c.value, want));
        let Some(page) = self.pages.get_mut(want) else { return changed };
        if matches!(page.phase, Phase::Failed(_)) {
            return changed;
        }
        if page.slot.is_none() {
            page.slot = Some(NativeView::new());
            return true;
        }
        let Some(cookie) = cookie else { return changed };
        if may_open && !page.opened && page.loading_since.is_none() {
            page.loading_since = Some(Instant::now());
        }
        let was_open = page.opened;
        match page.show(&cookie, may_open, &self.make) {
            Ok(moved) => changed |= moved,
            Err(error) => {
                page.phase = Phase::Failed(error);
                changed = true;
            }
        }
        if !was_open && page.opened {
            self.verified = None;
        }
        changed
    }
}

pub struct Webs {
    host: String,
    now: Web,
    others: HashMap<String, Web>,
}

impl Webs {
    pub fn new() -> Webs {
        Webs { host: "local".into(), now: Web::new(), others: HashMap::new() }
    }

    pub fn turn(&mut self, host: &str) {
        if self.host == host {
            return;
        }
        let next = self.others.remove(host).unwrap_or_else(Web::new);
        let left = std::mem::replace(&mut self.host, host.to_string());
        self.others.insert(left, std::mem::replace(&mut self.now, next));
        self.now.pages.values_mut().for_each(|page| page.cookie.forget());
    }

    pub fn of(&mut self, host: &str) -> Option<&mut Web> {
        if self.host == host { Some(&mut self.now) } else { self.others.get_mut(host) }
    }
}

impl std::ops::Deref for Webs {
    type Target = Web;
    fn deref(&self) -> &Web {
        &self.now
    }
}

impl std::ops::DerefMut for Webs {
    fn deref_mut(&mut self) -> &mut Web {
        &mut self.now
    }
}

fn leaves(url: &str, page: &str) -> bool {
    (url.starts_with("http://") || url.starts_with("https://")) && !feed::extensions::same_origin(url, page)
}

fn expired(cookie: &WebSession, now: OffsetDateTime) -> bool {
    OffsetDateTime::parse(&cookie.expires_at, &Rfc3339).map_or(true, |at| at <= now)
}

fn expiring(cookie: &WebSession, now: OffsetDateTime) -> bool {
    OffsetDateTime::parse(&cookie.expires_at, &Rfc3339).map_or(true, |at| at - now < RENEW_BEFORE)
}

#[cfg(target_vendor = "apple")]
impl Surface for wry::WebView {
    fn hand(&self, cookie: &WebSession, page: &str, done: Box<dyn Fn()>) -> Result<(), String> {
        let cookie = feed::extensions::page_cookie(cookie, page).ok_or_else(|| format!("{page} has no host"))?;
        crate::cookie_store::set(self, &cookie, done).map_err(|e| format!("Couldn't hand the page its sign-in: {e}"))
    }

    fn load(&self, url: &str) -> Result<(), String> {
        self.load_url(url).map_err(|e| format!("Couldn't open {url}: {e}"))
    }

    fn slide(&self, by: Slide) {
        slide(self, by);
    }
}

#[cfg(target_vendor = "apple")]
pub(crate) fn slide(view: &wry::WebView, by: Slide) {
    #[cfg(target_os = "ios")]
    if matches!(by, Slide::Down(_)) {
        crate::device::coast::stop(view);
    }
    let _ = view.evaluate_script(&by.script());
}

#[cfg(not(target_vendor = "apple"))]
fn build(_slot: &NativeView, _page: &str, _loads: Sender<Load>, _follow: Sender<String>) -> Result<Option<Box<dyn Surface>>, String> {
    Err("Pages open in the Mac app.".into())
}

#[cfg(target_vendor = "apple")]
const OUTSIDE_LINKS: &str = r#"document.addEventListener("click", (event) => {
  const link = event.target instanceof Element ? event.target.closest("a[href]") : null;
  if (!link || event.defaultPrevented || !["", "_self", "_top", "_parent"].includes(link.target)) return;
  const url = new URL(link.href, location.href);
  if ((url.protocol === "http:" || url.protocol === "https:") && url.origin !== location.origin) {
    event.preventDefault();
    window.open(url.href, "_blank");
  }
}, true);"#;

#[cfg(target_vendor = "apple")]
fn build(slot: &NativeView, page: &str, loads: Sender<Load>, follow: Sender<String>) -> Result<Option<Box<dyn Surface>>, String> {
    use feed::extensions::{Navigation, navigation};
    if !crate::device::in_window(slot) {
        return Ok(None);
    }
    let (home, opener) = (page.to_string(), page.to_string());
    let view = wry::WebViewBuilder::new()
        .with_focused(false)
        .with_initialization_script_for_main_only(OUTSIDE_LINKS, true)
        .with_navigation_handler(move |url| navigation(&url, &home) != Navigation::Refuse)
        .with_new_window_req_handler(move |url, _| {
            match navigation(&url, &opener) {
                Navigation::Allow => {
                    let _ = follow.send(url);
                }
                Navigation::Elsewhere => crate::open_link(&url),
                Navigation::Refuse => {}
            }
            wry::NewWindowResponse::Deny
        })
        .with_on_page_load_handler(move |event, url| {
            let _ = loads.send(match event {
                wry::PageLoadEvent::Started => Load::Started(url),
                wry::PageLoadEvent::Finished => Load::Finished(url),
            });
        })
        .build_as_child(slot)
        .map_err(|e| format!("No web view: {e}"))?;
    Ok(Some(Box::new(view)))
}

#[cfg(test)]
#[path = "web_tests.rs"]
pub(crate) mod tests;
