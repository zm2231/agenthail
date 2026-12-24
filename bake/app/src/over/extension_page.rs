use rune::{Cx, El, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, KitCx, Spinner};
use rune_theme_opencode::icons;

use agenthail_ui::page::Page;
use agenthail_ui::theme;

use crate::App;
use crate::over::extensions::{app_icon, entry_icon, find};
use crate::over::ui::{self, BODY, BODY_STRONG, META, TITLE};
use crate::web::{Phase, Web};

fn closed(title: &str, detail: String, session: Option<String>, k: &Kit) -> El {
    let mut actions = row().gap(8.0).child(Button::new("All apps").variant(ButtonVariant::Neutral).control_size(ControlSize::Small).on_press(|s: &mut App| crate::over::nav::go(s, agenthail_ui::nav::Route::apps())).build(k).key("ext-all"));
    if let Some(session) = session {
        actions = actions.child(Button::new("Open the request").variant(ButtonVariant::Contrast).control_size(ControlSize::Small).on_press(move |s: &mut App| crate::over::nav::go(s, agenthail_ui::nav::Route::session(&session))).build(k).key("ext-open-ask"));
    }
    col()
        .w_full()
        .h_full()
        .items_center()
        .justify_center()
        .gap(10.0)
        .padding(32.0)
        .child(icon(&icons::EXTENSIONS, 28.0).color(theme::ink3()))
        .child(text(title.to_string()).font(k.text(TITLE)).color(theme::ink()))
        .child(text(detail).font(k.text(BODY)).color(theme::ink2()).wrap().max_w(520.0))
        .child(actions)
}

fn slow_words(host: &str) -> String {
    format!("Still loading. If it doesn't open, check that {host} is serving it, then Reload.")
}

fn phase_note(web: &Web, host: &str, k: &Kit) -> Option<El> {
    let label = match web.phase() {
        _ if web.slow() => slow_words(host),
        Phase::SigningIn => "Signing in…".into(),
        Phase::Loading => "Loading…".into(),
        _ => return None,
    };
    Some(row().gap(6.0).items_center().child(Spinner::new().size(k.text_size(11.0)).build(k)).child(text(label).font(k.text(META)).color(theme::ink2()).truncate().max_w(420.0).shrink().min_w(0.0)))
}

fn reload(s: &App, k: &Kit) -> El {
    let pane = s.chat().id;
    rune_kit::IconButton::new(&icons::REFRESH).label("Reload").help("Reload").control_size(ControlSize::Small).on_press(crate::ui::chat_pane::act(pane, |s, _| s.chat_mut().web.reload())).build(k).key("ext-page-reload")
}

fn page_tools(s: &App, id: &str, k: &Kit) -> El {
    if agenthail_ui::form::touch() {
        return reload(s, k);
    }
    let fill = !s.ov.sidebar.is_open();
    let tabbed = crate::ui::panel::extension_pinned(s, id);
    let pin = id.to_string();
    row()
        .gap(4.0)
        .items_center()
        .child(
            rune_kit::IconButton::new(&agenthail_ui::icons::PANEL_RIGHT)
                .label(if tabbed { "In the chat panel" } else { "Add to the chat panel" })
                .help(if tabbed { "Shown as a tab in the chat panel" } else { "Add as a tab in the chat panel" })
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut App| crate::ui::panel::pin_extension(s, &pin))
                .build(k)
                .key("ext-page-panel"),
        )
        .child(reload(s, k))
        .child(
            rune_kit::IconButton::new(if fill { &icons::COLLAPSE } else { &icons::EXPAND })
                .label(if fill { "Show the sidebar" } else { "Fill the window" })
                .help(if fill { "Show the sidebar" } else { "Fill the window" })
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| s.ov.sidebar.toggle())
                .build(k)
                .key("ext-page-fill"),
        )
}

pub fn panel_page(s: &App, id: &str, k: &Kit) -> El {
    let Some(entry) = find(s, id) else {
        return col().w_full().h_full().items_center().justify_center().padding(24.0).child(text("This app isn't on any computer this app can reach.".to_string()).font(k.text(META)).color(theme::ink2()).wrap().max_w(260.0));
    };
    let web = &s.panel_web;
    let slot = entry.url.as_deref().filter(|url| web.shows(url)).and_then(|url| web.slot_for(url));
    let body = match (&entry.url, web.phase(), slot) {
        (Some(_), Phase::Failed(message), _) => col()
            .w_full()
            .h_full()
            .items_center()
            .justify_center()
            .gap(8.0)
            .padding(24.0)
            .child(text(message).font(k.text(META)).color(theme::ink2()).wrap().max_w(260.0))
            .child(Button::new("Reload").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(|s: &mut App| s.panel_web.reload()).build(k).key("panel-ext-retry")),
        (Some(_), _, Some(_)) if crate::over::pages_covered(s) => el().w_full().h_full(),
        (Some(_), _, Some(slot)) => el().key("panel-ext-page").w_full().h_full().radius(10.0).native_view(slot),
        (Some(_), _, _) if web.slow() => col()
            .key("panel-ext-slow")
            .w_full()
            .h_full()
            .items_center()
            .justify_center()
            .gap(8.0)
            .padding(24.0)
            .child(Spinner::new().size(k.text_size(14.0)).build(k))
            .child(text(slow_words(&entry.host_name)).font(k.text(META)).color(theme::ink2()).wrap().max_w(260.0))
            .child(Button::new("Reload").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(|s: &mut App| s.panel_web.reload()).build(k).key("panel-ext-reload")),
        (Some(_), _, _) => col().w_full().h_full().items_center().justify_center().child(Spinner::new().size(k.text_size(14.0)).build(k)),
        (None, _, _) => closed(&entry.label, entry.closed_reason(), entry.approval_session.clone(), k),
    };
    col().w_full().h_full().px(crate::ui::panel::INSET).pb(crate::ui::panel::INSET).child(col().key("panel-ext-body").w_full().h_full().child(body))
}

