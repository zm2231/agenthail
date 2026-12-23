use std::collections::BTreeSet;

use feed::delivery::{Outcome, who};
use feed::handoffs::{Channel, GOAL_COMPLETED, Handoffs, Relay, TURN_FINISHED, WORDS, channel_name, rule_choices, rule_of, session_ref};
use feed::queue::Queued;
use rune::{Color, El, TextEdit, Tx, col, el, icon, row, text};
use rune_kit::{ControlSize, Kit, TextArea, TextInput};
use time::OffsetDateTime;

use super::super::handoffs::{self, Who, channels, forget, queue, relays};
use super::super::parts::{self, Blocks, section};
use super::super::{Prefs, Section, busy, saving, touch};
use crate::ui::delivery::{Asked, ask};
use agenthail_ui::dialog::Dialog;
use agenthail_ui::form::TARGET;
use agenthail_ui::icons;
use agenthail_ui::menu::{Menu, MenuItem};
use agenthail_ui::theme::{self, BODY, META, space};

const FIRST: usize = 5;

#[derive(Clone, Debug, PartialEq)]
pub enum Page {
    NewHandoff,
    EditHandoff,
    NewChannel,
    Channel,
}

#[derive(Clone, Debug, PartialEq)]
pub enum More {
    Handoff(i64),
    Channel { name: String, chats: BTreeSet<String> },
}

impl More {
    fn listed(&self, h: &Handoffs) -> bool {
        match self {
            More::Handoff(id) => h.relays.iter().any(|r| r.id == *id),
            More::Channel { name, chats } => h.channel(name).is_some_and(|c| chats_of(c) == *chats),
        }
    }
}

fn chats_of(c: &Channel) -> BTreeSet<String> {
    c.people().into_iter().map(|m| m.id).collect()
}

#[derive(Default)]
pub struct Shown {
    pub page: Option<Page>,
    pub more: Option<More>,
    pub deleting: Option<More>,
    pub all: bool,
}

impl Shown {
    pub fn close_changed(&mut self, h: &Handoffs) {
        self.more.take_if(|what| !what.listed(h));
        self.deleting.take_if(|what| !what.listed(h));
    }
}

pub struct Form {
    pub title: String,
    pub body: El,
    pub foot: El,
}

pub fn open(s: &mut Prefs, page: Page) {
    forget(s);
    s.handoffs.shown.page = Some(page);
}

pub fn back(s: &mut Prefs) -> bool {
    if s.tab != handoffs::TAB || s.handoffs.shown.page.is_none() {
        return false;
    }
    forget(s);
    s.open_select = None;
    s.handoffs.shown.page = None;
    true
}

fn small(words: impl Into<String>, color: Color, k: &Kit) -> El {
    parts::wrapped(text(words.into()).font(k.text(META)).color(color))
}

fn button(label: &str, key: String, off: bool, press: impl Fn(&mut Prefs) + 'static, k: &Kit) -> El {
    parts::button(label).control_size(ControlSize::Small).disabled(off).on_press(press).build(k).key(key)
}

fn more(key: String, about: &str, what: More, k: &Kit) -> El {
    row()
        .key(key)
        .size(TARGET, TARGET)
        .shrink_by(0.0)
        .center()
        .radius(theme::radius::CONTROL)
        .hover(theme::hover())
        .role("button")
        .label(format!("More for {about}"))
        .on_press(move |s: &mut Prefs| s.handoffs.shown.more = Some(what.clone()))
        .child(icon(&icons::MORE, k.text_size(18.0)).color(theme::ink2()))
}

