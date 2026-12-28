//! What the user says of transit: whether the router of this profile relays
//! other people's traffic, and how much of it (spec §7.7; Phase 5 patch P5.6).
//!
//! `<profile>/transit.cbor` lies outside the encrypted database, since the
//! router starts before the profile is unlocked: out of the database it would
//! relay by the default until somebody unlocks, against what the user said.
//! It is no secret. Anybody can see of a router whether it relays (the mark
//! `G` of its RouterInfo).
//!
//! No file: nobody has said anything, and it is as the platform has it
//! ([`TransitSection::defaults_for`]). A file that is there and cannot be
//! read: what the user chose is not known, so nothing is relayed.

use std::fs;
use std::io::{ErrorKind, Read};
use std::path::Path;

use inim_cbor::Value;
use sha2::{Digest, Sha256};

use crate::core::PlatformKind;
use crate::info::TransitSection;
use crate::profile::write_atomic;
use crate::{CoreError, Result};

const TYPE: &str = "inim-transit";
const VERSION: u64 = 1;
/// A file of this module has less than half of it.
const FILE_MAX: u64 = 256;

/// The router relays up to this share of its bandwidth.
pub const SHARE_MAX: u8 = 100;
/// How many tunnels of others it may take. The router makes 2 of a smaller
/// number when it starts with it, though it takes 1 while it runs.
pub const TUNNELS_MIN: u32 = 2;
pub const TUNNELS_MAX: u32 = 100_000;

/// What is to hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    pub enabled: bool,
    pub share: u8,
    /// `None`: as the router has it, until somebody sets it.
    pub max_tunnels: Option<u32>,
}

/// Where it is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Nobody has said anything.
    Default,
    User,
    /// The file cannot be read: off.
    Unreadable,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Default => "default",
            Source::User => "user",
            Source::Unreadable => "unreadable",
        }
    }
}

impl Policy {
    pub fn default_for(p: PlatformKind) -> Policy {
        let d = TransitSection::defaults_for(p);
        Policy {
            enabled: d.enabled,
            share: d.share_percent,
            max_tunnels: None,
        }
    }

    /// Whether anything at all is relayed: with a share of 0 the router
    /// refuses every request, as when it is switched off.
    pub fn relays(&self) -> bool {
        self.enabled && self.share > 0
    }

    pub fn is_valid(&self) -> bool {
        self.share <= SHARE_MAX
            && (self.max_tunnels).is_none_or(|n| (TUNNELS_MIN..=TUNNELS_MAX).contains(&n))
    }

    fn fields(&self) -> Vec<(&'static str, Value)> {
        let mut m = vec![
            ("t", Value::text(TYPE)),
            ("v", Value::Uint(VERSION)),
            ("on", Value::Bool(self.enabled)),
            ("share", Value::Uint(self.share.into())),
        ];
        if let Some(n) = self.max_tunnels {
            m.push(("max", Value::Uint(n.into())));
        }
        m
    }

    /// The first bytes of the hash of everything else: a file with one byte
    /// changed could be a good one that says something else.
    fn sum(&self) -> Result<Vec<u8>> {
        let b = inim_cbor::encode(&Value::map(self.fields())).map_err(cbor)?;
        Ok(Sha256::digest(b)[..8].to_vec())
    }

    fn to_bytes(self) -> Result<Vec<u8>> {
        let mut m = self.fields();
        m.push(("h", Value::bytes(self.sum()?)));
        inim_cbor::encode(&Value::map(m)).map_err(cbor)
    }

    fn from_bytes(b: &[u8]) -> Option<Policy> {
        let v = inim_cbor::decode(b).ok()?;
        let u = |k: &str| v.get(k).and_then(Value::as_uint);
        let p = Policy {
            enabled: v.get("on").and_then(Value::as_bool)?,
            share: u("share")?.try_into().ok()?,
            max_tunnels: match v.get("max") {
                Some(n) => Some(n.as_uint()?.try_into().ok()?),
                None => None,
            },
        };
        // the type, the version, the sum, and nothing that is not known
        (p.is_valid() && p.to_bytes().is_ok_and(|same| same == b)).then_some(p)
    }
}

fn cbor(e: impl std::fmt::Display) -> CoreError {
    CoreError::Internal(format!("cbor: {e}"))
}