pub fn page(s: &App, cx: &mut Cx<App>, id: &str, main_kit: &Kit) -> El {
    let k = cx.kit();
    let entry = find(s, id);
    let label = entry.as_ref().map(|e| e.label.clone()).unwrap_or_else(|| "App".into());
    let main = match &entry {
        Some(entry) => match (&entry.url, &s.chat().web.phase(), s.chat().web.slot()) {
            (Some(_), Phase::Failed(message), _) => {
                col()
                    .w_full()
                    .h_full()
                    .items_center()
                    .justify_center()
                    .gap(10.0)
                    .padding(32.0)
                    .child(icon(&icons::WARNING, 28.0).color(theme::fail()))
                    .child(text(entry.label.clone()).font(k.text(TITLE)).color(theme::ink()))
                    .child(text(message.clone()).font(k.text(BODY)).color(theme::ink2()).wrap().max_w(520.0))
                    .child(Button::new("Reload").variant(ButtonVariant::Neutral).control_size(ControlSize::Small).on_press(crate::ui::chat_pane::act(s.chat().id, |s, _| s.chat_mut().web.reload())).build(&k).key("ext-retry"))
            }
            (Some(url), _, Some(_)) if crate::over::pages_covered(s) || !s.chat().web.shows(url) => el().w_full().h_full(),
            (Some(_), _, Some(slot)) => el().key(s.chat().key("ext-page")).w_full().h_full().radius(10.0).native_view(slot),
            (Some(_), _, None) => el().w_full().h_full(),
            (None, _, _) => closed(&entry.label, entry.closed_reason(), entry.approval_session.clone(), &k),
        },
        None if s.ov.ext.catalogs.iter().all(|c| c.list.is_none()) => col().w_full().h_full().items_center().justify_center().child(Spinner::new().size(k.text_size(16.0)).build(&k)),
        None => closed("This extension was removed", "It is no longer on any computer this app can reach.".into(), None, &k),
    };
    let host = entry.as_ref().map(|e| format!("on {}", e.host_name)).unwrap_or_default();
    let one_page = agenthail_ui::form::one_page();
    let up = || [row().on_press(|s: &mut App| crate::over::nav::go(s, agenthail_ui::nav::Route::apps())).child(ui::crumb(&[("Apps", false)], &k)), icon(&icons::CHEVRON_RIGHT, k.text_size(10.0)).color(theme::ink3())];
    let crumb = row()
        .gap(theme::space::S8)
        .items_center()
        .shrink()
        .min_w(0.0)
        .children((!one_page).then(up).into_iter().flatten())
        .children(entry.as_ref().map(|e| app_icon(entry_icon(e), 18.0, &k)))
        .child(text(label).key("ext-page-name").font(k.text(BODY_STRONG)).color(theme::ink()).truncate().max_w(380.0).shrink().min_w(0.0))
        .children((!one_page).then(|| text(host).key("ext-page-host").font(k.text(META)).color(theme::ink3()).truncate().shrink_by(20.0).min_w(0.0)));
    let mut note = None;
    let mut trailing = row().gap(theme::space::S8).items_center();
    if entry.as_ref().is_some_and(|e| e.url.is_some()) {
        note = phase_note(&s.chat().web, entry.as_ref().map_or("the computer", |e| e.host_name.as_str()), &k);
        trailing = trailing.children(note.take_if(|_| !one_page)).child(page_tools(s, id, &k));
    }
    let body = col().w_full().h_full().padding(if one_page { 0.0 } else { 6.0 }).children(note.map(|n| n.w_full().px(theme::space::S16).pb(theme::space::S8))).child(main.shrink().min_h(0.0));
    let page = Page::new(body).title(crate::over::nav::title(s, &k, crumb)).actions(trailing.children(ui::needs_button(s, &k)));
    ui::frame(cx, s, Some(crate::shell::sidebar::sidebar(s, None, None, &k)), page, main_kit)
}