fn waiting(s: &Prefs, q: &Queued, now: OffsetDateTime, off: bool, k: &Kit) -> El {
    let failed = q.evidence == "failed";
    let state = q.summary(now).replace("Delivers on the next scan", "Sends shortly");
    let mut out = col()
        .key(format!("settings-waiting-{}", q.id))
        .w_full()
        .gap(space::S2)
        .px(space::S16)
        .py(space::S12)
        .children(q.stuck().then(|| small(q.status_label(), theme::you(), k)))
        .child(parts::told(text(who(if q.target.trim().is_empty() { &q.session_id } else { &q.target })).font(k.text(BODY)).color(theme::ink())))
        .child(small(q.headline(), theme::ink2(), k).max_lines(2))
        .child(small(state, if failed { theme::fail() } else { theme::ink2() }, k));
    let mut actions = Vec::new();
    if !q.ask_id.is_empty() {
        let (session, id) = (q.session_id.clone(), q.ask_id.clone());
        actions.push(button("Open", format!("settings-queue-open-{}", q.id), false, move |s| {
            ask(Asked::Answer { session: session.clone(), ask: id.clone() });
            touch::away(s);
        }, k));
    } else if q.stuck() && !q.session_id.is_empty() {
        let session = q.session_id.clone();
        actions.push(button("Open chat", format!("settings-queue-chat-{}", q.id), false, move |s| {
            ask(Asked::ShowChat(session.clone()));
            touch::away(s);
        }, k));
    }
    if q.can_take_back() {
        let it = q.clone();
        actions.push(button("Take back", format!("settings-queue-take-{}", q.id), off, move |s| queue::take_back(s, &it), k));
    }
    if q.can_cancel() {
        let it = q.clone();
        let key = queue::cancel_key(q);
        actions.push(button("Cancel", format!("settings-{key}"), off || saving(s, &key), move |s| queue::cancel(s, &it), k));
    }
    if !actions.is_empty() {
        out = out.child(row().w_full().flex_wrap().gaps(space::S8, space::S8).pt(space::S8).children(actions));
    }
    out
}

fn sent(o: &Outcome, now: OffsetDateTime, k: &Kit) -> El {
    let color = if o.failed { theme::fail() } else { theme::ink2() };
    let from = o.from.as_ref().filter(|f| *f != "You").map(|f| format!(" · from {f}")).unwrap_or_default();
    let head = row()
        .w_full()
        .gap(space::S8)
        .child(parts::told(text(format!("To {}", o.target)).font(k.text(BODY)).color(theme::ink())).grow(1.0))
        .child(text(feed::catalog::ago(&o.created_at, now)).font(k.text(META)).color(theme::ink2()).shrink_by(0.0));
    let words = o.detail.as_deref().map(queue::close_up).filter(|d| !d.is_empty());
    col()
        .w_full()
        .gap(space::S2)
        .px(space::S16)
        .py(space::S12)
        .child(head)
        .children(words.map(|d| small(d, theme::ink2(), k).max_lines(2)))
        .child(small(format!("{}{from}", o.label), color, k))
        .children(o.problem.clone().map(|p| small(p, color, k)))
}

fn recent(s: &Prefs, h: &Handoffs, now: OffsetDateTime, k: &Kit) -> El {
    let mut rows = match &h.history {
        None => vec![parts::words("Reading recent messages…", k)],
        Some(Err(error)) => vec![parts::problem(error.clone(), k)],
        Some(Ok(history)) => {
            let list = queue::finished(h, history);
            let hidden = list.len() > FIRST && !s.handoffs.shown.all;
            let mut rows: Vec<El> = list.iter().take(if hidden { FIRST } else { list.len() }).map(|o| sent(o, now, k)).collect();
            if hidden {
                rows.push(row().w_full().px(space::S16).py(space::S8).child(button("Show all", "settings-recent-all".into(), false, |s| s.handoffs.shown.all = true, k)));
            }
            rows
        }
    };
    if rows.is_empty() {
        rows.push(parts::words("Nothing has been sent yet.", k));
    }
    section("Recent", rows, None, k)
}

fn sentence(r: &Relay) -> String {
    let (from, to) = (who(&r.from), who(&r.to));
    if r.handoff == GOAL_COMPLETED { format!("When {from} completes its goal, tell {to}") } else { format!("When {from} finishes, tell {to}") }
}

fn standing(r: &Relay, now: OffsetDateTime) -> String {
    let mut said = Vec::new();
    if rule_of(&r.pattern).0 != feed::handoffs::EVERY {
        said.push(r.rule());
    }
    if r.once {
        said.push("Once".into());
    }
    if !r.active {
        said.push("Finished".into());
    } else if r.stuck() {
        said.push("Not handing off".into());
    } else if r.paused {
        said.push("Paused, so replies until then aren't passed on".into());
    }
    if r.pending_count > 0 {
        said.push(format!("{} waiting", r.pending_count));
    }
    match r.last_fired_at.as_deref().map(|at| feed::catalog::ago(at, now)).as_deref() {
        None | Some("") => {}
        Some("now") => said.push("Last sent just now".into()),
        Some(age) => said.push(format!("Last sent {age} ago")),
    }
    said.join(" · ")
}

