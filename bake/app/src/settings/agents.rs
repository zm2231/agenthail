use std::collections::HashMap;

use feed::agents::{self, ActionView, Assignment, Change, Decision, Draft, Kind, Loaded, Request, RoleView, Roles};
use feed::prefs::Failure;
use rune::{El, TextEdit, Tx, col, el, row, text};
use agenthail_ui::dialog::Dialog;
use agenthail_ui::menu::Select;
use rune_kit::{ControlSize, Kit, SegmentedControl, SelectAppearance, Switch, TextArea, TextInput};

use super::parts::{self, line, section};
use super::{Done, Prefs, Read, Section};
use agenthail_ui::theme::{self, BODY, META};

pub const TAB: usize = 6;

pub enum Got {
    Read(u64, Result<Loaded, Failure>),
    Sessions(u64, Vec<(String, String)>),
    Wrote(After, u64, Result<Roles, Change>),
}

pub enum After {
    Saved(String),
    Removed(String),
    Created(String),
    Assigned,
    Unassigned,
}

#[derive(Default)]
pub struct Form {
    read: Option<Result<Loaded, Failure>>,
    read_only: Option<String>,
    sessions: Vec<(String, String)>,
    seq: u64,
    sessions_seq: u64,
    page: usize,
    selected: Option<String>,
    draft: Option<Draft>,
    kept: HashMap<String, Draft>,
    orphans: Vec<Draft>,
    description: TextEdit,
    creating: Option<TextEdit>,
    removing: bool,
    save_error: Option<Failure>,
    busy: bool,
    open: Option<String>,
    kind: usize,
    session: String,
    typed: TextEdit,
    role: String,
}

fn roles(s: &Prefs) -> Option<&Roles> {
    s.agents.read.as_ref()?.as_ref().ok().map(|l| &l.roles)
}

fn editable(s: &Prefs) -> bool {
    roles(s).is_some() && s.agents.read_only.is_none() && !super::view_only(s) && !s.agents.busy
}

fn kind(s: &Prefs) -> Kind {
    Kind::ALL[s.agents.kind.min(Kind::ALL.len() - 1)]
}

pub fn escape(s: &mut Prefs) -> bool {
    s.agents.open.take().is_some() || s.agents.creating.take().is_some() || std::mem::take(&mut s.agents.removing)
}

#[cfg(test)]
pub fn show(s: &mut Prefs, roles: Roles, selected: &str) {
    s.agents.page = 1;
    s.agents.selected = Some(selected.to_string());
    s.agents.read = Some(Ok(Loaded { roles, read_only: None }));
    settle(s);
}

#[cfg(test)]
pub fn drafted(s: &Prefs) -> Option<&agents::Definition> {
    s.agents.draft.as_ref().map(|d| &d.definition)
}

pub fn opened(s: &mut Prefs) {
    if s.tab == TAB {
        reload(s);
    }
}

pub fn reload(s: &mut Prefs) {
    if s.tab == TAB && s.agents.page != 0 {
        read(s);
    }
}

fn read(s: &mut Prefs) {
    let Some(client) = s.client.clone() else {
        s.agents.read = Some(Err(super::unread(s)));
        return;
    };
    s.agents.seq += 1;
    s.agents.sessions_seq += 1;
    let (seq, sessions_seq) = (s.agents.seq, s.agents.sessions_seq);
    s.in_flight += 2;
    let (tx, more) = (s.tx.clone(), s.tx.clone());
    let other = client.clone();
    std::thread::spawn(move || {
        let _ = tx.send(Done::Agents(Got::Read(seq, client.agent_roles())));
    });
    std::thread::spawn(move || {
        let list = other.snapshot().map(|snap| session_choices(&snap.sessions)).unwrap_or_default();
        let _ = more.send(Done::Agents(Got::Sessions(sessions_seq, list)));
    });
}

fn session_choices(sessions: &[feed::catalog::Session]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = sessions.iter().filter(|x| !x.archived).map(|x| (x.id.clone(), x.alias.as_ref().filter(|a| !a.is_empty()).map_or_else(|| feed::search::one_line(&x.name), |a| format!("@{a}")))).collect();
    out.sort_by_key(|(_, label)| label.to_lowercase());
    let labels: Vec<String> = out.iter().map(|(_, l)| l.clone()).collect();
    let mut seen = std::collections::HashSet::new();
    for (id, label) in &mut out {
        let mut shown = if labels.iter().filter(|l| *l == label).count() > 1 { format!("{label} · {id}") } else { label.clone() };
        while !seen.insert(shown.clone()) || (shown != *label && labels.contains(&shown)) {
            shown = format!("{shown} · {id}");
        }
        *label = shown;
    }
    out
}

