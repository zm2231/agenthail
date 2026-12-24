use super::rows_memo_lines::settle;
use super::text_scale::laid_out;
use super::*;

fn texts(rt: &Runtime<App>) -> Vec<(String, [f32; 4], String)> {
    rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| Some((e.text?, e.rect, e.path))).collect()
}

#[test]
fn nothing_needing_you_hides_the_toolbar_count_and_home_says_active_now() {
    if !isolated("polish::nothing_needing_you_hides_the_toolbar_count_and_home_says_active_now") {
        return;
    }
    let dir = Dir::new("polish-home");
    let chat = laid_out(1.0, "session", &dir);
    assert_eq!(crate::over::needs_count(&chat.state), Some(0), "nothing needs you in this fixture");
    let shown = texts(&chat);
    assert!(shown.iter().any(|(t, _, _)| t == "Show work"), "the chat's toolbar is drawn");
    assert!(!shown.iter().any(|(t, _, _)| t.ends_with("need you")), "the toolbar shows no count when nothing needs you: {:?}", shown.iter().map(|t| &t.0).collect::<Vec<_>>());
    let rt = laid_out(1.0, "now", &dir);
    let shown = texts(&rt);
    assert!(shown.iter().any(|(t, _, _)| t == "active now"), "a project active just now says so");
    assert!(!shown.iter().any(|(t, _, _)| t.ends_with("now ago")), "no time reads 'now ago'");
}

#[test]
fn overview_changes_counts_end_at_the_same_inset_as_their_total() {
    if !isolated("polish::overview_changes_counts_end_at_the_same_inset_as_their_total") {
        return;
    }
    let dir = Dir::new("polish-changes");
    let mut rt = laid_out(1.0, "session", &dir);
    super::panel_card::with_an_edit(&mut rt, "a");
    rt.update(|s, _| s.ov.inspector.set_open(true));
    settle(&mut rt);
    let shown = texts(&rt);
    let mut counts: Vec<[f32; 4]> = shown.iter().filter(|(t, _, p)| t.starts_with('−') && p.contains("panel-body-overview")).map(|(_, r, _)| *r).collect();
    counts.sort_by(|a, b| a[1].total_cmp(&b[1]));
    assert!(counts.len() >= 2, "the Overview lists the total and the edited file with their counts: {counts:?}");
    let total = [counts[0][0] + counts[0][2]];
    let rows: Vec<f32> = counts[1..].iter().map(|r| r[0] + r[2]).collect();
    for end in rows {
        assert!((end - total[0]).abs() < 0.5, "a file's counts end where the total's do: {end} vs {}", total[0]);
    }
}

fn presented(rt: &Runtime<App>, words: &str, within: &str) -> Option<(rune::Color, [f32; 4])> {
    rt.elements().into_iter().find(|e| !e.exiting && e.text.as_deref() == Some(words) && e.path.contains(within)).map(|e| (e.text_color.unwrap_or(rune::Color::TRANSPARENT), e.rect))
}

#[test]
fn a_wait_on_an_unnamed_chat_reads_another_chat_in_plain_ink() {
    if !isolated("polish::a_wait_on_an_unnamed_chat_reads_another_chat_in_plain_ink") {
        return;
    }
    let dir = Dir::new("polish-unnamed-wait");
    let mut rt = super::lead_chat::lead_chat(&dir, json!({"display": {"kind": "idle", "label": "Waiting on @w1, a session"}}), false, (1440.0, 900.0));
    for (where_, route) in [("the lead's chat", None), ("the project Overview", Some(agenthail_ui::nav::Route::project("p1")))] {
        if let Some(route) = route {
            rt.update(move |s, _| crate::over::nav::go(s, route.clone()));
            settle(&mut rt);
        }
        let (ink, _) = presented(&rt, "another chat", "lead-line").unwrap_or_else(|| panic!("{where_}: the crew line says another chat"));
        assert_eq!(ink, agenthail_ui::theme::ink2(), "{where_}: in plain ink, not a name's colour");
        assert!(presented(&rt, "@w1", "lead-line").is_some(), "{where_}: a named chat keeps its name");
        let said: Vec<(String, String)> = texts(&rt).into_iter().filter(|(t, _, _)| t.contains("a session")).map(|(t, _, p)| (t, p)).collect();
        assert!(said.is_empty(), "{where_}: nothing says 'a session': {said:?}");
        for e in rt.elements().into_iter().filter(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.starts_with("Waiting on @w1"))) {
            assert_ne!(e.text_color, Some(agenthail_ui::theme::you()), "{where_}: a wait on another chat is not drawn as waiting on you: {}", e.path);
        }
    }
}

