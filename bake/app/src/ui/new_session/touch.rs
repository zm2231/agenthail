use rune::{El, TextEdit, Tx, col, el, icon, row, text, text_input};
use rune_kit::{Button, ButtonVariant, Kit, Switch};

use agenthail_ui::dialog::{Dialog, over};
use agenthail_ui::form::{self, TARGET};
use agenthail_ui::icons;
use agenthail_ui::menu::{Menu, MenuItem};
use agenthail_ui::theme::{self, BODY, META, fail, ink, ink2, ink3, space};
use feed::create::{self, Launch};

use super::{Choice, MAX_W, Panel, Sheet, capitalized, choose, check_again, open_existing, sheet_mut, start, start_again, start_another, toggle};
use crate::App;
use crate::shell::{beside, narrow};

const LABEL_W: f32 = 92.0;
const SHORT_LABEL_W: f32 = 66.0;
const BESIDE_REASON_W: f32 = 120.0;
const LARGE_TEXT: f32 = 1.5;
const MESSAGE_LEAST: f32 = 80.0;

type Pairs = Vec<(String, String)>;

fn opening(name: String) -> String {
    if name == "this computer" { capitalized(&name) } else { name }
}

pub fn blocked(s: &App) -> Option<String> {
    (s.hosts.client().is_none() || crate::ui::connect::unreached(s)).then(|| format!("{} can't be reached right now.", opening(crate::pairing::here())))
}

fn show(panel: Option<Panel>) -> impl Fn(&mut App) + 'static {
    move |s: &mut App| {
        if let Some(sheet) = s.new_session.as_mut() {
            (sheet.panel, sheet.open) = (panel, None);
        }
    }
}

fn close_choice(s: &mut App) {
    if let Some(sheet) = s.new_session.as_mut() {
        sheet.open = None;
    }
}

fn see_chats(s: &mut App) {
    crate::over::nav::go(s, crate::over::sessions::route());
}

fn retry(s: &mut App) {
    super::load(s);
}

fn discard(s: &mut App) {
    s.new_session = None;
    super::close_hidden_forms(s);
    if super::showing(s) {
        super::go_back(s);
    }
}

fn discard_asked(s: &mut App) {
    if sheet_mut(s).message.text.trim().is_empty() {
        discard(s);
    } else {
        show(Some(Panel::Discard))(s);
    }
}

fn last_part(folder: &str) -> &str {
    folder.trim_end_matches('/').rsplit('/').next().unwrap_or(folder)
}

fn labelled(choices: &Pairs, value: &str) -> Option<String> {
    choices.iter().find(|(_, v)| v == value).map(|(label, _)| label.clone())
}

fn with_default(pairs: &[(&str, &str)]) -> Pairs {
    std::iter::once(("Default".to_string(), String::new())).chain(pairs.iter().map(|(value, label)| (label.to_string(), value.to_string()))).collect()
}

impl Sheet {
    fn place_name(&self) -> String {
        let folder = self.folder.text.trim();
        match self.place_choices().into_iter().find(|(_, path, _)| path == folder) {
            Some((label, _, "Projects")) => label,
            _ if folder.is_empty() && self.options.is_none() => "Loading…".into(),
            _ if folder.is_empty() => "Choose a folder".into(),
            _ if self.options.is_none() => last_part(folder).into(),
            _ => folder.into(),
        }
    }

    fn model_pairs(&self) -> Pairs {
        self.model_choices().into_iter().map(|(label, value)| (if label == "Runtime default" { "Default".into() } else { label }, value)).collect()
    }

    fn mode_pairs(&self) -> Pairs {
        self.agent_modes().into_iter().map(|(label, value)| if value.is_empty() { ("Default".into(), value) } else { (capitalized(&label), value) }).collect()
    }

    fn permission_pairs(&self) -> Pairs {
        if self.launch.in_terminal() { Vec::new() } else { Some(create::permission_modes(&self.launch.surface)).filter(|m| !m.is_empty()).map(with_default).unwrap_or_default() }
    }