pub fn take(s: &mut Prefs, got: Got) {
    match got {
        Got::Read(seq, result) => {
            if seq != s.agents.seq {
                return;
            }
            if let Ok(l) = &result {
                s.agents.read_only.clone_from(&l.read_only);
            }
            s.agents.read = Some(result);
            settle(s);
        }
        Got::Sessions(seq, list) => {
            if seq == s.agents.sessions_seq {
                s.agents.sessions = list;
            }
        }
        Got::Wrote(after, started, result) => {
            s.agents.busy = false;
            match result {
                Ok(updated) => {
                    let overtaken = started != s.agents.seq;
                    s.agents.seq += 1;
                    let read_only = s.agents.read_only.clone();
                    s.agents.read = Some(Ok(Loaded { roles: updated, read_only }));
                    match after {
                        After::Saved(name) | After::Removed(name) => {
                            s.agents.kept.remove(&name);
                            let shown = s.agents.selected.as_deref() == Some(name.as_str());
                            if let Some(role) = roles(s).and_then(|r| r.role(&name)).cloned().filter(|_| shown) {
                                set_draft(s, Draft::of(&role));
                            }
                        }
                        After::Created(name) => {
                            s.agents.creating = None;
                            s.agents.orphans.retain(|d| d.name != name);
                            select(s, name);
                        }
                        After::Assigned => {
                            s.agents.typed = TextEdit::new("");
                            s.agents.session.clear();
                        }
                        After::Unassigned => {}
                    }
                    settle(s);
                    if overtaken {
                        read(s);
                    }
                }
                Err(Change::ReadOnly) => {
                    s.agents.read_only = Some(agents::READ_ONLY.into());
                    s.agents.save_error = Some(Failure::new(agents::READ_ONLY));
                }
                Err(Change::Failed(f)) => {
                    let unsure = f.uncertain;
                    s.agents.save_error = Some(f);
                    if unsure {
                        read(s);
                    }
                }
            }
        }
    }
}

fn settle(s: &mut Prefs) {
    let Some(r) = roles(s) else { return };
    let names: Vec<String> = r.roles.iter().map(|x| x.name.clone()).collect();
    let gone: Vec<String> = s.agents.kept.keys().filter(|n| !names.contains(n)).cloned().collect();
    for name in gone {
        s.agents.orphans.extend(s.agents.kept.remove(&name));
    }
    if s.agents.selected.as_ref().is_none_or(|n| !names.contains(n)) {
        s.agents.orphans.extend(s.agents.draft.take().filter(Draft::changed));
        s.agents.draft = None;
        s.agents.selected = names.first().cloned();
    }
    let Some(role) = s.agents.selected.as_ref().and_then(|n| roles(s)?.role(n)).cloned() else { return };
    match &mut s.agents.draft {
        Some(d) if d.name == role.name => {
            let before = d.definition.description.clone();
            d.follow(&role);
            if d.definition.description != before {
                s.agents.description = TextEdit::new(d.definition.description.as_deref().unwrap_or(""));
            }
        }
        _ => {
            let mut d = s.agents.kept.remove(&role.name).unwrap_or_else(|| Draft::of(&role));
            d.follow(&role);
            set_draft(s, d);
        }
    }
}

fn select(s: &mut Prefs, name: String) {
    if s.agents.selected.as_deref() == Some(name.as_str()) {
        return;
    }
    if let Some(d) = s.agents.draft.take().filter(Draft::changed) {
        s.agents.kept.insert(d.name.clone(), d);
    }
    s.agents.selected = Some(name);
    s.agents.save_error = None;
    s.agents.removing = false;
    settle(s);
}

fn set_draft(s: &mut Prefs, d: Draft) {
    s.agents.description = TextEdit::new(d.definition.description.as_deref().unwrap_or(""));
    s.agents.draft = Some(d);
}

fn send(s: &mut Prefs, request: Request, after: After) {
    write(s, after, move |c| c.change_agent_role(&request));
}

fn write(s: &mut Prefs, after: After, job: impl FnOnce(&feed::catalog::Client) -> Result<Roles, Change> + Send + 'static) {
    if !editable(s) {
        return;
    }
    let Some(client) = s.client.clone() else { return };
    s.agents.busy = true;
    s.agents.save_error = None;
    s.in_flight += 1;
    let tx = s.tx.clone();
    let started = s.agents.seq;
    std::thread::spawn(move || {
        let _ = tx.send(Done::Agents(Got::Wrote(after, started, job(&client))));
    });
}

