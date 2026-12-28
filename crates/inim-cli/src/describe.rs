//! `inim describe`: the API for people. Programs read the document itself
//! (`--format json`, OpenRPC; `docs/api/openrpc.json`).

use serde_json::Value;

use crate::s;

/// All methods, a line each, or `whole` what there is to know of those in the
/// document.
pub fn render(doc: &Value, whole: bool) -> String {
    let methods = doc["methods"].as_array().into_iter().flatten();
    if whole {
        return methods
            .map(|m| method(doc, m))
            .collect::<Vec<_>>()
            .join("\n\n");
    }
    let mut out = vec![format!(
        "version {} of the API; more of one: inim describe METHOD",
        s(&doc["x-api-version"])
    )];
    out.extend(methods.map(|m| format!("  {:<24} {}", s(&m["name"]), s(&m["summary"]))));
    out.join("\n")
}

fn method(doc: &Value, m: &Value) -> String {
    let mut out = vec![format!("{}: {}", s(&m["name"]), s(&m["summary"]))];
    let needs = m["x-capabilities"].as_array().into_iter().flatten();
    let needs: Vec<String> = needs.map(s).collect();
    let mut who = match &needs[..] {
        [] => "any agent".to_owned(),
        [o] if o == "owner" => "the owner alone".to_owned(),
        l => format!("agents with {}", l.join(" or ")),
    };
    if m["x-asks"] == true {
        who += "; with a right that asks it waits for a yes";
    }
    out.push(format!("  for      {who}"));
    let params = m["params"].as_array().into_iter().flatten();
    out.extend(params.map(|p| {
        let need = if p["required"] == true {
            ""
        } else {
            " (or left out)"
        };
        line("", &s(&p["name"]), &p["schema"], need, &p["description"])
    }));
    let answer = &m["result"]["schema"];
    out.push(format!("  answer   {}", kind(answer)));
    out.extend(fields(doc, answer));
    let errors: Vec<String> = m["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| Some(e["$ref"].as_str()?.rsplit('/').next()?.to_owned()))
        .collect();
    let more = match errors.is_empty() {
        true => "those any call may have",
        false => ", and those any call may have",
    };
    out.push(format!("  errors   {}{more}", errors.join(", ")));
    out.join("\n")
}

/// The fields of an object, also of one the document has a name for.
fn fields(doc: &Value, schema: &Value) -> Vec<String> {
    let all = schema["anyOf"].as_array();
    let one = std::slice::from_ref(schema);
    let mut out = Vec::new();
    for o in all.map_or(one, Vec::as_slice) {
        let o = named(o).map_or(o, |n| &doc["components"]["schemas"][n]);
        let must = o["required"].as_array();
        for (name, f) in o["properties"].as_object().into_iter().flatten() {
            let always = must.is_some_and(|l| l.iter().any(|m| m == name.as_str()));
            let need = if always { "" } else { " (not always)" };
            out.push(line("  ", name, f, need, &f["description"]));
        }
    }
    out
}

fn line(deeper: &str, name: &str, schema: &Value, need: &str, says: &Value) -> String {
    let says = says.as_str().map(|t| format!(": {t}")).unwrap_or_default();
    format!("    {deeper}{name}  {}{need}{says}", kind(schema))
}

fn named(schema: &Value) -> Option<&str> {
    schema["$ref"].as_str()?.rsplit('/').next()
}

/// A schema in few words.
fn kind(schema: &Value) -> String {
    if let Some(n) = named(schema) {
        return n.to_owned();
    }
    let either = |l: &Vec<Value>| l.iter().map(kind).collect::<Vec<_>>().join(" | ");
    if let Some(l) = schema["anyOf"].as_array() {
        return either(l);
    }
    if let Some(l) = schema["enum"].as_array() {
        return l.iter().map(s).collect::<Vec<_>>().join(" | ");
    }
    match schema["type"].as_str() {
        Some("string") => "text".into(),
        Some("integer") => "number".into(),
        Some("boolean") => "true | false".into(),
        Some("array") => format!("list of {}", kind(&schema["items"])),
        Some(t) => t.to_owned(),
        None => "anything".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SF8: of every method there is something to read, and of a named one
    /// all its parameters, fields and errors.
    #[test]
    fn sf8_for_people() {
        let doc = inim_ipc::schema::document();
        let all = render(doc, false);
        for m in inim_ipc::METHODS {
            assert!(all.contains(&format!("  {} ", m.name)), "{}", m.name);
        }
        let of = |m: &str| {
            let doc = inim_ipc::schema::of_methods(&[m.to_owned()]);
            render(&doc.expect("known"), true)
        };
        let send = of("send_message");
        for part in [
            "for      agents with send; with a right that asks",
            "idempotency_key  text (or left out): ",
            "answer   Sent | Waits",
            "      app_event_id  ",
            "no_conversation, ambiguous_conversation",
        ] {
            assert!(send.contains(part), "{part}:\n{send}");
        }
        assert!(of("unlock").contains("for      the owner alone"));
        assert!(of("info").contains("for      any agent"));
    }
}
