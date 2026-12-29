//! Rows SF4 … SF7 of docs/plans/p6-test-matrix.md: the tables against the
//! files of docs/api, against the parameters inimd reads, and what "frozen"
//! means.

use std::path::PathBuf;

use serde::de::DeserializeOwned;

use super::*;
use crate::agents::*;
use crate::*;

fn file(name: &str) -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/api")).join(name)
}

fn kept_facts() -> Vec<String> {
    std::fs::read_to_string(file("v1.txt"))
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

const HEAD: &str = "# What version 1 of the API promises, one line each. docs/api/README.md says what may change.\n";

/// SF4, SF7: `docs/api/openrpc.json` is what `describe` answers, and
/// `docs/api/v1.txt` holds every promise. With `INIM_WRITE_API=1` they are
/// written; a promise that is broken is not, it has to be taken out by hand.
#[test]
fn sf4_the_files() {
    let now = facts();
    let gone = broken(&kept_facts(), &now);
    assert!(gone.is_empty(), "version 1 promised this: {gone:#?}");
    let text = serde_json::to_string_pretty(document()).expect("json") + "\n";
    let lines = format!("{HEAD}{}\n", now.join("\n"));
    if std::env::var_os("INIM_WRITE_API").is_some() {
        std::fs::write(file("openrpc.json"), &text).expect("write");
        std::fs::write(file("v1.txt"), &lines).expect("write");
    }
    for (name, want) in [("openrpc.json", text), ("v1.txt", lines)] {
        let is = std::fs::read_to_string(file(name)).unwrap_or_default();
        assert!(
            is == want,
            "docs/api/{name} is not what the tables make: docs/api/README.md says how to write it"
        );
    }
}

/// SF4: every reference leads somewhere, every method says what it answers,
/// every error and event has a word of explanation, and the names are the ones
/// the program uses.
#[test]
fn sf4_the_document_is_whole() {
    fn refs(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(o) => {
                if let Some(Value::String(r)) = o.get("$ref") {
                    out.push(r.clone());
                }
                o.values().for_each(|v| refs(v, out));
            }
            Value::Array(a) => a.iter().for_each(|v| refs(v, out)),
            _ => {}
        }
    }
    let one = of_methods(&["send_message".into(), "wait_events".into()]).expect("known");
    let alone = |m: &MethodSpec| of_methods(&[m.name.to_owned()]).expect("known");
    let mut docs: Vec<Value> = METHODS.iter().map(alone).collect();
    docs.extend([document().clone(), one.clone()]);
    for doc in &docs {
        let mut all = Vec::new();
        refs(doc, &mut all);
        for r in &all {
            let at = r.strip_prefix('#').expect("inside");
            assert!(doc.pointer(at).is_some_and(|v| !v.is_null()), "{r}");
        }
        // and no shape that nothing refers to
        for name in doc["components"]["schemas"]
            .as_object()
            .expect("shapes")
            .keys()
        {
            let its = format!("#/components/schemas/{name}");
            assert!(
                all.contains(&its),
                "{name} in {}",
                doc["methods"][0]["name"]
            );
        }
    }
    let names = |v: &Value| -> Vec<String> {
        let l = v["methods"].as_array().expect("methods");
        l.iter()
            .map(|m| m["name"].as_str().expect("name").into())
            .collect()
    };
    assert_eq!(names(&one), ["send_message", "wait_events"]);
    assert_eq!(names(document()).len(), METHODS.len());
    assert_eq!(of_methods(&["no.such".into()]), Err("no.such".into()));

    for m in METHODS {
        assert!(
            !m.summary.is_empty() && !matches!(m.gives, Ty::Free) || m.name == "describe",
            "{}",
            m.name
        );
        for e in m.errors {
            assert!(
                ERRORS.iter().any(|x| x.code == *e) && !COMMON_ERRORS.contains(e),
                "{}: {e}",
                m.name
            );
        }
    }
    for c in COMMON_ERRORS {
        assert!(ERRORS.iter().any(|x| x.code == *c), "{c}");
    }
    for e in ERRORS {
        assert!(
            rpc_code(e.code) != -31000 || OLD.contains(&e.code),
            "{}",
            e.code
        );
        assert!(!e.says.is_empty() && !e.then.is_empty(), "{}", e.code);
        let used =
            COMMON_ERRORS.contains(&e.code) || METHODS.iter().any(|m| m.errors.contains(&e.code));
        assert!(used, "{} is said by nobody", e.code);
    }
    let mut names: Vec<&str> = EVENTS.iter().map(|e| e.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), EVENTS.len());
    assert!(EVENTS.iter().all(|e| !e.summary.is_empty()));
    let mut reasons: Vec<&str> = REASONS.iter().map(|r| r.0).collect();
    reasons.sort_unstable();
    reasons.dedup();
    assert_eq!(reasons.len(), REASONS.len());
}

