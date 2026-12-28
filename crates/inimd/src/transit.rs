//! What the user says of transit (spec §7.7, ADR-009; Phase 5 patch P5.6,
//! design: docs/plans/p5-plan.md §10): `transit.get` and `transit.set`.
//!
//! A setting is kept first, in the profile's `transit.cbor`
//! ([`inim_core::transit`]), and then the router is told. The router's
//! configuration is written of the same setting, and a router is ready only
//! once it says that it has it so ([`crate::router`]): what was kept holds
//! from then on, whatever dies in between. Only the supervisor's task speaks
//! to the router about it, and settings are taken one after the other, so the
//! file and the router do not come apart.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use inim_core::PlatformKind;
use inim_core::transit::{self, Policy, Source};
use inim_ipc::{NoParams, RpcError, TransitSetParams, parse_params};
use serde_json::value::RawValue;
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::router::Router;
use crate::server::{Daemon, core_err};

/// How long a setting waits for the router to say that it has it.
const TOLD_WITHIN: Duration = Duration::from_secs(4);

/// What holds, and the how manieth setting of this `inimd` it is.
#[derive(Debug, Clone, Copy)]
struct Now {
    policy: Policy,
    source: Source,
    n: u64,
}

#[derive(Debug)]
pub struct Keeper {
    path: PathBuf,
    /// The router is a hidden one (F-14): it relays nothing.
    hidden: bool,
    turn: tokio::sync::Mutex<()>,
    now: Mutex<Now>,
    /// The number of the last setting: the supervisor waits for it to grow.
    set: watch::Sender<u64>,
    /// The number of the last one that the router has said it has.
    told: watch::Sender<u64>,
}

/// How far a setting got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    /// The router has said that it has it so.
    Confirmed,
    /// Kept. No router is ready, or it does not answer: it is told when it
    /// does, and the next one starts with it.
    Saved,
}

impl Reach {
    fn as_str(self) -> &'static str {
        match self {
            Reach::Confirmed => "router_confirmed",
            Reach::Saved => "saved",
        }
    }
}

impl Keeper {
    pub fn open(path: PathBuf, platform: PlatformKind, hidden: bool) -> Arc<Keeper> {
        let (policy, source) = transit::load(&path, platform);
        if source == Source::Unreadable {
            tracing::error!(
                file = %path.display(),
                "the transit setting cannot be read: this router relays nothing until it is set anew"
            );
        }
        Arc::new(Keeper {
            path,
            hidden,
            turn: tokio::sync::Mutex::new(()),
            now: Mutex::new(Now {
                policy,
                source,
                n: 0,
            }),
            set: watch::Sender::new(0),
            told: watch::Sender::new(0),
        })
    }

    fn now(&self) -> Now {
        *self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the router is to have, and the number of the setting.
    pub fn wanted(&self) -> (u64, Policy) {
        let Now { policy, n, .. } = self.now();
        let enabled = policy.enabled && !self.hidden;
        (n, Policy { enabled, ..policy })
    }

    /// For the supervisor: when there is a new setting.
    pub fn settings(&self) -> watch::Receiver<u64> {
        self.set.subscribe()
    }

    /// The supervisor: the router has said that it has setting `n`.
    pub fn told(&self, n: u64) {
        self.told.send_replace(n);
    }

    async fn set(&self, p: TransitSetParams, router: &Router) -> Result<Reach, RpcError> {
        if p.enabled.is_none() && p.share_percent.is_none() && p.max_tunnels.is_none() {
            return Err(RpcError::invalid_params(
                "one of enabled, share_percent, max_tunnels",
            ));
        }
        let _turn = self.turn.lock().await;
        let was = self.now();
        let bounds = || {
            RpcError::invalid_params(format!(
                "share_percent is 0 … {}, max_tunnels {} … {}",
                transit::SHARE_MAX,
                transit::TUNNELS_MIN,
                transit::TUNNELS_MAX
            ))
        };
        let policy = Policy {
            enabled: p.enabled.unwrap_or(was.policy.enabled),
            share: match p.share_percent {
                Some(n) => n.try_into().map_err(|_| bounds())?,
                None => was.policy.share,
            },
            max_tunnels: match p.max_tunnels {
                Some(n) => Some(n.try_into().map_err(|_| bounds())?),
                None => was.policy.max_tunnels,
            },
        };
        if !policy.is_valid() {
            return Err(bounds());
        }
        if self.hidden && p.enabled == Some(true) {
            return Err(RpcError::refused("router_hidden"));
        }
        let path = self.path.clone();
        match tokio::task::spawn_blocking(move || transit::save(&path, &policy)).await {
            Ok(kept) => kept.map_err(core_err)?,
            // inimd is ending and has not begun with this: no answer, as in
            // `server::with_core_t`
            Err(e) if e.is_cancelled() => std::future::pending().await,
            Err(e) => return Err(RpcError::app("internal", e.to_string())),
        }
        let n = was.n + 1;
        *self.now.lock().unwrap_or_else(PoisonError::into_inner) = Now {
            policy,
            source: Source::User,
            n,
        };
        tracing::info!(
            enabled = policy.enabled,
            share = policy.share,
            max_tunnels = policy.max_tunnels,
            "transit set"
        );
        self.set.send_replace(n);
        if !router.answers() {
            return Ok(Reach::Saved);
        }
        let mut told = self.told.subscribe();
        Ok(
            match tokio::time::timeout(TOLD_WITHIN, told.wait_for(|t| *t >= n)).await {
                Ok(Ok(_)) => Reach::Confirmed,
                _ => {
                    // the next one need not wait for it as well
                    router.does_not_answer();
                    Reach::Saved
                }
            },
        )
    }

    /// The `transit` section of `info`, and what `transit.get` answers.
    pub fn json(&self, router: Option<&Router>) -> Value {
        let has = router.and_then(Router::transit);
        let (_, want) = self.wanted();
        let source = if self.hidden {
            "router-hidden"
        } else {
            self.now().source.as_str()
        };
        json!({
            "enabled": want.enabled,
            "share_percent": want.share,
            "max_tunnels": want.max_tunnels,
            "source": source,
            "applied": has.is_some_and(|t| t.is(&want)),
        })
    }

    /// The same, and how the router has it.
    fn whole(&self, router: Option<&Router>) -> Value {
        let mut v = self.json(router);
        v["router"] = json!(router.and_then(Router::transit).map(|t| t.json()));
        v
    }
}

/// `transit.get` and `transit.set`; `None`: another method.
pub async fn method(
    d: &Daemon,
    method: &str,
    raw: Option<&RawValue>,
) -> Option<Result<Value, RpcError>> {
    let router = d.router.as_deref();
    Some(match method {
        "transit.get" => parse_params(raw).map(|NoParams {}| d.transit.whole(router)),
        "transit.set" => {
            async {
                let p: TransitSetParams = parse_params(raw)?;
                let Some(r) = router else {
                    return Err(RpcError::app(
                        "no_router",
                        "inimd runs no router of its own (--router): there is none to set",
                    ));
                };
                let reach = d.transit.set(p, r).await?;
                let mut v = d.transit.whole(router);
                v["state"] = json!(reach.as_str());
                Ok(v)
            }
            .await
        }
        _ => return None,
    })
}
