use super::*;

fn facts() -> Facts {
    let mut f = Facts { listed: true, ..Facts::default() };
    f.projects.insert("p1".into(), ProjectFacts { archived: false, lead: Some("lead1".into()) });
    f.projects.insert("p2".into(), ProjectFacts { archived: false, lead: None });
    f.sessions.insert("lead1".into(), Some("boss".into()));
    f.sessions.insert("s1".into(), None);
    f.sessions.insert("s2".into(), Some("helper".into()));
    f.slots.get_or_insert_default().insert(map());
    f
}

fn map() -> SlotId {
    SlotId { host: "forge".into(), ext: "atlas".into(), name: "map".into() }
}

fn run(nav: &mut Nav, f: &Facts, ev: Event) -> Vec<Effect> {
    step(nav, f, ev).into_iter().collect()
}

fn go(nav: &mut Nav, f: &Facts, route: Route) {
    run(nav, f, Event::Go(route));
}

fn work() -> Route {
    Route::Work { key: WorkKey::new("repo", "W1") }
}

fn decisions(key: &str) -> Route {
    Route::Project { key: key.into(), view: ProjectView::Decisions }
}

#[test]
fn a_project_row_opens_its_overview_from_any_route() {
    let f = facts();
    let froms = [
        Route::Home,
        Route::project("p1"),
        decisions("p1"),
        Route::Project { key: "p1".into(), view: ProjectView::Work },
        Route::Project { key: "p1".into(), view: ProjectView::Page(map()) },
        Route::session("lead1"),
        Route::session("s1"),
        work(),
        Route::Sessions { filter: Filter::default(), project: Some("p1".into()) },
        Route::Apps,
        Route::Page { slot: map() },
        Route::NewSession { project: Some("p1".into()) },
        Route::project("p2"),
    ];
    for from in froms {
        let mut nav = Nav::new(from.clone());
        run(&mut nav, &f, Event::ProjectRow("p1".into()));
        assert_eq!(nav.route(), Some(&Route::project("p1")), "from {from:?}");
        let behind: &[Route] = if from == Route::project("p1") { &[] } else { std::slice::from_ref(&from) };
        assert_eq!(nav.state().back(), behind, "from {from:?}");
    }
}

#[test]
fn clicking_the_project_on_screen_again_changes_nothing() {
    let f = facts();
    let mut nav = Nav::new(Route::Home);
    run(&mut nav, &f, Event::ProjectRow("p1".into()));
    let shown = nav.clone();
    assert_eq!(run(&mut nav, &f, Event::ProjectRow("p1".into())), vec![]);
    assert_eq!(nav, shown, "a second click adds no history entry");
    assert_eq!(nav.state().back(), &[Route::Home]);
}

#[test]
fn a_project_row_leaves_the_old_route_and_talks_to_the_live_lead() {
    let f = facts();
    let mut nav = Nav::new(Route::session("s1"));
    let fx = run(&mut nav, &f, Event::ProjectRow("p1".into()));
    assert_eq!(
        fx,
        vec![
            Effect::Leave(Route::session("s1")),
            Effect::SwitchComposer { from: Some("s1".into()), to: Some("lead1".into()) },
            Effect::Arrive(Route::project("p1")),
            Effect::Persist,
        ]
    );
    let fx = run(&mut nav, &f, Event::ProjectRow("p2".into()));
    assert!(fx.contains(&Effect::SwitchComposer { from: Some("lead1".into()), to: None }), "a project with no live lead has no composer: {fx:?}");
}

#[test]
fn the_lead_chat_is_the_leads_session() {
    let f = facts();
    let mut nav = Nav::new(Route::project("p1"));
    run(&mut nav, &f, Event::Link { link: Link::Lead("p1".into()), now: 0.0 });
    assert_eq!(nav.route(), Some(&Route::session("lead1")));
    assert_eq!(nav.state().back(), &[Route::project("p1")]);
}