    fn summary(&self) -> String {
        let Some(options) = &self.options else { return if self.load_error.is_some() { "Not loaded".into() } else { "Loading…".into() } };
        let launch = self.request();
        let named = |pairs: Pairs, value: &str| (!value.is_empty()).then(|| labelled(&pairs, value).unwrap_or_else(|| value.to_string()));
        let mut set: Vec<String> = Vec::new();
        set.extend(named(self.model_pairs(), &launch.model));
        if !launch.in_terminal() {
            set.extend((!launch.effort.is_empty()).then(|| format!("{} effort", launch.effort)));
            let permission = named(self.permission_pairs(), &launch.permission).or_else(|| named(self.mode_pairs(), &launch.permission));
            set.extend(permission.map(|name| if launch.permission == "plan" { "plan mode".into() } else { name.to_lowercase() }));
        }
        if launch.takes_codex_options() {
            set.extend(named(with_default(&create::CODEX_MODES), &launch.mode).map(|name| format!("{} mode", name.to_lowercase())));
            set.extend(named(with_default(&create::CODEX_SERVICE_TIERS), &launch.service_tier).map(|name| format!("{} speed", name.to_lowercase())));
        }
        if launch.surface == create::CLAUDE {
            set.extend(options.claude_config_roots.iter().find(|r| r.root == launch.config_root).map(|r| format!("account {}", r.title())));
            set.extend((!launch.agent.trim().is_empty() && !launch.in_terminal()).then(|| format!("agent {}", launch.agent.trim())));
        }
        set.extend(launch.launcher.as_ref().map(|l| format!("in {}", l.title())));
        set.extend((launch.worktree && launch.takes_worktree()).then(|| "separate copy".to_string()));
        set.extend((!launch.alias_name().is_empty()).then(|| format!("named {}", launch.alias_name())));
        set.extend((launch.takes_codex_options() && !launch.output_schema.trim().is_empty()).then(|| "JSON answers".to_string()));
        if set.is_empty() {
            set.push("default model".into());
        }
        let agent = options.surface(&launch.surface).map(|x| x.title()).unwrap_or_default();
        std::iter::once(agent).chain(set).filter(|part| !part.is_empty()).collect::<Vec<_>>().join(", ")
    }
}

fn switched_off(launch: &Launch) -> Option<String> {
    let launcher = launch.launcher.as_ref()?;
    let off = match launch.surface.as_str() {
        _ if !launch.in_terminal() => "a separate copy",
        create::CLAUDE => "effort, permissions, a Claude agent or a separate copy",
        create::CODEX => "effort, approvals, mode, speed, an answer format or a separate copy",
        _ => "a mode or a separate copy",
    };
    Some(format!("{} doesn't take {off}, so those are off.", launcher.title()))
}

fn rule() -> El {
    el().w_full().h(1.0).shrink_by(0.0).fill(theme::line()).a11y_hidden()
}

fn large_text(k: &Kit) -> bool {
    k.text_size(1.0) > LARGE_TEXT
}

fn line() -> El {
    row().w_full().min_h(TARGET).gap(space::S8).items_center()
}

fn named(name: &str, wide: f32, value: El, k: &Kit) -> El {
    let label = text(name.to_string()).color(ink3()).wrap();
    if large_text(k) && form::compact() {
        return col().w(1.0).grow(1.0).min_w(0.0).py(space::S4).child(label.font(k.text(META)).w_full()).child(value.w_full());
    }
    row().w(1.0).grow(1.0).min_w(0.0).gap(space::S8).items_center().child(label.font(k.text(BODY)).w(k.text_size(wide)).shrink_by(0.0)).child(value.w(1.0).grow(1.0).min_w(0.0))
}