/// Without a number of their own since Phase 2.
const OLD: &[&str] = &["profile_header_invalid", "storage", "io"];

// ---- the parameters ---------------------------------------------------------------

/// A value of this type, and whether another one would be told apart.
fn example(ty: &Ty) -> Value {
    match ty {
        Ty::Str => json!("x"),
        Ty::Hex(n) => json!("ab".repeat((*n).max(1))),
        Ty::Npub => json!(format!("npub1{}", "q".repeat(58))),
        Ty::Bool => json!(true),
        Ty::Num => json!(1),
        Ty::Word(w) => json!(w[0]),
        Ty::List(t) => json!([example(t)]),
        Ty::Or(t) => example(t),
        Ty::Obj(fields) | Ty::Open(fields) => fields
            .iter()
            .map(|f| (f.name.to_owned(), example(&f.ty)))
            .collect::<Map<_, _>>()
            .into(),
        Ty::Any(all) => example(&all[0]),
        Ty::Shape(s) => example(&s.ty),
        Ty::Free => json!(null),
    }
}

/// The names serde says it expects.
fn expected<T: DeserializeOwned>() -> Vec<String> {
    let why = serde_json::from_value::<T>(json!({ "\u{1}": 0 }));
    let why = why.err().expect("strict").to_string();
    let mut names: Vec<String> = why
        .split_once("expected")
        .map_or("", |x| x.1)
        .split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect();
    names.sort_unstable();
    names
}

/// `takes` of these fields is what `T` reads: no field more or less, the same
/// ones have to be given, and a value of another type is refused.
fn reads<T: DeserializeOwned>(who: &str, fields: &[Field]) {
    let mut names: Vec<&str> = fields.iter().map(|f| f.name).collect();
    names.sort_unstable();
    assert_eq!(expected::<T>(), names, "{who}");
    let whole = example(&Ty::Obj(for_good(fields)));
    let ok = |v: &Value| serde_json::from_value::<T>(v.clone()).is_ok();
    assert!(ok(&whole), "{who}: {whole}");
    for f in fields {
        let mut less = whole.clone();
        less.as_object_mut().expect("object").remove(f.name);
        assert_eq!(ok(&less), !f.must, "{who}: without {}", f.name);
        let mut other = whole.clone();
        other[f.name] = json!({ "another": ["type"] });
        assert!(!ok(&other), "{who}: {} of another type", f.name);
        if matches!(f.ty, Ty::Num) {
            // a place in the log may be any number: row EL7
            let far = f.name == "since";
            for (n, good) in [(MAX_NUMBER, true), (MAX_NUMBER + 1, far)] {
                other[f.name] = json!(n);
                assert_eq!(ok(&other), good, "{who}: {} of {n}", f.name);
            }
        }
    }
}

/// The fields for as long as the test runs.
fn for_good(fields: &[Field]) -> &'static [Field] {
    Box::leak(fields.to_vec().into_boxed_slice())
}

