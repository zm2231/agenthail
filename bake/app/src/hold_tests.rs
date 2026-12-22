use super::parked;

struct View {
    name: &'static str,
    parent: Option<&'static View>,
}

static WINDOW: View = View { name: "window content", parent: None };
static CLIP: View = View { name: "clip", parent: Some(&WINDOW) };
static CONTAINER: View = View { name: "container", parent: Some(&CLIP) };
static LOOSE: View = View { name: "loose container", parent: None };

#[test]
fn a_slot_is_parked_by_the_view_rune_hosts_and_never_by_its_inner_view() {
    let parent = |v: &'static View| v.parent;
    assert_eq!(parked(&CONTAINER, parent).map(|v| v.name), Some("clip"), "the clip goes, carrying the container inside it");
    assert!(parked(&LOOSE, parent).is_none(), "a container outside any clip isn't parked");
}