#[test]
fn going_somewhere_new_drops_the_forward_routes() {
    let f = facts();
    let mut nav = Nav::new(Route::Home);
    go(&mut nav, &f, Route::project("p1"));
    go(&mut nav, &f, Route::session("s1"));
    run(&mut nav, &f, Event::Back);
    assert_eq!(nav.state().fwd(), &[Route::session("s1")]);
    go(&mut nav, &f, work());
    assert_eq!(nav.state().fwd(), &[] as &[Route]);
    assert_eq!(nav.state().back(), &[Route::Home, Route::project("p1")]);
}

#[test]
fn back_and_forward_skip_routes_whose_subject_is_gone() {
    let mut f = facts();
    let mut nav = Nav::new(Route::Home);
    for r in [Route::project("p1"), Route::session("s1"), Route::project("p2"), Route::Page { slot: map() }, work()] {
        go(&mut nav, &f, r);
    }
    f.projects.get_mut("p2").unwrap().archived = true;
    f.slots = Some(Default::default());
    f.removed.insert("s1".into());
    assert!(nav.state().can_back(&f));

    let fx = run(&mut nav, &f, Event::Back);
    assert_eq!(nav.route(), Some(&Route::project("p1")), "the removed session, archived project and uninstalled page are passed over");
    assert_eq!(fx.first(), Some(&Effect::Leave(work())));
    assert_eq!(fx.iter().filter(|e| matches!(e, Effect::Arrive(_))).count(), 1, "only the route landed on arrives: {fx:?}");

    run(&mut nav, &f, Event::Forward);
    assert_eq!(nav.route(), Some(&work()), "forward passes over the same gone routes");
    assert_eq!(nav.state().back(), &[Route::Home, Route::project("p1"), Route::session("s1"), Route::project("p2"), Route::Page { slot: map() }], "skipped routes keep their places");

    f.projects.remove("p1");
    run(&mut nav, &f, Event::Back);
    assert_eq!(nav.route(), Some(&Route::Home), "a project removed from the catalog is passed over too");
    assert!(!nav.state().can_back(&f));
    assert_eq!(run(&mut nav, &f, Event::Back), vec![], "nothing behind: back does nothing");
    assert_eq!(nav.route(), Some(&Route::Home));
}

#[test]
fn before_the_catalog_loads_nothing_counts_as_gone() {
    let f = Facts::default();
    let mut nav = Nav::new(Route::Home);
    go(&mut nav, &f, Route::project("unknown"));
    go(&mut nav, &f, Route::Page { slot: map() });
    run(&mut nav, &f, Event::Back);
    assert_eq!(nav.route(), Some(&Route::project("unknown")));
}

#[test]
fn a_rekeyed_session_follows_its_new_id_in_every_tab() {
    let f = facts();
    let mut nav = Nav::new(Route::Home);
    go(&mut nav, &f, Route::session("s1"));
    go(&mut nav, &f, Route::project("p1"));
    run(&mut nav, &f, Event::NewTab(Route::session("s1")));
    go(&mut nav, &f, work());
    run(&mut nav, &f, Event::Back);
    run(&mut nav, &f, Event::NewTab(Route::project("p1")));
    run(&mut nav, &f, Event::Link { link: Link::Session { reference: "s1-old".into(), panel: None }, now: 0.0 });

    let fx = run(&mut nav, &f, Event::Rekeyed { from: "s1".into(), to: "s9".into() });
    assert_eq!(fx, vec![Effect::Persist]);
    assert_eq!(nav.tabs()[0].back(), &[Route::Home, Route::session("s9")]);
    assert_eq!(nav.tabs()[1].route(), Some(&Route::session("s9")));
    assert_eq!(nav.tabs()[1].fwd(), &[work()]);

    run(&mut nav, &f, Event::Rekeyed { from: "s1-old".into(), to: "s9".into() });
    assert!(matches!(&nav.tabs()[2], State::Resolving { want: Want::Session { reference, .. }, .. } if reference == "s9"), "a link waiting on the old id waits on the new one");
    assert_eq!(run(&mut nav, &f, Event::Rekeyed { from: "nobody".into(), to: "x".into() }), vec![], "a rekey that touches no tab changes nothing");
}

