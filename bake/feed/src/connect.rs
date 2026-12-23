use std::time::Duration;

use serde_json::Value;

use crate::catalog::Client;
use crate::host::Endpoint;
use crate::version::Build;

pub const PROTOCOL: i64 = 1;
const PROBE: Duration = Duration::from_secs(8);

#[derive(Clone, Debug, PartialEq)]
pub enum Problem {
    NoToken,
    NotRunning(String),
    Slow,
    Refused,
    Incompatible(i64),
    Failed(String),
    StartFailed(String),
    Away(String),
}

impl Problem {
    pub fn title(&self) -> &'static str {
        match self {
            Problem::Slow => "Waiting for Agenthail",
            Problem::Refused => "Agenthail didn't accept this app",
            Problem::Incompatible(_) => "Agenthail needs an update",
            Problem::StartFailed(_) => "Agenthail didn't start",
            Problem::Failed(_) => "Can't reach Agenthail",
            Problem::Away(_) => "Can't reach your computer",
            Problem::NoToken | Problem::NotRunning(_) => "Agenthail isn't running",
        }
    }

    pub fn detail(&self) -> String {
        match self {
            Problem::NoToken => "This Mac has no Agenthail key yet (~/.agenthail/dashboard.token). Start Agenthail to create one.".into(),
            Problem::NotRunning(base) => format!("Nothing is answering at {base}. Start Agenthail to connect."),
            Problem::Slow => "Agenthail is running but took too long to answer. Retrying.".into(),
            Problem::Refused => "Agenthail is running but turned down this app's key. Quit and reopen the app to read the current key from ~/.agenthail/dashboard.token.".into(),
            Problem::Incompatible(p) => format!("The running Agenthail speaks protocol {p}; this app needs protocol {PROTOCOL}. Restart Agenthail to run the installed version, or update it."),
            Problem::Failed(why) => format!("The app can't reach the Agenthail daemon: {why}"),
            Problem::StartFailed(why) => why.clone(),
            Problem::Away(name) => crate::computers::unreached(name),
        }
    }

    pub fn start(&self) -> Option<&'static str> {
        match self {
            Problem::Slow | Problem::Refused | Problem::Away(_) => None,
            Problem::Incompatible(_) => Some("Restart Agenthail"),
            Problem::NoToken | Problem::NotRunning(_) | Problem::Failed(_) | Problem::StartFailed(_) => Some("Start Agenthail"),
        }
    }

    pub fn unreached(&self) -> bool {
        match self {
            Problem::NoToken | Problem::NotRunning(_) | Problem::Failed(_) | Problem::Away(_) => true,
            Problem::Slow | Problem::Refused | Problem::Incompatible(_) | Problem::StartFailed(_) => false,
        }
    }

    pub fn retries(&self) -> bool {
        !matches!(self, Problem::Slow | Problem::Refused)
    }

    pub fn status(&self) -> String {
        format!("daemon: {}", self.title())
    }

    pub fn of(error: &str) -> Problem {
        if error.contains("timed out") { Problem::Slow } else { Problem::Failed(error.into()) }
    }

    pub fn bar(&self, offline: Option<Duration>) -> String {
        match (self, offline) {
            (Problem::Slow, _) => "Agenthail is slow to respond".into(),
            (Problem::StartFailed(_), _) | (_, None) => self.title().into(),
            (_, Some(for_)) => format!("Offline · as of {}", age(for_)),
        }
    }
}

pub fn age(for_: Duration) -> String {
    let m = for_.as_secs() / 60;
    match m {
        0 => "now".to_string(),
        1..=59 => format!("{m}m"),
        60..=1439 => format!("{}h", m / 60),
        _ => format!("{}d", m / 1440),
    }
}

pub fn last_seen(problem: Option<&Problem>, for_: Duration) -> String {
    let said = match problem {
        None => "Updating",
        Some(Problem::Slow) => "Agenthail is slow to respond",
        Some(p) => p.title(),
    };
    format!("{said} · as of {}", age(for_))
}

pub fn open(endpoint: &Endpoint) -> Result<Client, Problem> {
    endpoint.client().map_err(|_| Problem::NoToken).and_then(keyed)
}

fn keyed(client: Client) -> Result<Client, Problem> {
    if client.token.trim().is_empty() { Err(Problem::NoToken) } else { Ok(client) }
}

pub fn check(reply: &Value) -> Result<Build, Problem> {
    let protocol = reply["protocol"].as_i64().unwrap_or(PROTOCOL);
    let low = reply["minimumProtocol"].as_i64().unwrap_or(protocol);
    let high = reply["maximumProtocol"].as_i64().unwrap_or(protocol);
    if !(low..=high).contains(&PROTOCOL) {
        return Err(Problem::Incompatible(protocol));
    }
    crate::reply::parse(reply.clone()).map_err(|e| Problem::Failed(e.to_string()))
}

impl Client {
    pub fn probe(&self) -> Result<Build, Problem> {
        self.probe_within(PROBE)
    }

    pub fn probe_within(&self, budget: Duration) -> Result<Build, Problem> {
        let client = self.timed(budget);
        let request = client.agent.get(&format!("{}/api/v1/version", client.base)).set("Authorization", &client.bearer()).set("Accept", "application/json");
        match request.call() {
            Ok(response) => check(&response.into_json::<Value>().map_err(|e| Problem::Failed(crate::catalog::body_failure(&e)))?),
            Err(ureq::Error::Status(401 | 403, _)) => Err(Problem::Refused),
            Err(ureq::Error::Status(code, _)) => Err(Problem::Failed(format!("it answered with status {code}"))),
            Err(ureq::Error::Transport(t)) => Err(match t.kind() {
                ureq::ErrorKind::ConnectionFailed | ureq::ErrorKind::Io if timed_out(&t) => Problem::Slow,
                ureq::ErrorKind::ConnectionFailed => Problem::NotRunning(client.base.clone()),
                _ => Problem::Failed(crate::catalog::transport_words(&t).into()),
            }),
        }
    }
}