#[test]
fn an_empty_waiting_on_you_lane_head_is_plain() {
    if !isolated("polish::an_empty_waiting_on_you_lane_head_is_plain") {
        return;
    }
    let dir = Dir::new("polish-lane-zero");
    let mut rt = laid_out(1.0, "project", &dir);
    rt.update(|s, _| crate::over::lanes::open(s, "p1", None));
    settle(&mut rt);
    let (ink, _) = presented(&rt, "Waiting on you", "lane-head-0").expect("the Work page heads its first lane");
    assert_eq!(ink, agenthail_ui::theme::ink(), "with nothing in it, the heading is plain");
}

#[test]
fn the_project_overview_shows_what_needs_you_in_its_toolbar() {
    if !isolated("polish::the_project_overview_shows_what_needs_you_in_its_toolbar") {
        return;
    }
    use feed::derive::Group;
    use feed::derive::needs::{Need, NeedKind, Target};
    let dir = Dir::new("polish-overview-needs");
    let mut rt = laid_out(1.0, "project", &dir);
    rt.update(|s, _| {
        s.ov.needs = (0..10).map(|i| Need { kind: NeedKind::Question, group: Group::Waiting, project: "Alpha".into(), project_key: "p1".into(), title: format!("Question {i}"), who: "a".into(), at: "2026-11-27T08:50:00Z".into(), target: Target::Session("a".into()), host: String::new(), label: None, questions: 0, full: String::new() }).collect();
    });
    settle(&mut rt);
    assert!(presented(&rt, "10 need you", "project-trailing").is_some(), "the Overview's toolbar has the count: {:?}", texts(&rt).iter().map(|t| &t.0).filter(|t| t.contains("need")).collect::<Vec<_>>());
}

#[test]
fn overview_lane_heads_line_up_with_the_work_heading_and_cards() {
    if !isolated("polish::overview_lane_heads_line_up_with_the_work_heading_and_cards") {
        return;
    }
    let dir = Dir::new("polish-lane-align");
    let rt = laid_out(1.0, "project", &dir);
    let (_, work) = presented(&rt, "Work", "overview-work").expect("the Work heading");
    let heads: Vec<[f32; 4]> = ["Now", "Up next"].iter().filter_map(|t| presented(&rt, t, "board-lane-").map(|p| p.1)).collect();
    assert!(!heads.is_empty(), "the Overview shows its lanes");
    for h in heads {
        assert!((h[0] - work[0]).abs() < 0.5, "a lane head starts where Work does: {} vs {}", h[0], work[0]);
    }
}

fn lead_row_line(rt: &Runtime<App>) -> ([f32; 4], [f32; 4], Option<[f32; 4]>) {
    let within = |e: &rune::ElementInfo| !e.exiting && e.path.contains("/s-lead/");
    let all = rt.elements();
    let line = all.iter().find(|e| within(e) && e.key.as_deref() == Some("line1")).expect("the lead's row").rect;
    let title = all.iter().find(|e| within(e) && e.path.contains("/line1/") && e.text.is_some() && e.text.as_deref() != Some("Lead")).expect("its name").rect;
    let pill = all.iter().find(|e| within(e) && e.key.as_deref() == Some("pill-lead")).map(|e| e.rect);
    (line, title, pill)
}

