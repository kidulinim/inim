//! The text rule of INIM's self-declared names and notes (ADR-005 "Text
//! fields", owner decision 2026-12-18): the `name` hint of an Invitation, the
//! `name` and `note` of an `ENROLL_REQ` and (from WP4 patch B1) the profile
//! fields of spec §5.4 all use this one rule.
//!
//! - Length in Unicode scalar values: a name 1 … 64 (≤ 256 bytes of UTF-8),
//!   a note 1 … 256 (≤ 1 024 bytes). An empty text is never sent: the field
//!   is left out instead.
//! - Refused code points: C0 controls U+0000 … U+001F (a note keeps U+000A,
//!   the line feed), DEL U+007F, C1 controls U+0080 … U+009F, the line and
//!   paragraph separators U+2028, U+2029, and the bidirectional controls
//!   U+061C, U+200E, U+200F, U+202A … U+202E, U+2066 … U+2069. Zero-width
//!   joiner and non-joiner (U+200D, U+200C) stay: emoji sequences and
//!   Persian and Indic scripts need them.
//! - Hidden text a person does not see but a language model reads (added on
//!   review, 2026-12-18): tag characters U+E0000 … U+E007F ("ASCII
//!   smuggling") are refused, except inside the three subdivision flags
//!   Unicode recommends (England, Scotland, Wales: U+1F3F4, the tags of
//!   `gbeng`, `gbsct` or `gbwls`, U+E007F), so no emoji the user can type is
//!   lost; a variation selector (U+FE00 … U+FE0F, U+E0100 … U+E01EF) right
//!   after another one is refused (chains of selectors hide bytes after an
//!   emoji; one selector, as VS16 of an emoji or an ideographic variant,
//!   stays).
//! - The sender's core removes refused code points before it signs
//!   ([`clean`]): keyboards for right-to-left scripts insert U+200F by
//!   themselves. A receiver refuses a text that still holds one ([`check`]).
//! - Nothing is normalised (ADR-003: input is never rewritten on receipt).
//!
//! Display (not this crate): marked unverified, isolated (FSI … PDI), links
//! never made active, untrusted for agents (spec §10.5).

/// Which field a text is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextKind {
    /// One line: a name (Invitation hint, request, profile `name`).
    Name,
    /// Several lines: a note (request `note`, profile `about`).
    Note,
}

/// Largest name, in Unicode scalar values.
pub const NAME_MAX_CHARS: usize = 64;
/// Largest name, in bytes of UTF-8.
pub const NAME_MAX_BYTES: usize = 256;
/// Largest note, in Unicode scalar values.
pub const NOTE_MAX_CHARS: usize = 256;
/// Largest note, in bytes of UTF-8.
pub const NOTE_MAX_BYTES: usize = 1024;

/// Why a text is refused. Carries no part of the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TextError {
    #[error("text is empty")]
    Empty,
    #[error("text is too long")]
    TooLong,
    #[error("text holds a refused code point")]
    Refused,
}

impl TextKind {
    fn limits(self) -> (usize, usize) {
        match self {
            TextKind::Name => (NAME_MAX_CHARS, NAME_MAX_BYTES),
            TextKind::Note => (NOTE_MAX_CHARS, NOTE_MAX_BYTES),
        }
    }
}

/// The black flag that starts a subdivision flag.
const FLAG: char = '\u{1F3F4}';
/// The cancel tag that ends one.
const CANCEL_TAG: char = '\u{E007F}';
/// The subdivision flags Unicode recommends (RGI): the tag letters after
/// U+1F3F4.
const SUBDIVISIONS: [&str; 3] = ["gbeng", "gbsct", "gbwls"];

fn is_tag(c: char) -> bool {
    (0xE0000..=0xE007F).contains(&u32::from(c))
}

/// A variation selector (VS1 … VS16, VS17 … VS256).
fn is_variation_selector(c: char) -> bool {
    let u = u32::from(c);
    (0xFE00..=0xFE0F).contains(&u) || (0xE0100..=0xE01EF).contains(&u)
}

/// At `chars[i]` (a tag character right after U+1F3F4): the length of the
/// tags and cancel tag of a recommended subdivision flag, or 0.
fn flag_tags_at(chars: &[char], i: usize) -> usize {
    if i == 0 || chars[i - 1] != FLAG {
        return 0;
    }
    for sub in SUBDIVISIONS {
        let n = sub.len();
        let matches = chars.len() > i + n
            && sub
                .bytes()
                .zip(&chars[i..i + n])
                .all(|(a, t)| u32::from(*t) == 0xE0000 + u32::from(a))
            && chars[i + n] == CANCEL_TAG;
        if matches {
            return n + 1;
        }
    }
    0
}

/// Whether `c` is refused in a text of `kind` wherever it stands. Tag
/// characters and variation selectors depend on their neighbours and are
/// judged by [`check`] and [`clean`].
pub fn is_refused(c: char, kind: TextKind) -> bool {
    let u = u32::from(c);
    match u {
        0x0A => kind == TextKind::Name,
        0x00..=0x1F | 0x7F..=0x9F => true,
        0x061C | 0x200E | 0x200F | 0x2028 | 0x2029 => true,
        0x202A..=0x202E | 0x2066..=0x2069 => true,
        _ => false,
    }
}