fn edit(s: &mut Prefs, f: impl FnOnce(&mut Draft)) {
    if let Some(d) = &mut s.agents.draft {
        f(d);
    }
}

fn toggle(s: &mut Prefs, key: &str) {
    s.agents.open = if s.agents.open.as_deref() == Some(key) { None } else { Some(key.to_string()) };
}

struct Picker<'a> {
    key: String,
    label: &'a str,
    width: f32,
    disabled: bool,
}

fn picker(s: &Prefs, Picker { key, label, width, disabled }: Picker<'_>, choices: Vec<String>, current: Option<&str>, layer: &mut Vec<El>, choose: impl Fn(&mut Prefs, usize) + Clone + 'static, k: &Kit) -> El {
    let open = s.agents.open.as_deref() == Some(key.as_str());
    let values = choices.clone();
    let toggled = key.clone();
    Select::new(format!("settings-{key}"), &choices)
        .appearance(SelectAppearance::Field)
        .width(width)
        .current(current)
        .placeholder("Choose…")
        .closed_as(current.and_then(|c| c.split_once(" (")).map(|(first, _)| first).filter(|first| agenthail_ui::form::touch() || *first == "Automatic"))
        .label(label.to_string())
        .disabled(disabled)
        .open(open)
        .on_toggle(move |s: &mut Prefs| toggle(s, &toggled))
        .on_close(|s: &mut Prefs| s.agents.open = None)
        .on_choose(move |s: &mut Prefs, picked: &str, _: &mut Tx| {
            s.agents.open = None;
            if let Some(i) = values.iter().position(|v| v == picked) {
                choose(s, i);
            }
        })
        .build(k, layer)
}

fn small(label: &str, key: &str, disabled: bool, press: impl Fn(&mut Prefs) + 'static, k: &Kit) -> El {
    parts::button(label).control_size(ControlSize::Small).disabled(disabled).on_press(press).build(k).key(format!("settings-{key}"))
}

fn notices(s: &Prefs, k: &Kit) -> Vec<El> {
    let mut out = Vec::new();
    if s.agents.read_only.is_some() || super::view_only(s) {
        let reason = s.agents.read_only.clone().unwrap_or_default();
        let reason = if agenthail_ui::form::touch() { format!("Change roles on {}. They're shown here as they are.", crate::pairing::here()) } else { reason };
        out.push(parts::wrapped(text(reason).font(k.text(META)).color(theme::ink2())).px(4.0).key("agent-roles-read-only"));
    }
    if let Some(Err(f)) = &s.agents.read {
        let f = Failure { message: format!("Couldn't read the agent roles. {}", f.message), ..f.clone() };
        out.push(parts::failure(s, &f, k));
    }
    out
}

fn stacked() -> bool {
    use agenthail_ui::form;
    form::touch() && (form::one_page() || form::now() != form::Form::Wide)
}

fn role_list(s: &Prefs, r: &Roles, k: &Kit) -> El {
    let list = if stacked() { col().w_full() } else { col().w(170.0) };
    let mut list = list.radius(10.0).fill(theme::raised()).border(1.0, theme::line()).py(4.0);
    for role in &r.roles {
        let chosen = s.agents.selected.as_deref() == Some(role.name.as_str());
        let name = role.name.clone();
        let kind = if s.agents.kept.contains_key(&role.name) { format!("{} · not saved", agents::role_kind(role)) } else { agents::role_kind(role).to_string() };
        let words = text(kind).font(k.text(META)).color(if role.edited { theme::ink() } else { theme::ink2() }).wrap();
        let note = if role.edited { row().gap(6.0).items_center().child(el().key("agent-role-edited").w(6.0).h(6.0).radius(3.0).fill(theme::accent())).child(words) } else { words };
        let mut item = col().w_full().gap(2.0).px(12.0).py(8.0).radius(6.0).child(text(role.name.clone()).font(k.text(BODY)).color(theme::ink()).wrap_anywhere()).child(note);
        if chosen {
            item = item.fill(theme::selected());
        }
        list = list.child(
            item.role("button")
                .label(role.name.clone())
                .on_press(move |s: &mut Prefs| select(s, name.clone()))
                .key(format!("agent-role-{}", role.name)),
        );
    }
    list
}

