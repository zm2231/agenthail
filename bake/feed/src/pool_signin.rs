use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::catalog::{Client, RespondError};
use crate::platform::SignInReturn;

pub const EXTENSION: &str = "claude-pool";
pub const CALLBACK_PORT: u16 = 54545;
pub const BROWSER_WAIT: Duration = Duration::from_secs(300);
const FINISH_TIMEOUT: Duration = Duration::from_secs(40);
const REQUEST_LIMIT: usize = 16 * 1024;
const REQUEST_WAIT: Duration = Duration::from_secs(5);
const PENDING_LIMIT: usize = 64;
const ACCEPT_BATCH: usize = 16;
const SIGNED_IN: &str = "<!doctype html><meta charset=utf-8><title>Signed in</title><body style=\"font:15px system-ui;margin:40px\">Signed in, you can close this tab.</body>";

#[derive(Clone, Debug, PartialEq)]
pub struct Holder {
    pub host: Option<String>,
    pub host_name: String,
    pub page: String,
}

pub struct Callback {
    listeners: Vec<TcpListener>,
}

impl SignInReturn for Callback {
    fn wait(&self, state: &str, wait: Duration, cancel: &AtomicBool) -> Result<String, String> {
        Callback::wait(self, state, wait, cancel)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Browser,
    Finishing,
}

impl Callback {
    pub fn bind(port: u16) -> Result<Callback, String> {
        let first = TcpListener::bind(("127.0.0.1", port)).map_err(|_| format!("Port {port} on this Mac is in use, so the browser's sign-in can't come back to the app. Open the Claude account pool page and paste the address there instead."))?;
        let port = first.local_addr().map_err(|e| e.to_string())?.port();
        let mut listeners = vec![first];
        if let Ok(v6) = TcpListener::bind(("::1", port)) {
            listeners.push(v6);
        }
        for l in &listeners {
            l.set_nonblocking(true).map_err(|e| e.to_string())?;
        }
        Ok(Callback { listeners })
    }

    pub fn port(&self) -> u16 {
        self.listeners[0].local_addr().map(|a| a.port()).unwrap_or_default()
    }