fn opens(key: &str, name: &str, wide: f32, value: String, k: &Kit, press: impl Fn(&mut App) + 'static) -> El {
    line()
        .key(key.to_string())
        .role("button")
        .label(name.to_string())
        .a11y_value(value.clone())
        .hover(theme::hover())
        .on_press(press)
        .child(named(name, wide, text(value).font(k.text(BODY)).color(ink()).wrap(), k))
        .child(icon(&icons::CHEVRON_RIGHT, k.text_size(14.0)).color(ink3()).shrink_by(0.0))
}

fn picks(key: &'static str, name: &str, which: Choice, pairs: Pairs, current: &str, sheet: &Sheet, popups: &mut Vec<El>, k: &Kit) -> El {
    let shown = labelled(&pairs, current).unwrap_or_else(|| "Choose…".into());
    let menu = pairs.into_iter().fold(Menu::new(key).title(name.to_string()).open(sheet.open == Some(which)).on_close(close_choice), |menu, (label, value)| {
        menu.item(MenuItem::new(label).checked(value == current).on_select(move |s: &mut App| choose(s, which, value.clone())))
    });
    menu.build(k, popups);
    opens(key, name, LABEL_W, shown, k, move |s| toggle(s, which))
}

fn typed(edit: &TextEdit, key: &'static str, name: &str, hint: &str, pick: fn(&mut Sheet) -> &mut TextEdit, k: &Kit) -> El {
    let input = text_input(edit, k.text(BODY)).single_line().key(key).label(name.to_string()).min_h(TARGET).py(((TARGET - k.text(BODY).line_px()) / 2.0).max(space::S4)).color(ink()).placeholder(hint.to_string(), ink3()).on_edit(move |s: &mut App| pick(sheet_mut(s)));
    line().child(named(name, LABEL_W, input, k))
}

fn said(words: &str, color: rune::Color, k: &Kit) -> El {
    text(words.to_string()).font(k.text(META)).color(color).wrap().w_full()
}

fn host_rows(sheet: &Sheet, popups: &mut Vec<El>, k: &Kit) -> El {
    let menu = sheet.hosts.iter().fold(Menu::new("new-session-host").title("Computer").open(sheet.open == Some(Choice::Host)).on_close(close_choice), |menu, host| {
        let id = host.id.clone();
        let item = MenuItem::new(host.name.clone()).checked(host.id == sheet.launch.host).disabled(!host.available()).on_select(move |s: &mut App| choose(s, Choice::Host, id.clone()));
        menu.item(if host.available() { item } else { item.description("Not connected") })
    });
    menu.build(k, popups);
    opens("new-session-host", "Computer", SHORT_LABEL_W, sheet.host_name(), k, |s| toggle(s, Choice::Host))
}

fn place_row(sheet: &Sheet, popups: &mut Vec<El>, k: &Kit) -> El {
    let places = sheet.place_choices();
    let known = !places.is_empty();
    let (current, mut group) = (sheet.folder.text.trim().to_string(), "");
    let mut menu = Menu::new("new-session-place").title("Project").open(known && sheet.open == Some(Choice::Place)).on_close(close_choice);
    for (name, path, of) in places {
        if of != group {
            menu = menu.group_label(of);
            group = of;
        }
        menu = menu.item(MenuItem::new(name).checked(path == current).on_select(move |s: &mut App| choose(s, Choice::Place, path.clone())));
    }
    menu.separator().item(MenuItem::new("Another folder…").key("new-session-another-folder").on_select(show(Some(Panel::Folder)))).build(k, popups);
    let ready = sheet.options.is_some();
    opens("new-session-place", "Project", SHORT_LABEL_W, sheet.place_name(), k, move |s| match (ready, known) {
        (true, true) => toggle(s, Choice::Place),
        (true, false) => show(Some(Panel::Folder))(s),
        _ => {}
    })
}