fn decision_row(s: &Prefs, d: &Draft, role: &RoleView, a: &ActionView, locked: bool, layer: &mut Vec<El>, k: &Kit) -> El {
    let chosen = d.decision(&a.name);
    let mut choices = vec![agents::default_title(a, role, &d.definition.reach)];
    choices.extend(Decision::ALL.iter().map(|x| x.title().to_string()));
    let current = chosen.map_or(choices[0].clone(), |x| x.title().to_string());
    let name = a.name.clone();
    let control = picker(s, Picker { key: format!("agent-decision-{}", a.name), label: &a.title(), width: k.text_size(150.0), disabled: locked }, choices, Some(&current), layer, move |s, i| edit(s, |d| d.set_decision(&name, i.checked_sub(1).map(|i| Decision::ALL[i]))), k);
    let dot = el().w(6.0).h(6.0).radius(3.0).fill(if chosen.is_some() { theme::accent() } else { theme::line() });
    let words = parts::lead(col()).child(text(a.title()).font(k.text(BODY)).color(theme::ink()).wrap());
    parts::spread(row().w_full().gap(12.0).items_center().px(16.0).py(8.0)).child(dot).child(words).child(control)
}

struct Limit {
    value: i64,
    fallback: i64,
    range: std::ops::RangeInclusive<i64>,
}

fn limit_row(label: &str, key: &str, Limit { value, fallback, range }: Limit, locked: bool, set: fn(&mut Draft, i64), k: &Kit) -> El {
    let shown = text(agents::limit_label(value, fallback)).font(k.text(BODY)).color(theme::ink2());
    let less = small("−", &format!("{key}-less"), locked || value <= *range.start(), move |s| edit(s, |d| set(d, value - 1)), k);
    let more = small("+", &format!("{key}-more"), locked || value >= *range.end(), move |s| edit(s, |d| set(d, value + 1)), k);
    line(label, None, row().gap(8.0).items_center().child(shown).child(less).child(more), k)
}

fn detail(s: &Prefs, r: &Roles, role: &RoleView, d: &Draft, layer: &mut Vec<El>, k: &Kit) -> El {
    let locked = !editable(s);
    let description = TextArea::new(&s.agents.description)
        .label("Description")
        .placeholder("What this role is for")
        .width(None)
        .auto_grow(1, 4)
        .disabled(locked)
        .on_edit(|s: &mut Prefs| &mut s.agents.description)
        .on_change(|s: &mut Prefs, _: &mut Tx| {
            let t = s.agents.description.text.clone();
            edit(s, |d| d.definition.description = Some(t).filter(|t| !t.is_empty()));
        })
        .build(k)
        .key("settings-agent-role-description");
    let reaches: Vec<String> = agents::REACHES.iter().map(|(_, t)| t.to_string()).collect();
    let reach = picker(s, Picker { key: "agent-role-reach".into(), label: "Reach", width: parts::field(200.0), disabled: locked }, reaches, Some(agents::reach_title(&d.definition.reach)), layer,|s, i| edit(s, |d| d.definition.reach = agents::REACHES[i].0.into()), k);
    let mut out = col().w_full().gap(16.0);
    out = out.child(section(&role.name, vec![row().w_full().px(16.0).py(12.0).child(description.grow(1.0)), line("Reach", None, reach, k)], None, k));
    let actions = r.actions.iter().map(|a| decision_row(s, d, role, a, locked, layer, k)).collect();
    out = out.child(section("Actions", actions, None, k));
    out = out.child(section(
        "Limits",
        vec![
            limit_row("Spawn depth", "agent-role-depth", Limit { value: d.depth(), fallback: agents::DEFAULT_DEPTH, range: agents::DEPTH_RANGE }, locked, Draft::set_depth, k),
            limit_row("Running chats", "agent-role-running", Limit { value: d.running(), fallback: agents::DEFAULT_RUNNING, range: agents::RUNNING_RANGE }, locked, Draft::set_running, k),
        ],
        None, k));
    let seen = role.tools.clone().unwrap_or_else(|| r.tools.clone());
    let on = d.default_tools();
    let mut tools = vec![line("Default tools", None, parts::switch("agent-role-default-tools", "Default tools", on, locked, move |s| edit(s, |d| d.set_default_tools(!on, &seen)), k), k)];
    if on {
        tools.push(parts::words(agents::DEFAULT_TOOLS_HINT, k));
    } else {
        for tool in &r.tools {
            let sees = d.sees(tool);
            let (name, every) = (tool.clone(), r.tools.clone());
            let switch = parts::easy_to_tap(Switch::new(sees).label(tool.clone()).hide_label().disabled(locked).on_toggle(move |s: &mut Prefs| edit(s, |d| d.set_tool(&name, !sees, &every))).build(k).key(format!("settings-agent-tool-{tool}")));
            tools.push(row().w_full().gap(16.0).items_center().px(16.0).py(if agenthail_ui::form::touch() { 0.0 } else { 8.0 }).child(text(tool.clone()).font(k.text(META)).color(theme::ink()).grow(1.0)).child(switch));
        }
    }
    out = out.child(section("Agenthail tools", tools, None, k));
    out.child(footer(s, role, d, locked, k))
}

