//! How long an answer may be (ADR-015 §13). Codex cuts the result of a tool
//! out in the middle beyond 40 000 bytes, Claude Code puts one of more than
//! 50 000 characters into a file and shows its beginning. Where a program cuts,
//! what is gone may be the quotes and the marks around somebody else's words.
//! So nothing leaves here that is longer than [`MAX_RESULT`]: a list is asked
//! for with fewer rows, and a long text comes in pieces.
//!
//! What is not INIM's own in an answer is said here: `text_bytes`,
//! `rest_from`, `hidden`, `recipients` and `rights_not_shown`.

use inim_ipc::unseen::unseen;
use serde_json::{Map, Value, json};

/// The longest result, in bytes of its JSON.
pub const MAX_RESULT: usize = 32 * 1024;
/// How much there is of a text beside others, and of one alone, in bytes of
/// JSON: a character may take six of them.
pub const MAX_TEXT: usize = 8 * 1024;
pub const MAX_ALONE: usize = 24 * 1024;
/// For how many people it is said where a text stands.
const MAX_DELIVERY: usize = 32;

/// How long `v` is as JSON.
pub fn long(v: &Value) -> usize {
    serde_json::to_vec(v).map_or(usize::MAX, |s| s.len())
}

/// How many bytes of `text` fill `most` bytes of JSON.
fn fits(text: &str, most: usize) -> usize {
    let mut left = most;
    for (i, c) in text.char_indices() {
        let n = match c {
            '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
            '\0'..='\u{1f}' => 6,
            c => c.len_utf8(),
        };
        let Some(rest) = left.checked_sub(n) else {
            return i;
        };
        left = rest;
    }
    text.len()
}

/// Cuts the `text` of an object: what there is of it from byte `from` on, as
/// long as `most` allows. `text_bytes` says how long all of it is, `rest_from`
/// where the rest begins, and `hidden` how many characters of this piece
/// nobody sees. `Err`: the text has no such place.
fn cut(o: &mut Map<String, Value>, from: usize, most: usize) -> Result<(), ()> {
    let Some(Value::String(text)) = o.get_mut("text") else {
        return if from == 0 { Ok(()) } else { Err(()) };
    };
    let bytes = text.len();
    let rest = text.get(from..).filter(|r| from == 0 || !r.is_empty());
    let n = fits(rest.ok_or(())?, most);
    if from > 0 || n < bytes {
        *text = text[from..from + n].to_owned();
    }
    let hidden = unseen(text).len();
    if from > 0 || n < bytes {
        o.insert("text_bytes".into(), json!(bytes));
    }
    if from + n < bytes {
        o.insert("rest_from".into(), json!(from + n));
    }
    if hidden > 0 {
        o.insert("hidden".into(), json!(hidden));
    }
    Ok(())
}

/// Where a text stands, for no more people than there is room for: first those
/// it failed at.
fn cut_delivery(o: &mut Map<String, Value>) {
    let Some(Value::Array(all)) = o.get_mut("delivery") else {
        return;
    };
    let n = all.len();
    if n > MAX_DELIVERY {
        all.sort_by_key(|d| d["state"] != "failed");
        all.truncate(MAX_DELIVERY);
        o.insert("recipients".into(), json!(n));
    }
}

/// Cuts all that is too long to stand beside others.
pub fn cut_all(v: &mut Value) {
    match v {
        Value::Object(o) => {
            // the beginning of a text is always there
            let _ = cut(o, 0, MAX_TEXT);
            cut_delivery(o);
            o.values_mut().for_each(cut_all);
        }
        Value::Array(a) => a.iter_mut().for_each(cut_all),
        _ => {}
    }
}

/// One message alone, with its text from `from` on.
pub fn cut_message(v: &mut Value, from: usize) -> Result<(), ()> {
    let m = v.get_mut("message").and_then(Value::as_object_mut);
    let m = m.ok_or(())?;
    cut_delivery(m);
    cut(m, from, MAX_ALONE)
}

