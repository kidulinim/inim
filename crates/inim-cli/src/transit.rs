//! `inim transit`: whether the router relays other people's traffic (spec
//! §7.7, ADR-009; Phase 5 patch P5.6).

use clap::Subcommand;
use inim_ipc::{Client, NoParams, TransitSetParams};
use serde_json::Value;

use crate::{Fail, s};

#[derive(Debug, Subcommand)]
pub enum TransitCmd {
    /// What was set, and what the router has.
    Show,
    /// Set it. What is left out stays as it is.
    Set {
        /// Relay or not: `--enabled`, `--enabled=false`.
        #[arg(long, value_name = "BOOL", num_args = 0..=1, require_equals = true,
              default_missing_value = "true", required_unless_present_any = ["share", "max_tunnels"])]
        enabled: Option<bool>,
        /// Up to this share of the router's bandwidth, 0 … 100 %; with 0 it
        /// relays nothing.
        #[arg(long, value_name = "PERCENT", value_parser = clap::value_parser!(u64).range(..=100))]
        share: Option<u64>,
        /// So many tunnels of others at most, 2 … 100000.
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u64).range(2..=100_000))]
        max_tunnels: Option<u64>,
    },
}

pub fn run(action: &TransitCmd, c: &mut Client) -> Result<Value, Fail> {
    Ok(match action {
        TransitCmd::Show => c.call("transit.get", &NoParams {})?,
        TransitCmd::Set {
            enabled,
            share,
            max_tunnels,
        } => c.call(
            "transit.set",
            &TransitSetParams {
                enabled: *enabled,
                share_percent: *share,
                max_tunnels: *max_tunnels,
            },
        )?,
    })
}

fn relays(t: &Value) -> bool {
    t["enabled"] == true && t["share_percent"] != 0
}

/// The setting in one line, for `inim info` too.
pub fn line(t: &Value) -> String {
    let mut line = if relays(t) {
        format!("on, up to {} % of the bandwidth", s(&t["share_percent"]))
    } else {
        "off".to_owned()
    };
    if relays(t)
        && let Some(n) = t["max_tunnels"].as_u64()
    {
        line += &format!(" and {n} tunnels");
    }
    line += match t["source"].as_str() {
        Some("default") => " (as it comes)",
        Some("router-hidden") => " (a hidden router relays nothing)",
        Some("unreadable") => {
            " (what you had set cannot be read; until you set it anew nothing is relayed)"
        }
        _ => "",
    };
    line
}

pub fn render(v: &Value) -> String {
    let mut out = vec![format!("transit    {}", line(v))];
    let r = &v["router"];
    let running = r["transit_tunnels"].as_u64().unwrap_or(0);
    out.push(match (r.is_object(), v["applied"] == true) {
        (true, false) => format!("router     has something else: {}", line(r)),
        (true, true) => format!("router     has it so, {running} tunnels of others run"),
        // an agent is told no more
        (false, true) => "router     has it so".into(),
        (false, false) if v.get("router").is_none() => "router     does not have it so yet".into(),
        (false, false) => "router     not ready: it will have it so when it is".into(),
    });
    if !relays(v) {
        if running > 0 {
            out.push(format!(
                "The {running} that run are not cut: they end within 11 minutes."
            ));
        }
        out.push(
            "A router that relays nothing can be told from the others: its public record says so \
             (the mark G). The routers it connects to see that at once, everybody else within 40 \
             minutes. Your messages go through the tunnels of others all the same."
                .into(),
        );
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// GT7: what is said of it.
    #[test]
    fn gt7_words() {
        let v = |enabled: bool, share: u64, source: &str, applied: bool, router: Value| {
            json!({"enabled": enabled, "share_percent": share, "max_tunnels": 300,
                "source": source, "applied": applied, "router": router})
        };
        let r = |enabled: bool, n: u64| {
            json!({"enabled": enabled, "share_percent": 20, "max_tunnels": 300,
                "transit_tunnels": n})
        };
        let t = render(&v(true, 20, "user", true, r(true, 7)));
        assert_eq!(
            t,
            "transit    on, up to 20 % of the bandwidth and 300 tunnels\n\
             router     has it so, 7 tunnels of others run"
        );
        for (off, n) in [
            (v(false, 20, "user", true, r(false, 7)), 7),
            (v(true, 0, "user", true, r(true, 0)), 0),
        ] {
            let t = render(&off);
            assert!(t.starts_with("transit    off\nrouter     has it so"), "{t}");
            assert_eq!(t.contains("within 11 minutes"), n > 0, "{t}");
            assert!(t.contains("the mark G"), "{t}");
        }
        let t = render(&v(true, 20, "default", false, Value::Null));
        assert!(
            t.contains("(as it comes)") && t.contains("not ready"),
            "{t}"
        );
        let t = render(&v(false, 20, "unreadable", false, r(true, 3)));
        assert!(
            t.contains("cannot be read") && t.contains("something else: on"),
            "{t}"
        );
        assert!(line(&v(false, 50, "router-hidden", true, Value::Null)).contains("hidden"));
    }

    /// TC5: what an agent is shown of it.
    #[test]
    fn tc5_words() {
        let v = |applied: bool| json!({"enabled": true, "share_percent": 20, "max_tunnels": null, "applied": applied});
        let on = "transit    on, up to 20 % of the bandwidth\nrouter     ";
        assert_eq!(render(&v(true)), format!("{on}has it so"));
        assert_eq!(render(&v(false)), format!("{on}does not have it so yet"));
    }
}
