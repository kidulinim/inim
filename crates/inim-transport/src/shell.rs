//! The task of one local Destination: its I2CP connection and its own
//! control-channel connection, the [`Core`] in between. Nothing here
//! decides anything; a failed or closed connection is [`Input::Lost`].

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use inim_cbor::{Key, Map, Value};
use inim_i2cp::Error as I2cpError;
use inim_i2cp::client::I2cp;
use inim_i2cp::control::{self, Control};
use inim_i2cp::msg::{FromRouter, ToRouter};
use inim_transport_api::{Action, Event};
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use zeroize::Zeroize;

use crate::Config;
use crate::core::{Core, CtlAnswer, CtlEvent, CtlOp, Input, Output};

/// Milliseconds since the epoch.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

struct Io {
    i2cp: I2cp<UnixStream>,
    ctl: Control<UnixStream>,
}

async fn connect(cfg: &Config) -> Result<Io, I2cpError> {
    let s = UnixStream::connect(&cfg.i2cp).await?;
    let i2cp = I2cp::connect(s).await?;
    let c = UnixStream::connect(&cfg.control).await?;
    let ctl = Control::connect(c).await?;
    Ok(Io { i2cp, ctl })
}

/// An F-5 event as the core reads it.
pub fn parse_event(e: &control::Event) -> CtlEvent {
    fn bytes32(m: &Map, k: &str) -> Option<[u8; 32]> {
        m.get(&Key::from(k))
            .and_then(Value::as_bytes)
            .and_then(|b| <[u8; 32]>::try_from(b).ok())
    }
    fn text(m: &Map, k: &str) -> Option<String> {
        m.get(&Key::from(k))
            .and_then(Value::as_text)
            .map(str::to_owned)
    }
    let m = &e.fields;
    match e.name.as_str() {
        "leaseset_verified" => match m
            .get(&Key::from("published"))
            .and_then(Value::as_uint)
            .and_then(|p| u32::try_from(p).ok())
        {
            Some(published) => CtlEvent::Verified { published },
            None => CtlEvent::Other(e.name.clone()),
        },
        "session_down" => match (bytes32(m, "static"), text(m, "reason")) {
            (Some(static_key), Some(reason)) => CtlEvent::SessionDown { static_key, reason },
            _ => CtlEvent::Other(e.name.clone()),
        },
        "outbound_refused" => match (
            bytes32(m, "remote"),
            bytes32(m, "static"),
            text(m, "reason"),
        ) {
            (Some(remote), Some(static_key), Some(reason)) => CtlEvent::OutboundRefused {
                remote,
                static_key,
                reason,
            },
            _ => CtlEvent::Other(e.name.clone()),
        },
        _ => CtlEvent::Other(e.name.clone()),
    }
}

/// `published` of the LeaseSet in a `subscribe` snapshot.
pub fn snapshot_published(m: &Map) -> Option<u32> {
    m.get(&Key::from("leaseset"))
        .and_then(Value::as_map)
        .and_then(|l| l.get(&Key::from("published")))
        .and_then(Value::as_uint)
        .and_then(|p| u32::try_from(p).ok())
}

/// `Err` is a lost connection.
async fn exec(ctl: &mut Control<UnixStream>, dest: &[u8; 32], op: CtlOp) -> Result<CtlAnswer, ()> {
    let r = match op {
        CtlOp::Subscribe => ctl
            .subscribe(dest, &[])
            .await
            .map(|m| CtlAnswer::Subscribed {
                ls_published: snapshot_published(&m),
            }),
        CtlOp::KeyringSet {
            blinded,
            key,
            statics,
        } => ctl
            .keyring_set(dest, &blinded, &key, &statics)
            .await
            .map(|()| CtlAnswer::Done),
        CtlOp::KeyringRemove { blinded } => {
            ctl.keyring_remove(dest, &blinded)
                .await
                .map(|(removed, (before, after))| CtlAnswer::KeyringRemoved {
                    removed,
                    before,
                    after,
                })
        }
        CtlOp::AllowlistAdd(keys) => ctl
            .allowlist_add(dest, &keys)
            .await
            .map(|_| CtlAnswer::Done),
        CtlOp::AllowlistRemove(keys) => ctl
            .allowlist_remove(dest, &keys)
            .await
            .map(|(_, revoked, _)| CtlAnswer::AllowlistRemoved { revoked }),
    };
    match r {
        Ok(a) => Ok(a),
        Err(I2cpError::Refused(code)) => Ok(CtlAnswer::Refused(code)),
        Err(_) => Err(()),
    }
}

async fn recv_i2cp(io: Option<&mut I2cp<UnixStream>>) -> Result<FromRouter, I2cpError> {
    match io {
        Some(c) => c.recv().await,
        None => std::future::pending().await,
    }
}

async fn recv_ctl(io: Option<&mut Control<UnixStream>>) -> Result<control::Event, I2cpError> {
    match io {
        Some(c) => c.next_event().await,
        None => std::future::pending().await,
    }
}

async fn sleep_until_ms(t: Option<u64>) {
    match t {
        Some(t) => {
            let now = now_ms();
            if t > now {
                tokio::time::sleep(Duration::from_millis(t - now)).await;
            }
        }
        None => std::future::pending().await,
    }
}

