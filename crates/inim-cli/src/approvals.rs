//! `inim approvals`: what waits for a yes (Phase 6 patch P6.3a, ADR-015 §9).

use clap::Subcommand;
use inim_ipc::agents::{ApprovalParams, ApprovalsParams, ResolveParams};
use inim_ipc::{Client, list_of};
use serde_json::Value;

use crate::{ALL, Fail, answers, clean, look_up, s, shown};

#[derive(Debug, Subcommand)]
pub enum ApprovalsCmd {
    /// What waits: contact requests, transport offers, and calls of agents
    /// whose rights ask. With an agent's token: its own calls.
    List {
        /// Also the calls that are decided or over, of the last seven days.
        #[arg(long)]
        all: bool,
    },
    /// One of them, and what became of it.
    Show { id: String },
    /// Yes: a call runs as it is shown, once.
    Accept { id: String },
    /// No.
    Reject { id: String },
    /// With an agent's token: take back a call of its own that waits.
    Withdraw { id: String },
}

pub fn run(action: &ApprovalsCmd, c: &mut Client) -> Result<Value, Fail> {
    let one = |id: &String| ApprovalParams { id: id.clone() };
    let decide = |id: &String, approve: bool| ResolveParams {
        id: id.clone(),
        approve,
    };
    Ok(match action {
        ApprovalsCmd::List { all } => {
            c.list("approvals.list", &ApprovalsParams { settled: *all }, ALL)?
        }
        ApprovalsCmd::Show { id } => c.call("approvals.state", &one(id))?,
        ApprovalsCmd::Accept { id } => c.call("approvals.resolve", &decide(id, true))?,
        ApprovalsCmd::Reject { id } => c.call("approvals.resolve", &decide(id, false))?,
        ApprovalsCmd::Withdraw { id } => c.call("approvals.withdraw", &one(id))?,
    })
}

/// For the text output: beside each text that waits, the message it answers.
pub fn look_up_all(c: &mut Client, v: &mut Value) {
    let rows = match v.get("approvals") {
        Some(_) => v["approvals"].as_array_mut().map_or(&mut [][..], |l| l),
        None => std::slice::from_mut(v),
    };
    for r in rows {
        let conv = r["group"].clone();
        if let Some(call) = r.get_mut("call") {
            look_up(c, &conv, call);
        }
    }
}

/// What a command says when its call waits.
pub fn waits(v: &Value) -> Option<String> {
    (v["state"] == "needs_approval").then(|| {
        format!(
            "waits for a yes: {} (inim approvals show {0})",
            s(&v["approval"])
        )
    })
}

/// Where it stands, and what came of it.
fn state_line(v: &Value) -> String {
    let mut line = s(&v["state"]);
    let mut add = |what: &str, k: &str| {
        if let Some(t) = v[k].as_str() {
            line += &format!("  {what}{}", clean(t));
        }
    };
    add("", "error");
    add("", "reason");
    add("message ", "app_event_id");
    add("invitation ", "invitation_id");
    add("search ", "search_id");
    add("link ", "link_id");
    line
}

/// What a yes to a switch of transit gives away. Without it the owner might
/// say yes because the very person who had the program ask wants it.
const SEEN_BY_ALL: &str = "    the whole network sees this change: whoever had the program ask for it \
     can see by it which router is yours, and its address";

/// The fields of a call as its agent gave them, one a line.
fn call_lines(id: &str, call: &Value) -> Vec<String> {
    let fields = call.as_object().into_iter().flatten();
    let mut lines: Vec<String> = fields
        .filter(|(k, v)| !matches!(k.as_str(), "untrusted" | "cut" | "answered") && !v.is_null())
        .map(|(k, v)| {
            if k == "reply_to" {
                return answers(call);
            }
            let v = v.as_str().map_or_else(|| v.to_string(), str::to_owned);
            format!("    {k}: {}", clean(&v))
        })
        .collect();
    if call["cut"] == true {
        lines.push(format!("    … this is not all: inim approvals show {id}"));
    }
    lines
}

fn row(v: &Value) -> String {
    let id = s(&v["id"]);
    match v["kind"].as_str() {
        Some("call") => {
            let name = v["agent_name"].as_str().unwrap_or("an agent that is gone");
            let mut head = format!("{id}  {}  {}", clean(name), s(&v["method"]));
            if let Some(to) = v["npub"].as_str().or(v["group"].as_str()) {
                head += &format!(" to {to}");
            }
            let mut lines = vec![head];
            lines.extend(call_lines(&id, &v["call"]));
            if v["method"] == "transit.set" && v["state"] == "open" {
                lines.push(SEEN_BY_ALL.into());
            }
            lines.push(if v["state"] == "open" {
                format!("    waits until {}", s(&v["expires_at"]))
            } else {
                format!("    {}", state_line(v))
            });
            lines.join("\n")
        }
        Some("request") => {
            let mut t = format!(
                "{id}\n    {}: {}, note {}",
                if v["again"] == true {
                    "is a contact and asks to be added again"
                } else {
                    "wants to be a contact"
                },
                shown(&v["name"]),
                shown(&v["note"])
            );
            if v["again"] == true {
                t += "\n    a yes ends the access of the device it had and closes the conversation \
                      until now; then compare the safety number again (inim contacts sas)";
            }
            t
        }
        Some("offer") => format!("{id}\n    offers a new transport address"),
        _ => clean(&v.to_string()),
    }
}

