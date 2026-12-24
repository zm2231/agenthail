use std::collections::HashSet;

use agenthail_ui::nav::{ProjectView, Route, SlotId, WorkKey};

use crate::kinds;

fn pages() -> Vec<Route> {
    let slot = SlotId { host: "h".into(), ext: "e".into(), name: "n".into() };
    let mut pages = vec![Route::home(), Route::apps(), Route::chats(), Route::new_chat(None), Route::session("a"), Route::work(WorkKey::new("p", "W1")), Route::app_page(slot.clone())];
    pages.extend([ProjectView::Overview, ProjectView::Decisions, ProjectView::Work, ProjectView::Page(slot)].map(|view| Route::project_view("p", view)));
    pages
}

#[test]
fn every_page_has_one_kind_that_opens_it() {
    let names: HashSet<_> = kinds::all().iter().map(|k| k.name()).collect();
    assert_eq!(names.len(), kinds::all().len(), "no two kinds share a name");
    for at in pages() {
        assert!(kinds::opens(&at) && kinds::of(&at).name() == at.kind(), "{at:?}");
        assert!(crate::link::parse(&at.url(crate::link::SCHEME)).is_some(), "{at:?} opens from its link");
    }
}

#[test]
fn a_link_that_names_no_page_is_refused() {
    for path in ["session", "session/a/b", "project", "project/a/board", "project/a/page/map", "work", "work/repo", "page", "page/forge/atlas", "apps/x", "new/x", "chats/x", "open/extra", "unknown", "unknown/a"] {
        assert!(crate::link::parse(&format!("{}://{path}", crate::link::SCHEME)).is_none(), "{path}");
    }
}

#[test]
fn no_two_kinds_keep_the_same_type_of_state() {
    let states: Vec<_> = kinds::all().iter().filter_map(|k| k.state()).map(|x| (*x).type_id()).collect();
    assert_eq!(states.iter().collect::<HashSet<_>>().len(), states.len());
}
