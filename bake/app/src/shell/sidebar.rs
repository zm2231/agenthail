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
use crate::shell::rows::{self, ChatRow, Group, Second};
use agenthail_ui::theme::{self, BODY, BODY_STRONG, CAPTION, META, space};
use agenthail_ui::form;
use agenthail_ui::nav::Route;

use crate::App;
use crate::over::nav::opens_tabs;

const NAME_ROOM: f32 = 60.0;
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
pub const LISTED: f32 = CHILD;
const CHAT: f32 = CHILD + space::S12;
const CREW: f32 = 14.0;
const TEXT_GAP: f32 = space::S8;
const MARK_DOT: f32 = 6.0;
const PIN: f32 = 11.0;
const COMPUTER_MOST: f32 = 120.0;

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
    let r = row().key(key.into()).w_full().h(form::target(k.text_size(height))).pl(pad_left).pr(space::S8).items_center().radius(theme::radius::CONTROL).hover(theme::hover()).hover_group_pointer();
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

fn hint_if_it_fits(words: &str, said: &str, on: bool, mark: Option<El>, k: &Kit) -> El {
    let h = k.text(BODY).line_px();
    let room = rune::text::advance(words, k.text(BODY)).ceil() + mark.as_ref().map_or(0.0, |_| k.text_size(GLYPH + space::S8));
    let named = row().h(h).flex_basis(room).min_w(room).grow(1.0).gap(k.text_size(space::S8)).items_center().child(label(words, on, k)).children(mark);
    row().key("name-and-hint").grow(1.0).shrink().min_w(0.0).h(h).gap(k.text_size(space::S8)).flex_wrap().clip_soft(0.0).a11y_clip().child(named).child(row().h(h).items_center().child(hint(said, k)))
}

fn icon_button(key: impl Into<String>, glyph: &'static Icon, name: &str, k: &Kit) -> El {
    let side = form::target(k.text_size(BUTTON));
    row().key(key.into()).size(side, side).center().radius(theme::radius::PILL).hover(theme::hover()).label(name.to_string()).child(icon(glyph, k.text_size(GLYPH)).color(theme::ink2()))
}

struct Head {
    id: &'static str,
    words: &'static str,
    glyph: &'static Icon,
    hint: Option<String>,
    working: bool,
    on: bool,
    pick: fn(&mut App, &mut Tx),
    route: Option<Route>,
}

fn head_part<'a>(h: Head, k: &'a Kit) -> Part<'a> {
    Part::row(h.id, (h.words, h.hint.clone(), h.working, h.on), move || {
        let r = line(h.id, HEAD_H, CHILD, h.on, k).gap(k.text_size(space::S8)).label(h.words).child(leading(h.glyph, h.on, k));
        let mark = h.working.then(|| marks::glyph(Mark::Working, k));
        let r = match &h.hint {
            Some(words) if form::touch() => r.child(hint_if_it_fits(h.words, words, h.on, mark, k)),
            words => r.child(label(h.words, h.on, k)).children(mark).children(words.as_ref().map(|words| hint(words, k))),
        };
        let pick = h.pick;
        let r = r.on_press(move |s: &mut App, tx: &mut Tx| pick(s, tx));
        match h.route.clone() {
            Some(route) => opens_tabs(r, route),
            None => r,
        }
    })
}

fn home_keys() -> Option<String> {
    if form::touch() {
        return None;
    }
    crate::ui::bindings::read(|sc| sc.command_on(feed::shortcuts::NOW)).is_none().then(|| "⌘⇧N".to_string())
}

