use super::*;

fn link(url: &str) -> Option<Link> {
    Link::parse(url, "agenthail")
}

fn to(route: Route) -> Option<Link> {
    Some(Link::Route(route))
}

fn slot() -> SlotId {
    SlotId { host: "forge".into(), ext: "atlas".into(), name: "map".into() }
}

#[test]
fn every_deep_link_reads_as_its_route() {
    let project = |view| to(Route::Project { key: "agenthail".into(), view });
    assert_eq!(link("agenthail://"), to(Route::Home));
    assert_eq!(link("agenthail:///"), to(Route::Home));
    assert_eq!(link("agenthail://open"), to(Route::Home));
    assert_eq!(link("AgentHail://OPEN"), to(Route::Home));
    assert_eq!(link("agenthail://project/agenthail"), project(ProjectView::Overview));
    assert_eq!(link("agenthail:///project/agenthail/"), project(ProjectView::Overview));
    assert_eq!(link("agenthail://project/agenthail/lead"), Some(Link::Lead("agenthail".into())));
    assert_eq!(link("agenthail://project/agenthail/decisions"), project(ProjectView::Decisions));
    assert_eq!(link("agenthail://project/agenthail/work"), project(ProjectView::Work));
    assert_eq!(link("agenthail://project/agenthail/page/forge/atlas/map"), project(ProjectView::Page(slot())));
    assert_eq!(link("agenthail://work/repo%3Agithub.com%2Fa%2Fb/W212"), to(Route::Work { key: WorkKey::new("repo:github.com/a/b", "W212") }));
    assert_eq!(link("agenthail://session/019a-thread"), Some(Link::Session { reference: "019a-thread".into(), panel: None }));
    assert_eq!(link("agenthail://session/@optimizer"), Some(Link::Session { reference: "@optimizer".into(), panel: None }));
    assert_eq!(link("agenthail://session/a%20b"), Some(Link::Session { reference: "a b".into(), panel: None }));
    assert_eq!(link("agenthail://session/019a/decisions"), Some(Link::Session { reference: "019a".into(), panel: Some(Panel::Decisions) }));
    assert_eq!(link("agenthail://new"), to(Route::NewSession { project: None }));
    assert_eq!(link("agenthail://new?project=agenthail"), to(Route::NewSession { project: Some("agenthail".into()) }));
    assert_eq!(link("agenthail://new?project=my%20app"), to(Route::NewSession { project: Some("my app".into()) }));
    assert_eq!(link("agenthail://apps"), to(Route::Apps));
    assert_eq!(link("agenthail://page/forge/atlas/map"), to(Route::Page { slot: slot() }));
}

#[test]
fn anything_else_is_refused() {
    for url in [
        "agenthail://session",
        "agenthail://session/%20",
        "agenthail://session/a/b",
        "agenthail://session/%zz",
        "agenthail://session/%ff",
        "agenthail://pair?endpoint=x&secret=y",
        "agenthail://unknown",
        "agenthail://open/extra",
        "agenthail://new/x",
        "agenthail://new?",
        "agenthail://new?project=",
        "agenthail://new?project=a&b=c",
        "agenthail://new?other=a",
        "agenthail://new#x",
        "agenthail://project",
        "agenthail://project/a/board",
        "agenthail://project/a/page/map",
        "agenthail://project/a/lead?x=1",
        "agenthail://work/repo",
        "agenthail://page/forge/atlas",
        "agenthail://apps/x",
        "https://session/a",
        "agenthail-bake://open",
        "agenthail:open",
        "agenthail://?x=1",
        "agenthail://open?x=1",
        "agenthail://session/a?x=1",
        "agenthail://session/a#x",
        "agenthail://user@session/a",
        "agenthail://session:1/a",
        "agenthail://project//p",
        "agenthail://session//s1",
        "agenthail://page/forge//map",
        "agenthail://session/s1//",
        "agenthail:////project/p",
    ] {
        assert_eq!(link(url), None, "{url}");
    }
}

#[test]
fn test_builds_answer_only_their_own_scheme() {
    assert_eq!(Link::parse("agenthail-bake://new", "agenthail-bake"), to(Route::NewSession { project: None }));
    assert_eq!(Link::parse("agenthail://new", "agenthail-bake"), None);
}

#[test]
fn every_link_reads_back_as_itself() {
    let odd = "a b/c?d#e%f+g:h";
    let routes = [
        Route::Home,
        Route::Apps,
        Route::NewSession { project: None },
        Route::NewSession { project: Some(odd.into()) },
        Route::project(odd),
        Route::Project { key: odd.into(), view: ProjectView::Decisions },
        Route::Project { key: odd.into(), view: ProjectView::Work },
        Route::Project { key: odd.into(), view: ProjectView::Page(SlotId { host: odd.into(), ext: "e".into(), name: "n".into() }) },
        Route::Work { key: WorkKey::new(odd, "W1") },
        Route::Page { slot: slot() },
    ];
    for route in routes {
        let url = route.url("agenthail").expect("every route but the sessions list has a link");
        assert_eq!(link(&url), to(route.clone()), "{url}");
        assert_eq!(Link::Route(route).url("agenthail"), url);
    }
    for l in [
        Link::Lead(odd.into()),
        Link::Session { reference: odd.into(), panel: None },
        Link::Session { reference: "@optimizer".into(), panel: Some(Panel::Decisions) },
        Link::Session { reference: "forge::019a".into(), panel: None },
    ] {
        let url = l.url("agenthail-bake");
        assert_eq!(Link::parse(&url, "agenthail-bake"), Some(l.clone()), "{url}");
    }
    assert_eq!(Route::session("forge::019a").url("agenthail").as_deref(), Some("agenthail://session/forge%3A%3A019a"));
    assert_eq!(link("agenthail://session/forge%3A%3A019a"), Some(Link::Session { reference: "forge::019a".into(), panel: None }), "a session's own link names it by id");
    assert_eq!(Route::Sessions { filter: Filter::default(), project: None }.url("agenthail"), None);
}
