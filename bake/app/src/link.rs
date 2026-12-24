use agenthail_ui::nav::{Event, Link, Panel, Route, State, Want};
use feed::search::Command;
use rune::Tx;

use crate::{App, Bg};

const RELEASE: bool = matches!(env!("AGENTHAIL_RELEASE").as_bytes(), b"true");
pub const SCHEME: &str = if RELEASE { "agenthail" } else { "agenthail-bake" };
pub const INSTANCE: &str = if RELEASE { "com.agenthail.app" } else { "com.agenthail.bake" };
pub const LOCK: &str = if RELEASE { "menu-app.lock" } else { "bake-app.lock" };

pub struct Found {
    want: Want,
    result: Result<feed::catalog::Session, String>,
}

/// Reads a link to any page the app has.
pub fn parse(url: &str) -> Option<Link> {
    Link::parse_with(url, SCHEME, crate::kinds::opens)
}

pub fn on_open_url(s: &mut App, url: &str, tx: &mut Tx) {
    if crate::pairing::on() && feed::computers::is_invite(url) {
        return crate::pairing::offered(s, url);
    }
    let Some(link) = parse(url) else {
        eprintln!("agenthail: ignored a link it doesn't handle");
        return;
    };
    crate::menubar::front(s);
    crate::ui::window::within(s, crate::ui::window::MAIN, |s| follow(s, link, tx));
}

fn follow(s: &mut App, link: Link, tx: &mut Tx) {
    match link {
        Link::Route(at) if at.is(agenthail_ui::nav::NEW) => match at.new_chat_project() {
            None => crate::over::search::run(s, Command::NewSession, tx),
            Some(key) => {
                let prefill = crate::ui::new_session::project_prefill(s, key);
                crate::ui::new_session::open(s, prefill, tx);
            }
        },
        link => {
            let now = s.clock;
            crate::over::nav::send(s, Event::Link { link, now });
        }
    }
}

pub fn resolve(s: &mut App, want: Want) {
    let Want::Session { reference, .. } = &want else { return };
    let Some(client) = s.hosts.client().cloned() else { return };
    let reference = reference.clone();
    let tx = s.outbox.clone();
    std::thread::spawn(move || {
        let result = client.session_for_link(&reference);
        let _ = tx.send(Bg::Link(Found { want, result }));
    });
}

pub fn found(s: &mut App, found: Found) {
    crate::ui::window::within(s, crate::ui::window::MAIN, |s| {
        let waits = |p: &crate::ui::chat_pane::ChatPane| matches!(p.nav.state(), State::Resolving { want, .. } if *want == found.want);
        let pane = s.chats.iter().find(|p| waits(p)).map(|p| p.id);
        if let Some(pane) = pane {
            crate::ui::chat_pane::within(s, pane, |s| settle(s, found));
        }
    });
}

fn settle(s: &mut App, found: Found) {
    let State::Resolving { want, attempt, .. } = s.chat().nav.state() else { return };
    if *want != found.want {
        return;
    }
    let attempt = *attempt;
    match found.result {
        Ok(mut row) => {
            row.id = feed::composer::current(&s.rekeyed, &row.id).to_string();
            let id = row.id.clone();
            if !s.sessions.iter().any(|x| x.id == id) {
                crate::over::search::pin_read(s, row);
            }
            crate::over::nav::go_here(s, Route::session(id.clone()));
            crate::over::nav::send(s, Event::Abandon { attempt });
            if matches!(found.want, Want::Session { panel: Some(Panel::Decisions), .. }) {
                crate::over::nav::decisions_for(s, &id);
            }
        }
        Err(message) => {
            s.ov.notice = Some(message);
            crate::over::nav::send(s, Event::Due { attempt, now: f64::INFINITY });
        }
    }
}

#[cfg(test)]
pub fn found_for_test(s: &mut App, session: feed::catalog::Session) {
    let want = s.chats.iter().find_map(|p| p.nav.tabs().iter().find_map(|t| if let State::Resolving { want, .. } = t { Some(want.clone()) } else { None })).expect("a link is waiting");
    found(s, Found { want, result: Ok(session) });
}
