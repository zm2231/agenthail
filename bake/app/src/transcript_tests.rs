use rune_kit::Kit;
use rune_kit::syntax::{Syntax, SyntaxTheme};

use super::markdown_kit;

#[test]
fn code_blocks_follow_the_window_kits_increased_contrast() {
    for dark in [true, false] {
        let window = Kit::neutral(dark);
        let normal = markdown_kit(dark, &window);
        let increased = markdown_kit(dark, &window.increased_contrast());
        assert!(!normal.increased_contrast);
        assert!(increased.increased_contrast, "code blocks hold 7:1 when the system asks for more contrast");
        assert_ne!(SyntaxTheme::from_kit(&increased).color(Syntax::Comment), SyntaxTheme::from_kit(&normal).color(Syntax::Comment), "comments read more strongly");
        assert_eq!(increased.roles, window.increased_contrast().roles);
    }
}

#[test]
fn code_blocks_and_tables_sit_on_the_light_paper_and_dark_stays_as_it_was() {
    for dark in [true, false] {
        let raw = Kit::neutral(dark);
        let kit = markdown_kit(dark, &raw);
        for (got, was) in [(kit.c.layer_01, raw.c.layer_01), (kit.c.bg_base, raw.c.bg_base), (kit.c.border_base, raw.c.border_base)] {
            let want = if dark { was } else { crate::cream::cream(was) };
            assert_eq!(got, want, "dark: {dark}");
        }
    }
}
