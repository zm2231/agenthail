use std::collections::HashMap;

use feed::tabs::NEW_SESSION;
use feed::watch::Removal;

use super::*;

#[derive(Clone, Copy, Debug)]
enum Order {
    OverviewThenRekey,
    RekeyThenOverview,
    CatalogThenRekey,
}

fn moves() -> HashMap<String, String> {
    HashMap::from([("a".to_string(), "a2".to_string()), ("c".to_string(), "c2".to_string())])
}

fn deliver(rt: &mut Runtime<App>, order: Order) {
    let moved = || sessions(&["a2", "b", "c2"]);
    let mut listed = fetched(recorded(2, moved()));
    listed.recorded.rekeyed = moves();
    let rekey = || Bg::SendSettings(String::new(), moves(), Vec::new());
    let removed = |id: &str, to: &str| Removal { id: id.into(), unlisted: false, rekeyed_to: Some(to.into()) };
    let steps = match order {
        Order::OverviewThenRekey => vec![Bg::Overview(Box::new(listed)), rekey()],
        Order::RekeyThenOverview => vec![rekey(), Bg::Overview(Box::new(listed))],
        Order::CatalogThenRekey => vec![Bg::Removed(vec![removed("a", "a2"), removed("c", "c2")]), snapshot(2, moved(), Some(&["a", "c", "a2", "c2"])), rekey()],
    };
    for step in steps {
        send(rt, step);
        rt.frame(DT);
    }
}

#[test]
fn a_moved_sessions_tab_reopen_note_and_waiting_tab_follow_it_whichever_arrives_first() {
    if !isolated("tab_move::a_moved_sessions_tab_reopen_note_and_waiting_tab_follow_it_whichever_arrives_first") {
        return;
    }
    for order in [Order::OverviewThenRekey, Order::RekeyThenOverview, Order::CatalogThenRekey] {
        let dir = Dir::new("tab-move");
        let mut rt = unframed(app(sessions(&["a", "b", "c"]), &dir));
        rt.update(|s, _| {
            for id in ["a", "b", "c"] {
                crate::over::open_session(s, id);
            }
            s.tabs.capacity = 3;
            crate::ui::new_session::show(s);
        });
        let ids = |rt: &Runtime<App>| rt.state.tabs.tabs.tabs().iter().map(|t| t.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&rt), ["b", "c", NEW_SESSION], "New Session made room by closing a");
        deliver(&mut rt, order);
        assert_eq!(ids(&rt), ["b", "c2", NEW_SESSION], "{order:?}: the open tab follows its session");
        assert_eq!(rt.state.tabs.closed.as_ref().map(|(id, _, _)| id.as_str()), Some("a2"), "{order:?}: Reopen brings back the moved session");
        rt.update(|s, _| crate::ui::tabs::close(s, NEW_SESSION));
        assert_eq!(ids(&rt), ["a2", "b", "c2"], "{order:?}: the tab New Session made room for comes back under its new id");
    }
}
