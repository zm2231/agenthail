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
    assert_eq!(chat.state.ov.needs_count(), Some(0), "nothing needs you in this fixture");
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