fn heads<'a>(s: &'a App, k: &'a Kit) -> Vec<Part<'a>> {
    let working = s.ov.d.working(&feed::derive::needs::needy(&s.ov.needs, None));
    let mut out = vec![
        head_part(Head { id: "jump", words: "Jump to", glyph: &icons::MAGNIFYING_GLASS, hint: (!form::touch()).then(|| "⌘K".into()), working: false, on: false, pick: go::jump, route: None }, k),
        head_part(Head { id: "home", words: "Home", glyph: &agenthail_ui::icons::HOME, hint: home_keys(), working: false, on: s.route() == Some(&Route::home()), pick: go::home, route: Some(Route::home()) }, k),
        head_part(Head { id: "chats", words: "Chats", glyph: &agenthail_ui::icons::MESSAGE, hint: if working > 0 { Some(format!("{working} working")) } else { (!form::touch()).then(|| "⇧⌘S".into()) }, working: working > 0, on: s.route().is_some_and(|r| r.is(agenthail_ui::nav::CHATS)), pick: go::chats, route: Some(crate::over::sessions::route()) }, k),
        head_part(Head { id: "apps", words: "Apps", glyph: &icons::EXTENSIONS, hint: None, working: false, on: s.route() == Some(&Route::apps()), pick: go::apps, route: Some(Route::apps()) }, k),
    ];
    for entry in crate::over::extensions::pinned(s) {
        let id = format!("pin-{}", entry.id());
        let on = s.route().and_then(|at| at.page()).is_some_and(|slot| crate::over::nav::entry_of(&slot) == entry.id());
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
    let add = icon_button("add-project-button", &icons::PLUS, "Add project", k).group_opacity(if form::touch() { 1.0 } else { 0.0 }, 1.0).on_press(|s: &mut App| go::add_project(s));
    row()
        .key("projects-heading")
        .w_full()
        .h(form::target(k.text_size(HEAD_H)))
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
    let side = form::target(k.text_size(CHEVRON_SLOT));
    let glyph = if open { &agenthail_ui::icons::CHEVRON_DOWN } else { &agenthail_ui::icons::CHEVRON_RIGHT };
    row()
        .key("chevron")
        .size(side, side)
        .center()
        .radius(theme::radius::PILL)
        .label(if open { "Collapse" } else { "Expand" })
        .expanded(open)
        .group_opacity(if open && !form::touch() { 0.0 } else { 1.0 }, 1.0)
        .on_press(move |s: &mut App| go::toggle(s, &key, open))
        .child(icon(glyph, k.text_size(CHEVRON)).color(theme::ink3()))
}

fn unread_dot(k: &Kit) -> El {
    let d = k.text_size(MARK_DOT);
    el().key("marks").size(d, d).radius(d / 2.0).fill(theme::accent()).label("Unread")
}

fn folded_unread(g: &Group) -> bool {
    g.needs == 0 && !g.open && g.unread
}

fn group_trailing(g: &Group, k: &Kit) -> El {
    let shown = if g.needs > 0 {
        text(g.needs.to_string()).key("needs").font(k.text(CAPTION)).color(theme::you()).a11y_hidden()
    } else if folded_unread(g) {
        row().key("unread").h(k.text_size(BUTTON)).items_center().child(unread_dot(k))
    } else {
        hint(&g.age, k)
    };
    if form::touch() {
        let more = g.key.clone().map(|key| {
            let trigger = format!("group-menu-{key}");
            placed(icon_button("project-more", &agenthail_ui::icons::MORE, &format!("Actions for {}", g.name), k), trigger.clone()).on_press(move |s: &mut App| go::project_menu(s, &key, below(&trigger)))
        });
        return row().key("trailing").pl(space::S8).shrink_by(0.0).items_center().justify_end().child(shown).children(more);
    }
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
    let mut r = line(id.clone(), HEAD_H, LEFT, g.selected, k).label(g.name.clone()).description(if g.needs > 0 { feed::derive::text::needs_you(g.needs) } else if folded_unread(g) { "Unread chats".into() } else { g.age.clone() });
    let slot = k.text_size(CHEVRON_SLOT);
    let (lead, end) = if form::touch() { (el().w(slot), Some(chevron(g, k).mr(-space::S8))) } else { (chevron(g, k), None) };
    r = r.child(lead);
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
            r = r.child(el().w(marks::tile(k) + k.text_size(space::S8))).child(name).children(folded_unread(g).then(|| row().key("trailing").pr(k.text_size(space::S8)).child(unread_dot(k)))).on_press(move |s: &mut App| go::toggle(s, rows::OTHER, open));
        }
    }
    r.children(end)
}