pub fn render(action: &ApprovalsCmd, v: &Value) -> String {
    match action {
        ApprovalsCmd::List { .. } => {
            let l: Vec<String> = list_of(v).iter().map(row).collect();
            if l.is_empty() {
                "nothing waits for a decision".into()
            } else {
                l.join("\n")
            }
        }
        ApprovalsCmd::Show { .. } => row(v),
        _ => format!("{}  {}", s(&v["approval"]), state_line(v)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_call_cannot_rewrite_the_screen() {
        let v = json!({
            "id": "call:3", "kind": "call", "state": "open", "agent_name": "h\u{1b}[2J",
            "method": "send_message", "npub": "npub1x", "group": "5f", "expires_at": 9,
            "call": {"text": "yes\n    waits until 1\u{202e}", "untrusted": true},
        });
        let t = row(&v);
        assert!(!t.contains(['\u{1b}', '\u{202e}']), "{t}");
        assert_eq!(t.lines().count(), 3, "{t}");
        assert!(t.contains("call:3") && t.contains("to npub1x"), "{t}");
        assert!(t.ends_with("waits until 9"), "{t}");
    }

    #[test]
    fn what_came_of_it() {
        let v = json!({"approval": "call:3", "state": "failed", "error": "refused",
                       "reason": "invitations_full"});
        let yes = ApprovalsCmd::Accept {
            id: "call:3".into(),
        };
        assert_eq!(
            render(&yes, &v),
            "call:3  failed  refused  invitations_full"
        );
        let v = json!({"state": "needs_approval", "approval": "call:4"});
        assert_eq!(
            waits(&v).as_deref(),
            Some("waits for a yes: call:4 (inim approvals show call:4)")
        );
        assert_eq!(waits(&json!({"state": "queued"})), None);
    }

    /// OW12: a yes to somebody who is a contact already is another matter.
    #[test]
    fn ow12_a_contact_that_comes_back() {
        let mut v = json!({
            "id": "request:0a:npub1x", "kind": "request", "npub": "npub1x", "again": false,
            "name": {"text": "Bob", "untrusted": true}, "note": null,
        });
        let first = row(&v);
        assert!(first.contains("wants to be a contact: "), "{first}");
        v["again"] = json!(true);
        let t = row(&v);
        assert!(
            t.contains("asks to be added again: ") && t.contains("Bob"),
            "{t}"
        );
        assert!(t.contains("closes the conversation until now"), "{t}");
        assert!(t.contains("compare the safety number again"), "{t}");
        assert!(!t.contains("wants to be"), "{t}");
    }

    /// RP9: whoever says yes to an answer sees what it answers.
    #[test]
    fn rp9_what_a_text_answers() {
        let id = "ab".repeat(32);
        let mut v = json!({
            "id": "call:3", "kind": "call", "state": "open", "agent_name": "h",
            "method": "send_message", "npub": "npub1x", "expires_at": 9,
            "call": {"text": "yes", "reply_to": id, "untrusted": true},
        });
        let t = row(&v);
        let lines: Vec<&str> = t.lines().collect();
        let gone = format!("    answers a message that cannot be shown: {id}");
        assert_eq!(lines[1..3], [&gone[..], "    text: yes"], "{t}");
        let long = format!("may\n\u{1b}[2J {}", "x".repeat(80));
        v["call"]["answered"] = json!({"direction": "in", "author": "npub1x", "text": long});
        let t = row(&v);
        let line = t.lines().nth(1).expect("a line");
        let said = "    answers npub1x: may\\u{a}\\u{1b}[2J xxx";
        assert!(line.starts_with(said) && line.ends_with("x…"), "{line}");
        assert!(line.len() < 100, "{line}");
        assert_eq!(t.lines().count(), 4, "{t}");
    }

    /// TC5: whoever says yes to a switch of transit knows what it gives away.
    #[test]
    fn tc5_what_a_yes_gives_away() {
        let mut v = json!({
            "id": "call:3", "kind": "call", "state": "open", "agent_name": "h",
            "method": "transit.set", "expires_at": 9,
            "call": {"enabled": false, "untrusted": true},
        });
        let t = row(&v);
        let lines: Vec<&str> = t.lines().collect();
        assert_eq!(lines[..2], ["call:3  h  transit.set", "    enabled: false"]);
        assert!(
            lines[2].contains("the whole network sees this change"),
            "{t}"
        );
        assert!(lines[2].contains("which router is yours"), "{t}");
        assert_eq!(lines.len(), 4, "{t}");
        // it is over
        v["state"] = json!("done");
        v["call"] = Value::Null;
        assert_eq!(row(&v), "call:3  h  transit.set\n    done");
    }

    /// AP18: nobody is to take a part of a text for all of it.
    #[test]
    fn ap18_a_part_says_so() {
        let mut v = json!({
            "id": "call:3", "kind": "call", "state": "open", "agent_name": "h",
            "method": "send_message", "npub": "npub1x", "expires_at": 9,
            "call": {"text": "a long", "untrusted": true},
        });
        assert_eq!(row(&v).lines().count(), 3);
        v["call"]["cut"] = json!(true);
        let t = row(&v);
        let lines: Vec<&str> = t.lines().collect();
        assert_eq!(lines[1], "    text: a long");
        assert_eq!(
            lines[2],
            "    … this is not all: inim approvals show call:3"
        );
        assert_eq!(lines.len(), 4, "{t}");
    }
}
