use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;

use super::*;

struct Seen {
    path: String,
    auth: String,
    body: Value,
}

fn fake_daemon() -> (Client, mpsc::Receiver<Seen>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let path = line.split_whitespace().nth(1).unwrap_or_default().to_string();
            let (mut length, mut auth) = (0usize, String::new());
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).unwrap();
                let header = header.trim_end();
                if header.is_empty() {
                    break;
                }
                match header.split_once(':') {
                    Some((n, v)) if n.eq_ignore_ascii_case("content-length") => length = v.trim().parse().unwrap(),
                    Some((n, v)) if n.eq_ignore_ascii_case("authorization") => auth = v.trim().to_string(),
                    _ => {}
                }
            }
            let mut raw = vec![0; length];
            reader.read_exact(&mut raw).unwrap();
            let reply = match path.as_str() {
                "/api/v1/hosts" => json!({"host": {"name": "mac"}, "hosts": [{"id": "h-off", "name": "laptop", "state": "unreachable"}, {"id": "h2", "name": "holder", "state": "connected"}]}),
                "/api/v1/extensions" => json!({"host": "running", "extensions": [{"id": "notes", "state": "loaded", "page": {"port": 1}}]}),
                "/api/v1/extensions?host=h2" => json!({"host": "running", "extensions": [{"id": "claude-pool", "state": "loaded", "actions": ["signin-finish", "signin-start"], "page": {"port": port, "entry": "/"}}]}),
                "/a/signin-start" => json!({"result": {"url": "https://claude.ai/oauth/authorize?state=st1", "state": "st1"}}),
                "/a/signin-finish" => json!({"result": {"account": "new@example.com"}}),
                other => panic!("unexpected request {other}"),
            };
            tx.send(Seen { path, auth, body: serde_json::from_slice(&raw).unwrap_or(Value::Null) }).unwrap();
            let body = reply.to_string();
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    (Client::new(&format!("http://127.0.0.1:{port}"), "secret"), rx)
}

fn browse(port: u16, target: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(stream, "GET {target} HTTP/1.1\r\nHost: localhost:54545\r\n\r\n").unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    reply
}

#[test]
fn the_browsers_redirect_is_caught_here_and_finished_on_the_pools_holder() {
    let (client, seen) = fake_daemon();
    let holder = client.pool_holder().unwrap().expect("the paired host runs the pool");
    assert_eq!((holder.host.as_deref(), holder.host_name.as_str()), (Some("h2"), "holder"));

    let callback = Callback::bind(0).unwrap();
    let port = callback.port();
    let (pages_tx, pages) = mpsc::channel();
    let open = move |url: &str| {
        assert_eq!(url, "https://claude.ai/oauth/authorize?state=st1");
        std::thread::spawn(move || {
            let stray = browse(port, "/favicon.ico");
            let stale = browse(port, "/callback?code=old&state=st0");
            let ours = browse(port, "/callback?code=abc%23st1&state=st1");
            pages_tx.send((stray, stale, ours)).unwrap();
        });
    };
    let steps = std::sync::Mutex::new(Vec::new());
    let account = client.pool_sign_in(&holder, Box::new(callback), open, Arc::new(AtomicBool::new(false)), |s| steps.lock().unwrap().push(s)).unwrap();

    assert_eq!(account.as_deref(), Some("new@example.com"));
    assert_eq!(*steps.lock().unwrap(), [Step::Browser, Step::Finishing]);
    let (stray, stale, ours) = pages.recv().unwrap();
    assert!(stray.starts_with("HTTP/1.1 404") && stale.starts_with("HTTP/1.1 404"));
    assert!(ours.starts_with("HTTP/1.1 200") && ours.contains("Signed in, you can close this tab."));

    let requests: Vec<Seen> = seen.try_iter().collect();
    let finish = requests.iter().find(|r| r.path == "/a/signin-finish").unwrap();
    assert_eq!(finish.body, json!({"redirect_url": "http://localhost:54545/callback?code=abc%23st1&state=st1"}));
    assert!(requests.iter().filter(|r| r.path.starts_with("/a/")).all(|r| r.auth == "Bearer secret"));
    assert!(TcpListener::bind(("127.0.0.1", port)).is_ok(), "the callback port is let go once the redirect is caught");
}

#[test]
fn a_taken_callback_port_points_to_pasting_instead() {
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let error = Callback::bind(taken.local_addr().unwrap().port()).err().unwrap();
    assert!(error.contains("in use") && error.contains("paste"), "{error}");
}

#[test]
fn cancelling_stops_waiting_for_the_browser() {
    let callback = Callback::bind(0).unwrap();
    let cancel = AtomicBool::new(true);
    assert_eq!(callback.wait("st1", BROWSER_WAIT, &cancel), Err("Sign-in cancelled.".into()));
}

#[test]
fn a_flood_of_stalled_or_oversized_requests_does_not_hold_up_the_redirect() {
    let callback = Callback::bind(0).unwrap();
    let port = callback.port();
    let attacker = std::thread::spawn(move || {
        let stalled: Vec<TcpStream> = (0..200).map(|_| TcpStream::connect(("127.0.0.1", port)).unwrap()).collect();
        let mut flood = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let _ = flood.write_all(&vec![b'a'; 1 << 20]);
        let sent = Instant::now();
        let page = browse(port, "/callback?code=abc&state=st1");
        (stalled, sent.elapsed(), page)
    });
    let caught = callback.wait("st1", BROWSER_WAIT, &AtomicBool::new(false)).unwrap();
    assert_eq!(caught, "http://localhost:54545/callback?code=abc&state=st1");
    let (_stalled, took, page) = attacker.join().unwrap();
    assert!(page.starts_with("HTTP/1.1 200"));
    assert!(took < Duration::from_secs(2), "took {took:?}");
}

#[test]
fn a_redirect_sent_before_a_flood_is_still_answered() {
    let callback = Callback::bind(0).unwrap();
    let port = callback.port();
    let browser = std::thread::spawn(move || browse(port, "/callback?code=abc&state=st1"));
    std::thread::sleep(Duration::from_millis(50));
    let flood = std::thread::spawn(move || (0..120).filter_map(|_| TcpStream::connect(("127.0.0.1", port)).ok()).collect::<Vec<_>>());
    let caught = callback.wait("st1", Duration::from_secs(5), &AtomicBool::new(false)).unwrap();
    assert_eq!(caught, "http://localhost:54545/callback?code=abc&state=st1");
    assert!(browser.join().unwrap().starts_with("HTTP/1.1 200"));
    drop(flood.join().unwrap());
}

#[test]
fn a_redirect_arriving_with_a_burst_after_partial_requests_is_answered() {
    let callback = Callback::bind(0).unwrap();
    let port = callback.port();
    let partial: Vec<TcpStream> = (0..64)
        .map(|_| {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(b"G").unwrap();
            s
        })
        .collect();
    let browser = std::thread::spawn(move || browse(port, "/callback?code=abc&state=st1"));
    let burst: Vec<TcpStream> = (0..20).filter_map(|_| TcpStream::connect(("127.0.0.1", port)).ok()).collect();
    let caught = callback.wait("st1", Duration::from_secs(5), &AtomicBool::new(false)).unwrap();
    assert_eq!(caught, "http://localhost:54545/callback?code=abc&state=st1");
    assert!(browser.join().unwrap().starts_with("HTTP/1.1 200"));
    drop((partial, burst));
}