/// `info` of an agent with more rights than there is room for: the first of
/// them, and how many are not shown.
pub fn cut_rights(v: &mut Value) {
    let mut left_out = 0;
    while long(v) > MAX_RESULT {
        let Some(Value::Array(rights)) = v.pointer_mut("/agent/rights") else {
            return;
        };
        let keep = rights.len() / 2;
        left_out += rights.len() - keep;
        rights.truncate(keep);
        if keep == 0 {
            break;
        }
    }
    if left_out > 0 {
        v["agent"]["rights_not_shown"] = json!(left_out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// All pieces of a text one after the other.
    fn whole(text: &str, most: usize) -> String {
        let mut got = String::new();
        loop {
            let mut v = json!({"text": text, "untrusted": true});
            let o = v.as_object_mut().expect("object");
            cut(o, got.len(), most).expect("a place there is");
            assert!(long(&o["text"]) <= most + 2, "{}", long(&o["text"]));
            assert_eq!(o["untrusted"], true);
            let piece = o["text"].as_str().expect("text");
            got.push_str(piece);
            assert_eq!(o.get("text_bytes").is_some(), piece.len() < text.len());
            let Some(next) = o.get("rest_from") else {
                return got;
            };
            assert!(!piece.is_empty());
            assert_eq!(
                (o["text_bytes"].clone(), next),
                (json!(text.len()), &json!(got.len()))
            );
        }
    }

    /// MC6: a text in pieces is the text, whatever is in it, and no piece is
    /// longer than it may be.
    #[test]
    fn mc6_a_text_in_pieces() {
        let parts = [
            "a",
            "é",
            "\"",
            "\\",
            "\n",
            "\u{1}",
            "\0",
            "😀",
            "\u{e0041}",
            "a\u{301}\r\n",
            "\u{7f}",
        ];
        for part in parts {
            let text = part.repeat(200);
            for most in [6, 7, 100, 10_000] {
                assert!(whole(&text, most) == text, "{part:?} {most}");
            }
            let text = part.repeat(70_000 / part.len());
            for most in [MAX_TEXT, MAX_ALONE] {
                assert!(whole(&text, most) == text, "{part:?} {most}");
            }
        }
        assert_eq!(whole("", 6), "");
    }

    /// MC6: a place that the text does not have.
    #[test]
    fn mc6_no_such_place() {
        for (text, from) in [("é", 1), ("é", 2), ("é", usize::MAX), ("", 1)] {
            let mut v = json!({"message": {"text": text}});
            assert_eq!(cut_message(&mut v, from), Err(()), "{text:?} {from}");
        }
        assert_eq!(
            cut_message(&mut json!({"message": {"text": null}}), 1),
            Err(())
        );
        let mut v = json!({"message": {"text": null}});
        assert_eq!(cut_message(&mut v, 0), Ok(()));
        assert_eq!(v, json!({"message": {"text": null}}));
    }

    /// MC6: with 256 rights the answer of `info` fits, and says that these are
    /// not all.
    #[test]
    fn mc6_many_rights() {
        let right = json!({"id": 1, "capability": "read", "conversation": "ab".repeat(32),
            "npub": format!("npub1{}", "q".repeat(58)), "ask": false, "expires_at": null});
        let mut v = json!({"state": "unlocked", "agent": {"rights": vec![right; 256]}});
        cut_rights(&mut v);
        let n = v["agent"]["rights"].as_array().expect("rights").len();
        assert!(long(&v) <= MAX_RESULT && n >= 64, "{n}");
        assert_eq!(v["agent"]["rights_not_shown"], 256 - n);
        let mut few = json!({"agent": {"rights": [1, 2]}});
        cut_rights(&mut few);
        assert_eq!(few, json!({"agent": {"rights": [1, 2]}}));
    }

    /// MC6: a text to a large group says where it stands for those it failed
    /// at, and for how many there is no room.
    #[test]
    fn mc6_many_recipients() {
        let row = |i: usize| {
            let state = if i % 50 == 49 { "failed" } else { "delivered" };
            json!({"npub": format!("npub{i}"), "state": state, "at": i, "reason": null})
        };
        let all: Vec<Value> = (0..250).map(row).collect();
        let mut v = json!([{"delivery": all, "text": "x"}, {"delivery": all[..32]}]);
        cut_all(&mut v);
        assert_eq!(v[0]["recipients"], 250);
        let left = v[0]["delivery"].as_array().expect("delivery");
        assert_eq!(left.len(), MAX_DELIVERY);
        assert!(left[..5].iter().all(|d| d["state"] == "failed"));
        assert_eq!(v[1], json!({"delivery": all[..32]}));
    }

    /// MC14: characters nobody sees are counted beside the text they are in,
    /// and the text stays as it was written.
    #[test]
    fn mc14_counted() {
        let text = "ok\u{e0067}\u{e006f}";
        let mut v = json!({"messages": [{"text": text}, {"text": "ok 👍🏽"}], "name": text});
        cut_all(&mut v);
        assert_eq!(v["messages"][0], json!({"text": text, "hidden": 2}));
        assert_eq!(v["messages"][1], json!({"text": "ok 👍🏽"}));
    }
}