fn footer(s: &Prefs, role: &RoleView, d: &Draft, locked: bool, k: &Kit) -> El {
    let mut out = col().w_full().gap(8.0);
    if d.conflicts(role) {
        out = out.child(text(format!("{} changed elsewhere while you edited it. Save replaces that change; Revert shows it.", role.name)).font(k.text(META)).color(theme::ink2()).wrap().key("agent-role-conflict"));
    }
    if let Some(f) = &s.agents.save_error {
        out = out.child(parts::failure(s, f, k).key("agent-role-error"));
    }
    let changed = d.changed();
    let remove = if role.built_in {
        small("Reset", "agent-role-reset", locked || !role.edited, |s| s.agents.removing = true, k)
    } else {
        small("Delete", "agent-role-delete", locked, |s| s.agents.removing = true, k)
    };
    let save = parts::button("Save")
        .control_size(ControlSize::Small)
        .disabled(locked || !changed)
        .on_press(|s: &mut Prefs| {
            if let Some(d) = s.agents.draft.clone() {
                send(s, d.request(), After::Saved(d.name));
            }
        })
        .build(k)
        .key("settings-agent-role-save");
    let buttons = row()
        .w_full()
        .gap(8.0)
        .items_center()
        .child(el().grow(1.0))
        .child(small("New from this role…", "agent-role-new", locked, |s| s.agents.creating = Some(TextEdit::new("")), k))
        .child(remove)
        .child(small("Revert", "agent-role-revert", !changed, |s| {
            s.agents.save_error = None;
            s.agents.draft = None;
            if let Some(name) = s.agents.selected.clone() {
                s.agents.kept.remove(&name);
            }
            settle(s);
        }, k))
        .child(save);
    out.child(buttons)
}

fn remove_dialog(s: &Prefs, role: &RoleView, layer: &mut Vec<El>, k: &Kit) {
    if !s.agents.removing {
        return;
    }
    let (title, label, about) = if role.built_in {
        (format!("Reset {} to how Agenthail ships it?", role.name), "Reset", "Its actions, tools and limits go back to their defaults.")
    } else {
        (format!("Delete {}?", role.name), "Delete", "Chats assigned this role go back to their usual role.")
    };
    let name = role.name.clone();
    let close = |s: &mut Prefs| s.agents.removing = false;
    let buttons = row()
        .w_full()
        .gap(8.0)
        .px(16.0)
        .py(12.0)
        .child(el().grow(1.0))
        .child(parts::button("Cancel").control_size(ControlSize::Small).on_press(close).build(k).key("agent-role-remove-cancel"))
        .child(
            parts::button(label)
                .skin_with(parts::danger)
                .control_size(ControlSize::Small)
                .disabled(!editable(s))
                .on_press(move |s: &mut Prefs| {
                    s.agents.removing = false;
                    send(s, Request::Delete(name.clone()), After::Removed(name.clone()));
                })
                .build(k)
                .key("agent-role-remove-confirm"),
        );
    Dialog::new("agent-role-remove", title).description(about).open(true).width(420.0).on_close(close).child(buttons).build(k, layer);
}

fn create(s: &mut Prefs) {
    let Some(name) = s.agents.creating.as_ref().map(|e| e.text.trim().to_string()).filter(|n| !n.is_empty()) else { return };
    let taken: Vec<&str> = roles(s).map(|r| r.roles.iter().map(|x| x.name.as_str()).collect()).unwrap_or_default();
    if agents::name_hint(&name, &taken).is_some() {
        return;
    }
    let Some(from) = s.agents.selected.as_ref().and_then(|n| roles(s)?.role(n)).map(|r| r.definition.clone()) else { return };
    let named = name.clone();
    write(s, After::Created(name), move |c| c.create_agent_role(&named, &from));
}