#[test]
fn a_work_item_follows_its_project_to_a_new_ledger_in_every_tab_and_its_history() {
    let f = facts();
    let moved = |id: &str| Route::Work { key: WorkKey::new("shared:p1", id) };
    let at = |id: &str| Route::Work { key: WorkKey::new("project:p1", id) };
    let mut nav = Nav::new(at("W3"));
    go(&mut nav, &f, at("W1"));
    run(&mut nav, &f, Event::NewTab(at("W2")));
    run(&mut nav, &f, Event::NewTab(Route::Work { key: WorkKey::new("project:p2", "W1") }));

    let fx = run(&mut nav, &f, Event::LedgerMoved { from: "project:p1".into(), to: "shared:p1".into() });
    assert_eq!(fx, vec![Effect::Persist]);
    assert_eq!((nav.tabs()[0].route(), nav.tabs()[0].back()), (Some(&moved("W1")), &[moved("W3")][..]));
    assert_eq!(nav.tabs()[1].route(), Some(&moved("W2")));
    assert_eq!(nav.tabs()[2].route(), Some(&Route::Work { key: WorkKey::new("project:p2", "W1") }), "another project's items stay");
}

#[test]
fn a_rekey_onto_a_neighbouring_route_leaves_no_repeat() {
    let f = facts();
    let mut nav = Nav::new(Route::session("a"));
    go(&mut nav, &f, Route::session("b"));
    go(&mut nav, &f, Route::session("c"));
    run(&mut nav, &f, Event::Rekeyed { from: "b".into(), to: "c".into() });
    assert_eq!(nav.state().back(), &[Route::session("a")]);
    run(&mut nav, &f, Event::Rekeyed { from: "a".into(), to: "c".into() });
    assert_eq!(nav.state().back(), &[] as &[Route]);
}

#[test]
fn a_link_to_a_listed_target_lands_at_once() {
    let f = facts();
    let mut nav = Nav::new(Route::Home);
    let fx = run(&mut nav, &f, Event::Link { link: Link::Session { reference: "@helper".into(), panel: Some(Panel::Decisions) }, now: 0.0 });
    assert_eq!(nav.route(), Some(&Route::session("s2")));
    assert_eq!(fx.last(), Some(&Effect::SelectPanel { session: "s2".into(), panel: Panel::Decisions }));
    run(&mut nav, &f, Event::Link { link: Link::Route(decisions("p1")), now: 0.0 });
    assert_eq!(nav.route(), Some(&decisions("p1")));
}

#[test]
fn a_link_before_the_catalog_lists_its_target_resolves_when_it_does() {
    let mut f = Facts::default();
    let mut nav = Nav::new(Route::Home);
    let fx = run(&mut nav, &f, Event::Link { link: Link::Lead("p1".into()), now: 5.0 });
    let State::Resolving { attempt, due, .. } = nav.state().clone() else { panic!("{:?}", nav.state()) };
    assert_eq!(due, 5.0 + LINK_WAIT);
    assert_eq!(fx, vec![Effect::Leave(Route::Home), Effect::Resolve(Want::Lead { project: "p1".into() }), Effect::WakeAt(due), Effect::Persist]);
    assert_eq!(nav.route(), None);

    assert_eq!(run(&mut nav, &f, Event::Catalog), vec![], "still unlisted: it keeps waiting");
    f = facts();
    let fx = run(&mut nav, &f, Event::Catalog);
    assert_eq!(nav.route(), Some(&Route::session("lead1")));
    assert_eq!(nav.state().back(), &[Route::Home]);
    assert_eq!(fx, vec![Effect::SwitchComposer { from: None, to: Some("lead1".into()) }, Effect::Arrive(Route::session("lead1")), Effect::Persist]);

    assert_eq!(run(&mut nav, &f, Event::Due { attempt, now: due }), vec![], "the timer of a link that resolved is stale");
    assert_eq!(nav.route(), Some(&Route::session("lead1")));
}