fn handoff(s: &Prefs, r: &Relay, now: OffsetDateTime, off: bool, k: &Kit) -> El {
    let words = sentence(r);
    let state = Some(standing(r, now)).filter(|w| !w.is_empty());
    let told = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(space::S2)
        .py(space::S8)
        .child(parts::wrapped(text(words.clone()).font(k.text(BODY)).color(theme::ink())))
        .children(state.map(|w| small(w, theme::ink2(), k)))
        .children(r.problem().map(|p| small(p, if r.stuck() { theme::fail() } else { theme::ink2() }, k)));
    let (id, paused) = (r.id, r.paused);
    let flip = r.changeable().then(|| {
        let turning = saving(s, &format!("relay-pause-{id}")) || saving(s, &format!("relay-resume-{id}"));
        parts::switch(&format!("relay-on-{id}"), &words, !paused, off || turning, move |s| relays::pause(s, id, !paused), k)
    });
    row().key(format!("settings-relay-{id}")).w_full().pl(space::S16).pr(space::S4).py(space::S4).gap(space::S4).items_center().child(told).children(flip).child(more(format!("settings-relay-more-{id}"), &words, More::Handoff(id), k))
}

fn channel(c: &Channel, k: &Kit) -> El {
    let count = c.people().len();
    let members = match count {
        0 => "No chats yet".to_string(),
        1 => "1 chat".to_string(),
        n => format!("{n} chats"),
    };
    let name = c.name.clone();
    row()
        .key(format!("settings-channel-{}", c.name))
        .w_full()
        .min_h(TARGET + space::S8)
        .gap(space::S12)
        .px(space::S16)
        .py(space::S8)
        .items_center()
        .hover(theme::hover())
        .role("button")
        .label(format!("#{}, {members}", c.name))
        .on_press(move |s: &mut Prefs| {
            channels::pick(s, name.clone());
            open(s, Page::Channel);
        })
        .child(parts::told(text(format!("#{}", c.name)).font(k.text(BODY)).color(theme::ink())).grow(1.0))
        .child(text(members).font(k.text(META)).color(theme::ink2()).shrink_by(0.0))
        .child(icon(&icons::CHEVRON_RIGHT, k.text_size(14.0)).color(theme::ink3()).shrink_by(0.0))
}

fn opens(label: &str, key: &str, page: Page, off: bool, k: &Kit) -> El {
    row().w_full().px(space::S16).py(space::S8).child(button(label, key.into(), off, move |s| open(s, page.clone()), k))
}

pub fn page(s: &Prefs, k: &Kit) -> Blocks {
    let h = match &s.base {
        None => return Blocks::new(None, vec![parts::reading("messages", k)]),
        Some(Err(_)) => return Blocks::new(None, Vec::new()),
        Some(Ok(b)) => &b.handoffs,
    };
    let now = OffsetDateTime::now_utc();
    let locked = !handoffs::writable(s);
    let off = locked || busy(s);
    let mut queue: Vec<&Queued> = h.queue.iter().collect();
    queue.sort_by_key(|q| (!q.stuck() && q.ask_id.is_empty(), !q.stuck()));
    let mut first: Vec<El> = queue.into_iter().map(|q| waiting(s, q, now, off, k)).collect();
    if first.is_empty() {
        first.push(parts::words("Nothing is waiting.", k));
    }
    first.extend(handoffs::status(s, Section::Queue, k));
    let mut rules: Vec<El> = h.relays.iter().map(|r| handoff(s, r, now, off, k)).collect();
    rules.extend(handoffs::status(s, Section::RelayRows, k));
    rules.push(opens("New handoff", "settings-relay-new", Page::NewHandoff, locked, k));
    let mut groups: Vec<El> = h.channels.iter().map(|c| channel(c, k)).collect();
    groups.push(opens("New channel", "settings-channel-new", Page::NewChannel, locked, k));
    let mut out = parts::led("Waiting to go out", first, k);
    out.rest.extend(locked.then(|| parts::failure(s, &handoffs::read_only(s), k)));
    out.rest.push(recent(s, h, now, k));
    out.rest.push(section("Automatic handoffs", rules, Some("When one chat finishes, its reply is sent to another.".into()), k));
    out.rest.push(section("Channels", groups, Some("Everyone in a channel receives what is sent to it.".into()), k));
    out
}

fn next(s: &Prefs, key: &str) -> Option<&'static str> {
    match key {
        "relay-from" if s.handoffs.relay_rule == WORDS => Some("settings-relay-pattern"),
        "relay-from" | "relay-pattern" => Some("settings-relay-to"),
        _ => None,
    }
}

