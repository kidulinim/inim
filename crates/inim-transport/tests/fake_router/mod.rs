//! The fork's control channel with a network database behind it and nothing
//! else, for tests without a router: `hello`, `netdb.put` and `netdb.get` as
//! `docs/plans/f13-netdb.md` has them. Two floodfills of each kind keep the
//! LeaseSet with the largest `published` under a key, as the real ones do.
//! Used by `tests/netdb.rs` (rows NB) and, through `#[path]`, by
//! `crates/inimd/tests/box_rpc.rs` (rows NU10 … NU12).
#![allow(dead_code)]

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use inim_cbor::{Key, Map, Value};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::time::Instant;

/// What the router does with one operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// Carries it out.
    Do,
    /// Carries nothing out and ends so.
    End(&'static str),
    /// `ok` false.
    Refuse(&'static str),
    /// Never answers.
    Silence,
    /// Answers for this many keys, then the connection ends.
    BreakAfter(usize),
    /// Answers for this many keys, then a frame that is none.
    GarbageAfter(usize),
    /// The answers of a router that is not right: a part for a key nobody
    /// asked for, one key twice (the second time with nothing), one not at
    /// all.
    Muddle,
}

/// One operation as it came.
#[derive(Debug, Clone)]
pub struct Op {
    pub at: Instant,
    pub name: String,
    /// `netdb.get`: the keys; `netdb.put`: the key of the record.
    pub keys: Vec<[u8; 32]>,
    pub record: Vec<u8>,
    pub day: u64,
    pub kind: String,
    pub floodfills: u64,
}

type Shelf = BTreeMap<(String, [u8; 32]), Vec<Vec<u8>>>;

#[derive(Debug, Default)]
pub struct Shared {
    pub ops: Vec<Op>,
    /// What to do with the next ones; then always [`Act::Do`].
    pub script: VecDeque<Act>,
    /// How long each takes.
    pub delay: Duration,
    /// (kind, key) → the copies the floodfills hold.
    pub shelf: Shelf,
}

/// The router: gone, its connections too, when dropped.
pub struct FakeRouter {
    pub path: PathBuf,
    pub shared: Arc<Mutex<Shared>>,
    /// Connections at the moment, and the most there were.
    pub open: Arc<AtomicUsize>,
    pub most: Arc<AtomicUsize>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for FakeRouter {
    fn drop(&mut self) {
        self.task.abort();
        let _ = std::fs::remove_file(&self.path);
    }
}

fn published(r: &[u8]) -> u32 {
    u32::from_be_bytes([r[34], r[35], r[36], r[37]])
}

/// The key a type-5 LeaseSet (without its type) is kept under.
pub fn key_of(record: &[u8]) -> [u8; 32] {
    Sha256::digest(&record[..34]).into()
}

impl FakeRouter {
    /// Listens on `path` (in the current tokio runtime).
    pub fn start(path: &Path) -> FakeRouter {
        let shared = Arc::new(Mutex::new(Shared::default()));
        Self::with(path, shared)
    }

    /// The same floodfills behind another socket.
    pub fn with(path: &Path, shared: Arc<Mutex<Shared>>) -> FakeRouter {
        let _ = std::fs::remove_file(path);
        let listener = UnixListener::bind(path).expect("bind");
        let (open, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let task = {
            let (shared, open, most) = (shared.clone(), open.clone(), most.clone());
            tokio::spawn(async move {
                // the connections end with this task
                let mut set = tokio::task::JoinSet::new();
                while let Ok((s, _)) = listener.accept().await {
                    let (shared, open, most) = (shared.clone(), open.clone(), most.clone());
                    set.spawn(async move {
                        let n = open.fetch_add(1, Ordering::SeqCst) + 1;
                        most.fetch_max(n, Ordering::SeqCst);
                        let _left = Leave(open);
                        let _ = connection(s, shared).await;
                    });
                }
            })
        };
        FakeRouter {
            path: path.to_owned(),
            shared,
            open,
            most,
            task,
        }
    }

    pub fn script(&self, acts: impl IntoIterator<Item = Act>) {
        self.shared.lock().expect("lock").script.extend(acts);
    }

    pub fn delay(&self, d: Duration) {
        self.shared.lock().expect("lock").delay = d;
    }

    pub fn ops(&self) -> Vec<Op> {
        self.shared.lock().expect("lock").ops.clone()
    }

    /// Puts a LeaseSet on a floodfill beside what is there.
    pub fn add(&self, kind: &str, key: [u8; 32], copy: Vec<u8>) {
        let mut g = self.shared.lock().expect("lock");
        g.shelf.entry((kind.into(), key)).or_default().push(copy);
    }
}

struct Leave(Arc<AtomicUsize>);

impl Drop for Leave {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

async fn read(s: &mut UnixStream) -> std::io::Result<Map> {
    let mut h = [0u8; 4];
    s.read_exact(&mut h).await?;
    let mut b = vec![0u8; u32::from_be_bytes(h) as usize];
    s.read_exact(&mut b).await?;
    match inim_cbor::decode(&b) {
        Ok(Value::Map(m)) => Ok(m),
        other => panic!("not a request: {other:?}"),
    }
}

async fn write(s: &mut UnixStream, v: &Value) -> std::io::Result<()> {
    let b = inim_cbor::encode(v).expect("cbor");
    s.write_all(&(b.len() as u32).to_be_bytes()).await?;
    s.write_all(&b).await
}

fn text(m: &Map, k: &str) -> String {
    m.get(&Key::from(k))
        .and_then(Value::as_text)
        .unwrap_or_default()
        .to_owned()
}

fn uint(m: &Map, k: &str) -> u64 {
    m.get(&Key::from(k))
        .and_then(Value::as_uint)
        .unwrap_or_default()
}

fn part(id: u64, key: &[u8; 32], copies: &[Vec<u8>]) -> Value {
    Value::map([
        ("t", Value::text("part")),
        ("id", Value::Uint(id)),
        ("key", Value::bytes(key.to_vec())),
        (
            "copies",
            Value::Array(copies.iter().map(|c| Value::bytes(c.clone())).collect()),
        ),
        ("asked", Value::Uint(2)),
        (
            "none",
            Value::Uint(2u64.saturating_sub(copies.len() as u64)),
        ),
    ])
}

async fn connection(mut s: UnixStream, shared: Arc<Mutex<Shared>>) -> std::io::Result<()> {
    read(&mut s).await?;
    let ops = ["hello", "netdb.get", "netdb.put"];
    let hello = Value::map([
        ("t", Value::text("hello")),
        ("v", Value::Uint(1)),
        ("impl", Value::text("fake")),
        ("ver", Value::text("0")),
        (
            "ops",
            Value::Array(ops.iter().map(|o| Value::text(*o)).collect()),
        ),
    ]);
    write(&mut s, &hello).await?;
    loop {
        let m = read(&mut s).await?;
        let id = uint(&m, "id");
        let record = m
            .get(&Key::from("record"))
            .and_then(Value::as_bytes)
            .unwrap_or_default()
            .to_vec();
        let keys: Vec<[u8; 32]> = match m.get(&Key::from("keys")).and_then(Value::as_array) {
            Some(a) => a
                .iter()
                .filter_map(|k| k.as_bytes().and_then(|b| b.try_into().ok()))
                .collect(),
            None if record.len() >= 108 => vec![key_of(&record)],
            None => vec![],
        };
        let op = Op {
            at: Instant::now(),
            name: text(&m, "op"),
            keys,
            record,
            day: uint(&m, "day"),
            kind: text(&m, "kind"),
            floodfills: uint(&m, "floodfills"),
        };
        let (act, delay) = {
            let mut g = shared.lock().expect("lock");
            g.ops.push(op.clone());
            (g.script.pop_front().unwrap_or(Act::Do), g.delay)
        };
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        let res = |ok: bool, more: Vec<(&'static str, Value)>| {
            let mut v = vec![
                ("t", Value::text("res")),
                ("id", Value::Uint(id)),
                ("ok", Value::Bool(ok)),
            ];
            v.extend(more);
            Value::map(v)
        };
        let put = op.name == "netdb.put";
        match act {
            // until the other side has enough
            Act::Silence => {
                read(&mut s).await?;
            }
            Act::Refuse(e) => {
                write(&mut s, &res(false, vec![("err", Value::text(e))])).await?;
                continue;
            }
            Act::End(e) => {
                let mut v = vec![("end", Value::text(e))];
                if put {
                    v.push(("sent", Value::Uint(0)));
                }
                write(&mut s, &res(true, v)).await?;
                continue;
            }
            _ => {}
        }
        if put {
            if !matches!(act, Act::Do) {
                return Ok(());
            }
            {
                let mut g = shared.lock().expect("lock");
                let at = g.shelf.entry((op.kind.clone(), op.keys[0])).or_default();
                if at.iter().all(|r| published(r) < published(&op.record)) {
                    *at = vec![op.record.clone()];
                }
            }
            let v = vec![
                ("sent", Value::Uint(op.floodfills.min(2))),
                ("end", Value::text("done")),
            ];
            write(&mut s, &res(true, v)).await?;
            continue;
        }
        // the last key first: in any order
        let answers: Vec<([u8; 32], Vec<Vec<u8>>)> = {
            let g = shared.lock().expect("lock");
            op.keys
                .iter()
                .rev()
                .map(|k| {
                    let c = g.shelf.get(&(op.kind.clone(), *k));
                    (*k, c.cloned().unwrap_or_default())
                })
                .collect()
        };
        match act {
            Act::BreakAfter(n) | Act::GarbageAfter(n) => {
                for (k, c) in answers.iter().take(n) {
                    write(&mut s, &part(id, k, c)).await?;
                }
                if matches!(act, Act::GarbageAfter(_)) {
                    s.write_all(&[0, 0, 0, 3, 0xff, 0xff, 0xff]).await?;
                    read(&mut s).await?;
                }
                return Ok(());
            }
            Act::Muddle => {
                write(&mut s, &part(id, &[0xee; 32], &[])).await?;
                for (k, c) in answers.iter().skip(1) {
                    write(&mut s, &part(id, k, c)).await?;
                    write(&mut s, &part(id, k, &[])).await?;
                }
            }
            _ => {
                for (k, c) in &answers {
                    write(&mut s, &part(id, k, c)).await?;
                }
            }
        }
        write(&mut s, &res(true, vec![("end", Value::text("done"))])).await?;
    }
}