fn new_dialog(s: &Prefs, r: &Roles, from: &RoleView, layer: &mut Vec<El>, k: &Kit) {
    let Some(edit) = &s.agents.creating else { return };
    let taken: Vec<&str> = r.roles.iter().map(|x| x.name.as_str()).collect();
    let mut body = col().w_full().gap(8.0).px(16.0).pt(4.0);
    body = body.child(
        TextInput::new(edit)
            .label("Name")
            .placeholder("reviewer")
            .width(None)
            .on_edit(|s: &mut Prefs| s.agents.creating.as_mut().expect("the new role sheet is open"))
            .on_submit(|s: &mut Prefs, _: &mut Tx| create(s))
            .build(k)
            .key("agent-role-new-name"),
    );
    if let Some(hint) = agents::name_hint(&edit.text, &taken) {
        body = body.child(text(hint).font(k.text(META)).color(theme::ink2()).wrap());
    }
    if let Some(f) = &s.agents.save_error {
        body = body.child(parts::failure(s, f, k));
    }
    let close = |s: &mut Prefs| {
        s.agents.creating = None;
        s.agents.save_error = None;
    };
    let blocked = edit.text.trim().is_empty() || agents::name_hint(&edit.text, &taken).is_some();
    let buttons = row()
        .w_full()
        .gap(8.0)
        .px(16.0)
        .py(12.0)
        .child(el().grow(1.0))
        .child(parts::button("Cancel").control_size(ControlSize::Small).on_press(close).build(k).key("agent-role-new-cancel"))
        .child(parts::button("Create").control_size(ControlSize::Small).disabled(blocked || !editable(s)).on_press(create).build(k).key("agent-role-create"));
    Dialog::new("agent-role-new", format!("New role from {}", from.name)).open(true).width(360.0).on_close(close).child(body).child(buttons).build(k, layer);
}

fn orphans(s: &Prefs, k: &Kit) -> Option<El> {
    if s.agents.orphans.is_empty() {
        return None;
    }
    let locked = !editable(s);
    let rows = s
        .agents
        .orphans
        .iter()
        .map(|d| {
            let (again, drop) = (d.clone(), d.name.clone());
            let recreate = small(&format!("Recreate {}", d.name), &format!("agent-orphan-recreate-{}", d.name), locked, move |s| {
                let (name, from) = (again.name.clone(), again.definition.clone());
                write(s, After::Created(name.clone()), move |c| c.create_agent_role(&name, &from));
            }, k);
            let discard = small("Discard", &format!("agent-orphan-discard-{}", d.name), false, move |s| s.agents.orphans.retain(|x| x.name != drop), k);
            let words = text(format!("{} was removed elsewhere while it had changes you hadn't saved.", d.name)).font(k.text(META)).color(theme::ink()).wrap();
            parts::spread(row().w_full().gap(8.0).items_center().px(16.0).py(12.0)).child(parts::lead(col()).child(words)).child(discard).child(recreate)
        })
        .collect();
    let mut out = col().w_full().gap(8.0).child(section("Unsaved changes", rows, None, k));
    if let Some(f) = s.agents.save_error.as_ref().filter(|_| s.agents.draft.is_none()) {
        out = out.child(parts::failure(s, f, k));
    }
    Some(out)
}

fn roles_page(s: &Prefs, r: &Roles, layer: &mut Vec<El>, k: &Kit) -> El {
    let chosen = s.agents.selected.as_ref().and_then(|n| r.role(n));
    let right = match (chosen, &s.agents.draft) {
        (Some(role), Some(d)) if d.name == role.name => {
            remove_dialog(s, role, layer, k);
            new_dialog(s, r, role, layer, k);
            detail(s, r, role, d, layer, k)
        }
        _ => col().w_full().py(24.0).items_center().child(text("Choose a role.").font(k.text(BODY)).color(theme::ink2())),
    };
    let split = if stacked() { col().w_full().gap(16.0).child(role_list(s, r, k)).child(right.w_full()) } else { row().w_full().gap(16.0).items_start().child(role_list(s, r, k)).child(col().grow(1.0).min_w(0.0).child(right)) };
    col().w_full().gap(16.0).children(orphans(s, k)).child(split)
}

fn session_name(s: &Prefs, id: &str) -> Option<String> {
    s.agents.sessions.iter().find(|(x, _)| x == id).map(|(_, label)| label.clone())
}