#[test]
fn a_link_whose_target_never_appears_times_out() {
    let f = facts();
    let mut nav = Nav::new(Route::Home);
    run(&mut nav, &f, Event::Link { link: Link::Session { reference: "@nobody".into(), panel: None }, now: 1.0 });
    let State::Resolving { attempt, due, .. } = nav.state().clone() else { panic!("{:?}", nav.state()) };
    assert_eq!(run(&mut nav, &f, Event::Due { attempt, now: due - 0.5 }), vec![], "an early wake changes nothing");
    assert!(matches!(nav.state(), State::Resolving { .. }));
    assert_eq!(run(&mut nav, &f, Event::Due { attempt: Attempt(attempt.0 + 7), now: due }), vec![], "another attempt's timer is stale");
    assert_eq!(run(&mut nav, &f, Event::Due { attempt, now: due }), vec![Effect::Persist]);
    assert_eq!(nav.state(), &State::Gone { route: Route::session("@nobody"), why: GoneWhy::NotFound, back: vec![Route::Home], fwd: vec![] });
    run(&mut nav, &f, Event::Back);
    assert_eq!(nav.route(), Some(&Route::Home));
}

#[test]
fn a_newer_link_replaces_a_waiting_one() {
    let f = Facts::default();
    let mut nav = Nav::new(Route::Home);
    run(&mut nav, &f, Event::Link { link: Link::Lead("p1".into()), now: 0.0 });
    let State::Resolving { attempt: first, .. } = nav.state().clone() else { panic!() };
    run(&mut nav, &f, Event::Link { link: Link::Lead("p2".into()), now: 1.0 });
    let State::Resolving { want, attempt: second, .. } = nav.state().clone() else { panic!() };
    assert_eq!(want, Want::Lead { project: "p2".into() });
    assert_ne!(first, second);
    assert_eq!(run(&mut nav, &f, Event::Due { attempt: first, now: 100.0 }), vec![], "the replaced link's timer is stale");
    assert_eq!(nav.state().back(), &[Route::Home], "waiting adds nothing to history");
}

#[test]
fn moving_away_from_a_waiting_link_drops_it() {
    let f = Facts::default();
    let mut nav = Nav::new(Route::Home);
    run(&mut nav, &f, Event::Link { link: Link::Lead("p1".into()), now: 0.0 });
    let fx = run(&mut nav, &f, Event::Back);
    assert_eq!(nav.route(), Some(&Route::Home));
    assert_eq!(fx, vec![Effect::Arrive(Route::Home), Effect::Persist]);
    assert_eq!(run(&mut nav, &facts(), Event::Catalog), vec![], "the dropped link does not land later");
    assert_eq!(nav.route(), Some(&Route::Home));
}

#[test]
fn a_lead_link_to_a_project_without_a_lead_is_gone() {
    let f = facts();
    let mut nav = Nav::new(Route::Home);
    let fx = run(&mut nav, &f, Event::Link { link: Link::Lead("p2".into()), now: 0.0 });
    assert_eq!(nav.state(), &State::Gone { route: Route::project("p2"), why: GoneWhy::NoLead, back: vec![Route::Home], fwd: vec![] });
    assert_eq!(fx, vec![Effect::Leave(Route::Home), Effect::Persist]);
    run(&mut nav, &f, Event::Link { link: Link::Lead("p404".into()), now: 0.0 });
    assert!(matches!(nav.state(), State::Gone { why: GoneWhy::ProjectMissing, .. }));

    let mut waiting = Nav::new(Route::Home);
    run(&mut waiting, &Facts::default(), Event::Link { link: Link::Lead("p2".into()), now: 0.0 });
    run(&mut waiting, &f, Event::Catalog);
    assert!(matches!(waiting.state(), State::Gone { why: GoneWhy::NoLead, .. }), "a lead link that waited for the catalog is gone once it lists the project without a lead");
}

