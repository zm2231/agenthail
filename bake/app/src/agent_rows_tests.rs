use super::rows_memo_lines::settle;
use super::*;

fn conversation(dir: &Dir, size: (f32, f32), here: serde_json::Value) -> (Runtime<App>, feed::wake::Sender<feed::source::Message>) {
    let remote = session("r", 1, json!({"name": "fe-nav", "host": {"id": "he9e165a4c12a", "name": "forge-agents", "state": "connected"}}));
    let mut a = app(vec![session("a", 0, json!({"name": "fe-chat", "capabilities": {"send": true}, "host": here})), remote], dir);
    let stream = streaming(&mut a, "a");
    let mut rt = runtime(a, size);
    let items: Vec<feed::Item> = serde_json::from_value(json!([
        {"id": "u1", "kind": "message", "role": "user", "text": "Check in with the nav session.", "timestamp": at(1)},
        {"id": "in1", "kind": "message", "role": "user", "text": "The cutover branch is merged; rebase when you can.", "timestamp": at(2),
         "agent": {"direction": "in", "kind": "peer", "peer": "forge-agents::@fe-nav", "summary": "The cutover branch is merged; rebase when you can."}},
        {"id": "c1", "kind": "toolCall", "title": "Bash", "callId": "b1", "text": "git rebase origin/ah/fe-nav-cutover", "timestamp": at(3)},
        {"id": "r1", "kind": "toolResult", "callId": "b1", "text": "Successfully rebased.", "timestamp": at(4)},
        {"id": "s1", "kind": "toolCall", "title": "mcp__agenthail__agenthail_send", "callId": "k1", "text": "{\"message\":\"Rebased and green.\"}", "timestamp": at(5),
         "agent": {"direction": "out", "kind": "send", "peer": "he9e165a4c12a::@fe-nav", "summary": "Rebased and green."}},
        {"id": "c2", "kind": "toolCall", "title": "Read", "callId": "b2", "text": "bake/app/src/ui/panel.rs", "timestamp": at(6)},
        {"id": "r2", "kind": "toolResult", "callId": "b2", "text": "fn panel()", "timestamp": at(7)},
        {"id": "in2", "kind": "message", "role": "user", "text": "Hello from a computer this app doesn't know.", "timestamp": at(8),
         "agent": {"direction": "in", "kind": "peer", "peer": "h0000unknown::@ghost", "summary": "Hello from a computer this app doesn't know."}},
        {"id": "m1", "kind": "message", "role": "assistant", "text": "Done; both sides are in sync.", "timestamp": at(9)},
    ]))
    .unwrap();
    stream.send(feed::source::Message::Batch(feed::source::Batch { seq: 1, events: items.into_iter().map(feed::wire::Event::Upsert).collect() })).unwrap();
    stream.send(feed::source::Message::CaughtUp).unwrap();
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::session("a")));
    until(&mut rt, |s| s.panes.get("a").is_some_and(|p| !p.blocks.is_empty()));
    settle(&mut rt);
    (rt, stream)
}

fn row_text(rt: &Runtime<App>, id: &str) -> Vec<String> {
    let scope = format!("/agent-{id}/");
    rt.elements().into_iter().filter(|e| e.path.contains(&scope)).filter_map(|e| e.text).filter(|t| !t.is_empty()).collect()
}

