//! `inim agents`: tokens for programs, with rights of their own (Phase 6
//! patch P6.1, ADR-015).

use std::path::Path;

use clap::{ArgGroup, Subcommand};
use inim_ipc::agents::{
    AgentCreateParams, AgentGrantParams, AgentPolicyParams, AgentRenewParams, AgentRevokeParams,
    GiveCapability, new_token_file, write_agent_token,
};
use inim_ipc::{Client, NoParams, list_of};
use serde_json::{Value, json};

use crate::{ALL, Fail, clean, parse_ttl, s};

/// Rights are no wall for a program that runs as this user (ADR-015 §1, T3).
pub const NOTE_FILES: &str = "note: rights do not hold back a program that can read your files \
     or run commands as you; such a one belongs in a container or under another user, with \
     inimd --agent-socket";
/// `search.start` for somebody who waits already is a yes (ADR-015 §4).
const NOTE_LETS_IN: &str = "note: search and invite.accept also let in a person who already waits \
     for your decision, when the agent looks for that person or uses their invitation";

const EXPORT: &str = "identity.export";
/// The key cannot be taken back (ADR-015 §9).
const NOTE_EXPORT: &str = "note: whoever has the exported key is you, for good. Each export waits \
     for your yes (inim approvals); no agent can give it";

const TRANSIT: &str = "transit.configure";
/// Everybody can see of a router whether it relays (ADR-015 §4).
const NOTE_TRANSIT: &str = "note: the whole network sees whether your router relays, so whoever has \
     this program switch it can see which router is yours. Each change waits for your yes (inim \
     approvals); no agent can give it";
const NOTE_TRANSIT_ALONE: &str = "note: the whole network sees whether your router relays, so \
     whoever has this program switch it can see which router is yours. It changes that without \
     asking you four times a day at most; more waits for your yes (inim approvals)";

/// What the owner is told of the right that was given.
fn note_transit(capability: &str, ask: Option<bool>) {
    if capability == TRANSIT {
        let alone = ask == Some(false);
        eprintln!(
            "{}",
            if alone {
                NOTE_TRANSIT_ALONE
            } else {
                NOTE_TRANSIT
            }
        );
    }
}