struct Input {
    key: &'static str,
    section: Section,
    label: &'static str,
    hint: &'static str,
    who: Option<Who>,
    pick: for<'a> fn(&'a mut Prefs) -> &'a mut TextEdit,
}

fn input(Input { key, section, label, hint, who, pick }: Input, edit: &TextEdit, off: bool, k: &Kit) -> El {
    TextInput::new(edit)
        .label(label.to_string())
        .placeholder(hint.to_string())
        .width(None)
        .disabled(off)
        .on_edit(pick)
        .on_change(move |s: &mut Prefs, _: &mut Tx| handoffs::typed(s, section, who))
        .on_submit(move |s: &mut Prefs, tx: &mut Tx| match next(s, key) {
            Some(then) => tx.focus(then, true),
            None => tx.blur(),
        })
        .build(k)
        .key(format!("settings-{key}"))
}

fn asks(label: &str, control: El, k: &Kit) -> El {
    col().w_full().gap(space::S8).px(space::S16).py(space::S12).child(text(label.to_string()).font(k.text(BODY)).color(theme::ink()).wrap()).child(control)
}

fn finds(rows: &mut Vec<El>, s: &Prefs, who: Who, label: &str, field: El, off: bool, k: &Kit) {
    rows.push(col().w_full().child(asks(label, field, k)).children(handoffs::matches(s, who, off, k)));
}

fn foot(actions: Vec<El>) -> El {
    row().w_full().gap(space::S8).items_center().px(parts::gutter()).py(space::S8).children(actions)
}

fn when() -> Vec<(String, String)> {
    vec![("Finishes a reply".into(), TURN_FINISHED.into()), ("Completes its goal".into(), GOAL_COMPLETED.into())]
}

fn new_handoff(s: &Prefs, still: bool, layer: &mut Vec<El>, k: &Kit) -> Form {
    let f = &s.handoffs;
    let mut rows = Vec::new();
    finds(&mut rows, s, Who::From, "When this chat", input(Input { key: "relay-from", section: Section::Relays, label: "When this chat", hint: "Find a chat or @alias", who: Some(Who::From), pick: |s| &mut s.handoffs.relay_from }, &f.relay_from, still, k), still, k);
    rows.push(parts::line("Does this", None, parts::select(s, parts::Picker { key: "settings-relay-handoff", label: "Does this", disabled: still }, when(), &f.relay_handoff, layer, |s, value| {
        s.handoffs.relay_handoff = value;
        handoffs::edited(s, Section::Relays);
    }, k), k));
    rows.push(parts::line("Which replies", None, parts::select(s, parts::Picker { key: "settings-relay-rule", label: "Which replies", disabled: still }, rule_choices(".*"), &f.relay_rule, layer, |s, value| {
        s.handoffs.relay_rule = value;
        handoffs::edited(s, Section::Relays);
    }, k), k));
    if f.relay_rule == WORDS {
        rows.push(asks("Words to look for", input(Input { key: "relay-pattern", section: Section::Relays, label: "Words to look for", hint: "done", who: None, pick: |s| &mut s.handoffs.relay_pattern }, &f.relay_pattern, still, k), k));
    }
    finds(&mut rows, s, Who::To, "Tell this chat", input(Input { key: "relay-to", section: Section::Relays, label: "Tell this chat", hint: "Find a chat or @alias", who: Some(Who::To), pick: |s| &mut s.handoffs.relay_to }, &f.relay_to, still, k), still, k);
    let once = f.relay_once;
    rows.push(parts::line("Only once", None, parts::switch("relay-once", "Only once", once, still, move |s| {
        s.handoffs.relay_once = !once;
        handoffs::edited(s, Section::Relays);
    }, k), k));
    let adding = saving(s, "relay-add");
    let press = button(if adding { "Adding…" } else { "Add handoff" }, "settings-relay-add".into(), still || busy(s) || !relays::ready(s), relays::add, k);
    Form { title: "New handoff".into(), body: section("", rows, None, k), foot: foot(told(s, Section::Relays, vec![press], k)) }
}

fn told(s: &Prefs, at: Section, mut actions: Vec<El>, k: &Kit) -> Vec<El> {
    let said = handoffs::status(s, at, k).unwrap_or_else(el);
    actions.insert(0, said.w(1.0).grow(1.0).min_w(0.0));
    actions
}