#[test]
fn an_uninstalled_page_is_gone_and_comes_back_when_reinstalled() {
    let mut f = facts();
    f.slots = Some(Default::default());
    let mut nav = Nav::new(Route::Home);
    run(&mut nav, &f, Event::Link { link: Link::Route(Route::Page { slot: map() }), now: 0.0 });
    assert!(matches!(nav.state(), State::Gone { why: GoneWhy::SlotMissing, .. }));
    f.slots.get_or_insert_default().insert(map());
    let fx = run(&mut nav, &f, Event::Catalog);
    assert_eq!(nav.route(), Some(&Route::Page { slot: map() }));
    assert_eq!(fx, vec![Effect::MountPage(map()), Effect::Arrive(Route::Page { slot: map() }), Effect::Persist]);
}

#[test]
fn a_route_whose_subject_vanishes_turns_gone_in_every_tab() {
    let mut f = facts();
    let mut nav = Nav::new(Route::project("p1"));
    run(&mut nav, &f, Event::NewTab(Route::session("s1")));
    f.projects.get_mut("p1").unwrap().archived = true;
    f.removed.insert("s1".into());
    let fx = run(&mut nav, &f, Event::Catalog);
    assert_eq!(fx, vec![Effect::Leave(Route::session("s1")), Effect::SwitchComposer { from: Some("s1".into()), to: None }, Effect::Persist], "only the tab on screen leaves");
    assert!(matches!(nav.tabs()[0], State::Gone { why: GoneWhy::ProjectArchived, .. }));
    assert!(matches!(nav.tabs()[1], State::Gone { why: GoneWhy::SessionRemoved, .. }));
}

#[test]
fn closing_the_last_tab_leaves_one_on_home() {
    let f = facts();
    let mut nav = Nav::new(Route::Home);
    go(&mut nav, &f, Route::Page { slot: map() });
    let fx = run(&mut nav, &f, Event::CloseTab(0));
    assert_eq!(nav.tabs(), &[State::showing(Route::Home)]);
    assert_eq!(nav.active(), 0);
    assert_eq!(fx, vec![Effect::Leave(Route::Page { slot: map() }), Effect::UnmountPage(map()), Effect::Arrive(Route::Home), Effect::Persist]);
}

#[test]
fn closing_a_tab_shows_its_neighbour() {
    let f = facts();
    let mut nav = Nav::new(Route::Home);
    run(&mut nav, &f, Event::NewTab(Route::session("s1")));
    run(&mut nav, &f, Event::NewTab(Route::session("s2")));
    run(&mut nav, &f, Event::ActivateTab(1));
    run(&mut nav, &f, Event::CloseTab(1));
    assert_eq!((nav.active(), nav.route()), (1, Some(&Route::session("s2"))), "the tab to the right takes the closed tab's place");
    run(&mut nav, &f, Event::CloseTab(1));
    assert_eq!((nav.active(), nav.route()), (0, Some(&Route::Home)), "closing the rightmost shows the one to its left");
    run(&mut nav, &f, Event::NewTab(work()));
    let fx = run(&mut nav, &f, Event::CloseTab(0));
    assert_eq!((nav.active(), nav.route()), (0, Some(&work())), "closing a tab behind the active one keeps the same tab active");
    assert_eq!(fx, vec![Effect::Persist]);
    assert_eq!(run(&mut nav, &f, Event::CloseTab(4)), vec![]);
}

#[test]
fn each_tab_keeps_its_own_history() {
    let f = facts();
    let mut nav = Nav::new(Route::Home);
    go(&mut nav, &f, Route::project("p1"));
    run(&mut nav, &f, Event::NewTab(Route::session("s1")));
    go(&mut nav, &f, work());
    run(&mut nav, &f, Event::ActivateTab(0));
    run(&mut nav, &f, Event::Back);
    assert_eq!(nav.route(), Some(&Route::Home));
    run(&mut nav, &f, Event::ActivateTab(1));
    run(&mut nav, &f, Event::Back);
    assert_eq!(nav.route(), Some(&Route::session("s1")));
}

