//! Answers by way of the core, when one runs beside the app on this computer. It takes one answer to a question whoever asks,
//! and remembers across restarts that one may have arrived. Without a core, or for a question it doesn't have, the service is
//! asked directly, as before.
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::catalog::RespondError;
use crate::request::{REPLY, Response};

/// Longer than the core itself waits for an agent.
const ANSWERING: Duration = Duration::from_secs(100);
const ASKING: Duration = Duration::from_secs(3);
const OFFERS: [&str; 5] = ["allow", "always", "deny", "never", "stop"];

pub fn door(home: &str) -> PathBuf {
    Path::new(home).join(".agenthail/core/door.json")
}

#[derive(Deserialize)]
struct Door {
    url: String,
    token: String,
}

/// What came of answering, or None when the core has no part in this one and nothing was sent.
pub fn answer(door: &Path, chat: &str, request: &str, response: &Response) -> Option<Result<(), RespondError>> {
    let door: Door = serde_json::from_slice(&std::fs::read(door).ok()?).ok()?;
    let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(1)).build();
    let bearer = format!("Bearer {}", door.token);
    let known: Value = agent.get(&format!("{}/requests", door.url)).set("Authorization", &bearer).timeout(ASKING).call().ok()?.into_json().ok()?;
    let card = known["cards"].as_array()?.iter().find(|c| c["request"]["chat"] == chat && c["request"]["id"] == request)?;
    let body = json!({"key": card["key"], "answer": translate(&card["request"], response)?});
    let sent = agent.post(&format!("{}/requests/answer", door.url)).set("Authorization", &bearer).timeout(ANSWERING).send_json(body);
    let reply: Value = match sent {
        Ok(reply) => reply.into_json().unwrap_or_default(),
        // Not an answer it can read, or a core that just stopped: nothing went out.
        Err(ureq::Error::Status(400 | 401 | 404, _)) => return None,
        Err(ureq::Error::Status(..)) => Value::Null,
        Err(ureq::Error::Transport(e)) if e.kind() == ureq::ErrorKind::ConnectionFailed => return None,
        Err(ureq::Error::Transport(_)) => Value::Null,
    };
    let words = reply["words"].as_str().filter(|w| !w.is_empty());
    let error = |code: &str, status: u16, maybe_delivered: bool| {
        Err(RespondError { message: words.unwrap_or("the core didn't say what came of it").into(), code: code.into(), maybe_delivered, reply: Value::Null, answered: !reply.is_null(), status })
    };
    Some(match reply["kind"].as_str() {
        Some("taken") => Ok(()),
        Some("gone") => error("stale", 409, false),
        Some("refused") => error("refused", 400, false),
        _ => error("unconfirmed", 0, true),
    })
}