pub(crate) fn timed_out(t: &ureq::Transport) -> bool {
    let io = std::error::Error::source(t).and_then(|e| e.downcast_ref::<std::io::Error>());
    io.is_some_and(|e| matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock)) || t.to_string().contains("timed out")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_daemon_that_doesnt_speak_this_apps_protocol_is_named() {
        assert_eq!(check(&json!({"protocol": 3, "minimumProtocol": 2, "maximumProtocol": 3})), Err(Problem::Incompatible(3)));
        let ok = check(&json!({"protocol": 2, "minimumProtocol": 1, "maximumProtocol": 2, "version": "v0.2.171", "revision": "1f2373224a7c"})).unwrap();
        assert_eq!(ok.version, "v0.2.171");
        assert!(check(&json!({"version": "v0.1"})).is_ok());
    }

    #[test]
    fn no_daemon_listening_means_not_running_with_a_start_button() {
        let base = "http://127.0.0.1:1".to_string();
        let problem = Client::new(&base, "t").probe().unwrap_err();
        assert_eq!(problem, Problem::NotRunning(base.clone()));
        assert_eq!(problem.title(), "Agenthail isn't running");
        assert_eq!(problem.start(), Some("Start Agenthail"));
        assert!(problem.retries());
        assert!(problem.detail().contains(&base));
    }

    #[test]
    fn a_refused_key_asks_to_reopen_not_to_start() {
        let (client, _paths) = crate::mock::daemon(vec![(401, r#"{"error":{"code":"unauthorized"}}"#.into())]);
        let problem = client.probe().unwrap_err();
        assert_eq!(problem, Problem::Refused);
        assert_eq!(problem.start(), None);
        assert!(!problem.retries());
        assert!(problem.detail().contains("reopen"));
    }

    #[test]
    fn the_probe_reads_the_version_and_the_protocol() {
        let (client, paths) = crate::mock::daemon(vec![(200, r#"{"protocol":2,"minimumProtocol":1,"maximumProtocol":2,"revision":"abc"}"#.into()), (200, r#"{"protocol":4,"minimumProtocol":3,"maximumProtocol":4}"#.into())]);
        assert_eq!(client.probe().unwrap().revision, "abc");
        assert_eq!(paths.recv().unwrap().0, "/api/v1/version");
        let problem = client.probe().unwrap_err();
        assert_eq!(problem, Problem::Incompatible(4));
        assert_eq!(problem.start(), Some("Restart Agenthail"));
    }

    #[test]
    fn a_failed_read_that_timed_out_is_slow() {
        assert_eq!(Problem::of("http://127.0.0.1:7412/api/v1/snapshot: Network Error: timed out reading response"), Problem::Slow);
        assert_eq!(Problem::of("Network Error: Unexpected EOF"), Problem::Failed("Network Error: Unexpected EOF".into()));
        assert_eq!(Problem::Failed("x".into()).title(), "Can't reach Agenthail");
    }

    #[test]
    fn the_bar_says_how_old_the_shown_data_is() {
        let down = Problem::NotRunning("http://127.0.0.1:7412".into());
        assert_eq!(down.bar(None), "Agenthail isn't running");
        assert_eq!(down.bar(Some(Duration::from_secs(20))), "Offline · as of now");
        assert_eq!(down.bar(Some(Duration::from_secs(5 * 60))), "Offline · as of 5m");
        assert_eq!(down.bar(Some(Duration::from_secs(3 * 3600))), "Offline · as of 3h");
        assert_eq!(Problem::Slow.bar(Some(Duration::from_secs(600))), "Agenthail is slow to respond");
        assert_eq!(Problem::StartFailed("boom".into()).bar(Some(Duration::from_secs(600))), "Agenthail didn't start");
    }

    #[test]
    fn what_was_kept_from_the_last_run_says_how_old_it_is_and_why() {
        assert_eq!(last_seen(None, Duration::from_secs(12 * 60)), "Updating · as of 12m");
        assert_eq!(last_seen(Some(&Problem::Slow), Duration::from_secs(3 * 3600)), "Agenthail is slow to respond · as of 3h");
        assert_eq!(last_seen(Some(&Problem::NotRunning("http://127.0.0.1:7412".into())), Duration::from_secs(30)), "Agenthail isn't running · as of now");
    }

    #[test]
    fn an_empty_key_is_no_key() {
        assert_eq!(keyed(Client::new("http://127.0.0.1:1", " \n")).err(), Some(Problem::NoToken));
        assert!(keyed(Client::new("http://127.0.0.1:1", "t")).is_ok());
    }

    #[test]
    fn a_server_error_is_shown_as_is() {
        let (client, _paths) = crate::mock::daemon(vec![(500, "{}".into())]);
        assert_eq!(client.probe().unwrap_err(), Problem::Failed("it answered with status 500".into()));
    }

    #[test]
    fn a_daemon_that_hangs_reads_as_slow_and_retries_by_itself() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let problem = Client::new(&base, "t").probe_within(Duration::from_millis(300)).unwrap_err();
        assert_eq!(problem, Problem::Slow);
        assert_eq!(problem.start(), None);
        assert!(!problem.retries());
        drop(listener);
    }
}