#[derive(Debug, Subcommand)]
pub enum AgentsCmd {
    /// A token for a program: a script, a bot, an AI agent. Without options it
    /// may do nothing.
    ///
    /// The token is printed once; with --token-file FILE it is written to that
    /// new file instead.
    Create {
        name: String,
        /// It may read this conversation (npub or group id); `own`, those that
        /// come of the agent itself, by its invitations, links, requests and
        /// searches; or `all`, those to come as well. Repeatable.
        #[arg(long, value_name = "CONV|own|all")]
        read: Vec<String>,
        /// It may write to this conversation, to its `own`, or to `all`.
        /// Repeatable.
        #[arg(long, value_name = "CONV|own|all")]
        send: Vec<String>,
        /// contacts.manage, invite.create, invite.accept, search,
        /// approvals.resolve, admin, or transit.configure, which waits for a
        /// yes all the same. Repeatable.
        #[arg(long, value_name = "CAPABILITY")]
        allow: Vec<String>,
        /// It may ask to write to this conversation, to its `own`, or to
        /// `all`: each text waits for a yes (inim approvals). Repeatable.
        #[arg(long, value_name = "CONV|own|all")]
        ask_send: Vec<String>,
        /// The same for one of the capabilities of --allow: whatever changes
        /// something waits for a yes. identity.export is given only so.
        /// Repeatable.
        #[arg(long, value_name = "CAPABILITY")]
        ask: Vec<String>,
        /// transit.configure without a question, four changes a day at most.
        /// Not together with what shows the program words of others: --read,
        /// contacts.manage, invite.accept, approvals.resolve.
        #[arg(long)]
        transit_without_asking: bool,
        /// How long the token lives: 24h, 30d (default 90d; at most 366d).
        #[arg(long, value_parser = parse_ttl)]
        ttl: Option<u64>,
        /// Texts a minute, over all conversations (default 20; at most 600).
        #[arg(long, value_name = "N")]
        sends_per_minute: Option<u32>,
    },
    /// Agents, their rights and connections.
    List,
    /// What agents of this profile may do at all. Without an option it only
    /// shows it.
    Policy {
        /// Whether an agent may make an invitation that accepts whoever uses
        /// it, without asking you (off at first).
        #[arg(long, value_name = "on|off", value_parser = parse_on)]
        auto_accept: Option<bool>,
    },
    /// Give an agent one more right.
    #[command(group(ArgGroup::new("right").required(true)
        .args(["read", "send", "allow", "ask_send", "ask", "transit_without_asking"])))]
    Grant {
        /// The agent's id.
        id: String,
        #[arg(long, value_name = "CONV|own|all")]
        read: Option<String>,
        #[arg(long, value_name = "CONV|own|all")]
        send: Option<String>,
        #[arg(long, value_name = "CAPABILITY")]
        allow: Option<String>,
        #[arg(long, value_name = "CONV|own|all")]
        ask_send: Option<String>,
        #[arg(long, value_name = "CAPABILITY")]
        ask: Option<String>,
        #[arg(long)]
        transit_without_asking: bool,
        /// How long it holds (default: as long as the token).
        #[arg(long, value_parser = parse_ttl)]
        ttl: Option<u64>,
    },
    /// Revoke an agent's token, or one of its rights.
    Revoke {
        id: String,
        /// Only this right, by its number.
        #[arg(long, value_name = "N")]
        right: Option<i64>,
    },
    /// Give a token a new end; also one that has ended.
    Renew {
        id: String,
        /// From now on (default 90d; at most 366d).
        #[arg(long, value_parser = parse_ttl)]
        ttl: Option<u64>,
    },
}

fn parse_on(s: &str) -> Result<bool, String> {
    match s {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err("on or off".into()),
    }
}

/// `ask`: what is not said is as it is with that capability.
fn right(capability: &str, conv: Option<&str>, ask: Option<bool>) -> GiveCapability {
    GiveCapability {
        capability: capability.to_owned(),
        conv: conv.map(str::to_owned),
        ask,
        ttl_s: None,
    }
}

pub fn run(action: &AgentsCmd, c: &mut Client, token_file: Option<&Path>) -> Result<Value, Fail> {
    Ok(match action {
        AgentsCmd::Create {
            name,
            read,
            send,
            allow,
            ask_send,
            ask,
            transit_without_asking,
            ttl,
            sends_per_minute,
        } => {
            let alone = transit_without_asking.then(|| right(TRANSIT, None, Some(false)));
            let capabilities: Vec<_> = read
                .iter()
                .map(|v| right("read", Some(v), None))
                .chain(send.iter().map(|v| right("send", Some(v), None)))
                .chain(allow.iter().map(|v| right(v, None, None)))
                .chain(ask_send.iter().map(|v| right("send", Some(v), Some(true))))
                .chain(ask.iter().map(|v| right(v, None, Some(true))))
                .chain(alone)
                .collect();
            let given = capabilities.clone();
            let p = AgentCreateParams {
                name: name.clone(),
                capabilities,
                ttl_s: *ttl,
                sends_per_min: *sends_per_minute,
            };
            let v = create(c, &p, token_file)?;
            eprintln!("{NOTE_FILES}");
            if allow.iter().any(|a| a == "search" || a == "invite.accept") {
                eprintln!("{NOTE_LETS_IN}");
            }
            if ask.iter().any(|a| a == EXPORT) {
                eprintln!("{NOTE_EXPORT}");
            }
            for g in &given {
                note_transit(&g.capability, g.ask);
            }
            v
        }
        AgentsCmd::List => c.list("agents.list", &NoParams {}, ALL)?,
        AgentsCmd::Policy { auto_accept } => c.call(
            "agents.policy",
            &AgentPolicyParams {
                auto_accept: *auto_accept,
            },
        )?,
        AgentsCmd::Grant {
            id,
            read,
            send,
            allow,
            ask_send,
            ask,
            transit_without_asking,
            ttl,
        } => {
            let transit = transit_without_asking.then(|| TRANSIT.to_owned());
            let given = [
                ("read", read, true, None),
                ("send", send, true, None),
                ("", allow, false, None),
                ("send", ask_send, true, Some(true)),
                ("", ask, false, Some(true)),
                ("", &transit, false, Some(false)),
            ];
            let Some((name, value, for_conv, ask)) = given
                .into_iter()
                .find_map(|(n, v, c, a)| v.as_deref().map(|v| (n, v, c, a)))
            else {
                return Err(Fail::Usage(
                    "give --read, --send, --allow, --ask-send, --ask or --transit-without-asking"
                        .into(),
                ));
            };
            let capability = if for_conv { name } else { value };
            let v = c.call(
                "agents.grant",
                &AgentGrantParams {
                    id: id.clone(),
                    capability: capability.to_owned(),
                    conv: for_conv.then(|| value.to_owned()),
                    ask,
                    ttl_s: *ttl,
                },
            )?;
            if capability == EXPORT {
                eprintln!("{NOTE_EXPORT}");
            }
            note_transit(capability, ask);
            v
        }
        AgentsCmd::Revoke { id, right } => c.call(
            "agents.revoke",
            &AgentRevokeParams {
                id: id.clone(),
                right: *right,
            },
        )?,
        AgentsCmd::Renew { id, ttl } => c.call(
            "agents.renew",
            &AgentRenewParams {
                id: id.clone(),
                ttl_s: *ttl,
            },
        )?,
    })
}