/// The answer in the core's shape, or None for one it has no words for.
fn translate(request: &Value, response: &Response) -> Option<Value> {
    let questions = request["questions"].as_array()?;
    let mut offer = Value::Null;
    let mut note = response.message.clone();
    let mut answers: Vec<(String, Vec<String>, String)> = response.answers.iter().map(|(q, words)| (q.clone(), Vec::new(), words.clone())).collect();
    for choice in &response.choices {
        let of = questions.iter().find(|q| q["options"].as_array().is_some_and(|all| all.iter().any(|o| o["id"] == choice.as_str())));
        if let Some(id) = of.and_then(|q| q["id"].as_str()) {
            match answers.iter_mut().find(|(q, ..)| q == id) {
                Some((_, picks, _)) => picks.push(choice.clone()),
                None => answers.push((id.into(), vec![choice.clone()], String::new())),
            }
        } else if OFFERS.contains(&choice.as_str()) {
            offer = json!(choice);
        } else if choice == REPLY {
            match questions.first().and_then(|q| q["id"].as_str()) {
                Some(id) => answers.push((id.into(), Vec::new(), std::mem::take(&mut note))),
                None => offer = json!("deny"),
            }
        } else {
            return None;
        }
    }
    let values: Vec<Value> = response.content.as_ref().and_then(Value::as_object).into_iter().flatten().map(|(field, value)| json!({"field": field, "value": value})).collect();
    let answers: Vec<Value> = answers.into_iter().map(|(question, picks, words)| json!({"question": question, "picks": picks, "words": words})).collect();
    Some(json!({"offer": offer, "answers": answers, "values": values, "note": note}))
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;

    use super::*;
    use crate::catalog::Client;

    /// A stand-in that gives each reply in turn and tells what it was asked.
    fn server(replies: Vec<(u16, Value)>) -> (String, mpsc::Receiver<(String, Value)>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for (status, body) in replies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let (mut first, mut length) = (String::new(), 0);
                reader.read_line(&mut first).unwrap();
                loop {
                    let mut header = String::new();
                    reader.read_line(&mut header).unwrap();
                    if header.trim().is_empty() {
                        break;
                    }
                    if let Some(n) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap();
                    }
                }
                let mut raw = vec![0; length];
                reader.read_exact(&mut raw).unwrap();
                tx.send((first.split_whitespace().nth(1).unwrap().into(), serde_json::from_slice(&raw).unwrap_or_default())).unwrap();
                let body = body.to_string();
                write!(stream, "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        (base, rx)
    }

    fn cards() -> Value {
        json!({"cards": [
            {"key": "k0", "request": {"chat": "b", "id": "r1", "questions": []}},
            {"key": "k1", "request": {"chat": "a", "id": "r1", "questions": [{"id": "Which?", "options": [{"id": "o0"}]}, {"id": "Why?", "options": []}]}},
        ]})
    }

    fn door_at(url: &str) -> PathBuf {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let file = std::env::temp_dir().join(format!("agenthail-door-{}-{n}.json", std::process::id()));
        std::fs::write(&file, json!({"url": url, "token": "t"}).to_string()).unwrap();
        file
    }

    /// Answers through a core that replies so; what the core and the service were each asked.
    fn through(core: Vec<(u16, Value)>, chat: &str, response: &Response) -> (Result<(), RespondError>, Vec<(String, Value)>, Vec<(String, Value)>) {
        let (url, asked) = server(core);
        let (base, direct) = server(vec![(200, json!({"ok": true}))]);
        let file = door_at(&url);
        let result = Client::new(&base, "t").by_way_of(Some(file.clone())).answer(chat, "r1", response);
        std::fs::remove_file(file).unwrap();
        (result, asked.try_iter().collect(), direct.try_iter().collect())
    }

    #[test]
    fn an_answer_goes_through_the_core_once_and_never_to_the_service_as_well() {
        let response = Response::picks(vec!["o0".into()], [("Why?".to_string(), "because".to_string())].into());
        for (reply, stale, maybe) in [(json!({"kind": "gone", "words": "Already."}), true, false), (json!({"kind": "refused", "words": "No."}), false, false), (json!({"kind": "unsure", "words": "?"}), false, true), (Value::Null, false, true)] {
            let (result, asked, direct) = through(vec![(200, cards()), (200, reply)], "a", &response);
            let e = result.unwrap_err();
            assert_eq!((e.code == "stale", e.maybe_delivered), (stale, maybe));
            assert_eq!(asked[1].1["key"], "k1");
            assert!(direct.is_empty());
        }
        let (result, asked, direct) = through(vec![(200, cards()), (200, json!({"kind": "taken", "words": ""}))], "a", &response);
        assert!(result.is_ok() && direct.is_empty());
        let answers = asked[1].1["answer"]["answers"].as_array().unwrap().clone();
        assert!(answers.contains(&json!({"question": "Which?", "picks": ["o0"], "words": ""})) && answers.contains(&json!({"question": "Why?", "picks": [], "words": "because"})));
    }

    #[test]
    fn a_question_the_core_doesnt_have_goes_to_the_service() {
        for core in [vec![(200, json!({"cards": []}))], vec![(500, Value::Null)]] {
            let (result, _, direct) = through(core, "a", &Response::choose("allow"));
            assert!(result.is_ok());
            assert_eq!(direct.len(), 1);
        }
        let (base, direct) = server(vec![(200, json!({"ok": true}))]);
        let gone = door_at("http://127.0.0.1:1");
        assert!(Client::new(&base, "t").by_way_of(Some(gone.clone())).answer("a", "r1", &Response::choose("allow")).is_ok());
        std::fs::remove_file(gone).unwrap();
        assert_eq!(direct.try_iter().count(), 1);
    }

    #[test]
    fn typed_words_land_where_they_were_meant() {
        let ask = &cards()["cards"][1]["request"];
        let approval = &cards()["cards"][0]["request"];
        let reply = Response::with_message(REPLY, "do it later");
        assert_eq!(translate(ask, &reply).unwrap()["answers"], json!([{"question": "Which?", "picks": [], "words": "do it later"}]));
        let denied = translate(approval, &reply).unwrap();
        assert_eq!((&denied["offer"], &denied["note"]), (&json!("deny"), &json!("do it later")));
        assert_eq!(translate(approval, &Response::form(json!({"port": 80}))).unwrap()["values"], json!([{"field": "port", "value": 80}]));
        assert!(translate(approval, &Response::choose("something-new")).is_none());
    }
}