/// The receiver's check: non-empty, within the limits, no refused code point.
pub fn check(s: &str, kind: TextKind) -> Result<(), TextError> {
    if s.is_empty() {
        return Err(TextError::Empty);
    }
    let (chars, bytes) = kind.limits();
    if s.len() > bytes || s.chars().count() > chars {
        return Err(TextError::TooLong);
    }
    let chars: Vec<char> = s.chars().collect();
    let (mut i, mut after_selector) = (0, false);
    while i < chars.len() {
        let c = chars[i];
        if is_tag(c) {
            let n = flag_tags_at(&chars, i);
            if n == 0 {
                return Err(TextError::Refused);
            }
            i += n;
            after_selector = false;
            continue;
        }
        if is_refused(c, kind) {
            return Err(TextError::Refused);
        }
        let selector = is_variation_selector(c);
        if selector && after_selector {
            return Err(TextError::Refused);
        }
        after_selector = selector;
        i += 1;
    }
    Ok(())
}

/// The sender's cleaning before it signs: removes every refused code point.
/// `None` when nothing is left. It does not shorten: a text still too long
/// after cleaning is refused by [`check`] and must be shortened by the user.
pub fn clean(s: &str, kind: TextKind) -> Option<String> {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut last: Option<char> = None;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if is_tag(c) {
            // A recommended flag keeps its tags (its U+1F3F4 was kept just
            // before them); any other tag character goes.
            let n = flag_tags_at(&chars, i);
            if n > 0 && last == Some(FLAG) {
                out.extend(&chars[i..i + n]);
                last = Some(CANCEL_TAG);
                i += n;
            } else {
                i += 1;
            }
            continue;
        }
        let keep = !is_refused(c, kind)
            && !(is_variation_selector(c) && last.is_some_and(is_variation_selector));
        if keep {
            out.push(c);
            last = Some(c);
        }
        i += 1;
    }
    if out.is_empty() { None } else { Some(out) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rule_boundaries() {
        assert!(check("Anna", TextKind::Name).is_ok());
        assert_eq!(check("", TextKind::Name), Err(TextError::Empty));
        assert!(check(&"é".repeat(64), TextKind::Name).is_ok());
        assert_eq!(
            check(&"é".repeat(65), TextKind::Name),
            Err(TextError::TooLong)
        );
        // 64 four-byte scalars are exactly 256 bytes.
        assert!(check(&"😀".repeat(64), TextKind::Name).is_ok());
        assert!(check("a\nb", TextKind::Note).is_ok());
        assert_eq!(check("a\nb", TextKind::Name), Err(TextError::Refused));
        for c in [
            '\u{0}', '\u{9}', '\u{D}', '\u{1F}', '\u{7F}', '\u{80}', '\u{9F}', '\u{61C}',
            '\u{200E}', '\u{200F}', '\u{2028}', '\u{2029}', '\u{202A}', '\u{202E}', '\u{2066}',
            '\u{2069}',
        ] {
            for kind in [TextKind::Name, TextKind::Note] {
                assert!(is_refused(c, kind), "{:04X} {kind:?}", u32::from(c));
            }
        }
        for c in [
            '\u{200C}', '\u{200D}', '\u{20}', '\u{A0}', '\u{202F}', '\u{2065}',
        ] {
            assert!(!is_refused(c, TextKind::Name), "{:04X}", u32::from(c));
        }
        assert_eq!(
            clean("\u{200F}مرحبا\u{200F}", TextKind::Name).as_deref(),
            Some("مرحبا")
        );
        assert_eq!(clean("\u{202E}\u{2066}", TextKind::Name), None);
        assert_eq!(clean("a\nb", TextKind::Name).as_deref(), Some("ab"));
        assert_eq!(clean("a\nb", TextKind::Note).as_deref(), Some("a\nb"));
        let england = "\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}";
        assert!(check(england, TextKind::Name).is_ok());
        assert_eq!(clean(england, TextKind::Name).as_deref(), Some(england));
        assert_eq!(
            check("Bob\u{E0069}\u{E0067}", TextKind::Name),
            Err(TextError::Refused)
        );
        assert_eq!(
            clean("Bob\u{E0069}\u{E0067}", TextKind::Name).as_deref(),
            Some("Bob")
        );
        assert!(check("\u{2764}\u{FE0F}", TextKind::Name).is_ok());
        assert_eq!(
            check("a\u{FE0F}\u{FE0F}", TextKind::Name),
            Err(TextError::Refused)
        );
        // Removing a refused character between two selectors does not leave
        // a chain behind.
        assert_eq!(
            clean("a\u{FE0F}\u{200F}\u{FE0E}", TextKind::Name).as_deref(),
            Some("a\u{FE0F}")
        );
    }
}