#[test]
fn moving_a_tab_keeps_the_same_tab_active() {
    let f = facts();
    let mut nav = Nav::new(Route::Home);
    run(&mut nav, &f, Event::NewTab(Route::session("s1")));
    run(&mut nav, &f, Event::NewTab(Route::session("s2")));
    run(&mut nav, &f, Event::ActivateTab(1));
    assert_eq!(run(&mut nav, &f, Event::MoveTab(1, 2)), vec![Effect::Persist]);
    assert_eq!((nav.active(), nav.route()), (2, Some(&Route::session("s1"))));
    run(&mut nav, &f, Event::MoveTab(0, 2));
    assert_eq!((nav.active(), nav.route()), (1, Some(&Route::session("s1"))));
    run(&mut nav, &f, Event::MoveTab(2, 0));
    assert_eq!((nav.active(), nav.route()), (2, Some(&Route::session("s1"))));
    assert_eq!(nav.tabs().iter().map(|t| t.route().cloned()).collect::<Vec<_>>(), vec![Some(Route::Home), Some(Route::session("s2")), Some(Route::session("s1"))]);
    assert_eq!(run(&mut nav, &f, Event::MoveTab(0, 3)), vec![]);
}

#[test]
fn switching_tabs_leaves_one_route_and_arrives_at_the_other() {
    let f = facts();
    let mut nav = Nav::new(Route::Project { key: "p1".into(), view: ProjectView::Page(map()) });
    let fx = run(&mut nav, &f, Event::NewTab(Route::session("s1")));
    assert_eq!(
        fx,
        vec![
            Effect::Leave(Route::Project { key: "p1".into(), view: ProjectView::Page(map()) }),
            Effect::UnmountPage(map()),
            Effect::SwitchComposer { from: None, to: Some("s1".into()) },
            Effect::Arrive(Route::session("s1")),
            Effect::Persist,
        ]
    );
    assert_eq!(run(&mut nav, &f, Event::ActivateTab(1)), vec![], "the tab already active");
}

#[test]
fn a_replaced_route_keeps_the_tabs_history_without_itself() {
    let f = facts();
    let mut nav = Nav::new(Route::Home);
    go(&mut nav, &f, Route::NewSession { project: None });
    let fx = run(&mut nav, &f, Event::Replace(Route::session("s1")));
    assert_eq!(fx, vec![Effect::Leave(Route::NewSession { project: None }), Effect::SwitchComposer { from: None, to: Some("s1".into()) }, Effect::Arrive(Route::session("s1")), Effect::Persist]);
    assert_eq!(nav.state().back(), &[Route::Home]);
    run(&mut nav, &f, Event::Back);
    assert_eq!(nav.route(), Some(&Route::Home), "back skips the form the session replaced");
}

#[test]
fn a_tab_opened_behind_sits_beside_the_active_one_and_leaves_it_on_screen() {
    let f = facts();
    let mut nav = Nav::new(Route::Home);
    run(&mut nav, &f, Event::NewTab(Route::session("s1")));
    run(&mut nav, &f, Event::ActivateTab(0));
    assert_eq!(run(&mut nav, &f, Event::OpenBehind(Route::session("s2"))), vec![Effect::Persist]);
    assert_eq!((nav.active(), nav.route()), (0, Some(&Route::Home)));
    assert_eq!(nav.tabs().iter().map(|t| t.route().cloned()).collect::<Vec<_>>(), vec![Some(Route::Home), Some(Route::session("s2")), Some(Route::session("s1"))]);
}

#[test]
fn a_tab_keeps_its_id_through_moves_and_closes_and_a_reused_slot_gets_a_new_one() {
    let f = facts();
    let mut nav = Nav::restore(vec![Route::Home, Route::session("s1"), Route::session("s2")], 1);
    let s2 = nav.ids()[2];
    run(&mut nav, &f, Event::MoveTab(2, 0));
    run(&mut nav, &f, Event::CloseTab(2));
    assert_eq!(nav.index_of(s2), Some(0));
    assert_eq!(nav.tabs()[nav.index_of(s2).unwrap()].route(), Some(&Route::session("s2")));
    run(&mut nav, &f, Event::CloseTab(1));
    run(&mut nav, &f, Event::CloseTab(0));
    assert_eq!(nav.index_of(s2), None, "the Home tab left after the last close is a new tab");
}