#[test]
fn a_narrow_sidebar_drops_the_lead_pill_before_the_name() {
    if !isolated("polish::a_narrow_sidebar_drops_the_lead_pill_before_the_name") {
        return;
    }
    let dir = Dir::new("polish-lead-pill");
    let mut rt = super::lead_chat::lead_chat(&dir, json!({"name": "Coordinator of the release train"}), false, (1440.0, 900.0));
    for (width, pill_shows) in [(480.0, true), (200.0, false)] {
        rt.update(move |s, _| s.ov.sidebar.set_width(width));
        settle(&mut rt);
        let (line, title, pill) = lead_row_line(&rt);
        let pill_in_line = pill.is_some_and(|p| p[1] >= line[1] - 0.5 && p[1] + p[3] <= line[1] + line[3] + 0.5);
        assert_eq!(pill_in_line, pill_shows, "at {width}: the Lead pill shows on the name's line only while the name keeps room");
        assert!(title[2] >= 59.5, "at {width}: the name keeps at least 60 points: {title:?}");
        let name = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("s-lead")).and_then(|e| e.label).unwrap_or_default();
        assert!(name.ends_with(", lead"), "at {width}: the row still says it's the lead: {name}");
    }
}

fn centre_y(r: [f32; 4]) -> f32 {
    r[1] + r[3] / 2.0
}

fn two_line_lead_rows(rt: &Runtime<App>, at: &str) -> usize {
    let all = rt.elements();
    let mut checked = 0;
    for pill in all.iter().filter(|e| !e.exiting && e.key.as_deref() == Some("pill-lead")) {
        let Some((row, _)) = pill.path.split_once("/lines/") else { continue };
        let inside = |key: &str| all.iter().find(|e| !e.exiting && e.path.starts_with(&format!("{row}/")) && e.key.as_deref() == Some(key)).map(|e| e.rect);
        if inside("second").is_none() {
            continue;
        }
        let kind = inside("kind-slot").unwrap_or_else(|| panic!("{at}: {row} has its agent icon"));
        assert!((centre_y(pill.rect) - centre_y(kind)).abs() < 0.5, "{at}: the Lead pill {:?} is centred with the row's icon {kind:?} in {row}", pill.rect);
        if let Some(time) = inside("trailing") {
            assert!((centre_y(pill.rect) - centre_y(time)).abs() < 0.5, "{at}: the Lead pill {:?} is centred with the time {time:?} in {row}", pill.rect);
        }
        checked += 1;
    }
    checked
}

#[test]
fn the_lead_pill_on_a_two_line_row_lines_up_with_the_rows_icons() {
    if !isolated("polish::the_lead_pill_on_a_two_line_row_lines_up_with_the_rows_icons") {
        return;
    }
    let dir = Dir::new("polish-two-line-pill");
    let mut rt = super::lead_chat::lead_chat(&dir, json!({"name": "Coordinator", "display": {"kind": "waiting", "label": "Waiting on w2"}}), false, (1440.0, 900.0));
    rt.update(|s, tx| {
        crate::commands::run(s, "showChats", tx);
        let ids = ["lead", "w1", "w2", "w3"];
        let view = serde_json::from_value(json!({
            "projects": [{"id": "p1", "name": "Alpha", "counts": {"families": 4, "sessions": 4}, "collapsedFamilyIds": ids}],
            "families": ids.iter().map(|id| json!({"id": id, "rootId": id, "projectId": "p1", "members": [{"id": id}]})).collect::<Vec<_>>(),
        }))
        .unwrap();
        let page = feed::listing::Page { sessions: s.ov.d.sessions.to_vec(), view, next: None };
        crate::over::listing::show(s, feed::listing::Listing::first(page));
    });
    settle(&mut rt);
    assert!(two_line_lead_rows(&rt, "Chats") > 0, "Chats shows the lead on two lines");
    rt.update(crate::shell::go::jump);
    settle(&mut rt);
    assert!(two_line_lead_rows(&rt, "Jump") > 0, "Jump shows the lead on two lines");
}
