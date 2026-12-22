use super::*;

const SECRET: &str = "0123456789abcdefghijklmn";

fn link(endpoint: &str, secret: &str, rest: &str) -> String {
    let endpoint = crate::catalog::enc(endpoint);
    format!("agenthail://pair?endpoint={endpoint}&secret={secret}{rest}")
}

#[test]
fn only_a_tailscale_link_that_names_its_computer_is_a_pairing_code() {
    let good = Invite::parse(&format!("  {}\n", link("https://studio.example.ts.net:7412/", SECRET, "&host=h-a&name=Studio&scope=read")), false).unwrap();
    assert_eq!((good.endpoint.as_str(), good.host_id.as_str(), good.title().as_str(), good.address().as_str()), ("https://studio.example.ts.net:7412", "h-a", "Studio", "studio.example.ts.net"));
    assert_eq!(Invite::parse(&link("https://studio.example.ts.net", SECRET, "&host=h-a&name="), false).unwrap().title(), "studio.example.ts.net");
    let bad = [
        ("plain http", link("http://studio.example.ts.net", SECRET, "&host=h-a")),
        ("another site", link("https://example.com", SECRET, "&host=h-a")),
        ("a name that only ends alike", link("https://evil-ts.net", SECRET, "&host=h-a")),
        ("the bare suffix", link("https://ts.net", SECRET, "&host=h-a")),
        ("a password", link("https://me:pw@studio.example.ts.net", SECRET, "&host=h-a")),
        ("a path", link("https://studio.example.ts.net/x", SECRET, "&host=h-a")),
        ("a query", link("https://studio.example.ts.net/?x=1", SECRET, "&host=h-a")),
        ("a short secret", link("https://studio.example.ts.net", "short", "&host=h-a")),
        ("no computer", link("https://studio.example.ts.net", SECRET, "")),
        ("a fragment", link("https://studio.example.ts.net", SECRET, "&host=h-a#x")),
        ("this phone", link("http://127.0.0.1:7412", SECRET, "&host=h-a")),
        ("another link", format!("agenthail://session/s1?secret={SECRET}")),
        ("a web address", "https://studio.example.ts.net".into()),
        ("nothing", String::new()),
    ];
    for (what, link) in bad {
        assert_eq!(Invite::parse(&link, false), Err(NOT_A_CODE.to_string()), "{what}");
    }
    assert!(Invite::parse(&link("http://127.0.0.1:7412", SECRET, "&host=h-a"), true).is_ok());
}

#[test]
fn a_token_or_a_code_never_shows_in_a_debug_print() {
    let computer = Computer::new("h-a", "Studio", "https://studio.example.ts.net", "the-token");
    let invite = Invite::parse(&link("https://studio.example.ts.net", SECRET, "&host=h-a"), false).unwrap();
    for shown in [format!("{computer:?}"), format!("{invite:?}"), format!("{:?}", computer.endpoint())] {
        assert!(!shown.contains("the-token") && !shown.contains(SECRET), "{shown}");
    }
}

fn invite(client: &Client) -> Invite {
    Invite::parse(&link(client.base(), SECRET, "&host=h-a&name=Studio"), true).unwrap()
}