#[test]
fn one_agent_reads_the_same_both_ways_and_an_unknown_computer_never_shows_its_id() {
    if !isolated("agent_rows::one_agent_reads_the_same_both_ways_and_an_unknown_computer_never_shows_its_id") {
        return;
    }
    let dir = Dir::new("agent-rows");
    let (rt, _stream) = conversation(&dir, (1440.0, 900.0), json!({}));
    let from = row_text(&rt, "in1");
    let to = row_text(&rt, "s1");
    assert!(from.contains(&"From @fe-nav".to_string()) && from.contains(&"on forge-agents".to_string()), "{from:?}");
    assert!(to.contains(&"To @fe-nav".to_string()) && to.contains(&"on forge-agents".to_string()), "{to:?}");
    assert_eq!(from[0], "F", "the badge shows the agent's initial: {from:?}");
    assert_eq!(to[0], "F", "the reply's badge matches: {to:?}");
    let label = |id: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(&format!("agent-{id}"))).and_then(|e| e.label).unwrap_or_default();
    assert!(label("in1").starts_with("From @fe-nav on forge-agents") && label("s1").starts_with("To @fe-nav on forge-agents"), "{} / {}", label("in1"), label("s1"));

    let incoming = feed::item::AgentMessage { direction: "in".into(), kind: "peer".into(), peer: Some("forge-agents::@fe-nav".into()), ..Default::default() };
    let outgoing = feed::item::AgentMessage { direction: "out".into(), kind: "send".into(), peer: Some("he9e165a4c12a::@fe-nav".into()), ..Default::default() };
    let (a, b) = (crate::ui::peers::who(&rt.state, "a", &incoming), crate::ui::peers::who(&rt.state, "a", &outgoing));
    assert_eq!((&a, a.initial(), a.hue()), (&b, b.initial(), b.hue()), "From and To are one agent with one colour");
    let channel = feed::item::AgentMessage { channel: Some("team".into()), ..incoming.clone() };
    let c = crate::ui::peers::who(&rt.state, "a", &channel);
    assert_eq!((c.initial(), c.hue(), c.shown.as_str()), (a.initial(), a.hue(), "@fe-nav · #team"), "a channel message keeps the agent's colour and names its channel");

    let ghost = row_text(&rt, "in2");
    assert!(ghost.contains(&"From @ghost".to_string()), "{ghost:?}");
    assert!(!rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|t| t.contains("h0000unknown") || t.contains("he9e165a4c12a")) || e.label.as_deref().is_some_and(|t| t.contains("h0000unknown") || t.contains("he9e165a4c12a"))), "a host id is never shown");
}

#[test]
fn the_same_computer_is_not_named() {
    if !isolated("agent_rows::the_same_computer_is_not_named") {
        return;
    }
    let dir = Dir::new("agent-rows-local");
    let (rt, _stream) = conversation(&dir, (1440.0, 900.0), json!({"id": "he9e165a4c12a", "name": "forge-agents", "state": "connected"}));
    let outgoing = feed::item::AgentMessage { direction: "out".into(), kind: "send".into(), peer: Some("he9e165a4c12a::@fe-nav".into()), ..Default::default() };
    assert_eq!(crate::ui::peers::who(&rt.state, "a", &outgoing).computer, None, "an agent on the chat's own computer is just its name");
}

#[test]
fn shot() {
    let Some(out) = std::env::var_os("AGENTHAIL_SHOT_DIR").map(std::path::PathBuf::from) else { return };
    if !isolated("agent_rows::shot") {
        return;
    }
    let dir = Dir::new("agent-rows-shot");
    let size = (1100.0, 800.0);
    let gpu = rune::render::Gpu::headless();
    let mut renderer = rune::render::Renderer::new(&gpu.device, rune::render::OFFSCREEN_FORMAT);
    for dark in [true, false] {
        for focus in [true, false] {
            let (mut rt, _stream) = conversation(&dir, size, json!({}));
            rt.set_system_dark(dark);
            rt.update(move |s, _| {
                s.ov.inspector.set_open(false);
                crate::transcript::set_focus(s, focus);
            });
            settle(&mut rt);
            let target = rune::render::Offscreen::new(&gpu.device, size.0 as u32, size.1 as u32);
            rt.frame(DT);
            renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, &mut rt);
            let name = format!("agent-rows-{}-{}.png", if dark { "dark" } else { "light" }, if focus { "focus" } else { "show-work" });
            rune::render::write_png(&out.join(name), size.0 as u32, size.1 as u32, &target.read(&gpu.device)).unwrap();
        }
    }
    std::mem::forget(renderer);
    std::mem::forget(gpu);
}

#[test]
fn a_computer_learned_later_names_the_rows_already_drawn() {
    if !isolated("agent_rows::a_computer_learned_later_names_the_rows_already_drawn") {
        return;
    }
    let dir = Dir::new("agent-rows-later");
    let (mut rt, _stream) = conversation(&dir, (1440.0, 900.0), json!({}));
    let alone = vec![session("a", 0, json!({"name": "fe-chat", "capabilities": {"send": true}}))];
    send(&rt, Bg::Overview(Box::new(fetched(recorded(2, alone)))));
    settle(&mut rt);
    assert!(!row_text(&rt, "s1").contains(&"on forge-agents".to_string()), "an unknown computer isn't named");
    let both = vec![session("a", 0, json!({"name": "fe-chat", "capabilities": {"send": true}})), session("r", 1, json!({"name": "fe-nav", "host": {"id": "he9e165a4c12a", "name": "forge-agents", "state": "connected"}}))];
    send(&rt, Bg::Overview(Box::new(fetched(recorded(3, both)))));
    settle(&mut rt);
    assert!(row_text(&rt, "s1").contains(&"on forge-agents".to_string()), "once the computer is known the row names it: {:?}", row_text(&rt, "s1"));
}
