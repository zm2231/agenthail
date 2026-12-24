use feed::catalog::Client;
use feed::computers;
use feed::create::Host;
use feed::extensions::Entry;

use crate::App;
use crate::over::extensions::Done;
use crate::web::{Web, Webs};

#[derive(Clone, Copy)]
pub enum Which {
    Screen(crate::transcript::Spot),
    Panel(crate::ui::window::Id),
}

pub(super) fn own(key: &str) -> Option<Client> {
    computers::with(|b| b.get(key).cloned()).flatten().filter(|_| key != "local").map(|c| c.client())
}

pub(super) fn serving(s: &App, key: &str) -> Option<Client> {
    own(key).or_else(|| s.hosts.client().cloned())
}

pub(super) fn with_own(mut hosts: Vec<Host>) -> Vec<Host> {
    let at = computers::current().map(|c| c.host_id);
    for computer in computers::with(|b| b.all().to_vec()).unwrap_or_default() {
        if Some(&computer.host_id) != at.as_ref() && !hosts.iter().any(|h| h.id == computer.host_id) {
            hosts.push(Host { id: computer.host_id, name: computer.host_name, state: "connected".into() });
        }
    }
    hosts
}

pub(super) fn web(s: &mut App, which: Which) -> &mut Webs {
    match which {
        Which::Screen(_) => &mut s.chat_mut().web,
        Which::Panel(_) => &mut s.panel_web,
    }
}

pub(super) fn in_web(s: &mut App, which: Which, host: &str, f: impl FnOnce(&mut Web)) {
    match which {
        Which::Screen((w, pane)) if crate::ui::window::alive(s, w) => crate::ui::window::within(s, w, |s| {
            crate::ui::chat_pane::within(s, pane, |s| s.chat_mut().web.of(host).map(f));
        }),
        Which::Panel(w) if crate::ui::window::alive(s, w) => crate::ui::window::within(s, w, |s| {
            s.panel_web.of(host).map(f);
        }),
        Which::Screen(_) | Which::Panel(_) => {}
    }
}

pub(super) fn address(entry: Entry) -> Option<(String, String)> {
    entry.url.map(|url| (entry.host_id, url))
}

pub(super) fn drive(s: &mut App, which: Which, want: Option<(String, String)>) -> bool {
    let (host, want) = want.unzip();
    if let Some(host) = &host {
        web(s, which).turn(host);
    }
    let host = host.unwrap_or_default();
    if want.is_some()
        && let Some(client) = serving(s, &host)
        && web(s, which).sign_in_due(time::OffsetDateTime::now_utc())
    {
        let (tx, host) = (s.ov.ext.tx.clone(), host.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Done::Signed(which, host, client.web_session().map_err(|e| e.message)));
        });
    }
    if let Some((page, cookie)) = web(s, which).check_due(want.as_deref()) {
        let tx = s.ov.ext.tx.clone();
        std::thread::spawn(move || {
            let known = feed::extensions::session_known(&page, &cookie);
            let _ = tx.send(Done::Checked(which, host, page, cookie.value, known));
        });
    }
    web(s, which).pump(want.as_deref())
}
