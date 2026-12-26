use std::collections::HashMap;
use std::path::PathBuf;

use super::*;

fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    move |name| map.get(name).cloned()
}

#[test]
fn the_default_endpoint_is_this_machines_daemon_and_its_dashboard_token_file() {
    let endpoint = Endpoint::local_from(env(&[("HOME", "/Users/someone")])).unwrap();
    assert_eq!(endpoint.base, "http://127.0.0.1:7412");
    assert_eq!(endpoint.token, TokenSource::File(PathBuf::from("/Users/someone/.agenthail/dashboard.token")));
}

#[test]
fn the_environment_points_the_local_endpoint_elsewhere() {
    let endpoint = Endpoint::local_from(env(&[("AGENTHAIL_API_URL", "http://127.0.0.1:9000/"), ("AGENTHAIL_API_TOKEN", "k")])).unwrap();
    assert_eq!(endpoint, Endpoint { base: "http://127.0.0.1:9000".into(), token: TokenSource::Given("k".into()), door: None });
}

#[test]
fn without_a_home_only_a_given_token_keys_the_local_endpoint() {
    assert!(Endpoint::local_from(env(&[])).is_err());
    assert!(Endpoint::local_from(env(&[("AGENTHAIL_API_TOKEN", "k")])).is_ok());
}

#[test]
fn a_token_file_is_read_fresh_and_trimmed_each_time() {
    let dir = std::env::temp_dir().join(format!("feed-host-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("token");
    let endpoint = Endpoint::new("http://h", TokenSource::File(path.clone()));
    assert!(endpoint.client().is_err());
    std::fs::write(&path, "first\n").unwrap();
    assert_eq!(endpoint.token().unwrap(), "first");
    std::fs::write(&path, "second\n").unwrap();
    assert_eq!(endpoint.client().unwrap().token, "second");
    std::fs::remove_dir_all(&dir).unwrap();
}