/// Makes the agent. The file comes first: a token is made only when there is
/// a place for it.
fn create(c: &mut Client, p: &AgentCreateParams, token_file: Option<&Path>) -> Result<Value, Fail> {
    let Some(path) = token_file else {
        return Ok(c.call("agents.create", p)?);
    };
    let no = |e: std::io::Error| Fail::Other(format!("{}: {e}", path.display()));
    let file = new_token_file(path).map_err(no)?;
    let made = c.call("agents.create", p);
    let mut v = match made {
        Ok(v) => v,
        Err(e) => {
            let _ = std::fs::remove_file(path);
            return Err(e.into());
        }
    };
    let token = v["token"].take();
    write_agent_token(file, token.as_str().unwrap_or_default()).map_err(no)?;
    if let Some(o) = v.as_object_mut() {
        o.remove("token");
        o.insert("token_file".into(), json!(path));
    }
    Ok(v)
}

// ---- text output -------------------------------------------------------------------

fn right_line(r: &Value) -> String {
    let mut line = format!("  {:>4}  {:<17}", s(&r["id"]), s(&r["capability"]));
    match r["conversation"].as_str() {
        None => {}
        Some(some @ ("all" | "own")) => line += &format!(" {some}"),
        Some(g) => {
            line += &format!(" {g}");
            if let Some(n) = r["npub"].as_str() {
                line += &format!(" ({n})");
            }
        }
    }
    if r["ask"] == true {
        line += "  asks";
    }
    if let Some(t) = r["expires_at"].as_u64() {
        line += &format!("  until {t}");
    }
    match r["state"].as_str() {
        None | Some("active") => {}
        Some("former") => line += "  former: the contact was added again since",
        Some(state) => line += &format!("  {state}"),
    }
    line
}

