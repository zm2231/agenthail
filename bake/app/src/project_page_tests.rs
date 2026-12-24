use std::sync::{Arc, Mutex};

use agenthail_ui::nav::Event;

use super::*;
use crate::web::Phase;

const OPENS: &str = "Pages open in the Mac app.";

fn daemon() -> (feed::catalog::Client, Arc<Mutex<Vec<String>>>) {
    serving(|port| json!([{"id": "notes", "label": "Notes", "state": "loaded", "page": {"port": port, "entry": "/"}}]))
}

pub(super) fn serving(apps: impl FnOnce(u16) -> serde_json::Value) -> (feed::catalog::Client, Arc<Mutex<Vec<String>>>) {
    use std::io::{BufRead, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let base = format!("http://127.0.0.1:{port}");
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    let apps = apps(port);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (apps, log) = (apps.clone(), log.clone());
            std::thread::spawn(move || {
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                let _ = reader.read_line(&mut first);
                let mut body = 0;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':')
                        && name.eq_ignore_ascii_case("content-length")
                    {
                        body = value.trim().parse().unwrap_or(0);
                    }
                }
                let _ = std::io::Read::read_exact(&mut reader, &mut vec![0; body]);
                log.lock().unwrap().push(first.trim().to_string());
                let (status, reply) = if first.starts_with("GET /api/v1/extensions") {
                    ("200 OK", json!({"host": "running", "extensions": apps}))
                } else if first.starts_with("GET /api/v1/hosts") {
                    ("200 OK", json!({"hosts": [{"id": "h2", "name": "far", "state": "connected"}]}))
                } else if first.starts_with("POST /api/v1/web-session") {
                    ("200 OK", json!({"name": "agenthail_web", "value": "v", "path": "/", "expiresAt": "2099-01-01T00:00:00Z"}))
                } else if first.starts_with("GET /_agenthail/signin.js") {
                    ("404 Not Found", json!({}))
                } else {
                    ("200 OK", json!({"items": []}))
                };
                let reply = reply.to_string();
                let mut stream = stream;
                let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
            });
        }
    });
    (feed::catalog::Client::new(&base, "t"), asked)
}

fn until(rt: &mut Runtime<App>, what: &str, done: impl Fn(&App) -> bool) {
    let started = std::time::Instant::now();
    while !done(&rt.state) {
        assert!(started.elapsed() < WAIT, "{what}: phase {:?}", rt.state.ov.ext.web.phase());
        rt.frame(DT);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn opened(s: &App) -> bool {
    let reached = if cfg!(target_vendor = "apple") { Phase::Loading } else { Phase::Failed(OPENS.into()) };
    s.ov.ext.web.slot().is_some() && s.ov.ext.web.phase() == reached
}

fn page_tab(s: &App) -> usize {
    s.chat().nav.tabs().iter().position(|t| matches!(t, agenthail_ui::nav::State::Showing { route, .. } if route.page().is_some())).expect("the page has a tab")
}

fn opens_from_a_project_link(test: &str, host: &str) {
    if !isolated(test) {
        return;
    }
    let dir = Dir::new("project-page");
    let mut rt = super::text_scale::laid_out(1.0, "session", &dir);
    let (client, asked) = daemon();
    rt.update(|s, _| s.hosts.connected(client));
    for _ in 0..20 {
        rt.frame(DT);
    }
    assert!(rt.state.ov.ext.pins.is_empty() && rt.state.panel.extensions.is_empty(), "nothing is pinned and the panel holds no app");
    let link = format!("{}://project/p1/page/{host}/notes/page", crate::link::SCHEME);
    rt.update(|s, tx| crate::link::on_open_url(s, &link, tx));
    until(&mut rt, "the project page signs in and opens", opened);
    assert_eq!(asked.lock().unwrap().iter().filter(|r| r.starts_with("POST /api/v1/web-session")).count(), 1, "it asked for its web session once");

    let page = page_tab(&rt.state);
    rt.update(|s, _| crate::over::nav::send(s, Event::NewTab(agenthail_ui::nav::Route::session("b"))));
    until(&mut rt, "the chat tab is shown", |s| s.route() == Some(&agenthail_ui::nav::Route::session("b")));
    for _ in 0..20 {
        rt.frame(DT);
    }
    rt.update(|s, _| crate::over::nav::send(s, Event::ActivateTab(page)));
    until(&mut rt, "back on its tab, the page opens again", opened);
}

#[test]
fn a_project_page_on_this_computer_opens_from_a_link() {
    opens_from_a_project_link("project_page::a_project_page_on_this_computer_opens_from_a_link", "local");
}

#[test]
fn a_project_page_on_a_paired_computer_opens_from_a_link() {
    opens_from_a_project_link("project_page::a_project_page_on_a_paired_computer_opens_from_a_link", "h2");
}