fn second_line(c: &ChatRow, k: &Kit) -> Option<El> {
    let words = c.second.as_ref().map(|second| {
        let (words, color) = match second {
            Second::Asks(t) => (t, theme::you()),
            Second::OnAgent(t) => (t, theme::ink2()),
            Second::Error(t) => (t, theme::fail()),
            Second::Gist(t) => (t, theme::ink2()),
        };
        text(words.clone()).key("second").font(k.text(META)).color(color).truncate()
    });
    let Some(computer) = &c.computer else { return words.map(|w| w.w_full().a11y_hidden()) };
    let name = if words.is_some() { format!("{computer} · ") } else { computer.clone() };
    let name = text(name).key("computer").font(k.text(META)).color(theme::ink3()).truncate().max_w(k.text_size(COMPUTER_MOST)).shrink_by(0.0);
    Some(row().key("second-line").w_full().child(name).children(words.map(|w| w.grow(1.0).shrink().min_w(0.0))).a11y_hidden())
}

pub fn chat_row(c: &ChatRow, base: f32, k: &Kit) -> El {
    let height = if c.second.is_some() || c.computer.is_some() { TWO_LINES } else { ONE_LINE };
    let indent = base + c.depth as f32 * CREW;
    let glyph = row().key("state").size(k.text_size(GLYPH), k.text_size(GLYPH)).center().children(c.mark.map(|m| marks::glyph(m, k)));
    let title = text(c.title.clone()).font(k.text(BODY)).color(theme::ink()).truncate().shrink().min_w(0.0).a11y_hidden();
    let room = rune::text::advance(&c.title, k.text(BODY)).ceil().min(k.text_size(NAME_ROOM));
    let lead_line = |key: &str, h: f32, words: El| {
        row()
            .key(key.to_string())
            .h(h)
            .gap(k.text_size(space::S4))
            .items_center()
            .flex_wrap()
            .clip_soft(0.0)
            .a11y_clip()
            .child(words.flex_basis(room).min_w(room).grow(1.0).shrink().h(h))
            .child(row().key("pill-slot").h(h).items_center().child(pill(&Pill::Lead, k).a11y_hidden()))
    };
    let lines = match (second_line(c, k), c.lead) {
        (Some(second), true) => {
            let words = col().key("words").justify_center().child(row().key("line1").w_full().items_center().child(title)).child(second);
            lead_line("lines", k.text_size(height), words).grow(1.0).shrink().min_w(0.0)
        }
        (second, lead) => {
            let first = if lead {
                lead_line("line1", k.text(BODY).line_px(), row().key("name").items_center().child(title.w_full())).w_full()
            } else {
                row().key("line1").w_full().items_center().child(title)
            };
            col().key("lines").grow(1.0).shrink().min_w(0.0).child(first).children(second)
        }
    };
    let trigger = format!("chat-menu-{base}-{}", c.id);
    let (menu_id, open_id, right_id) = (c.id.clone(), c.id.clone(), c.id.clone());
    let actions = if form::touch() { format!("Actions for {}", c.title) } else { "Chat actions".into() };
    let menu = placed(icon_button("chat-more", &agenthail_ui::icons::MORE, &actions, k), trigger.clone()).on_press(move |s: &mut App| {
        if let Some(at) = below(&trigger) {
            go::chat_menu(s, &menu_id, at);
        }
    });
    let slot = row().key("kind-slot").size(k.text_size(BUTTON), k.text_size(BUTTON)).center();
    let kind = match (c.menu, form::touch()) {
        (true, true) => menu.mr(-space::S8),
        (true, false) => slot.child(marks::kind(&c.surface, k).group_opacity(1.0, 0.0)).child(menu.absolute(0.0, 0.0).group_opacity(0.0, 1.0)),
        (false, _) => slot.child(marks::kind(&c.surface, k)),
    };
    let label = if c.lead { format!("{}, lead", c.title) } else { c.title.clone() };
    let mut r = line(rows::chat_key(&c.id), height, indent, c.selected, k).gap(k.text_size(TEXT_GAP)).label(label).help(c.gist.clone()).child(glyph).child(lines);
    if let Some(words) = state_words(c) {
        r = r.description(words);
    }
    if let Some(t) = &c.trailing {
        r = r.child(text(t.clone()).key("trailing").font(k.text(CAPTION)).color(theme::ink3()).a11y_hidden());
    }
    if c.marks.pinned {
        r = r.child(row().key("pinned").label("Pinned").child(icon(&agenthail_ui::icons::PIN, k.text_size(PIN)).color(theme::ink3())));
    }
    if c.marks.snoozed {
        r = r.child(row().key("snoozed").label("Snoozed").child(icon(&agenthail_ui::icons::CLOCK, k.text_size(PIN)).color(theme::ink3())));
    }
    if c.marks.unread {
        r = r.child(unread_dot(k));
    }
    opens_tabs(r.child(kind), Route::session(&c.id))
        .on_press(move |s: &mut App| go::chat(s, &open_id))
        .on_secondary_press(move |s: &mut App, at, _: &mut Tx| go::chat_menu(s, &right_id, at))
}