fn edit_handoff(s: &Prefs, still: bool, layer: &mut Vec<El>, k: &Kit) -> Option<Form> {
    let f = &s.handoffs;
    let r = f.editing.as_ref()?;
    let mut rows = vec![asks("When this chat", parts::wrapped(text(who(&r.from)).font(k.text(BODY)).color(theme::ink2())), k)];
    rows.push(parts::line("Does this", None, parts::select(s, parts::Picker { key: "settings-relay-edit-handoff", label: "Does this", disabled: still }, when(), &f.edit_handoff, layer, |s, value| {
        s.handoffs.edit_handoff = value;
        handoffs::edited(s, Section::RelayRows);
    }, k), k));
    rows.push(parts::line("Which replies", None, parts::select(s, parts::Picker { key: "settings-relay-edit-rule", label: "Which replies", disabled: still }, rule_choices(&r.pattern), &f.edit_rule, layer, |s, value| {
        s.handoffs.edit_rule = value;
        handoffs::edited(s, Section::RelayRows);
    }, k), k));
    if f.edit_rule == WORDS {
        rows.push(asks("Words to look for", input(Input { key: "relay-edit-pattern", section: Section::RelayRows, label: "Words to look for", hint: "done", who: None, pick: |s| &mut s.handoffs.edit_pattern }, &f.edit_pattern, still, k), k));
    }
    finds(&mut rows, s, Who::EditTo, "Tell this chat", input(Input { key: "relay-edit-to", section: Section::RelayRows, label: "Tell this chat", hint: "Find a chat or @alias", who: Some(Who::EditTo), pick: |s| &mut s.handoffs.edit_to }, &f.edit_to, still, k), still, k);
    let once = f.edit_once;
    rows.push(parts::line("Only once", None, parts::switch("relay-edit-once", "Only once", once, still, move |s| {
        s.handoffs.edit_once = !once;
        handoffs::edited(s, Section::RelayRows);
    }, k), k));
    let id = r.id;
    let saving_it = saving(s, &format!("relay-edit-{id}"));
    let cancel = button("Cancel", "settings-relay-edit-cancel".into(), saving_it, relays::stop_edit, k);
    let save = button(if saving_it { "Saving…" } else { "Save" }, "settings-relay-edit-save".into(), still || busy(s), relays::save_edit, k);
    Some(Form { title: "Edit handoff".into(), body: section("", rows, None, k), foot: foot(told(s, Section::RelayRows, vec![cancel, save], k)) })
}

fn new_channel(s: &Prefs, still: bool, k: &Kit) -> Form {
    let f = &s.handoffs;
    let field = input(Input { key: "channel-name", section: Section::Channels, label: "Name", hint: "launch-review", who: None, pick: |s| &mut s.handoffs.channel_name }, &f.channel_name, still, k);
    let press = button("Create", "settings-channel-create".into(), still || busy(s) || channel_name(&f.channel_name.text).is_err(), channels::create, k);
    let about = Some("A channel's name has no spaces. You add chats to it next.".into());
    Form { title: "New channel".into(), body: section("", vec![asks("Name", field, k)], about, k), foot: foot(told(s, Section::Channels, vec![press], k)) }
}

fn channel_page(s: &Prefs, c: &Channel, still: bool, k: &Kit) -> Form {
    let f = &s.handoffs;
    let off = still || busy(s);
    let mut rows: Vec<El> = c.people().into_iter().map(|m| {
        let (channel, id) = (c.name.clone(), m.id.clone());
        let key = channels::remove_key(&channel, &id);
        let off = off || saving(s, &key);
        parts::line(&who(&m.display), None, button("Remove", format!("settings-{key}"), off, move |s| channels::remove_member(s, &channel, &id), k), k)
    }).collect();
    if rows.is_empty() {
        rows.push(parts::words("No chats yet.", k));
    }
    let field = input(Input { key: "channel-member", section: Section::Channels, label: "Add a chat", hint: "Find a chat or @alias", who: Some(Who::Member), pick: |s| &mut s.handoffs.member }, &f.member, still, k);
    let add = button("Add", "settings-channel-add".into(), off || session_ref(&f.member.text).is_none(), channels::add_member, k);
    finds(&mut rows, s, Who::Member, "Add a chat", row().w_full().gap(space::S8).items_center().child(field.w(1.0).grow(1.0).min_w(0.0)).child(add.shrink_by(0.0)), still, k);
    let write = format!("Message everyone in #{}", c.name);
    let message = TextArea::new(&f.message)
        .label(write.clone())
        .placeholder("Message")
        .width(None)
        .auto_grow(2, 5)
        .disabled(still)
        .on_edit(|s: &mut Prefs| &mut s.handoffs.message)
        .on_change(|s: &mut Prefs, _: &mut Tx| handoffs::edited(s, Section::Channels))
        .build(k)
        .key("settings-channel-message");
    let send = button("Send", "settings-channel-send".into(), off || f.message.text.trim().is_empty(), channels::send, k);
    let menu = more("settings-channel-more".into(), &format!("#{}", c.name), More::Channel { name: c.name.clone(), chats: chats_of(c) }, k);
    let body = parts::page().child(section("Chats", rows, None, k)).child(section(&write, vec![row().w_full().px(space::S16).py(space::S12).child(message.w(1.0).grow(1.0))], None, k));
    Form { title: format!("#{}", c.name), body, foot: foot(told(s, Section::Channels, vec![menu, send], k)) }
}

