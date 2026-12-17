//! N7: the text rule of names and notes (ADR-005 "Text fields", owner
//! decision 2026-12-18). Criteria: docs/plans/p4-test-matrix.md, WP4.

mod support;

use inim_wire::text::{TextKind, check, clean};
use support::text_cases;

#[test]
fn n7_text_rules() {
    let mut refused = 0;
    let expect: &[(&str, bool)] = &[
        ("name_ascii", true),
        ("name_cyrillic", true),
        ("name_arabic", true),
        ("name_arabic_with_rlm", false),
        ("name_hebrew_with_lrm", false),
        ("name_persian_zwnj", true),
        ("name_emoji_zwj", true),
        ("name_64_chars", true),
        ("name_65_chars", false),
        ("name_64_four_byte_chars", true),
        ("name_empty", false),
        ("name_only_controls", false),
        ("name_line_feed", false),
        ("name_tab", false),
        ("name_del", false),
        ("name_c1", false),
        ("name_rlo", false),
        ("name_alm", false),
        ("name_isolates", false),
        ("note_lines", true),
        ("note_cr_lf", false),
        ("note_line_separator", false),
        ("note_paragraph_separator", false),
        ("note_256_chars", true),
        ("note_257_chars", false),
        ("note_1024_bytes", true),
        ("name_flag_england", true),
        ("name_flag_wales", true),
        ("name_flag_unknown_subdivision", false),
        ("name_flag_tags_then_a_letter", false),
        ("name_flag_without_cancel_tag", false),
        ("name_tag_smuggling", false),
        ("name_tags_without_flag", false),
        ("name_emoji_vs16", true),
        ("name_ideographic_variant", true),
        ("name_selector_chain", false),
        ("note_selector_smuggling", false),
    ];
    let cases = text_cases();
    assert_eq!(cases.len(), expect.len());
    for (c, (name, ok)) in cases.iter().zip(expect) {
        assert_eq!(c.name, *name);
        assert_eq!(c.category.is_none(), *ok, "{name}");
        if !ok {
            refused += 1;
        }
        // The sender's cleaning leaves a text the receiver accepts, unless
        // nothing is left or it is still too long.
        if let Some(cl) = &c.cleaned {
            let r = check(cl, c.kind);
            let too_long = cl.chars().count()
                > match c.kind {
                    TextKind::Name => 64,
                    TextKind::Note => 256,
                };
            assert_eq!(r.is_ok(), !too_long, "{name}: cleaned");
        }
    }
    assert_eq!(
        clean("\u{200F}مرحبا\u{200F}", TextKind::Name).as_deref(),
        Some("مرحبا")
    );
    assert_eq!(
        clean("Hi\r\nthere", TextKind::Note).as_deref(),
        Some("Hi\nthere")
    );
    // Hidden text: the tags go, the visible text and a recommended flag stay.
    assert_eq!(
        clean(&format!("Bob{}", support::tags("ignore")), TextKind::Name).as_deref(),
        Some("Bob")
    );
    assert_eq!(
        clean(&support::flag("gbsct"), TextKind::Name).as_deref(),
        Some(support::flag("gbsct").as_str())
    );
    assert_eq!(
        clean(&support::flag("gbxyz"), TextKind::Name).as_deref(),
        Some("\u{1F3F4}")
    );
    assert_eq!(
        clean("hi\u{E0100}\u{E0101}\u{E0102}", TextKind::Note).as_deref(),
        Some("hi\u{E0100}")
    );
    println!("N7: {} texts, {refused} refused as expected", cases.len());
}