fn where_to(sheet: &Sheet, popups: &mut Vec<El>, k: &Kit) -> El {
    let computers = sheet.hosts.len() > 1 || !sheet.hosts.is_empty() && !sheet.host_ready();
    let place = sheet.request().uses_folder().then(|| place_row(sheet, popups, k));
    let computer = computers.then(|| host_rows(sheet, popups, k));
    let options = opens("new-session-options", "Options", SHORT_LABEL_W, sheet.summary(), k, show(sheet.options.is_some().then_some(Panel::Options)));
    let first: Vec<El> = match (place, computer) {
        (Some(place), Some(computer)) if form::now() == form::Form::Wide && !large_text(k) => vec![row().w_full().gap(space::S16).child(place.w(1.0).grow(1.0).min_w(0.0)).child(computer.w(1.0).grow(1.0).min_w(0.0))],
        (place, computer) => place.into_iter().chain(computer).collect(),
    };
    let mut rows = col().w_full();
    for (i, line) in first.into_iter().chain([options]).enumerate() {
        rows = rows.children((i > 0).then(rule)).child(line);
    }
    rows
}

fn options_sheet(sheet: &Sheet, popups: &mut Vec<El>, k: &Kit) -> Vec<El> {
    let Some(options) = &sheet.options else { return Vec::new() };
    let launch = sheet.request();
    let surface = launch.surface.as_str();
    let mut rows: Vec<El> = Vec::new();
    let surfaces = options.surfaces.iter().map(|x| (x.title(), x.id.clone())).collect();
    rows.push(picks("new-session-surface", "Agent", Choice::Surface, surfaces, surface, sheet, popups, k));
    let launchers = sheet.launchers();
    if !launchers.is_empty() {
        let current = launch.launcher.as_ref().map(|l| l.id.clone()).unwrap_or_default();
        let shown = launch.launcher.as_ref().map_or("Default".to_string(), |l| l.title().to_string());
        let menu = Menu::new("new-session-launcher").title("Runs in").open(sheet.open == Some(Choice::Launcher)).on_close(close_choice);
        let menu = menu.item(MenuItem::new("Default").checked(current.is_empty()).on_select(|s: &mut App| choose(s, Choice::Launcher, String::new())));
        let menu = launchers.into_iter().fold(menu, |menu, l| {
            let id = l.id.clone();
            let item = MenuItem::new(l.title().to_string()).checked(l.id == current).disabled(!l.available).on_select(move |s: &mut App| choose(s, Choice::Launcher, id.clone()));
            menu.item(if l.available { item } else { item.description("Not available on this computer") })
        });
        menu.build(k, popups);
        let line = opens("new-session-launcher", "Runs in", LABEL_W, shown, k, |s| toggle(s, Choice::Launcher));
        rows.push(col().w_full().child(line).children(switched_off(&launch).map(|note| said(&note, ink2(), k).key("new-session-switched-off").pb(space::S8))));
    }
    let models = sheet.model_pairs();
    if !models.is_empty() {
        rows.push(picks("new-session-model", "Model", Choice::Model, models, &launch.model, sheet, popups, k));
    }
    if sheet.model_error.is_some() {
        rows.push(said("The list of models didn't load, so this chat uses the default one.", ink2(), k).py(space::S8));
    }
    let efforts = sheet.efforts();
    if !efforts.is_empty() {
        let pairs = std::iter::once(("Default".to_string(), String::new())).chain(efforts.iter().map(|e| (capitalized(e), e.clone()))).collect();
        rows.push(picks("new-session-effort", "Effort", Choice::Effort, pairs, &launch.effort, sheet, popups, k));
    }
    let accounts = sheet.account_choices();
    if !accounts.is_empty() {
        rows.push(picks("new-session-account", "Account", Choice::Account, accounts, &launch.config_root, sheet, popups, k));
    }
    let permissions = sheet.permission_pairs();
    if !permissions.is_empty() {
        rows.push(picks("new-session-permission", if surface == create::CODEX { "Approvals" } else { "Permissions" }, Choice::Permission, permissions, &launch.permission, sheet, popups, k));
    }
    let modes = sheet.mode_pairs();
    if !modes.is_empty() {
        rows.push(picks("new-session-agent-mode", "Mode", Choice::Permission, modes, &launch.permission, sheet, popups, k));
    }
    if launch.takes_codex_options() {
        rows.push(picks("new-session-mode", "Mode", Choice::Mode, with_default(&create::CODEX_MODES), &launch.mode, sheet, popups, k));
        rows.push(picks("new-session-tier", "Speed", Choice::Tier, with_default(&create::CODEX_SERVICE_TIERS), &launch.service_tier, sheet, popups, k));
    }
    if surface == create::CLAUDE && !launch.in_terminal() {
        rows.push(typed(&sheet.agent, "new-session-agent", "Claude agent", "Optional", |x| &mut x.agent, k));
    }
    if launch.takes_worktree() {
        let copy = Switch::new(launch.worktree)
            .label("Work in a separate copy")
            .hide_label()
            .on_toggle(|s: &mut App| {
                let sheet = sheet_mut(s);
                sheet.launch.worktree = !sheet.launch.worktree;
            })
            .build(k)
            .key("new-session-copy")
            .min_w(TARGET)
            .min_h(TARGET)
            .justify_end();
        rows.push(line().child(text("Work in a separate copy").font(k.text(BODY)).color(ink3()).wrap().grow(1.0).min_w(0.0)).child(copy));
        if launch.worktree {
            rows.push(typed(&sheet.branch, "new-session-branch", "Branch", "Named for you", |x| &mut x.branch, k));
            rows.push(typed(&sheet.base, "new-session-base", "Start from", "The current branch", |x| &mut x.base, k));
        }
    }
    rows.push(typed(&sheet.alias, "new-session-alias", "Name", "Optional", |x| &mut x.alias, k));
    if launch.takes_codex_options() {
        let schema = text_input(&sheet.schema, k.text(BODY)).key("new-session-schema").label("Answer format (JSON)").return_inserts_newline(true).w_full().min_h(TARGET).pb(space::S8).color(ink()).placeholder("Optional".to_string(), ink3()).on_edit(|s: &mut App| &mut sheet_mut(s).schema);
        rows.push(col().w_full().pt(space::S8).child(text("Answer format (JSON)").font(k.text(BODY)).color(ink3())).child(schema));
    }
    let problem = launch.options_problem().map(|problem| said(problem, fail(), k).py(space::S8));
    let mut body = col().key("new-session-options-list").focusable(true).autofocus().no_focus_ring().w_full().px(space::S16).pb(space::S8);
    for (i, line) in rows.into_iter().enumerate() {
        body = body.children((i > 0).then(rule)).child(line);
    }
    let body = body.children(problem);
    over("new-session-options-sheet", "Options", Some(&closes()), body, k)
}