/// What the profile says.
pub fn load(path: &Path, platform: PlatformKind) -> (Policy, Source) {
    let default = Policy::default_for(platform);
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return (default, Source::Default),
        // (nothing but a file: a pipe would never end)
        Ok(m) if m.is_file() => {
            let mut b = Vec::new();
            let read = fs::File::open(path).and_then(|f| f.take(FILE_MAX).read_to_end(&mut b));
            if read.is_ok()
                && let Some(p) = Policy::from_bytes(&b)
            {
                return (p, Source::User);
            }
        }
        _ => {}
    }
    let off = Policy {
        enabled: false,
        ..default
    };
    (off, Source::Unreadable)
}

/// Keeps it, in place of whatever was there.
pub fn save(path: &Path, p: &Policy) -> Result<()> {
    if !p.is_valid() {
        return Err(CoreError::InvalidArgument("transit policy".into()));
    }
    if fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
        // an empty one makes way; of anything else the rename says so
        let _ = fs::remove_dir(path);
    }
    write_atomic(path, &p.to_bytes()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    const HEADLESS: PlatformKind = PlatformKind::Headless;

    fn some() -> [Policy; 4] {
        let p = |enabled, share, max_tunnels| Policy {
            enabled,
            share,
            max_tunnels,
        };
        [
            p(true, 20, Some(300)),
            p(false, 50, None),
            p(true, 0, Some(TUNNELS_MIN)),
            p(true, 100, Some(TUNNELS_MAX)),
        ]
    }

    #[test]
    fn kept_and_read_again() {
        let d = tempfile::tempdir().expect("dir");
        let f = d.path().join("transit.cbor");
        assert_eq!(
            load(&f, HEADLESS),
            (Policy::default_for(HEADLESS), Source::Default)
        );
        assert!(Policy::default_for(HEADLESS).relays());
        assert!(!Policy::default_for(PlatformKind::Android).relays());
        for p in some() {
            save(&f, &p).expect("save");
            assert_eq!(load(&f, HEADLESS), (p, Source::User));
            assert_eq!(load(&f, PlatformKind::Android), (p, Source::User));
            let mode = fs::metadata(&f).expect("file").permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
            assert_eq!(fs::read_dir(d.path()).expect("dir").count(), 1);
        }
        for (share, n) in [(101, None), (5, Some(0)), (5, Some(1)), (5, Some(100_001))] {
            let p = Policy {
                enabled: true,
                share,
                max_tunnels: n,
            };
            assert!(save(&f, &p).is_err(), "{p:?}");
            assert_eq!(load(&f, HEADLESS), (some()[3], Source::User));
        }
    }

    /// GT5: whatever is wrong with the file, nothing is relayed.
    #[test]
    fn what_cannot_be_read_is_off() {
        let d = tempfile::tempdir().expect("dir");
        let f = d.path().join("transit.cbor");
        let off = |why: &str| {
            let (p, from) = load(&f, HEADLESS);
            assert_eq!((p.relays(), from), (false, Source::Unreadable), "{why}");
        };
        for p in some() {
            let whole = p.to_bytes().expect("bytes");
            for n in 0..whole.len() {
                fs::write(&f, &whole[..n]).expect("write");
                off(&format!("the first {n} bytes"));
                for by in [0x01, 0x80, 0xff] {
                    let mut b = whole.clone();
                    b[n] ^= by;
                    fs::write(&f, &b).expect("write");
                    off(&format!("byte {n} changed by {by:#x}"));
                }
            }
            fs::write(&f, [whole.as_slice(), &[0]].concat()).expect("write");
            off("one byte more");
        }
        // of a later version, with a sum that is right
        let mut m = some()[0].fields();
        m[1] = ("v", Value::Uint(VERSION + 1));
        let sum = Sha256::digest(inim_cbor::encode(&Value::map(m.clone())).expect("cbor"));
        m.push(("h", Value::bytes(sum[..8].to_vec())));
        fs::write(&f, inim_cbor::encode(&Value::map(m)).expect("cbor")).expect("write");
        off("a later version");
        // something else in its place; a new setting takes the place again
        fs::remove_file(&f).expect("remove");
        fs::create_dir(&f).expect("dir");
        off("a directory");
        save(&f, &some()[0]).expect("save");
        assert_eq!(load(&f, HEADLESS), (some()[0], Source::User));
        fs::remove_file(&f).expect("remove");
        std::os::unix::fs::symlink("/dev/zero", &f).expect("link");
        off("a link");
        save(&f, &some()[1]).expect("save");
        assert_eq!(load(&f, HEADLESS), (some()[1], Source::User));
        // a directory that is not empty stays, and it is said
        fs::remove_file(&f).expect("remove");
        fs::create_dir_all(f.join("x")).expect("dir");
        assert!(save(&f, &some()[0]).is_err());
        off("a directory with something in it");
    }
}
