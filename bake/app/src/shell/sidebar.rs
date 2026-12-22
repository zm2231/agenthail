use std::cell::RefCell;
use std::collections::HashMap;

use rune::{El, Icon, PointerPress, Tx, col, el, icon, row, text};
use rune_kit::Kit;
use rune_kit::shell::Sidebar;
use rune_theme_opencode::icons;

use crate::marks::{self, Mark};
use agenthail_ui::rows::{Part, hash, version};
use crate::shell::go;
use crate::shell::pills::{Pill, pill};
use crate::shell::rows::{self, ChatRow, Group, Second, View, ViewRow};
use agenthail_ui::theme::{self, BODY, BODY_STRONG, CAPTION, META, space};
use agenthail_ui::nav::Route;

use crate::App;
use crate::over::nav::opens_tabs;

const HEAD_H: f32 = 30.0;
const VIEW_H: f32 = 28.0;
const ONE_LINE: f32 = 30.0;
const TWO_LINES: f32 = 44.0;
const LEFT: f32 = 4.0;
const CHEVRON_SLOT: f32 = 14.0;
const CHEVRON: f32 = 10.0;
const MONO: f32 = 18.0;
const GLYPH: f32 = 14.0;
const BUTTON: f32 = 20.0;
const CHILD: f32 = LEFT + CHEVRON_SLOT;
const CREW: f32 = 14.0;
const TEXT_GAP: f32 = space::S12;
const MARK_DOT: f32 = 6.0;

thread_local! {
    static PLACED: RefCell<HashMap<String, [f32; 4]>> = RefCell::default();
}

fn placed(e: El, id: String) -> El {
    e.on_layout(move |_: &mut App, r: [f32; 4]| PLACED.with_borrow_mut(|p| _ = p.insert(id.clone(), r)))
}

fn below(id: &str) -> Option<PointerPress> {
    PLACED.with_borrow(|p| p.get(id).map(|r| PointerPress { x: r[0], y: r[1] + r[3] }))
}

fn line(key: impl Into<String>, height: f32, pad_left: f32, on: bool, k: &Kit) -> El {
    let r = row().key(key.into()).w_full().h(k.text_size(height)).pl(pad_left).pr(space::S8).items_center().radius(theme::radius::CONTROL).hover(theme::hover()).hover_group_pointer();
    if on { r.fill(theme::selected()) } else { r }
}

fn ink_for(on: bool) -> rune::Color {
    if on { theme::ink() } else { theme::ink2() }
}

fn leading(glyph: &'static Icon, on: bool, k: &Kit) -> El {
    row().size(k.text_size(MONO), k.text_size(MONO)).center().child(icon(glyph, k.text_size(GLYPH)).color(ink_for(on))).a11y_hidden()
}

fn hint(words: &str, k: &Kit) -> El {
    text(words.to_string()).font(k.text(CAPTION)).color(theme::ink3()).a11y_hidden()
}

fn label(words: &str, on: bool, k: &Kit) -> El {
    text(words.to_string()).font(k.text(BODY)).color(ink_for(on)).truncate().grow(1.0).shrink().min_w(0.0).a11y_hidden()
}

fn icon_button(key: impl Into<String>, glyph: &'static Icon, name: &str, k: &Kit) -> El {
    let side = k.text_size(BUTTON);
    row().key(key.into()).size(side, side).center().radius(theme::radius::PILL).hover(theme::hover()).label(name.to_string()).child(icon(glyph, k.text_size(GLYPH)).color(theme::ink2()))
}

struct Head {
    id: &'static str,
    words: &'static str,
    glyph: &'static Icon,
    hint: Option<String>,
    on: bool,
    pick: fn(&mut App, &mut Tx),
    route: Option<Route>,
}

fn head_part<'a>(h: Head, k: &'a Kit) -> Part<'a> {
    Part::row(h.id, (h.words, h.hint.clone(), h.on), move || {
        let mut r = line(h.id, HEAD_H, CHILD, h.on, k).gap(k.text_size(space::S8)).label(h.words).child(leading(h.glyph, h.on, k)).child(label(h.words, h.on, k));
        if let Some(words) = &h.hint {
            r = r.child(hint(words, k));
        }
        let pick = h.pick;
        let r = r.on_press(move |s: &mut App, tx: &mut Tx| pick(s, tx));
        match h.route.clone() {
            Some(route) => opens_tabs(r, route),
            None => r,
        }
    })
}

fn home_keys() -> Option<String> {
    crate::ui::bindings::read(|sc| sc.command_on(feed::shortcuts::NOW)).is_none().then(|| "⌘⇧N".to_string())
}