fn state_words(c: &ChatRow) -> Option<String> {
    let state = mark_words(c);
    let Some(computer) = &c.computer else { return state };
    Some(state.map_or_else(|| format!("On {computer}"), |state| format!("On {computer}. {state}")))
}

fn mark_words(c: &ChatRow) -> Option<String> {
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

fn more_row(g: &Group, k: &Kit) -> El {
    let key = g.key.clone();
    let words = format!("{} more", g.more);
    line(format!("more-{}", g.id()), VIEW_H, CHAT + k.text_size(GLYPH) + k.text_size(TEXT_GAP), false, k)
        .label(words.clone())
        .child(text(words).font(k.text(META)).color(theme::ink3()).grow(1.0).a11y_hidden())
        .children(g.more_unread.then(|| row().key("trailing").pr(k.text_size(space::S8)).child(unread_dot(k))))
        .on_press(move |s: &mut App| go::more_chats(s, key.as_deref()))
}

fn group_part<'a>(g: Group, k: &'a Kit) -> Part<'a> {
    let id = format!("group-{}", g.id());
    let Group { chats, more, .. } = g.clone();
    let bare = Group { chats: Vec::new(), ..g };
    let head = Group { more: 0, ..bare.clone() };
    let mut parts = vec![Part::row(bare.id(), hash(&head), move || group_head(&head, k))];
    parts.extend(chats.into_iter().map(|c| Part::row(rows::chat_key(&c.id), hash(&c), move || chat_row(&c, CHAT, k))));
    if more > 0 {
        let tail = bare.clone();
        parts.push(Part::row(format!("more-{}", bare.id()), (more, bare.more_unread, &bare.key), move || more_row(&tail, k)));
    }
    Part::group(id.clone(), version(bare.open, &parts), move || col().key(id).w_full().gap(space::S2).children(parts.into_iter().map(Part::el)))
}

pub fn sidebar(s: &App, current_project: Option<&str>, selected: Option<&str>, k: &Kit) -> El {
    if super::splits::aside(s) {
        return col();
    }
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
        let fade = k.text_size(rune_kit::shell::ROW_HEIGHT);
        let list = col().key("sidebar-list").role("list").label("Navigation").focus_group().focus_follows().w_full().pb(space::S8).gap(space::S2).children(body.into_iter().map(|b| b.el()));
        let scroll = col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(rune::ScrollSpec { stick_bottom: false })
            .scroll_fade(rune::ScrollFade::strength(fade).below_sticky().with_end(rune::ScrollFade::strength(space::S16)))
            .scroll_margin(fade);
        let scroll = super::beside::scrolls("sidebar-scroll", scroll, space::S8).child(list);
        let body = if form::touch() { col().child(scroll) } else { scroll };
        sb.body(body).build(k)
    })
}