fn scrub(m: &mut ToRouter) {
    // CreateLeaseSet2 carries the LeaseSet's private key
    if let ToRouter::CreateLeaseSet2 { body, .. } = m {
        body.zeroize();
    }
}

/// Runs one Destination until A2 or until the transport is dropped.
pub async fn run(
    mut core: Core,
    cfg: Arc<Config>,
    mut actions: mpsc::UnboundedReceiver<Action>,
    events: mpsc::UnboundedSender<Event>,
    stats: Arc<Mutex<BTreeMap<&'static str, u64>>>,
) {
    let mut io: Option<Io> = None;
    let mut outs: VecDeque<Output> = core.handle(now_ms(), Input::Tick).into();
    let dest = *core.hash();
    let mut dropped = false;
    loop {
        while let Some(o) = outs.pop_front() {
            let more = match o {
                Output::Connect => match connect(&cfg).await {
                    Ok(c) => {
                        let d = c.i2cp.router_date_ms();
                        io = Some(c);
                        core.handle(now_ms(), Input::Connected { router_date_ms: d })
                    }
                    Err(_) => core.handle(now_ms(), Input::ConnectFailed),
                },
                Output::Disconnect => {
                    io = None;
                    Vec::new()
                }
                Output::I2cp(mut m) => {
                    let r = match io.as_mut() {
                        Some(c) => c.i2cp.send(&m).await.is_ok(),
                        None => true, // dropped with the connection
                    };
                    scrub(&mut m);
                    if r {
                        Vec::new()
                    } else {
                        io = None;
                        core.handle(now_ms(), Input::Lost)
                    }
                }
                Output::Ctl { tok, op } => match io.as_mut() {
                    Some(c) => match exec(&mut c.ctl, &dest, op).await {
                        Ok(answer) => {
                            // events that came with the answer
                            let queued = c.ctl.take_queued_events();
                            let mut v = core.handle(now_ms(), Input::Ctl { tok, answer });
                            for e in queued {
                                v.extend(core.handle(now_ms(), Input::CtlEvent(parse_event(&e))));
                            }
                            v
                        }
                        Err(()) => {
                            io = None;
                            core.handle(now_ms(), Input::Lost)
                        }
                    },
                    None => Vec::new(),
                },
                Output::Event(e) => {
                    let _ = events.send(e);
                    Vec::new()
                }
                Output::Closed => {
                    flush(&mut core, &stats);
                    return;
                }
            };
            outs.extend(more);
        }
        flush(&mut core, &stats);
        let deadline = core.next_deadline();
        let (i, c) = match io.as_mut() {
            Some(x) => (Some(&mut x.i2cp), Some(&mut x.ctl)),
            None => (None, None),
        };
        let input = tokio::select! {
            // from a closed channel `None` comes at once, again and again
            a = actions.recv(), if !dropped => {
                dropped = a.is_none();
                // the transport was dropped: close this Destination
                Input::Action(a.unwrap_or(Action::CloseDestination { id: core.id() }))
            },
            m = recv_i2cp(i) => match m {
                Ok(m) => Input::Router(m),
                Err(_) => Input::Lost,
            },
            e = recv_ctl(c) => match e {
                Ok(e) => Input::CtlEvent(parse_event(&e)),
                Err(_) => Input::Lost,
            },
            () = sleep_until_ms(deadline) => Input::Tick,
        };
        if matches!(input, Input::Lost) {
            io = None;
        }
        outs.extend(core.handle(now_ms(), input));
    }
}

fn flush(core: &mut Core, stats: &Mutex<BTreeMap<&'static str, u64>>) {
    let s = core.take_stats();
    if s.is_empty() {
        return;
    }
    if let Ok(mut g) = stats.lock() {
        for (k, v) in s {
            *g.entry(k).or_default() += v;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use inim_transport_api::{DestKeys, ENC_TYPE_X25519, Role, SecretEncKey};
    use zeroize::Zeroizing;

    /// TU17: the transport is dropped while there is no router and something
    /// waits for one: the task of the Destination ends with it. It went round
    /// for ever once, and each time it kept one more action.
    #[tokio::test]
    async fn it_ends_with_the_transport() {
        let nobody = std::path::PathBuf::from("/nonexistent/router");
        let cfg = Arc::new(Config {
            i2cp: nobody.clone(),
            control: nobody,
            session_options: BTreeMap::new(),
        });
        let keys = DestKeys {
            seed: Zeroizing::new([1; 32]),
            crypto: Zeroizing::new([2; 32]),
            padding: [3; 32],
            ls_keys: vec![SecretEncKey {
                enc_type: ENC_TYPE_X25519,
                key: Zeroizing::new([4; 32]),
            }],
        };
        let core = Core::new(7, Role::Lane { n: 1 }, keys, BTreeMap::new());
        let (tx, rx) = mpsc::unbounded_channel();
        let (events, _heard) = mpsc::unbounded_channel();
        let wait = Action::SetAllowlist {
            id: 7,
            version: 1,
            statics: vec![[9; 32]],
        };
        tx.send(wait).expect("sent");
        let task = tokio::spawn(run(core, cfg, rx, events, Arc::default()));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!task.is_finished());
        drop(tx);
        let end = tokio::time::timeout(Duration::from_secs(5), task).await;
        end.expect("it goes on").expect("no panic");
    }
}