#[test]
fn pairing_returns_the_computer_and_its_token() {
    let (client, seen) = crate::mock::daemon(crate::mock::replies(&[(201, r#"{"device":{"id":"d1"},"token":"t1","protocol":1,"host":{"id":"h-a","name":"Studio"}}"#)]));
    let computer = pair(&invite(&client), "Test phone").unwrap();
    assert_eq!((computer.host_id.as_str(), computer.host_name.as_str(), computer.client().token.as_str()), ("h-a", "Studio", "t1"));
    assert_eq!(seen.recv().unwrap(), ("/api/v1/pair".into(), json!({"secret": SECRET, "name": "Test phone"})));
    let kept: Computer = serde_json::from_str(&serde_json::to_string(&computer).unwrap()).unwrap();
    assert_eq!(kept, computer);
    let from_the_older_app: Value = serde_json::from_str(r#"{"hostID":"h-a","hostName":"Studio","endpoint":"https://studio.example.ts.net","token":"t1","pairedAt":800000000.5}"#).unwrap();
    assert_eq!(serde_json::from_value::<Computer>(from_the_older_app).unwrap().client().token, "t1");
}

#[test]
fn a_code_that_answers_as_another_computer_is_given_back_and_refused() {
    let (client, seen) = crate::mock::daemon(crate::mock::replies(&[(201, r#"{"token":"t1","host":{"id":"h-z","name":"Other"}}"#), (200, r#"{"ok":true}"#)]));
    assert_eq!(pair(&invite(&client), "Test phone").unwrap_err().message, OTHER_COMPUTER);
    assert_eq!(seen.recv().unwrap().0, "/api/v1/pair");
    assert_eq!(seen.recv().unwrap().0, "/api/v1/device");
}

#[test]
fn a_refused_code_says_what_to_do_next() {
    for (status, code, words) in [(410, "pairing_expired", "expired"), (401, "pairing_invalid", "no longer works"), (410, "pairing_cancelled", "said so")] {
        let (client, _seen) = crate::mock::daemon(vec![(status, json!({"error": {"code": code, "message": "said so"}}).to_string())]);
        let refused = pair(&invite(&client), "").unwrap_err();
        assert!(refused.message.contains(words) && !refused.unreachable, "{refused:?}");
    }
    let nowhere = Invite::parse(&link("http://127.0.0.1:1", SECRET, "&host=h-a&name=Studio"), true).unwrap();
    assert_eq!(pair(&nowhere, "").unwrap_err(), Refusal { message: unreached("Studio"), unreachable: true });
}

#[test]
fn only_an_unauthorized_answer_drops_a_computers_token() {
    let table = [
        (200, r#"{"protocol":1}"#, Standing::Answers),
        (401, r#"{"error":{"code":"unauthorized"}}"#, Standing::Removed),
        (401, "<html>sign in</html>", Standing::Silent),
        (403, r#"{"error":{"code":"forbidden"}}"#, Standing::Silent),
        (502, "{}", Standing::Silent),
    ];
    for (status, body, want) in table {
        let (client, _seen) = crate::mock::daemon(vec![(status, body.to_string())]);
        assert_eq!(Computer::new("h-a", "Studio", client.base(), "t").standing(), want, "{status} {body}");
    }
    assert_eq!(Computer::new("h-a", "Studio", "http://127.0.0.1:1", "t").standing(), Standing::Silent);
}

#[test]
fn the_other_computers_of_the_network_are_its_active_hosts() {
    let network = r#"{"self":"h-a","members":[{"subject":"h-a","kind":"host","name":"Studio","state":"member"},{"subject":"h-b","kind":"host","name":"Laptop","state":"member"},{"subject":"h-c","kind":"host","name":"Old","state":"removed"},{"subject":"device:1","kind":"device","name":"Phone","state":"member"}],"paired":["h-b"]}"#;
    let good = json!({"pairingUrl": link("http://127.0.0.1:7412", SECRET, "&host=h-b&name=Laptop")}).to_string();
    let replies = vec![
        (200, network.to_string()),
        (200, good.clone()),
        (200, good),
        (503, r#"{"error":{"code":"host_unreachable","message":"away"}}"#.to_string()),
        (403, r#"{"error":{"code":"removed","message":"This device was removed from the network."}}"#.to_string()),
        (502, r#"{"error":{"code":"introduction_failed","message":"Laptop would not make a pairing link: This device was removed from the network."}}"#.to_string()),
        (502, r#"{"error":{"code":"introduction_failed","message":"Laptop would not make a pairing link: context deadline exceeded"}}"#.to_string()),
    ];
    let (client, seen) = crate::mock::daemon(replies);
    assert_eq!(client.network_members().unwrap(), vec![Member { id: "h-b".into(), name: "Laptop".into() }]);
    assert!(matches!(client.introduce("h-b", true), Introduced::Invite(i) if i.host_id == "h-b"));
    assert_eq!(client.introduce("h-d", true), Introduced::Refused(OTHER_COMPUTER.into()), "a link for another computer than asked");
    assert_eq!(client.introduce("h-b", true), Introduced::Asleep);
    assert_eq!(client.introduce("h-b", true), Introduced::Refused("This device was removed from the network.".into()));
    assert!(matches!(client.introduce("h-b", true), Introduced::Refused(why) if why.starts_with("Laptop would not")), "the other computer passes on that the phone was removed there");
    assert_eq!(client.introduce("h-b", true), Introduced::Asleep, "a computer that didn't answer in time is tried again");
    assert_eq!(seen.recv().unwrap().0, "/api/v1/network");
    assert_eq!(seen.recv().unwrap(), ("/api/v1/network/introduce".into(), json!({"host": "h-b"})));
}

#[test]
fn the_book_goes_back_to_the_last_computer_and_forgets_a_dropped_one() {
    let named = |id: &str| Computer::new(id, id, "https://x.example.ts.net", "t");
    let mut book = Book { list: vec![named("h-a"), named("h-b")], current: None };
    book.choose_last(Some("h-b"));
    assert_eq!(book.current().unwrap().host_id, "h-b");
    assert!(!book.choose("h-z"));
    book.drop("h-b");
    assert!(book.current().is_none());
    book.choose_last(Some("h-b"));
    assert_eq!(book.current().unwrap().host_id, "h-a");
    book.put(Computer::new("h-a", "Renamed", "https://x.example.ts.net", "t2"));
    assert_eq!((book.all().len(), book.current().unwrap().host_name.as_str()), (1, "Renamed"));
    book.drop("h-a");
    book.choose_last(None);
    assert!(book.current().is_none());
}
