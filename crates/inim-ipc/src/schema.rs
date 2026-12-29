//! The API as data (ADR-015 §12): what every method takes and answers, every
//! event, every error. The tables are in [`crate::api`]; here is what is made
//! of them:
//!
//! - [`document`]: an OpenRPC document, which `describe` hands out and which
//!   lies in the repository as `docs/api/openrpc.json`;
//! - [`facts`]: one line for each promise, kept in `docs/api/v1.txt`. What is
//!   there once stays as it is as long as [`crate::API_VERSION`] does
//!   ([`broken`]);
//! - [`check`]: whether an answer is what the tables say, to the last field.
//!   Debug builds ask it of every answer, so that every test does.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use serde_json::{Map, Value, json};

use crate::api::{COMMON_ERRORS, ERRORS, EVENTS, METHODS, REASONS, RULES, WAITS};
use crate::number::MAX_NUMBER;
use crate::{API_VERSION, RpcError, agents, rpc_code};

/// What a value is.
#[derive(Debug, Clone, Copy)]
pub enum Ty {
    Str,
    /// Lowercase hex digits of so many bytes; 0: of as many as there are.
    Hex(usize),
    Npub,
    Bool,
    /// A whole number, not negative.
    Num,
    /// One of these words. In an answer another one may come one day.
    Word(&'static [&'static str]),
    List(&'static Ty),
    /// This, or null.
    Or(&'static Ty),
    Obj(&'static [Field]),
    /// An object with these fields and others, which are for people: they may
    /// change with every version.
    Open(&'static [Field]),
    /// For people, the whole of it.
    Free,
    /// One of these.
    Any(&'static [Ty]),
    Shape(&'static Shape),
}

/// Something that has a name of its own in the document.
#[derive(Debug, Clone, Copy)]
pub struct Shape {
    pub name: &'static str,
    pub says: &'static str,
    pub ty: Ty,
}

#[derive(Debug, Clone, Copy)]
pub struct Field {
    pub name: &'static str,
    pub ty: Ty,
    /// Of a parameter: it has to be given. Of an answer: it is always there.
    pub must: bool,
    pub says: &'static str,
}

/// A parameter that has to be given, a field that is always there.
pub const fn must(name: &'static str, ty: Ty, says: &'static str) -> Field {
    Field {
        name,
        ty,
        must: true,
        says,
    }
}

/// A parameter that may be left out, a field that is not always there.
pub const fn may(name: &'static str, ty: Ty, says: &'static str) -> Field {
    Field {
        name,
        ty,
        must: false,
        says,
    }
}

#[derive(Debug, Clone, Copy)]
pub struct MethodSpec {
    pub name: &'static str,
    pub summary: &'static str,
    pub mutating: bool,
    /// Parameters carry secrets: never logged, zeroized after use.
    pub secret_params: bool,
    pub takes: &'static [Field],
    pub gives: Ty,
    /// What can go wrong besides [`COMMON_ERRORS`].
    pub errors: &'static [&'static str],
}

impl MethodSpec {
    pub const fn new(name: &'static str, summary: &'static str) -> Self {
        MethodSpec {
            name,
            summary,
            mutating: false,
            secret_params: false,
            takes: &[],
            gives: Ty::Free,
            errors: &[],
        }
    }
    pub const fn changes(self) -> Self {
        MethodSpec {
            mutating: true,
            ..self
        }
    }
    pub const fn secret(self) -> Self {
        MethodSpec {
            secret_params: true,
            ..self
        }
    }
    pub const fn takes(self, takes: &'static [Field]) -> Self {
        MethodSpec { takes, ..self }
    }
    pub const fn gives(self, gives: Ty) -> Self {
        MethodSpec { gives, ..self }
    }
    pub const fn errors(self, errors: &'static [&'static str]) -> Self {
        MethodSpec { errors, ..self }
    }

    /// The answer, that of a call that waits for a yes included.
    pub fn answers(&self) -> Vec<Ty> {
        let mut out = match self.gives {
            Ty::Any(all) => all.to_vec(),
            one => vec![one],
        };
        if agents::waits(self.name) && self.name != "export_identity" {
            out.push(Ty::Shape(&WAITS));
        }
        out
    }
}

#[derive(Debug, Clone, Copy)]
pub struct EventSpec {
    pub name: &'static str,
    pub summary: &'static str,
    /// Besides [`EVENT_FIELDS`].
    pub fields: &'static [Field],
}

/// What every event has.
pub const EVENT_FIELDS: &[Field] = &[
    must("id", Ty::Num, "its number in the log; numbers only grow"),
    must("at", Ty::Num, "when it was written, in Unix milliseconds"),
];

#[derive(Debug, Clone, Copy)]
pub struct ErrorSpec {
    pub code: &'static str,
    pub says: &'static str,
    /// What a program does about it.
    pub then: &'static str,
}

pub fn method_spec(name: &str) -> Option<&'static MethodSpec> {
    METHODS.iter().find(|m| m.name == name)
}

pub fn event_spec(name: &str) -> Option<&'static EventSpec> {
    EVENTS.iter().find(|e| e.name == name)
}

/// Whether what others wrote may be in it: something is marked so, by a field
/// `untrusted`, or the tables leave open what there is.
pub fn may_hold_others_words(ty: &Ty) -> bool {
    match ty {
        Ty::List(t) | Ty::Or(t) => may_hold_others_words(t),
        Ty::Obj(fields) => fields
            .iter()
            .any(|f| f.name == "untrusted" || may_hold_others_words(&f.ty)),
        Ty::Any(all) => all.iter().any(may_hold_others_words),
        Ty::Shape(s) => may_hold_others_words(&s.ty),
        Ty::Open(_) | Ty::Free => true,
        Ty::Str | Ty::Hex(_) | Ty::Npub | Ty::Bool | Ty::Num | Ty::Word(_) => false,
    }
}

// ---- does it fit ---------------------------------------------------------------

fn is_hex(s: &str) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_npub(s: &str) -> bool {
    let letters = |s: &str| s.bytes().all(|b| BECH32.as_bytes().contains(&b));
    match s.strip_prefix("npub1") {
        Some(rest) => rest.len() == 58 && letters(rest),
        // a key that is no point of the curve has no npub
        None => s
            .strip_prefix("hex:")
            .is_some_and(|h| h.len() == 64 && is_hex(h)),
    }
}

const BECH32: &str = "qpzry9x8gf2tvdw0s3jn54khce6mua7l";

/// Whether `v` is a `ty`, to the last field; `at` says where it is.
fn fits(ty: &Ty, v: &Value, at: &str) -> Result<(), String> {
    let not = |what: &str| Err(format!("{at}: {v} is not {what}"));
    match ty {
        Ty::Str if v.is_string() => Ok(()),
        Ty::Str => not("a string"),
        Ty::Hex(n) => match v.as_str() {
            Some(s)
                if is_hex(s)
                    && match n {
                        0 => !s.is_empty() && s.len() % 2 == 0,
                        n => s.len() == 2 * n,
                    } =>
            {
                Ok(())
            }
            _ => not(&format!("{n} bytes in hex")),
        },
        Ty::Npub if v.as_str().is_some_and(is_npub) => Ok(()),
        Ty::Npub => not("an npub"),
        Ty::Bool if v.is_boolean() => Ok(()),
        Ty::Bool => not("true or false"),
        Ty::Num if v.is_u64() => Ok(()),
        Ty::Num => not("a whole number"),
        Ty::Word(words) => match v.as_str() {
            Some(s) if words.contains(&s) => Ok(()),
            _ => not(&format!("one of {words:?}")),
        },
        Ty::List(t) => match v.as_array() {
            Some(l) => l
                .iter()
                .enumerate()
                .try_for_each(|(i, v)| fits(t, v, &format!("{at}[{i}]"))),
            None => not("a list"),
        },
        Ty::Or(_) if v.is_null() => Ok(()),
        Ty::Or(t) => fits(t, v, at),
        Ty::Obj(fields) | Ty::Open(fields) => {
            let Some(o) = v.as_object() else {
                return not("an object");
            };
            for f in *fields {
                match o.get(f.name) {
                    Some(v) => fits(&f.ty, v, &format!("{at}.{}", f.name))?,
                    None if f.must => return Err(format!("{at}: no {:?} in {v}", f.name)),
                    None => {}
                }
            }
            let known = |k: &String| fields.iter().any(|f| f.name == k);
            match o.keys().find(|k| !known(k)) {
                Some(k) if matches!(ty, Ty::Obj(_)) => {
                    Err(format!("{at}: {k:?} is not in the schema"))
                }
                _ => Ok(()),
            }
        }
        Ty::Free => Ok(()),
        Ty::Any(all) => fits_any(all, v, at),
        Ty::Shape(s) => fits(&s.ty, v, at),
    }
}

fn fits_any(all: &[Ty], v: &Value, at: &str) -> Result<(), String> {
    let mut why = Vec::new();
    for t in all {
        match fits(t, v, at) {
            Ok(()) => return Ok(()),
            Err(e) => why.push(e),
        }
    }
    Err(why.join("; "))
}

/// Whether what is given are parameters of these, each what it has to be. An
/// error says what is wrong.
pub fn given(fields: &'static [Field], o: &Map<String, Value>) -> Result<(), String> {
    let known = |k: &String| fields.iter().any(|f| f.name == k);
    if let Some(k) = o.keys().find(|k| !known(k)) {
        let all: Vec<&str> = fields.iter().map(|f| f.name).collect();
        let k: String = k.chars().take(64).collect();
        return Err(format!("no `{k}` here; there is: {}", all.join(", ")));
    }
    for f in fields {
        match o.get(f.name) {
            // (not what it is: it may be long)
            Some(v) if fits(&f.ty, v, f.name).is_err() => {
                return Err(format!("`{}` is not what it has to be: {}", f.name, f.says));
            }
            None if f.must => return Err(format!("`{}` is missing: {}", f.name, f.says)),
            _ => {}
        }
    }
    Ok(())
}

/// Whether `event` is what the tables say of its type.
pub fn check_event(event: &Value) -> Result<(), String> {
    let kind = event["type"].as_str().unwrap_or_default();
    let Some(spec) = event_spec(kind) else {
        return Err(format!("event {kind:?} is not in the schema"));
    };
    let mut rest = event.clone();
    if let Some(o) = rest.as_object_mut() {
        o.remove("type");
        for f in EVENT_FIELDS {
            let v = o.remove(f.name).unwrap_or_default();
            fits(&f.ty, &v, &format!("{kind}.{}", f.name))?;
        }
    }
    fits(&Ty::Obj(spec.fields), &rest, kind)
}

/// Whether the answer to `method` is what the tables say. Of a method that is
/// not in them nothing is known.
pub fn check(method: &str, answer: &Result<Value, RpcError>) -> Result<(), String> {
    let spec = method_spec(method);
    match (answer, spec) {
        (Ok(v), Some(m)) => {
            fits_any(&m.answers(), v, method)?;
            if method == "wait_events" {
                v["events"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .try_for_each(check_event)?;
            }
            Ok(())
        }
        (Ok(_), None) => Ok(()),
        (Err(e), m) => {
            let code = e.app_code().unwrap_or_default();
            let d = e.data.as_deref();
            let whole = match code {
                "refused" => {
                    let r = d.and_then(|d| d.reason.as_deref()).unwrap_or_default();
                    REASONS.iter().any(|(name, _)| *name == r)
                }
                "permission_denied" => d.is_some_and(|d| d.needs.is_some()),
                "approval_required" => d.is_some_and(|d| d.approval.is_some()),
                "rate_limited" => d.is_some_and(|d| d.retry_after_s.is_some()),
                _ => true,
            };
            let known =
                COMMON_ERRORS.contains(&code) || m.is_some_and(|m| m.errors.contains(&code));
            if known && whole && e.code == rpc_code(code) {
                Ok(())
            } else {
                Err(format!("{method}: the error {e:?} is not in the schema"))
            }
        }
    }
}

/// The answer itself, or in a debug build, if it is not what the tables say,
/// an error that says so.
pub fn checked(method: &str, answer: Result<Value, RpcError>) -> Result<Value, RpcError> {
    if cfg!(debug_assertions)
        && let Err(why) = check(method, &answer)
    {
        return Err(RpcError::app(
            "internal",
            format!("not as described: {why}"),
        ));
    }
    answer
}

// ---- the document -----------------------------------------------------------------

/// Whose words a type is in: what is given may be judged strictly, what is
/// answered may grow.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Given,
    Answered,
}

struct Shapes(BTreeMap<&'static str, Value>);

impl Shapes {
    fn of(&mut self, ty: &Ty, side: Side) -> Value {
        match ty {
            Ty::Str => json!({ "type": "string" }),
            Ty::Hex(0) => json!({ "type": "string", "pattern": "^([0-9a-f]{2})+$" }),
            Ty::Hex(n) => {
                json!({ "type": "string", "pattern": format!("^[0-9a-f]{{{}}}$", 2 * n) })
            }
            Ty::Npub => {
                let npub = format!("npub1[{BECH32}]{{58}}");
                let pattern = match side {
                    Side::Given => format!("^{npub}$"),
                    Side::Answered => format!("^({npub}|hex:[0-9a-f]{{64}})$"),
                };
                json!({ "type": "string", "pattern": pattern })
            }
            Ty::Bool => json!({ "type": "boolean" }),
            Ty::Num if side == Side::Given => {
                json!({ "type": "integer", "minimum": 0, "maximum": MAX_NUMBER })
            }
            Ty::Num => json!({ "type": "integer", "minimum": 0 }),
            Ty::Word(words) if side == Side::Given => json!({ "type": "string", "enum": words }),
            // more may come: whoever reads it is told so
            Ty::Word(words) => json!({ "anyOf": [{ "enum": words }, { "type": "string" }] }),
            Ty::List(t) => json!({ "type": "array", "items": self.of(t, side) }),
            Ty::Or(t) => json!({ "anyOf": [self.of(t, side), { "type": "null" }] }),
            Ty::Obj(fields) | Ty::Open(fields) => self.object(fields, side),
            Ty::Free => {
                json!({ "description": "For people: what is in it may change with every version." })
            }
            Ty::Any(all) => {
                let all: Vec<Value> = all.iter().map(|t| self.of(t, side)).collect();
                json!({ "anyOf": all })
            }
            Ty::Shape(s) => {
                if !self.0.contains_key(s.name) {
                    // before what it is made of, which may name it again
                    self.0.insert(s.name, Value::Null);
                    let v = said(self.of(&s.ty, side), s.says);
                    self.0.insert(s.name, v);
                }
                json!({ "$ref": format!("#/components/schemas/{}", s.name) })
            }
        }
    }

    fn object(&mut self, fields: &[Field], side: Side) -> Value {
        let mut props = Map::new();
        for f in fields {
            let v = self.of(&f.ty, side);
            props.insert(f.name.into(), said(v, f.says));
        }
        let needed: Vec<&str> = fields.iter().filter(|f| f.must).map(|f| f.name).collect();
        let mut o = json!({ "type": "object", "properties": props });
        if !needed.is_empty() {
            o["required"] = json!(needed);
        }
        if side == Side::Given {
            o["additionalProperties"] = json!(false);
        }
        o
    }

    fn event(&mut self, e: &'static EventSpec) {
        let fields: Vec<Field> = EVENT_FIELDS.iter().chain(e.fields).copied().collect();
        let mut v = self.object(&fields, Side::Answered);
        v["properties"]["type"] = json!({ "const": e.name });
        // as `x-capabilities` of a method; `["owner"]`: agents are not told
        v["x-capabilities"] = json!(agents::told(e.name).names());
        if let Some(r) = v["required"].as_array_mut() {
            r.insert(0, json!("type"));
        }
        self.0.insert(e.name, said(v, e.summary));
    }
}

/// `v` with a description. Beside a `$ref` nothing counts, so that goes into
/// an `allOf`.
fn said(v: Value, says: &str) -> Value {
    if says.is_empty() {
        return v;
    }
    let mut v = match v.get("$ref") {
        Some(_) => json!({ "allOf": [v] }),
        None => v,
    };
    v["description"] = json!(says);
    v
}

/// JSON Schema of an object with these fields, as parameters are given.
pub fn parameters(fields: &[Field]) -> Value {
    Shapes(BTreeMap::new()).object(fields, Side::Given)
}

/// JSON Schema of an object with these fields, as answers have it: there may be
/// others one day.
pub fn fields(fields: &[Field]) -> Value {
    Shapes(BTreeMap::new()).object(fields, Side::Answered)
}

fn error_json(e: &ErrorSpec) -> Value {
    json!({
        "code": rpc_code(e.code),
        "message": e.says,
        "data": { "code": e.code },
    })
}

fn method_json(m: &'static MethodSpec, shapes: &mut Shapes) -> Value {
    let params: Vec<Value> = m
        .takes
        .iter()
        .map(|f| {
            json!({
                "name": f.name,
                "description": f.says,
                "required": f.must,
                "schema": shapes.of(&f.ty, Side::Given),
            })
        })
        .collect();
    let answers = m.answers();
    let schema = match answers[..] {
        [one] => shapes.of(&one, Side::Answered),
        _ => {
            let all: Vec<Value> = answers
                .iter()
                .map(|t| shapes.of(t, Side::Answered))
                .collect();
            json!({ "anyOf": all })
        }
    };
    let mut o = json!({
        "name": m.name,
        "summary": m.summary,
        "paramStructure": "by-name",
        "params": params,
        "result": { "name": "answer", "schema": schema },
        "x-changes": m.mutating,
        "x-secret-params": m.secret_params,
        // `["owner"]`; `[]`: every agent; or those of which one is enough
        "x-capabilities": agents::need(m.name).names(),
        // whether it waits for a yes when that right is one that asks
        "x-asks": agents::waits(m.name),
    });
    if !m.errors.is_empty() {
        o["errors"] = m
            .errors
            .iter()
            .map(|c| json!({ "$ref": format!("#/components/errors/{c}") }))
            .collect();
    }
    o
}

fn make(methods: &mut dyn Iterator<Item = &'static MethodSpec>) -> Value {
    let mut shapes = Shapes(BTreeMap::new());
    let methods: Vec<&MethodSpec> = methods.collect();
    let listed: Vec<Value> = methods
        .iter()
        .map(|m| method_json(m, &mut shapes))
        .collect();
    let mut events = Vec::new();
    if methods.iter().any(|m| m.name == "wait_events") {
        for e in EVENTS {
            shapes.event(e);
            events.push(json!({ "$ref": format!("#/components/schemas/{}", e.name) }));
        }
    }
    let of_all = |c: &&ErrorSpec| {
        COMMON_ERRORS.contains(&c.code) || methods.iter().any(|m| m.errors.contains(&c.code))
    };
    let errors: BTreeMap<&str, Value> = ERRORS
        .iter()
        .filter(of_all)
        .map(|e| (e.code, error_json(e)))
        .collect();
    let then: BTreeMap<&str, &str> = ERRORS
        .iter()
        .filter(of_all)
        .map(|e| (e.code, e.then))
        .collect();
    let mut o = json!({
        // what its tools know; 1.4 says nothing else of what is used here
        "openrpc": "1.3.2",
        "info": {
            "title": "INIM on this machine",
            "version": format!("{API_VERSION}.0.0"),
            "description": "JSON-RPC 2.0, one object a line, over the Unix socket of inimd or, for a program with a token, over the standard input and output of `inim agent`. The first call of a connection to the socket is `hello`. docs/agent-guide.md says how to work with it.",
        },
        "x-api-version": API_VERSION,
        "x-rules": RULES,
        "methods": listed,
        "components": { "schemas": shapes.0, "errors": errors },
        // any method may answer with one of these
        "x-common-errors": COMMON_ERRORS,
        // what a program does about each
        "x-errors-then": then,
        "x-reasons": REASONS.iter().map(|(r, says)| ((*r).to_owned(), json!(says))).collect::<Map<_, _>>(),
    });
    if !events.is_empty() {
        o["x-events"] = json!(events);
    }
    o
}

/// The whole API.
pub fn document() -> &'static Value {
    static MADE: OnceLock<Value> = OnceLock::new();
    MADE.get_or_init(|| make(&mut METHODS.iter()))
}

/// The API as far as these methods go; an error names one there is not.
pub fn of_methods(names: &[String]) -> Result<Value, String> {
    if let Some(n) = names.iter().find(|n| method_spec(n).is_none()) {
        return Err(n.clone());
    }
    Ok(make(
        &mut METHODS.iter().filter(|m| names.iter().any(|n| n == m.name)),
    ))
}

// ---- what is promised -----------------------------------------------------------------

/// The lines of one type, below `at`.
fn lines(ty: &Ty, at: &str, side: Side, shapes: &mut BTreeSet<String>, out: &mut BTreeSet<String>) {
    let mut say = |what: &str| {
        out.insert(format!("{at} {what}"));
    };
    match ty {
        Ty::Str => say("string"),
        Ty::Hex(0) => say("hex"),
        Ty::Hex(n) => say(&format!("hex{n}")),
        Ty::Npub => say("npub"),
        Ty::Bool => say("bool"),
        Ty::Num => say("number"),
        Ty::Free => say("free"),
        Ty::Word(words) => {
            say("word");
            for w in *words {
                say(&format!("= {w}"));
            }
        }
        Ty::List(t) => lines(t, &format!("{at}[]"), side, shapes, out),
        Ty::Or(t) => {
            say("null");
            lines(t, at, side, shapes, out);
        }
        Ty::Any(all) => {
            for (i, t) in all.iter().enumerate() {
                match t {
                    Ty::Shape(_) => lines(t, at, side, shapes, out),
                    _ => lines(t, &format!("{at}#{i}"), side, shapes, out),
                }
            }
        }
        Ty::Obj(fields) | Ty::Open(fields) => {
            say("object");
            for f in *fields {
                field(f, &format!("{at}."), side, shapes, out);
            }
        }
        Ty::Shape(s) => {
            say(s.name);
            let word = if side == Side::Given {
                "given"
            } else {
                "shape"
            };
            let name = format!("{word} {}", s.name);
            if shapes.insert(name.clone()) {
                lines(&s.ty, &name, side, shapes, out);
            }
        }
    }
}

fn field(
    f: &Field,
    at: &str,
    side: Side,
    shapes: &mut BTreeSet<String>,
    out: &mut BTreeSet<String>,
) {
    let at = format!("{at}{}", f.name);
    if f.must {
        out.insert(format!("{at} {MUST}"));
    }
    lines(&f.ty, &at, side, shapes, out);
}

const MUST: &str = "must";
const OWNER: &str = " for owner";

/// Whom a method or an event is for.
fn whom(who: agents::Need, at: &str, out: &mut BTreeSet<String>) {
    match who.names()[..] {
        [] => {
            out.insert(format!("{at} for every agent"));
        }
        ref who => out.extend(who.iter().map(|w| format!("{at} for {w}"))),
    }
}

/// One line for each thing the API promises, in order.
pub fn facts() -> Vec<String> {
    let (mut out, mut shapes) = (BTreeSet::new(), BTreeSet::new());
    for m in METHODS {
        let at = format!("method {}", m.name);
        out.insert(at.clone());
        if m.mutating {
            out.insert(format!("{at} changes"));
        }
        whom(agents::need(m.name), &at, &mut out);
        for f in m.takes {
            field(
                f,
                &format!("param {} ", m.name),
                Side::Given,
                &mut shapes,
                &mut out,
            );
        }
        let at = format!("answer {}", m.name);
        for (i, t) in m.answers().iter().enumerate() {
            let at = match t {
                Ty::Shape(_) => at.clone(),
                _ if i == 0 => at.clone(),
                _ => format!("{at}#{i}"),
            };
            lines(t, &at, Side::Answered, &mut shapes, &mut out);
        }
        out.extend(
            m.errors
                .iter()
                .map(|e| format!("method {} error {e}", m.name)),
        );
    }
    for e in EVENTS {
        let at = format!("event {}", e.name);
        whom(agents::told(e.name), &at, &mut out);
        out.insert(at);
        for f in EVENT_FIELDS.iter().chain(e.fields) {
            let at = format!("event {} ", e.name);
            field(f, &at, Side::Answered, &mut shapes, &mut out);
        }
    }
    out.extend(
        ERRORS
            .iter()
            .map(|e| format!("error {} {}", e.code, rpc_code(e.code))),
    );
    out.extend(REASONS.iter().map(|(r, _)| format!("reason {r}")));
    out.extend(
        agents::CAPABILITIES
            .iter()
            .map(|c| format!("capability {}", c.as_str())),
    );
    out.into_iter().collect()
}

/// What `now` breaks of what `kept` promised, both as [`facts`] writes them:
/// - a line that is gone, but that a parameter need not be given any more, and
///   that something is no longer the owner's alone: the owner has it still;
/// - a parameter that has to be given now, to a method there was.
pub fn broken(kept: &[String], now: &[String]) -> Vec<String> {
    let was: BTreeSet<&str> = kept.iter().map(String::as_str).collect();
    let is: BTreeSet<&str> = now.iter().map(String::as_str).collect();
    let given = |l: &str| l.starts_with("param ") || l.starts_with("given ");
    let has_to = |l: &str| given(l) && l.ends_with(&format!(" {MUST}"));
    let opened = |l: &str| l.strip_suffix(OWNER).is_some_and(|what| is.contains(what));
    let gone = was
        .difference(&is)
        .filter(|l| !has_to(l) && !opened(l))
        .map(|l| format!("gone: {l}"));
    let known = |l: &str| {
        let whose = l.split(' ').nth(1).unwrap_or_default();
        let shape = whose.split('.').next().unwrap_or_default();
        was.contains(format!("method {whose}").as_str())
            || was.iter().any(|w| {
                w.strip_prefix("given ")
                    .is_some_and(|r| r == format!("{shape} object"))
            })
    };
    let asked = is
        .difference(&was)
        .filter(|l| has_to(l) && known(l))
        .map(|l| format!("has to be given now: {l}"));
    gone.chain(asked).collect()
}

/// The fields of `ty` by their paths, or of them those that `v` has, and not
/// as null.
fn paths(ty: &Ty, v: Option<&Value>, at: &str, out: &mut BTreeSet<String>) {
    let there = |v: Option<&Value>| v.is_none_or(|v| !v.is_null());
    match ty {
        Ty::List(t) => match v {
            None => paths(t, None, &format!("{at}[]"), out),
            Some(v) => {
                for v in v.as_array().into_iter().flatten() {
                    paths(t, Some(v), &format!("{at}[]"), out);
                }
            }
        },
        Ty::Or(t) if there(v) => paths(t, v, at, out),
        Ty::Obj(fields) | Ty::Open(fields) => {
            for f in *fields {
                let (at, v) = (format!("{at}.{}", f.name), v.map(|v| &v[f.name]));
                if there(v) {
                    paths(&f.ty, v, &at, out);
                    out.insert(at);
                }
            }
        }
        Ty::Any(all) => {
            for (k, t) in all.iter().enumerate() {
                if v.is_none_or(|v| fits(t, v, at).is_ok()) {
                    paths(t, v, &format!("{at}#{k}"), out);
                }
            }
        }
        Ty::Shape(s) => paths(&s.ty, v, s.name, out),
        _ => {}
    }
}

/// The fields the answers to `method` may have, or those that `answer` has: a
/// test that wants to have seen all of them compares the two.
pub fn answer_fields(method: &str, answer: Option<&Value>) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    if let Some(m) = method_spec(method) {
        out.insert(method.to_owned());
        for t in m.answers() {
            if answer.is_none_or(|v| fits(&t, v, method).is_ok()) {
                paths(&t, answer, method, &mut out);
            }
        }
    }
    out
}

/// The same of an event: the fields of its kind, or those it has.
pub fn event_fields(kind: &str, event: Option<&Value>) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    if let Some(e) = event_spec(kind) {
        out.insert(kind.to_owned());
        paths(&Ty::Obj(e.fields), event, kind, &mut out);
    }
    out
}

#[cfg(test)]
mod tests;