fn closes() -> rune::TxHandler {
    rune::TxHandler::new(|s: &mut App, _: &mut Tx| show(None)(s))
}

fn folder_sheet(sheet: &Sheet, k: &Kit) -> Vec<El> {
    let input = text_input(&sheet.folder, k.text(BODY))
        .single_line()
        .key("new-session-folder")
        .label("Folder")
        .w_full()
        .min_h(TARGET)
        .px(space::S12)
        .py(space::S8)
        .radius(theme::radius::CONTROL)
        .fill(theme::hover())
        .border(1.0, theme::line())
        .color(ink())
        .placeholder("/path/to/folder".to_string(), ink3())
        .on_edit(|s: &mut App| &mut sheet_mut(s).folder)
        .on_submit(|s: &mut App, _: &mut Tx| show(None)(s));
    let done = Button::new("Done").variant(ButtonVariant::Contrast).on_press(show(None)).build(k).key("new-session-folder-done").w_full().min_h(TARGET);
    let body = col().w_full().px(space::S16).pb(space::S8).gap(space::S12).child(input).child(done);
    over("new-session-folder-sheet", &format!("Folder on {}", sheet.host_name()), Some(&closes()), body, k)
}

fn question(key: &str, title: &str, about: &str, keep: &str, act: &str, danger: bool, press: impl Fn(&mut App) + 'static, layer: &mut Vec<El>, k: &Kit) {
    let button = |button: Button, key: String| button.build(k).key(key).grow(1.0).min_h(TARGET);
    let buttons = row()
        .w_full()
        .gap(space::S8)
        .px(space::S16)
        .pb(space::S8)
        .child(button(Button::new(keep).variant(ButtonVariant::Neutral).on_press(show(None)), format!("{key}-keep")))
        .child(button(Button::new(act).variant(if danger { ButtonVariant::Danger } else { ButtonVariant::Contrast }).on_press(press), format!("{key}-act")));
    Dialog::new(key, title).description(about).open(true).on_close(show(None)).child(buttons).build(k, layer);
}

