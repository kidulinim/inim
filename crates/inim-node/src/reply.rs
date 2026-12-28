//! An answer to a message (ADR-003 "An answer to a message"): a chat event whose
//! tags `e` and `q` name the message it answers, as Marmot writes it. What was
//! said there is not in it: whoever reads it looks it up in its own copy.

use inim_mls::cgka_traits::app_event::{MARMOT_APP_EVENT_KIND_CHAT, MarmotAppEvent};

/// The tags of an answer to the message with this app event id, for a chat
/// event beside its other tags. Whether there is such a message the node looks
/// when it is given the event ([`crate::Node::send_app_event`]).
pub fn reply_tags(app_event_id: &str) -> [Vec<String>; 2] {
    ["e", "q"].map(|t| vec![t.to_owned(), app_event_id.to_owned()])
}

/// The app event id of the message that `event` answers: what its first `q`
/// names, without one its first `e`. `None`: it answers none. That message may
/// be one that is not here, and never one of another conversation.
pub fn reply_to(event: &MarmotAppEvent) -> Option<&str> {
    if event.kind != MARMOT_APP_EVENT_KIND_CHAT {
        return None;
    }
    let first = |name: &str| {
        event
            .tags
            .iter()
            .find(|t| t.first().is_some_and(|n| n == name))
    };
    let id = first("q").or_else(|| first("e"))?.get(1)?;
    let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    (id.len() == 64 && id.bytes().all(hex)).then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "3d961ebd6df1f6328a0a5593d7dc6eab4c29727e727f099724e0766029f838fc";
    const B: &str = "f002415da5f8d396877f147d598bf8652b2b8e73222b1caf5f3f3085befa3046";

    fn with(kind: u64, tags: &[&[&str]]) -> MarmotAppEvent {
        let tags = tags
            .iter()
            .map(|t| t.iter().map(|s| (*s).to_owned()).collect());
        MarmotAppEvent::new(
            "11".repeat(32),
            1_767_225_660,
            kind,
            tags.collect(),
            "yes, at six",
        )
    }

    /// RP1: the example of ADR-003, byte for byte.
    #[test]
    fn rp1_the_example() {
        let mut tags = vec![vec!["salt".to_owned(), "8899aabbccddeeff".to_owned()]];
        tags.extend(reply_tags(A));
        let e = MarmotAppEvent::new("11".repeat(32), 1_767_225_660, 9, tags, "yes, at six");
        assert_eq!(e.id, B);
        assert_eq!(reply_to(&e), Some(A));
        let sent = e.encode().expect("encode");
        let want = format!(
            r#"{{"id":"{B}","pubkey":"{}","created_at":1767225660,"kind":9,"tags":[["salt","8899aabbccddeeff"],["e","{A}"],["q","{A}"]],"content":"yes, at six"}}"#,
            "11".repeat(32)
        );
        assert_eq!(String::from_utf8(sent.clone()).expect("text"), want);
        let back = MarmotAppEvent::decode(&sent).expect("decode");
        assert_eq!(reply_to(&back), Some(A));
    }

    /// RP2: which tag counts, and what is no answer.
    #[test]
    fn rp2_what_it_answers() {
        for (tags, want) in [
            (&[][..], None),
            (&[&["salt", A][..]][..], None),
            (&[&["e", A]], Some(A)),
            (&[&["q", A]], Some(A)),
            // the first q, wherever the e stands; the first e without one
            (&[&["e", A], &["q", B]], Some(B)),
            (&[&["q", B], &["q", A], &["e", A]], Some(B)),
            (&[&["e", B], &["e", A]], Some(B)),
            // more behind the id, as other programs write it
            (&[&["e", A, "", "reply"]], Some(A)),
            // the first q is wrong: it is not looked for another
            (&[&["q", "x"], &["e", A]], None),
            (&[&["q"], &["e", A]], None),
            (&[&[], &["q", A]], Some(A)),
            (&[&["q", ""]], None),
            (&[&["q", &A[..63]]], None),
            (&[&["Q", A]], None),
        ] {
            assert_eq!(reply_to(&with(9, tags)), want, "{tags:?}");
        }
        let long = format!("{A}0");
        let upper = A.to_uppercase();
        let wide = format!("{}é", &A[..62]);
        for bad in [&long, &upper, &wide] {
            assert_eq!(reply_to(&with(9, &[&["q", bad]])), None, "{bad}");
        }
        for kind in [0, 1, 7, 10, 1111, 30_078] {
            assert_eq!(reply_to(&with(kind, &[&["q", A]])), None, "{kind}");
        }
    }
}