/// An agent and its rights.
fn agent(a: &Value) -> String {
    let mut head = format!("{}  {}", s(&a["id"]), clean(&s(&a["name"])));
    if let Some(state) = a["state"].as_str() {
        head += &format!("  {state}");
    }
    if a["state"] != "revoked" {
        head += &format!(
            "  until {}  {} texts a minute",
            s(&a["expires_at"]),
            s(&a["sends_per_min"])
        );
    }
    if let Some(n) = a["connections"].as_u64().filter(|n| *n > 0) {
        head += &format!("  connections {n}");
    }
    let rights = a["rights"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    if a["state"] == "revoked" {
        return head;
    }
    let mut lines: Vec<String> = rights.iter().map(right_line).collect();
    if rights.is_empty() {
        lines.push("  no rights".into());
    }
    // the owner sees with whom a right for `own` lets it talk
    let own = a["own"].as_array().into_iter().flatten();
    lines.extend(own.map(|c| format!("  brought {}", s(&c["npub"]))));
    format!("{head}\n{}", lines.join("\n"))
}

pub fn render(action: &AgentsCmd, v: &Value) -> String {
    match action {
        AgentsCmd::Create { .. } => {
            let token = match v["token_file"].as_str() {
                Some(f) => format!("token written to {f}"),
                None => format!("token {}", s(&v["token"])),
            };
            format!("{}\n{token}", agent(v))
        }
        AgentsCmd::List => {
            let l: Vec<String> = list_of(v).iter().map(agent).collect();
            if l.is_empty() {
                "no agents (inim agents create NAME)".into()
            } else {
                l.join("\n")
            }
        }
        AgentsCmd::Policy { .. } => format!(
            "invitations of agents that accept whoever uses them: {}",
            if v["auto_accept"] == true {
                "allowed"
            } else {
                "not allowed"
            }
        ),
        AgentsCmd::Grant { .. } => right_line(v),
        AgentsCmd::Revoke { right: Some(r), .. } => format!("right {r} of {} revoked", s(&v["id"])),
        AgentsCmd::Revoke { .. } => format!(
            "{} revoked, connections closed: {}",
            s(&v["id"]),
            s(&v["connections_closed"])
        ),
        AgentsCmd::Renew { .. } => format!("{} until {}", s(&v["id"]), s(&v["expires_at"])),
    }
}

/// `inim info` with an agent's token.
pub fn render_info(v: &Value) -> String {
    format!(
        "INIM {} (API {})\nstate      {}\nidentity   {}\nnode       {}\nagent      {}",
        s(&v["daemon_version"]),
        s(&v["api_version"]),
        s(&v["state"]),
        s(&v["npub"]),
        s(&v["node"]),
        agent(&v["agent"])
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// OW11: an agent's line says that a right is for its own conversations,
    /// and which these are.
    #[test]
    fn ow11_own_conversations() {
        let v = json!({
            "id": "9f", "name": "bot", "state": "active", "expires_at": 9, "sends_per_min": 20,
            "rights": [{"id": 1, "capability": "read", "conversation": "own"},
                       {"id": 2, "capability": "send", "conversation": "all"}],
            "own": [{"group": "5f", "npub": "npub1x"}],
        });
        let t = agent(&v);
        let l: Vec<&str> = t.lines().collect();
        assert!(l[1].ends_with("read              own"), "{t}");
        assert!(l[2].ends_with("send              all"), "{t}");
        assert_eq!(l[3..], ["  brought npub1x"]);
        let on = AgentsCmd::Policy { auto_accept: None };
        let t = render(&on, &json!({"auto_accept": false}));
        assert!(t.ends_with(": not allowed"), "{t}");
        assert_eq!(parse_on("on"), Ok(true));
        assert!(parse_on("yes").is_err());
    }

    #[test]
    fn a_name_cannot_rewrite_the_screen() {
        let a = json!({"id": "ab", "name": "x\u{202e}y", "rights": [], "expires_at": 5,
                       "sends_per_min": 20, "state": "active"});
        let t = agent(&a);
        assert!(!t.contains('\u{202e}') && t.contains("\\u{202e}"), "{t}");
        assert!(t.contains("no rights") && t.contains("until 5"), "{t}");
        let r = json!({"id": 7, "capability": "send", "conversation": "5f", "npub": "npub1x",
                       "expires_at": null, "state": "former"});
        assert!(
            right_line(&r).contains("5f (npub1x)  former"),
            "{}",
            right_line(&r)
        );
    }
}
