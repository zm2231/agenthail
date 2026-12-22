use rune::Color;

use super::rows_memo_lines::settle;
use super::*;

pub(super) fn zain(theme: &str, wallpaper: bool) {
    let background = if wallpaper { format!("image: art/field-{theme}.jpg") } else { "none".into() };
    let view: feed::look::View = serde_json::from_value(json!({
        "values": {"theme": theme, "background": background, "background.light": background, "glass": "on", "glass.opacity": 0, "glass.blur": 0, "glass.composer.opacity": 0.3, "glass.readability": "auto", "glass.border": 0.08, "glass.tint": "ground"},
        "colors": {"accent": {"dark": "#a371f7", "light": "#a371f7"}},
        "chosen": {"background": "art: field", "theme.accent": "#a371f7"},
    }))
    .unwrap();
    crate::look::take_view(crate::look::ticket(), view);
    if wallpaper {
        let art = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../internal/uiconf/art/field-{theme}.jpg"))).expect("the field art is in the repository");
        crate::look::take_picture(&format!("art/field-{theme}.jpg"), feed::look::decode(&art, 2880, 512).expect("the field art decodes"));
    }
}

pub(super) fn changes(dir: &Dir, theme: &str, wallpaper: bool) -> Runtime<App> {
    let mut rt = super::text_scale::laid_out(1.0, "session", dir);
    rt.set_system_dark(theme == "dark");
    zain(theme, wallpaper);
    super::panel_card::with_an_edit(&mut rt, "a");
    rt.update(|s, _| {
        s.ov.inspector.set_open(true);
        crate::ui::panel::select(s, crate::ui::panel::CHANGES);
    });
    for _ in 0..3 {
        rt.frame(DT);
    }
    settle(&mut rt);
    rt
}

struct Line {
    label: String,
    fill: Color,
    inks: Vec<(String, Color, Color)>,
}

fn lines(rt: &Runtime<App>) -> Vec<Line> {
    let all: Vec<rune::ElementInfo> = rt.elements().into_iter().filter(|e| !e.exiting).collect();
    let under = |path: &str| -> Color {
        let mut at = path.to_string();
        while let Some((up, _)) = at.rsplit_once('/') {
            at = up.to_string();
            if let Some(e) = all.iter().find(|e| e.path == at && e.fill.a >= 0.99) {
                return e.fill;
            }
        }
        Color::TRANSPARENT
    };
    all.iter()
        .filter(|e| e.role == "listitem" && e.path.contains("/diff/"))
        .map(|line| {
            let inside = format!("{}/", line.path);
            let inks = all.iter().filter(|e| e.path.starts_with(&inside) && e.text.as_deref().is_some_and(|t| !t.trim().is_empty())).filter_map(|e| e.text_color.map(|c| (e.text.clone().unwrap_or_default(), c, under(&e.path)))).collect();
            Line { label: line.label.clone().unwrap_or_default(), fill: line.fill, inks }
        })
        .collect()
}

fn check(rt: &Runtime<App>, theme: &str, at: &str) -> Vec<Line> {
    let shown = lines(rt);
    let kinds = |word: &str| shown.iter().filter(|l| l.label.to_lowercase().contains(word)).count();
    assert!(kinds("added") > 0 && kinds("removed") > 0, "{at}: the Changes tab shows added and removed lines: {:?}", shown.iter().map(|l| &l.label).collect::<Vec<_>>());
    for line in &shown {
        let lum = line.fill.luminance();
        if theme == "dark" {
            assert!(lum < 0.08, "{at}: {:?} sits on a dark fill, not {:?} (luminance {lum})", line.label, line.fill);
        } else {
            assert!(lum > 0.6, "{at}: {:?} sits on a light fill, not {:?} (luminance {lum})", line.label, line.fill);
        }
        assert!(!line.inks.is_empty(), "{at}: {:?} has its text", line.label);
        for (words, ink, on) in &line.inks {
            let ratio = agenthail_ui::legible::contrast(agenthail_ui::legible::over(*ink, *on), *on);
            assert!(ratio >= 4.5, "{at}: {words:?} in {:?} reads at {ratio:.2}:1 on {on:?}", line.label);
        }
    }
    shown
}

#[test]
fn diff_lines_sit_on_the_surface_really_behind_them() {
    if !isolated("diff_colours::diff_lines_sit_on_the_surface_really_behind_them") {
        return;
    }
    for theme in ["dark", "light"] {
        for wallpaper in [true, false] {
            let at = format!("{theme}, {}", if wallpaper { "field wallpaper" } else { "no wallpaper" });
            let dir = Dir::new("diff-colours");
            let rt = changes(&dir, theme, wallpaper);
            let shown = check(&rt, theme, &at);
            let viewport = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some("diff")).expect("the diff");
            let pane = agenthail_ui::theme::paint().pane;
            assert!((viewport.fill.a - pane.a).abs() < 0.01, "{at}: the diff's own ground is as see-through as the pane: {:?} vs {pane:?}", viewport.fill);
            if !wallpaper {
                let pane = agenthail_ui::theme::paint().pane;
                let context = shown.iter().find(|l| !l.label.to_lowercase().contains("added") && !l.label.to_lowercase().contains("removed")).expect("a context line");
                let same = [(context.fill.r, pane.r), (context.fill.g, pane.g), (context.fill.b, pane.b)].iter().all(|(a, b)| (a - b).abs() < 1.0 / 255.0);
                assert!(same && pane.a == 1.0, "{at}: with nothing behind the pane, context lines keep the pane's own colour: {:?} vs {pane:?}", context.fill);
            }
        }
    }
}