/// SF5: the parameters the document names are the ones inimd reads.
#[test]
fn sf5_parameters() {
    let mut left: BTreeSet<&str> = METHODS.iter().map(|m| m.name).collect();
    macro_rules! same {
        ($t:ty: $($m:literal),+) => {$({
            assert!(left.remove($m), "{}", $m);
            reads::<$t>($m, method_spec($m).expect("known").takes);
        })+};
    }
    same!(HelloParams: "hello");
    same!(DescribeParams: "describe");
    same!(InitializeParams: "initialize");
    same!(UnlockParams: "unlock");
    same!(ImportIdentityParams: "import_identity");
    same!(ExportIdentityParams: "export_identity");
    same!(InviteCreateParams: "invite.create");
    same!(UriParams: "invite.preview");
    same!(InviteAcceptParams: "invite.accept");
    same!(IdParams: "invite.state", "invite.revoke", "link.revoke", "search.now", "search.withdraw");
    same!(EnrollmentParams: "enrollment.state");
    same!(NpubParams: "enrollment.sas", "blocklist.add", "blocklist.remove", "contacts.revoke",
        "contacts.revocation", "offers.accept", "offers.refuse");
    same!(RequestParams: "requests.accept");
    same!(RejectParams: "requests.reject");
    same!(LinkCreateParams: "link.create");
    same!(SearchStartParams: "search.start");
    same!(BoxReadingParams: "box.reading");
    same!(BoxScreenParams: "box.screen");
    same!(RenameParams: "contacts.rename");
    same!(SendParams: "send_message");
    same!(MessagesParams: "messages.list");
    same!(MessageParams: "messages.get", "messages.withdraw", "messages.send_again");
    same!(ReadParams: "messages.read");
    same!(ReceiptsPolicyParams: "receipts.policy");
    same!(TransitSetParams: "transit.set");
    same!(WaitEventsParams: "wait_events");
    same!(OfferPolicyParams: "offers.policy");
    same!(AgentCreateParams: "agents.create");
    same!(AgentGrantParams: "agents.grant");
    same!(AgentRevokeParams: "agents.revoke");
    same!(AgentRenewParams: "agents.renew");
    same!(AgentPolicyParams: "agents.policy");
    same!(ApprovalParams: "approvals.state", "approvals.withdraw");
    same!(ResolveParams: "approvals.resolve");
    // a list takes its page and, of these, what it takes itself
    same!(PageParams: "invite.list", "requests.list", "link.list", "search.list", "blocklist.list",
        "contacts.list", "offers.list", "agents.list", "list_audit_log");
    let own: Vec<Field> = method_spec("approvals.list")
        .expect("known")
        .takes
        .iter()
        .filter(|f| !["after", "limit"].contains(&f.name))
        .copied()
        .collect();
    reads::<ApprovalsParams>("approvals.list", &own);
    assert!(left.remove("approvals.list"));
    let Ty::List(Ty::Shape(give)) = method_spec("agents.create").expect("known").takes[1].ty else {
        panic!("the rights");
    };
    let Ty::Obj(fields) = give.ty else {
        panic!("an object")
    };
    reads::<GiveCapability>("capabilities", fields);
    for m in left {
        assert!(method_spec(m).expect("known").takes.is_empty(), "{m}");
    }
}

// ---- does it fit ---------------------------------------------------------------------

