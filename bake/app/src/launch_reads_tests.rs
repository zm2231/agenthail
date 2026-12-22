use std::sync::{Arc, Mutex};

use super::redraw::{answering, until_quiet};
use super::*;

#[test]
fn renamed_chats_read_their_sent_prompts_only_once_they_are_on_screen() {
    if !isolated("launch_reads::renamed_chats_read_their_sent_prompts_only_once_they_are_on_screen") {
        return;
    }
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let heard = asked.clone();
    let (client, reads) = answering(move |path| {
        let Some(id) = path.strip_prefix("/api/v1/prompts?").and_then(|q| q.split('&').find_map(|p| p.strip_prefix("sessionId="))) else { return json!({}) };
        heard.lock().unwrap().push(id.to_string());
        json!({"prompts": [{"sessionId": id, "itemId": "i1", "ts": "2026-12-01T10:00:00Z", "text": format!("said in {id}")}], "nextBefore": ""})
    });
    let ids: Vec<String> = (0..20).map(|i| format!("n{i}")).collect();
    let dir = Dir::new("launch-reads");
    let mut app = app(sessions(&ids.iter().map(String::as_str).collect::<Vec<_>>()), &dir);
    app.fixtures = None;
    let mut rt = runtime(app, (1200.0, 800.0));
    rt.update(|s, _| {
        s.hosts.connected(client);
        crate::over::nav::go(s, agenthail_ui::nav::Route::session("n0"));
    });
    until_quiet(&mut rt, &reads);
    assert_eq!(*asked.lock().unwrap(), ["n0"], "the open chat reads what was sent in it");
    asked.lock().unwrap().clear();
    rt.update(|s, _| {
        crate::follow_rekeys(s, (0..20).map(|i| (format!("o{i}"), format!("n{i}"))));
    });
    until_quiet(&mut rt, &reads);
    assert_eq!(*asked.lock().unwrap(), ["n0"], "twenty renames read again only for the chat on screen");
    asked.lock().unwrap().clear();
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("n5")));
    until_quiet(&mut rt, &reads);
    assert_eq!(*asked.lock().unwrap(), ["n5"], "a renamed chat opened later reads its prompts then");
    rt.key(rune::KeyEvent { key: rune::Key::Up, mods: rune::Mods::default() });
    rt.frame(DT);
    assert_eq!(rt.state.composer.text, "said in n5", "and Up brings back what was sent in it");
}