    pub fn wait(&self, state: &str, wait: Duration, cancel: &AtomicBool) -> Result<String, String> {
        let deadline = Instant::now() + wait;
        let mut pending: Vec<Pending> = Vec::new();
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err("Sign-in cancelled.".into());
            }
            if Instant::now() >= deadline {
                return Err("The browser didn't come back within 5 minutes. Try again, or paste the address on the Claude account pool page.".into());
            }
            let mut busy = false;
            for l in &self.listeners {
                for _ in 0..ACCEPT_BATCH {
                    let Ok((stream, _)) = l.accept() else { break };
                    busy = true;
                    if stream.set_nonblocking(true).is_ok() {
                        pending.push(Pending { stream, head: Vec::new(), since: Instant::now() });
                    }
                }
            }
            let mut i = 0;
            while i < pending.len() {
                match pending[i].read() {
                    Progress::More(progress) => {
                        busy |= progress;
                        i += 1;
                    }
                    Progress::Drop => {
                        pending.remove(i);
                    }
                    Progress::Head => {
                        busy = true;
                        let p = pending.remove(i);
                        if let Some(redirect) = p.answer(state) {
                            return Ok(redirect);
                        }
                    }
                }
            }
            while pending.len() > PENDING_LIMIT {
                let silent = pending.iter().position(|p| p.head.is_empty()).unwrap_or(0);
                pending.remove(silent);
            }
            if !busy {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

struct Pending {
    stream: TcpStream,
    head: Vec<u8>,
    since: Instant,
}

enum Progress {
    More(bool),
    Head,
    Drop,
}

impl Pending {
    fn read(&mut self) -> Progress {
        if self.since.elapsed() > REQUEST_WAIT {
            return Progress::Drop;
        }
        let mut chunk = [0u8; 2048];
        match std::io::Read::read(&mut self.stream, &mut chunk) {
            Ok(0) => Progress::Drop,
            Ok(n) => {
                self.head.extend_from_slice(&chunk[..n]);
                if self.head.windows(4).any(|w| w == b"\r\n\r\n") {
                    Progress::Head
                } else if self.head.len() > REQUEST_LIMIT {
                    Progress::Drop
                } else {
                    Progress::More(true)
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Progress::More(false),
            Err(_) => Progress::Drop,
        }
    }

    fn answer(mut self, state: &str) -> Option<String> {
        let head = String::from_utf8_lossy(&self.head).into_owned();
        let mut lines = head.split("\r\n");
        let target = lines.next().and_then(|l| l.split_whitespace().nth(1)).unwrap_or_default();
        let host = lines.filter_map(|l| l.split_once(':')).find(|(name, _)| name.eq_ignore_ascii_case("host")).map(|(_, v)| v.trim()).filter(|h| !h.is_empty()).unwrap_or("localhost");
        let url = url::Url::parse(&format!("http://{host}{target}")).ok();
        let ours = url.as_ref().is_some_and(|url| url.path() == "/callback" && url.query_pairs().any(|(k, v)| k == "state" && v == state) && url.query_pairs().any(|(k, _)| k == "code" || k == "error"));
        let (status, body) = if ours { ("200 OK", SIGNED_IN) } else { ("404 Not Found", "") };
        let _ = self.stream.set_nonblocking(false);
        let _ = self.stream.set_write_timeout(Some(Duration::from_secs(1)));
        let _ = write!(self.stream, "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        let _ = self.stream.flush();
        if ours { url.map(|u| u.to_string()) } else { None }
    }
}

fn words(error: RespondError) -> String {
    error.message
}

impl Client {
    pub fn pool_holder(&self) -> Result<Option<Holder>, String> {
        let hosts = self.hosts().map_err(|e| e.to_string())?;
        for host in hosts.iter().filter(|h| h.available()) {
            let id = (!host.is_local()).then(|| host.id.clone());
            let Ok(list) = self.extensions(id.as_deref()) else { continue };
            let Some(page) = list.extensions.iter().find(|e| e.id == EXTENSION && e.state == "loaded" && e.actions.iter().any(|a| a == "signin-start")).and_then(|e| e.page.as_ref()) else { continue };
            if let (Some(page), _) = crate::extensions::target(page.port, "/", page.published, &page.error, self.origin(), &host.name) {
                return Ok(Some(Holder { host: id, host_name: host.name.clone(), page: page.trim_end_matches('/').to_string() }));
            }
        }
        Ok(None)
    }

    fn pool_action(&self, holder: &Holder, name: &str, input: Value, timeout: Duration) -> Result<Value, String> {
        let request = self.timed(timeout).agent.post(&format!("{}/a/{name}", holder.page)).set("Authorization", &self.bearer()).set("Accept", "application/json");
        match request.send_json(input) {
            Ok(response) => response.into_json::<Value>().map(|v| v["result"].clone()).map_err(|e| e.to_string()),
            Err(ureq::Error::Status(code, response)) => Err(words(RespondError::from_status(name, code, &response.into_string().unwrap_or_default()))),
            Err(ureq::Error::Transport(error)) => Err(format!("{} can't be reached: {error}", holder.host_name)),
        }
    }

    pub fn pool_sign_in(&self, holder: &Holder, callback: Box<dyn SignInReturn>, open: impl FnOnce(&str), cancel: Arc<AtomicBool>, step: impl Fn(Step)) -> Result<Option<String>, String> {
        let started = self.pool_action(holder, "signin-start", json!({}), Duration::from_secs(30))?;
        let (Some(url), Some(state)) = (started["url"].as_str(), started["state"].as_str()) else { return Err("The pool didn't give a sign-in address.".into()) };
        open(url);
        step(Step::Browser);
        let redirect = callback.wait(state, BROWSER_WAIT, &cancel)?;
        drop(callback);
        step(Step::Finishing);
        let finished = self.pool_action(holder, "signin-finish", json!({"redirect_url": redirect}), FINISH_TIMEOUT)?;
        Ok(finished["account"].as_str().map(str::to_string))
    }
}

#[cfg(test)]
#[path = "pool_signin_tests.rs"]
mod tests;