fn heads<'a>(s: &'a App, k: &'a Kit) -> Vec<Part<'a>> {
    let working = s.ov.d.working(&feed::derive::needs::needy(&s.ov.needs, None));
    let mut out = vec![
        head_part(Head { id: "jump", words: "Jump to", glyph: &icons::MAGNIFYING_GLASS, hint: Some("⌘K".into()), on: false, pick: go::jump, route: None }, k),
        head_part(Head { id: "home", words: "Home", glyph: &agenthail_ui::icons::HOME, hint: home_keys(), on: s.route() == Some(&Route::Home), pick: go::home, route: Some(Route::Home) }, k),
        head_part(Head { id: "chats", words: "Chats", glyph: &agenthail_ui::icons::MESSAGE, hint: Some(if working > 0 { format!("{working} working") } else { "⇧⌘S".into() }), on: matches!(s.route(), Some(Route::Sessions { .. })), pick: go::chats, route: Some(crate::over::sessions::route()) }, k),
        head_part(Head { id: "apps", words: "Apps", glyph: &icons::EXTENSIONS, hint: None, on: s.route() == Some(&Route::Apps), pick: go::apps, route: Some(Route::Apps) }, k),
    ];
    for entry in crate::over::extensions::pinned(s) {
        let id = format!("pin-{}", entry.id());
        let on = s.route().and_then(Route::page).is_some_and(|slot| crate::over::nav::entry_of(slot) == entry.id());
        out.push(Part::row(id.clone(), (format!("{entry:?}"), on), move || {
            let mut r = line(id.clone(), HEAD_H, CHILD, on, k).gap(k.text_size(space::S8)).label(entry.label.clone()).child(leading(crate::over::extensions::entry_icon(&entry), on, k)).child(label(&entry.label, on, k));
            if let Some(b) = entry.badge.clone() {
                r = r.child(pill(&Pill::Badge(b), k));
            }
            r.on_press(move |s: &mut App| crate::over::extensions::open(s, &entry))
        }));
    }
    out
}

fn projects_heading(k: &Kit) -> El {
    let add = icon_button("add-project-button", &icons::PLUS, "Add project", k).group_opacity(0.0, 1.0).on_press(|s: &mut App| go::add_project(s));
    row()
        .key("projects-heading")
        .w_full()
        .h(k.text_size(HEAD_H))
        .pl(CHILD)
        .pr(space::S8)
        .pt(space::S8)
        .items_center()
        .hover_group_pointer()
        .role("heading")
        .label("Projects")
        .child(text("Projects".to_string()).font(k.text(META)).color(theme::ink3()).grow(1.0).a11y_hidden())
        .child(add)
}

fn chevron(g: &Group, k: &Kit) -> El {
    let (key, open) = (g.key.clone().unwrap_or_else(|| rows::OTHER.into()), g.open);
    let side = k.text_size(CHEVRON_SLOT);
    let glyph = if open { &agenthail_ui::icons::CHEVRON_DOWN } else { &agenthail_ui::icons::CHEVRON_RIGHT };
    row()
        .key("chevron")
        .size(side, side)
        .center()
        .radius(theme::radius::PILL)
        .label(if open { "Collapse" } else { "Expand" })
        .expanded(open)
        .group_opacity(if open { 0.0 } else { 1.0 }, 1.0)
        .on_press(move |s: &mut App| go::toggle(s, &key, open))
        .child(icon(glyph, k.text_size(CHEVRON)).color(theme::ink3()))
}

fn group_trailing(g: &Group, k: &Kit) -> El {
    let shown = if g.needs > 0 { pill(&Pill::Needs(g.needs), k) } else { hint(&g.age, k) };
    let mut slot = row().key("trailing").h(k.text_size(BUTTON)).items_center().justify_end().child(shown.group_opacity(if g.selected { 0.0 } else { 1.0 }, 0.0));
    if let Some(key) = g.key.clone() {
        let trigger = format!("group-menu-{key}");
        let (new_key, menu_key) = (key.clone(), key);
        let rest = if g.selected { 1.0 } else { 0.0 };
        let new = icon_button("new-chat", &icons::PLUS, "New chat", k).on_press(move |s: &mut App, tx: &mut Tx| go::new_chat(s, &new_key, tx));
        let menu = placed(icon_button("project-more", &agenthail_ui::icons::MORE, "Project actions", k), trigger.clone()).on_press(move |s: &mut App| go::project_menu(s, &menu_key, below(&trigger)));
        slot = slot.child(row().key("actions").absolute(0.0, 0.0).w_full().h_full().items_center().justify_end().gap(space::S2).group_opacity(rest, 1.0).child(new).child(menu));
    }
    slot.w(k.text_size(BUTTON * 2.0 + space::S2))
}