fn assignment_row(s: &Prefs, a: &Assignment, locked: bool, k: &Kit) -> El {
    let named = text(agents::assignment_line(a, |id| session_name(s, id))).font(k.text(BODY)).color(theme::ink());
    let mut words = parts::lead(col().gap(2.0)).child(if agenthail_ui::form::touch() { named.wrap() } else { named }).child(text(agents::assignment_kind(a)).font(k.text(META)).color(theme::ink2()));
    if let Some(stale) = a.stale.as_deref().filter(|x| !x.is_empty()) {
        words = words.child(text(format!("Applies to no chat: {stale}")).font(k.text(META)).color(theme::fail()).wrap());
    }
    let gone = a.clone();
    let unassign = small("Unassign", &format!("agent-unassign-{}", a.target), locked, move |s| send(s, Request::Unassign(gone.clone()), After::Unassigned), k);
    parts::spread(row().w_full().gap(12.0).items_center().px(16.0).py(12.0)).child(words).child(text(a.role.clone()).font(k.text(BODY)).color(theme::ink2())).child(unassign).key(format!("agent-assignment-{}", a.target))
}

fn target(s: &Prefs) -> String {
    let typed = s.agents.typed.text.trim().to_string();
    if kind(s) == Kind::Session && typed.is_empty() { s.agents.session.clone() } else { typed }
}

fn assign(s: &mut Prefs) {
    let (role, target) = (s.agents.role.clone(), target(s));
    if role.is_empty() || target.is_empty() {
        return;
    }
    send(s, Request::Assign { role, kind: kind(s), target }, After::Assigned);
}

fn assignments_page(s: &Prefs, r: &Roles, layer: &mut Vec<El>, k: &Kit) -> El {
    let locked = !editable(s);
    let mut assigned: Vec<El> = r.assignments.iter().map(|a| assignment_row(s, a, locked, k)).collect();
    if assigned.is_empty() {
        assigned.push(parts::words("No chat, identity or alias has an assigned role. Each acts under its usual role.", k));
    }
    let kinds: Vec<&str> = Kind::ALL.iter().map(|x| x.title()).collect();
    let picker_kind = parts::segments(SegmentedControl::new(&kinds, Some(s.agents.kind)).label("Kind"), true, k).on_pick(|s: &mut Prefs, i, _| {
        if s.agents.kind != i {
            s.agents.kind = i;
            s.agents.typed = TextEdit::new("");
        }
    });
    let mut rows = vec![line("Kind", None, picker_kind.build(k).key("settings-agent-assign-kind"), k)];
    if kind(s) == Kind::Session {
        let labels: Vec<String> = s.agents.sessions.iter().map(|(_, l)| l.clone()).collect();
        let current = session_name(s, &s.agents.session);
        rows.push(line("Chat", None, picker(s, Picker { key: "agent-assign-session".into(), label: "Chat", width: parts::field(220.0), disabled: locked }, labels, current.as_deref(), layer,|s, i| {
            if let Some((id, _)) = s.agents.sessions.get(i) {
                s.agents.session = id.clone();
            }
        }, k), k));
    }
    let (label, hint) = kind(s).field();
    let typed = TextInput::new(&s.agents.typed).label(label).placeholder(hint).width(Some(parts::field(220.0))).disabled(locked).on_edit(|s: &mut Prefs| &mut s.agents.typed).build(k).key("settings-agent-assign-target");
    rows.push(line(label, None, typed, k));
    let names: Vec<String> = r.roles.iter().map(|x| x.name.clone()).collect();
    let current = (!s.agents.role.is_empty()).then_some(s.agents.role.as_str());
    rows.push(line("Role", None, picker(s, Picker { key: "agent-assign-role".into(), label: "Role", width: parts::field(220.0), disabled: locked }, names.clone(), current, layer, move |s, i| s.agents.role = names[i].clone(), k), k));
    let status = match &s.agents.save_error {
        Some(f) => parts::failure(s, f, k),
        None => text(""),
    };
    let ready = !target(s).is_empty() && !s.agents.role.is_empty();
    rows.push(row().w_full().gap(12.0).items_center().px(16.0).py(12.0).child(col().grow(1.0).min_w(0.0).child(status)).child(small("Assign", "agent-assign", locked || !ready, assign, k)));
    col().w_full().gap(24.0).child(section("Assigned", assigned, None, k)).child(section("Assign a role", rows, Some(kind(s).footer().into()), k))
}