pub fn form(s: &Prefs, layer: &mut Vec<El>, k: &Kit) -> Option<Form> {
    if s.tab != handoffs::TAB {
        return None;
    }
    let still = !handoffs::writable(s) || s.writing.is_some();
    match s.handoffs.shown.page.as_ref()? {
        Page::NewHandoff => Some(new_handoff(s, still, layer, k)),
        Page::EditHandoff => edit_handoff(s, still, layer, k),
        Page::NewChannel => Some(new_channel(s, still, k)),
        Page::Channel => match &s.base {
            Some(Ok(b)) => b.handoffs.channel(&s.handoffs.picked).map(|c| channel_page(s, c, still, k)),
            _ => None,
        },
    }
}

fn listed<'a>(s: &'a Prefs, id: i64) -> Option<&'a Relay> {
    s.base.as_ref()?.as_ref().ok()?.handoffs.relays.iter().find(|r| r.id == id)
}

fn stop(s: &mut Prefs) {
    s.handoffs.shown.deleting = None;
}

fn delete(s: &mut Prefs) {
    if busy(s) {
        return;
    }
    if let Some(Ok(b)) = &s.base {
        s.handoffs.shown.close_changed(&b.handoffs);
    }
    match s.handoffs.shown.deleting.take() {
        Some(More::Handoff(id)) => relays::delete(s, id),
        Some(More::Channel { name, .. }) => channels::delete(s, &name),
        None => {}
    }
}

pub fn sheets(s: &Prefs, layer: &mut Vec<El>, k: &Kit) {
    let shown = &s.handoffs.shown;
    let off = !handoffs::writable(s) || busy(s);
    let named = |what: &More| match what {
        More::Handoff(id) => listed(s, *id).map(|r| (sentence(r), r.changeable().then(|| r.clone()))),
        More::Channel { name, .. } => Some((format!("#{name}"), None)),
    };
    if let Some((what, (title, edit))) = shown.more.as_ref().and_then(|w| Some((w.clone(), named(w)?))) {
        let mut menu = Menu::new("settings-messages-more").title(title).open(true).on_close(|s: &mut Prefs| s.handoffs.shown.more = None);
        if let Some(r) = edit {
            menu = menu.item(MenuItem::new("Edit").key(format!("settings-relay-edit-{}", r.id)).disabled(off).on_select(move |s: &mut Prefs| {
                s.handoffs.shown.more = None;
                if s.handoffs.editing.as_ref().is_none_or(|was| (was.id, was.edit()) != (r.id, r.edit())) {
                    relays::start_edit(s, &r);
                }
                open(s, Page::EditHandoff);
            }));
        }
        menu.item(MenuItem::new("Delete").key("settings-messages-delete").danger(true).disabled(off).on_select(move |s: &mut Prefs| {
            s.handoffs.shown.more = None;
            s.handoffs.shown.deleting = Some(what.clone());
        }))
        .build(k, layer);
    }
    if let Some((what, (title, _))) = shown.deleting.as_ref().and_then(|w| Some((w, named(w)?))) {
        let (ask, about) = match what {
            More::Handoff(_) => ("Delete this handoff?".to_string(), format!("{title}. This stops for good.")),
            More::Channel { .. } => (format!("Delete {title}?"), "Its chats stay, but messages to it stop.".into()),
        };
        let confirm = parts::button("Delete").skin_with(parts::danger).control_size(ControlSize::Small).disabled(off).on_press(delete).build(k).key("settings-delete-confirm");
        let buttons = row().w_full().gap(space::S8).px(space::S16).py(space::S12).child(el().grow(1.0)).child(button("Cancel", "settings-delete-cancel".into(), false, stop, k)).child(confirm);
        Dialog::new("settings-delete", ask).description(about).open(true).on_close(stop).child(buttons).build(k, layer);
    }
}