/// SF6: the check that every test of inimd goes through finds what is wrong.
#[test]
fn sf6_the_check_finds_it() {
    let npub = format!("npub1{}", "q".repeat(58));
    let good = json!({ "npub": npub, "sas": "123456" });
    let ok = |v: &Value| check("enrollment.sas", &Ok(v.clone()));
    assert_eq!(ok(&good), Ok(()));
    let with = |k: &str, v: Value| {
        let mut o = good.clone();
        o[k] = v;
        o
    };
    for (bad, why) in [
        (with("more", json!(1)), "is not in the schema"),
        (with("sas", json!(123_456)), "is not a string"),
        (with("npub", json!("npub1short")), "is not an npub"),
        (json!({ "npub": npub }), "no \"sas\""),
        (json!([good]), "is not an object"),
    ] {
        let e = ok(&bad).expect_err("bad");
        assert!(e.contains(why), "{e}");
    }
    // a word that is not in the table, a call that waits, an event, an error
    let state = |s: &str| {
        check(
            "requests.accept",
            &Ok(json!({ "id": "ab".repeat(16), "npub": npub, "state": s })),
        )
    };
    assert_eq!(state("accepted"), Ok(()));
    assert!(state("perhaps").is_err());
    let waits = json!({ "state": "needs_approval", "approval": "call:1", "repeated": false, "expires_at": 5 });
    assert_eq!(check("invite.create", &Ok(waits.clone())), Ok(()));
    assert!(
        check("invite.revoke", &Ok(waits)).is_err(),
        "that one does not wait"
    );
    let event =
        json!({ "id": 1, "at": 2, "type": "invitation.expired", "invitation_id": "ab".repeat(16) });
    let page = |e: &Value| {
        check(
            "wait_events",
            &Ok(json!({ "run": null, "reset": false, "gap": false, "events": [e], "next": 1 })),
        )
    };
    assert_eq!(page(&event), Ok(()));
    let mut bad = event.clone();
    bad["type"] = json!("invitation.lost");
    assert!(page(&bad).is_err());
    let mut bad = event;
    bad["why"] = json!("x");
    assert!(page(&bad).is_err());

    let err = |m: &str, e: RpcError| check(m, &Err(e));
    assert_eq!(err("info", RpcError::refused("lanes_full")), Ok(()));
    assert!(err("info", RpcError::refused("no_reason_we_know")).is_err());
    assert!(err("info", RpcError::app("no_code_we_know", "x")).is_err());
    assert!(err("info", RpcError::app("idempotency_conflict", "x")).is_err());
    assert_eq!(
        err("send_message", RpcError::app("idempotency_conflict", "x")),
        Ok(())
    );
    assert!(
        err("info", RpcError::app("permission_denied", "x")).is_err(),
        "says not what it lacks"
    );
    // what the debug build answers then
    let e = checked("enrollment.sas", Ok(json!({}))).expect_err("not as described");
    assert!(e.message.contains("not as described"), "{e}");
}

/// SF6: `approvals.list` shows of a call that waits what it was made with, so
/// every parameter of every such call has a place there. `inimd` leaves one out:
/// an agent can only say that it does not want `again`. Of two methods it shows
/// something else: a text, and who made an invitation.
#[test]
fn sf6_what_waits_is_described() {
    let mut n = 0;
    for m in METHODS.iter().filter(|m| waits(m.name)) {
        if ["send_message", "invite.accept"].contains(&m.name) {
            continue;
        }
        let mut call = example(&Ty::Obj(m.takes));
        call.as_object_mut().expect("an object").remove("again");
        call["untrusted"] = json!(true);
        let row = json!({ "id": "call:1", "kind": "call", "state": "open", "call": call });
        assert_eq!(check("approvals.state", &Ok(row)), Ok(()), "{}", m.name);
        n += 1;
    }
    assert!(n >= 10, "{n}");
}

/// The tests are built with the checks of a debug build, however much CI
/// optimizes them (docs/plans/ci-seeds.md). SF6 and SF19 rest on it: only then
/// is every answer of `inimd` compared with the tables.
#[test]
fn ci_the_checks_are_on() {
    use std::hint::black_box;
    let noticed = |f: fn()| std::panic::catch_unwind(f).is_err();
    assert!(noticed(|| debug_assert!(black_box(false))));
    assert!(noticed(|| assert_ne!(black_box(u8::MAX) + 1, 1)));
}

