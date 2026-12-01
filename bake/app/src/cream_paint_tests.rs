use rune::Color;
use rune::theme::over;
use rune_kit::{Kit, KitEnv};

use super::{cream, kit};
use crate::theme::Paint;

fn contrast(a: Color, b: Color) -> f32 {
    let (a, b) = (a.luminance(), b.luminance());
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn shown(fg: Color, bg: Color) -> f32 {
    contrast(over(fg, bg), bg)
}

fn warm(c: Color) -> bool {
    c.r > c.b * 1.01
}

fn surfaces(p: &Paint) -> [Color; 5] {
    [p.card, p.card_deep, p.raised, p.ground, p.pane]
}

fn inks(p: &Paint) -> [Color; 9] {
    [p.text, p.muted, p.faint, p.accent, p.attention, p.done, p.failed, p.line, p.wash]
}

#[test]
fn every_light_colour_reads_at_least_as_clearly_on_every_surface() {
    let (plain, cream) = (Paint::plain_light(), Paint::light());
    for (i, (was, now)) in inks(&plain).into_iter().zip(inks(&cream)).enumerate() {
        for (j, (under, under_now)) in surfaces(&plain).into_iter().zip(surfaces(&cream)).enumerate() {
            let (before, after) = (shown(was, under), shown(now, under_now));
            assert!(after >= before * 0.999, "colour {i} on surface {j}: {after} < {before}");
        }
    }
}

#[test]
fn light_surfaces_are_one_warm_paper_and_never_pure_white() {
    let p = Paint::light();
    for (i, s) in surfaces(&p).into_iter().enumerate() {
        assert!(warm(s), "surface {i} is warm: {s:?}");
        assert!(s.luminance() < 0.997, "surface {i} is off-white: {s:?}");
    }
    assert!(p.card.luminance() > p.card_deep.luminance() && p.card_deep.luminance() > p.raised.luminance(), "panels step darker in the same hue");
    let plain = Paint::plain_light().text;
    assert!(p.text.b / p.text.r < plain.b / plain.r, "text loses its cool cast: {:?} -> {:?}", plain, p.text);
}

#[test]
fn status_and_accent_colours_keep_their_hue() {
    let (plain, cream) = (Paint::plain_light(), Paint::light());
    for (was, now) in [(plain.accent, cream.accent), (plain.attention, cream.attention), (plain.done, cream.done), (plain.failed, cream.failed)] {
        let order = |c: Color| {
            let mut v = [(c.r, 0), (c.g, 1), (c.b, 2)];
            v.sort_by(|a, b| a.0.total_cmp(&b.0));
            v.map(|(_, i)| i)
        };
        assert_eq!(order(was), order(now), "{was:?} -> {now:?}");
    }
}

fn kits() -> [Kit; 2] {
    [Kit::neutral(false), rune_theme_opencode::kit(&KitEnv::new(false))]
}

#[test]
fn kit_text_reads_at_least_as_clearly_on_every_kit_surface() {
    for plain in kits() {
        let mut warmed = plain.clone();
        kit(&mut warmed);
        let pick = |k: &Kit| {
            let c = &k.c;
            (
                [c.text_base, c.text_muted, c.text_faint, c.text_strong, c.text_weak, c.icon_base, c.icon_muted, c.success.fg, c.warning.fg, c.danger.fg, c.info.fg],
                [c.page, c.bg_base, c.bg_deep, c.layer_01, c.surface_raised, c.surface_raised_base, c.surface_raised_hover, c.bg_button_neutral, c.success.bg, c.warning.bg, c.danger.bg, c.info.bg],
            )
        };
        let ((fg, bg), (fg_now, bg_now)) = (pick(&plain), pick(&warmed));
        for (i, (was, now)) in fg.into_iter().zip(fg_now).enumerate() {
            for (j, (under, under_now)) in bg.into_iter().zip(bg_now).enumerate() {
                if under.a < 1.0 {
                    continue;
                }
                let (before, after) = (shown(was, under), shown(now, under_now));
                assert!(after >= before * 0.999, "kit text {i} on surface {j}: {after} < {before}");
            }
        }
        for (i, s) in [warmed.c.page, warmed.c.bg_base, warmed.c.bg_deep, warmed.c.surface_raised].into_iter().enumerate() {
            assert!(warm(s) && s.luminance() < 0.997, "kit surface {i} is warm paper: {s:?}");
        }
    }
}

#[test]
fn saturated_colours_keep_their_balance() {
    let accent = rune::oklch(0.55, 0.17, 268.0);
    let c = cream(accent);
    assert!((c.b / c.r - accent.b / accent.r).abs() < 0.001 && (c.g / c.r - accent.g / accent.r).abs() < 0.001, "a saturated colour keeps its balance: {accent:?} -> {c:?}");
}

#[test]
fn text_down_to_near_black_keeps_its_contrast_and_black_gets_the_most_the_paper_allows() {
    let white = Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
    let paper = cream(white);
    for level in [0.003f32, 0.005, 0.01, 0.05, 0.2] {
        let ink = Color { r: level, g: level, b: level, a: 1.0 };
        let (before, after) = (contrast(ink, white), contrast(cream(ink), paper));
        assert!(after >= before * 0.999, "grey {level}: {after} < {before}");
    }
    for level in [0.0f32, 0.001] {
        let ink = cream(Color { r: level, g: level, b: level, a: 1.0 });
        assert_eq!(ink.luminance(), 0.0, "near-black {level} becomes black");
        assert!((contrast(ink, paper) - (paper.luminance() + 0.05) / 0.05).abs() < 1e-3, "black on the paper is as dark as any ink can be");
    }
}

#[test]
fn the_paper_stays_near_white_and_never_reads_beige() {
    let gamma = |x: f32| x.powf(1.0 / 2.2);
    let p = Paint::light();
    for (i, s) in surfaces(&p).into_iter().enumerate() {
        let spread = gamma(s.r) - gamma(s.b);
        assert!(spread < 0.02, "surface {i} is a hint warm, not tan: {spread}");
    }
    assert!(gamma(p.card.luminance()) > 0.97, "the page is near-white");
}