fn group_head(g: &Group, k: &Kit) -> El {
    let id = g.id();
    let mut r = line(id.clone(), HEAD_H, LEFT, g.selected, k).label(g.name.clone()).description(if g.needs > 0 { format!("{} need you", g.needs) } else { g.age.clone() }).child(chevron(g, k));
    let name = text(g.name.clone()).key("name").font(k.text(BODY_STRONG)).color(theme::ink()).truncate().grow(1.0).shrink().min_w(0.0).a11y_hidden();
    match g.key.clone() {
        Some(key) => {
            let menu_key = key.clone();
            r = r
                .child(row().key("monogram-slot").size(marks::tile(k), marks::tile(k)).center().child(marks::monogram(&g.name, k)).a11y_hidden())
                .child(el().w(k.text_size(space::S8)))
                .child(name)
                .child(group_trailing(g, k));
            r = opens_tabs(r, Route::project(key.clone()))
                .on_press(move |s: &mut App| go::project(s, &key))
                .on_secondary_press(move |s: &mut App, at, _: &mut Tx| go::project_menu(s, &menu_key, Some(at)));
        }
        None => {
            let open = g.open;
            r = r.child(el().w(marks::tile(k) + k.text_size(space::S8))).child(name).on_press(move |s: &mut App| go::toggle(s, rows::OTHER, open));
        }
    }
    r
}

fn view_row(key: &str, v: &ViewRow, k: &Kit) -> El {
    let (words, glyph) = match v.view {
        View::Decisions => ("Decisions", &agenthail_ui::icons::INBOX),
        View::Work => ("Work", &agenthail_ui::icons::LAYERS),
    };
    let id = format!("view-{key}-{words}");
    let mut r = line(id, VIEW_H, CHILD, v.selected, k).gap(k.text_size(TEXT_GAP)).label(words).child(row().size(k.text_size(GLYPH), k.text_size(GLYPH)).center().child(icon(glyph, k.text_size(GLYPH)).color(theme::ink3())).a11y_hidden()).child(label(words, v.selected, k));
    if v.view == View::Decisions && v.count > 0 {
        r = r.description(format!("{} waiting on you", v.count)).child(text(v.count.to_string()).font(k.text(CAPTION)).color(theme::you()).a11y_hidden());
    }
    let (key, view) = (key.to_string(), v.view);
    opens_tabs(r, go::view_route(&key, view)).on_press(move |s: &mut App| go::view(s, &key, view))
}

fn second_line(second: &Second, k: &Kit) -> El {
    let (words, color) = match second {
        Second::Asks(t) => (t, theme::you()),
        Second::OnAgent(t) => (t, theme::ink2()),
        Second::Error(t) => (t, theme::fail()),
        Second::Gist(t) => (t, theme::ink2()),
    };
    text(words.clone()).key("second").font(k.text(META)).color(color).truncate().w_full().a11y_hidden()
}

pub fn chat_row(c: &ChatRow, k: &Kit) -> El {
    let height = if c.second.is_some() { TWO_LINES } else { ONE_LINE };
    let indent = CHILD + c.depth as f32 * CREW;
    let glyph = row().key("state").size(k.text_size(GLYPH), k.text_size(GLYPH)).center().children(c.mark.map(|m| marks::glyph(m, k)));
    let mut first = row().key("line1").w_full().gap(k.text_size(space::S4)).items_center().child(text(c.title.clone()).font(k.text(BODY)).color(theme::ink()).truncate().shrink().min_w(0.0).a11y_hidden());
    if c.lead {
        first = first.child(pill(&Pill::Lead, k));
    }
    let lines = col().key("lines").grow(1.0).shrink().min_w(0.0).child(first).children(c.second.as_ref().map(|t| second_line(t, k)));
    let trigger = format!("chat-menu-{}", c.id);
    let (menu_id, open_id, right_id) = (c.id.clone(), c.id.clone(), c.id.clone());
    let menu = placed(icon_button("chat-more", &agenthail_ui::icons::MORE, "Chat actions", k), trigger.clone()).absolute(0.0, 0.0).group_opacity(0.0, 1.0).on_press(move |s: &mut App| {
        if let Some(at) = below(&trigger) {
            go::chat_menu(s, &menu_id, at);
        }
    });
    let slot = row().key("kind-slot").size(k.text_size(BUTTON), k.text_size(BUTTON)).center();
    let kind = if c.menu { slot.child(marks::kind(&c.surface, k).group_opacity(1.0, 0.0)).child(menu) } else { slot.child(marks::kind(&c.surface, k)) };
    let mut r = line(rows::chat_key(&c.id), height, indent, c.selected, k).gap(k.text_size(TEXT_GAP)).label(c.title.clone()).help(c.gist.clone()).child(glyph).child(lines);
    if let Some(words) = state_words(c) {
        r = r.description(words);
    }
    if let Some(t) = &c.trailing {
        r = r.child(text(t.clone()).key("trailing").font(k.text(CAPTION)).color(theme::ink3()).a11y_hidden());
    }
    if c.marks.any() {
        let d = k.text_size(MARK_DOT);
        r = r.child(el().key("marks").size(d, d).radius(d / 2.0).fill(theme::ink3()).label(marks_words(c.marks)));
    }
    opens_tabs(r.child(kind), Route::session(&c.id))
        .on_press(move |s: &mut App| go::chat(s, &open_id))
        .on_secondary_press(move |s: &mut App, at, _: &mut Tx| go::chat_menu(s, &right_id, at))
}