pub fn more(s: &App, k: &Kit) -> Option<El> {
    let sheet = s.new_session.as_ref().filter(|sheet| !sheet.untouched() && !sheet.starting && sheet.existing.is_none())?;
    let on = sheet.panel == Some(Panel::More);
    Some(narrow::bar_button("new-session-more", &icons::MORE, "More", k).on_press(show((!on).then_some(Panel::More))))
}

fn panels(sheet: &Sheet, layer: &mut Vec<El>, popups: &mut Vec<El>, k: &Kit) {
    match sheet.panel {
        None => {}
        Some(Panel::Options) => layer.extend(options_sheet(sheet, popups, k)),
        Some(Panel::Folder) => layer.extend(folder_sheet(sheet, k)),
        Some(Panel::More) => Menu::new("new-session-more-menu").title("New chat").open(true).on_close(show(None)).item(MenuItem::new("Discard").key("new-session-discard").danger(true).on_select(discard_asked)).build(k, layer),
        Some(Panel::Discard) => question("new-session-discard-ask", "Discard this message?", "What you wrote is deleted.", "Keep it", "Discard", true, discard, layer, k),
        Some(Panel::StartAgain) => question("new-session-again-ask", "Start a second chat?", "If the first one started, you'll have two.", "Not now", "Start again", false, |s: &mut App| {
            show(None)(s);
            start_again(s);
        }, layer, k),
    }
}