/// SF7: what may change in version 1 and what not.
#[test]
fn sf7_what_frozen_means() {
    let was = facts();
    assert!(was.len() > 900, "{}", was.len());
    assert_eq!(broken(&was, &was), Vec::<String>::new());
    let without = |l: &str| -> Vec<String> {
        assert!(was.iter().any(|x| x == l), "{l}");
        was.iter().filter(|x| *x != l).cloned().collect()
    };
    let with = |l: &[&str]| -> Vec<String> {
        was.iter()
            .cloned()
            .chain(l.iter().map(|l| (*l).to_owned()))
            .collect()
    };
    // gone or changed
    for l in [
        "method messages.get",
        "method messages.get for read",
        "param send_message idempotency_key string",
        "answer invite.create.uri string",
        "answer invite.create.uri must",
        "shape Delivery.state = failed",
        "event message.delivery state = failed",
        "event message group must",
        "error locked -31002",
        "reason lanes_full",
        "capability read",
        "given Give.conv string",
    ] {
        assert_eq!(broken(&was, &without(l)), [format!("gone: {l}")]);
    }
    // a parameter that has to be given now
    for l in ["param send_message subject must", "given Give.until must"] {
        assert_eq!(
            broken(&was, &with(&[l])),
            [format!("has to be given now: {l}")]
        );
    }
    // it need not be given any more: that hurts nobody
    assert!(broken(&was, &without("param send_message to must")).is_empty());
    // what was the owner's alone is opened to agents: the owner has it still
    let mut opened = without("method shutdown for owner");
    opened.push("method shutdown for admin".to_owned());
    assert!(broken(&was, &opened).is_empty());
    opened.retain(|l| !l.starts_with("method shutdown"));
    let gone = [
        "method shutdown",
        "method shutdown changes",
        "method shutdown for owner",
    ];
    assert_eq!(broken(&was, &opened), gone.map(|l| format!("gone: {l}")));
    // what Phase 9 brings, and P5.5
    let more = with(&[
        "method files.offer",
        "method files.offer changes",
        "method files.offer for files.send",
        "param files.offer path must",
        "param files.offer path string",
        "answer files.offer.id hex16",
        "answer files.offer.id must",
        "param send_message reply_to hex32",
        "given Give.paths[] string",
        "event message.queued",
        "event message.queued group must",
        "shape Delivery.state = read",
        "error quota_exceeded -31026",
        "reason offer_gone",
        "capability files.send",
    ]);
    assert!(broken(&was, &more).is_empty());
}

// ---- docs/agent-guide.md ----------------------------------------------------------------

/// SF21: the guide has a line for every error, in the words of the table, and
/// each method, event, right, field and word it names is one there is.
#[test]
fn sf21_the_guide() {
    let path = file("../agent-guide.md");
    let mut guide = std::fs::read_to_string(&path).expect("the guide");
    let mut table = String::from("| Code | What is the matter | What to do |\n|---|---|---|\n");
    for e in ERRORS {
        table += &format!("| `{}` | {} | {} |\n", e.code, e.says, e.then);
    }
    let from = "<!-- errors: written by the test, see api/README.md -->\n";
    let to = "<!-- end of errors -->";
    let (head, rest) = guide.split_once(from).expect("where it begins");
    let (is, tail) = rest.split_once(to).expect("where it ends");
    if is != table && std::env::var_os("INIM_WRITE_API").is_some() {
        guide = format!("{head}{from}{table}{to}{tail}");
        std::fs::write(&path, &guide).expect("write");
    } else {
        assert!(
            is == table,
            "docs/api/README.md says how to write the table"
        );
    }

    // the names there are
    let text = document().to_string();
    let mut known: BTreeSet<String> = text
        .split(|c: char| !(c.is_ascii_alphanumeric() || "_.".contains(c)))
        .map(str::to_owned)
        .collect();
    known.extend(CAPABILITIES.iter().map(|c| c.as_str().to_owned()));
    // of the program `inim`, of files, of JSON-RPC, and of `inim-mcp`
    known.extend(["helper.token", "inimd.sock", "own", "error.data.code"].map(str::to_owned));
    known.extend(["hidden", "rest_from"].map(str::to_owned));
    let mut seen = 0;
    let prose: String = {
        let mut inside = false;
        let lines = guide.lines().filter(|l| {
            let fence = l.starts_with("```");
            inside ^= fence;
            !(inside || fence)
        });
        lines.collect::<Vec<_>>().join("\n")
    };
    for name in prose.split('`').skip(1).step_by(2) {
        let name = name.trim_end_matches(": 0").trim_end_matches(": true");
        let is_name = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "_.".contains(c);
        // the tools: `mc13_the_table` in crates/inim-mcp
        if name.is_empty() || name.starts_with("inim_") || !name.chars().all(is_name) {
            continue;
        }
        seen += 1;
        assert!(known.contains(name), "the guide names `{name}`");
    }
    assert!(seen > 80, "{seen} names");
}