fn state_words(c: &ChatRow) -> Option<String> {
    let state = match c.mark? {
        Mark::Working => "Working",
        Mark::YourMove => "Your move",
        Mark::OnAgent => "Waiting on another agent",
        Mark::Queued => "Queued",
        Mark::Failed => "Failed",
    };
    Some(match &c.second {
        Some(Second::Asks(t) | Second::OnAgent(t) | Second::Error(t)) => format!("{state}: {t}"),
        Some(Second::Gist(_)) | None => state.to_string(),
    })
}

fn marks_words(m: crate::ui::session_menu::Marks) -> String {
    [(m.pinned, "Pinned"), (m.unread, "Unread"), (m.snoozed, "Snoozed")].into_iter().filter(|(on, _)| *on).map(|(_, w)| w).collect::<Vec<_>>().join(", ")
}

fn more_row(g: &Group, k: &Kit) -> El {
    let key = g.key.clone();
    let words = format!("{} more", g.more);
    line(format!("more-{}", g.id()), VIEW_H, CHILD + k.text_size(GLYPH) + k.text_size(TEXT_GAP), false, k)
        .label(words.clone())
        .child(text(words).font(k.text(META)).color(theme::ink3()).a11y_hidden())
        .on_press(move |s: &mut App| go::more_chats(s, key.as_deref()))
}

fn group_part<'a>(g: Group, k: &'a Kit) -> Part<'a> {
    let id = format!("group-{}", g.id());
    let key = g.key.clone().unwrap_or_default();
    let Group { views, chats, more, .. } = g.clone();
    let bare = Group { views: Vec::new(), chats: Vec::new(), ..g };
    let head = Group { more: 0, ..bare.clone() };
    let mut parts = vec![Part::row(bare.id(), hash(&head), move || group_head(&head, k))];
    if bare.open {
        parts.extend(views.into_iter().map(|v| {
            let key = key.clone();
            Part::row(format!("view-{key}-{:?}", v.view), hash(&v), move || view_row(&key, &v, k))
        }));
        parts.extend(chats.into_iter().map(|c| Part::row(rows::chat_key(&c.id), hash(&c), move || chat_row(&c, k))));
        if more > 0 {
            let tail = bare.clone();
            parts.push(Part::row(format!("more-{}", bare.id()), (more, &bare.key), move || more_row(&tail, k)));
        }
    }
    Part::group(id.clone(), version(bare.open, &parts), move || col().key(id).w_full().gap(space::S2).children(parts.into_iter().map(Part::el)))
}

pub fn sidebar(s: &App, current_project: Option<&str>, selected: Option<&str>, k: &Kit) -> El {
    sidebar_part(s, current_project, selected, k).el()
}

pub fn sidebar_part<'a>(s: &'a App, current_project: Option<&str>, selected: Option<&str>, k: &'a Kit) -> Part<'a> {
    let heads = heads(s, k);
    let listed = rows::projects(s, current_project, selected);
    let mut body: Vec<Part<'a>> = vec![Part::row("projects-heading", (), move || projects_heading(k))];
    body.extend(listed.groups.into_iter().map(|g| group_part(g, k)));
    if s.earlier.activity_missing {
        body.push(Part::row("activity-unread", (), move || crate::over::earlier::activity_note(s, k).unwrap_or_else(col)));
    }
    body.extend(crate::over::projects::sidebar_parts(s, listed.more, k));
    let v = version((), heads.iter().chain(&body));
    Part::group("sidebar", v, move || {
        let mut sb = Sidebar::new().label("Navigation").inset(0.0).header_gap(space::S2).header_padding(0.0, space::S8).row_gap(space::S2);
        for h in heads {
            sb = sb.header(h.el());
        }
        for b in body {
            sb = sb.child(b.el());
        }
        sb.build(k)
    })
}