fn foot(s: &App, sheet: &Sheet, k: &Kit) -> El {
    let blocked = blocked(s);
    let button = |name: &str, key: &'static str, variant: ButtonVariant| Button::new(name).variant(variant).disabled(sheet.starting).build(k).key(key).w(1.0).grow(1.0).min_h(TARGET);
    let quiet = |name: &str, key: &'static str| button(name, key, ButtonVariant::Neutral);
    let main = |name: &str, key: &'static str| button(name, key, ButtonVariant::Contrast);
    let off = |e: El| if blocked.is_some() { e.disabled(true).layer_opacity(0.45) } else { e };
    let mut lines: Vec<El> = Vec::new();
    let mut say = |words: &str, color| lines.push(said(words, color, k));
    let buttons = if sheet.starting {
        vec![main("Starting…", "new-session-start")]
    } else if sheet.existing.is_some() {
        say(sheet.error.as_deref().unwrap_or("The chat started, but its first message failed."), fail());
        say("Your message goes in that chat's message box.", ink2());
        vec![quiet("Start another", "new-session-another").on_press(start_another), main("Open the chat", "new-session-open").on_press(open_existing)]
    } else if let Some(submitted) = &sheet.submitted {
        if let Some(error) = &sheet.error {
            say(error, fail());
        }
        let asks = sheet.answers_again();
        let unsure = asks && sheet.uncertain;
        say(if unsure { "Agenthail can't tell whether this chat started. Check again to find out." } else { submitted }, ink2());
        let chats = |button: El| button.on_press(see_chats);
        let see = "See chats";
        let buttons = if asks {
            vec![chats(quiet(see, "new-session-chats")), off(main("Check again", "new-session-check")).on_press(check_again)]
        } else if sheet.uncertain || sheet.running {
            vec![quiet("Start again…", "new-session-again").on_press(show(Some(Panel::StartAgain))), chats(main(see, "new-session-chats"))]
        } else {
            vec![quiet("Start another", "new-session-another").on_press(start_another), chats(main(see, "new-session-chats"))]
        };
        if let Some(blocked) = &blocked {
            say(blocked, ink2());
        }
        buttons
    } else {
        if let Some(error) = &sheet.error {
            say(error, fail());
        }
        let failed = sheet.load_error.is_some() || sheet.hosts_lost && sheet.hosts.is_empty() && !sheet.host_ready();
        let unready = !sheet.host_ready() && !sheet.hosts.is_empty();
        let reason = if let Some(blocked) = &blocked {
            Some(blocked.clone())
        } else if failed {
            Some(format!("Couldn't load what {} can start.", sheet.host_name()))
        } else if unready {
            Some(format!("{} isn't connected.", opening(sheet.host_name())))
        } else if sheet.options.is_none() || !sheet.host_ready() {
            Some("Loading…".into())
        } else {
            sheet.request().problem().map(str::to_string)
        };
        if let Some(reason) = &reason {
            say(reason, ink2());
        }
        let again = (blocked.is_none() && (failed || unready)).then(|| quiet("Try again", "new-session-retry").on_press(retry));
        let ready = blocked.is_none() && sheet.can_start();
        let start = Button::new("Start").variant(ButtonVariant::Contrast).disabled(!ready).on_press(start).build(k).key("new-session-start").w(1.0).grow(1.0).min_h(TARGET);
        again.into_iter().chain([start]).collect()
    };
    let inner = if form::beside_clock() > 0.0 && form::foot_room().is_none() && buttons.len() == 1 {
        let buttons = buttons.into_iter().map(|button| if lines.is_empty() { button } else { button.w(BESIDE_REASON_W).grow(0.0).shrink_by(0.0) }).collect::<Vec<_>>();
        row().gap(space::S12).items_center().children((!lines.is_empty()).then(|| col().w(1.0).grow(1.0).min_w(0.0).children(lines))).children(buttons)
    } else {
        col().gap(space::S8).children(lines).child(row().w_full().gap(space::S8).children(buttons))
    };
    let inner = inner.w_full().max_w(MAX_W).px(super::PAD).pb(space::S8 + form::foot());
    narrow::foot_of(col().key("new-session-foot").items_center().shrink_by(0.0).child(inner))
}

pub fn page(s: &App, sheet: &Sheet, layer: &mut Vec<El>, k: &Kit) -> El {
    let mut popups = Vec::new();
    let view = rune::memo::window_layout_with("new-session", |r| r[3]).unwrap_or(0.0);
    let head = beside::head("new-session", 0.0, where_to(sheet, &mut popups, k));
    let message = text_input(&sheet.message, k.text(BODY))
        .key("new-session-message")
        .label("First message")
        .return_inserts_newline(true)
        .w_full()
        .min_h(MESSAGE_LEAST)
        .grow(1.0)
        .px(space::S12)
        .py(space::S8)
        .radius(theme::radius::CARD)
        .fill(theme::hover())
        .border(1.0, theme::line())
        .color(ink())
        .placeholder("What should the agent do?".to_string(), ink3())
        .on_edit(|s: &mut App| &mut sheet_mut(s).message);
    let form = col().w_full().max_w(MAX_W).px(super::PAD).min_h(view).pb(space::S16).gap(if form::beside_clock() > 0.0 { space::S16 } else { space::S12 }).child(head).child(message);
    let form = if sheet.starting { form.inert().layer_opacity(0.6) } else { form };
    let scroller = col().w_full().grow(1.0).min_h(0.0).items_center().scroll(rune::ScrollSpec { stick_bottom: false });
    let list = beside::scrolls_headed("new-session", scroller, 0.0).child(form);
    panels(sheet, layer, &mut popups, k);
    layer.extend(popups);
    let clock = if form::now() == form::Form::Wide { form::beside_holes(0.0, form::shape().size.1).1 } else { 0.0 };
    col().w_full().h_full().pr(clock).child(list).child(foot(s, sheet, k))
}