fn this_mac(s: &Prefs, layer: &mut Vec<El>, k: &Kit) -> El {
    let touch = agenthail_ui::form::touch();
    let note = if touch { feed::prefs::AGENT_SWITCH_NOTE.to_string() } else { format!("{} {}", feed::prefs::AGENT_SWITCH_NOTE, feed::prefs::AGENT_SWITCH_COMMAND) };
    let mut out = col().w_full().gap(24.0).child(section("", vec![parts::words(note, k)], None, k));
    let list = match &s.settings {
        None => return out.child(parts::reading("agents", k)),
        Some(Err(_)) if super::view_only(s) => return parts::page().child(parts::elsewhere("Which agents Agenthail works with is set", k)),
        Some(Err(f)) => return out.child(parts::failure(s, f, k)),
        Some(Ok(st)) => &st.agents,
    };
    let labels: Vec<String> = feed::prefs::AGENT_MODES.iter().map(|(_, t)| t.to_string()).collect();
    let rows = list
        .iter()
        .map(|a| {
            let current = feed::prefs::AGENT_MODES.iter().find(|(id, _)| *id == a.mode).map(|(_, t)| *t);
            let id = a.id.clone();
            let control = picker(s, Picker { key: format!("agent-mode-{}", a.id), label: &a.label, width: parts::field(220.0), disabled: super::busy(s) }, labels.clone(), current, layer, move |s, i| {
                let (id, mode) = (id.clone(), feed::prefs::AGENT_MODES[i].0);
                super::write(s, format!("agent-mode-{id}"), Section::Agents, &[Read::Settings], move |c| c.set_agent_mode(&id, mode));
            }, k);
            let state = parts::wrapped(text(parts::here(&a.state_line())).font(k.text(META)).color(if a.missing() { theme::fail() } else { theme::ink2() }));
            parts::beside(parts::lead(col().gap(2.0)).child(text(a.label.clone()).font(k.text(BODY)).color(theme::ink())).child(state), control)
        })
        .collect();
    out = out.child(section("Agents", rows, None, k));
    if let Some(f) = s.notes.get(&Section::Agents) {
        out = out.child(parts::failure(s, f, k));
    }
    out
}

pub fn page(s: &Prefs, layer: &mut Vec<El>, k: &Kit) -> El {
    let first = if agenthail_ui::form::touch() { "Installed" } else { "On this Mac" };
    let pages = parts::segments(SegmentedControl::new(&[first, "Roles", "Assignments"], Some(s.agents.page)).label("Agents"), false, k).on_pick(|s: &mut Prefs, i, _| {
        let first = s.agents.page == 0;
        s.agents.page = i;
        s.agents.open = None;
        s.agents.save_error = None;
        if first {
            reload(s);
        }
    });
    let mut out = parts::page().child(row().w_full().child(pages.build(k).key("settings-agents-page")));
    if s.agents.page == 0 {
        return out.child(this_mac(s, layer, k));
    }
    out = out.children(notices(s, k));
    let Some(r) = roles(s) else {
        return match &s.agents.read {
            None => out.child(parts::reading("agent roles", k)),
            Some(_) => out,
        };
    };
    if s.agents.page == 2 { out.child(assignments_page(s, r, layer, k)) } else { out.child(roles_page(s, r, layer, k)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: &str, name: &str, alias: Option<&str>) -> feed::catalog::Session {
        feed::reply::parse(serde_json::json!({"id": id, "name": name, "alias": alias})).unwrap()
    }

    #[test]
    fn sessions_with_the_same_label_stay_apart() {
        let list = session_choices(&[session("host-1::aaaa", "Fix tests", None), session("host-1::bbbb", "Fix tests", None), session("c", "Other", Some("rev"))]);
        let labels: Vec<&str> = list.iter().map(|(_, l)| l.as_str()).collect();
        assert_eq!(labels, ["@rev", "Fix tests · host-1::aaaa", "Fix tests · host-1::bbbb"]);
        assert_eq!(list[2].0, "host-1::bbbb");
        let tricky = session_choices(&[session("x", "A", None), session("y", "A", None), session("z", "A · x", None)]);
        let labels: Vec<&str> = tricky.iter().map(|(_, l)| l.as_str()).collect();
        let unique: std::collections::HashSet<&&str> = labels.iter().collect();
        assert_eq!(unique.len(), 3, "{labels:?}");
        let broken = session_choices(&[session("w", "Fix the\nimporter", None)]);
        assert_eq!(broken[0].1, "Fix the importer");
    }
}
