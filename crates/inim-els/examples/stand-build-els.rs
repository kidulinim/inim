//! `stand-build-els`: INIM's Encrypted LeaseSet2 builder on the E-1 stand
//! (ADR-018 C-7). Same arguments and output as `e1-keyhelper build-els` in DH
//! mode, so `e1-run.sh` runs the ADR-018 stand modes with it when
//! `E1_ELS_BUILDER` names this binary:
//!
//! ```text
//! stand-build-els build-els <keys-file> <ls-priv-hex32> <leases-hex|-> <auth-pubs-b64,...|-> [dh]
//! ```
//! prints the hex of `CreateLeaseSet2` after the session id: store type 5,
//! the LeaseSet, then the session's private key (secret; the probe pipes it
//! to the router). `published` is the current second; the probe keeps it
//! strictly increasing (ADR-018 C-3). When `INIM_ELS_LOG` names a file, one
//! line per LeaseSet is appended with public facts only:
//! `published <p> store_hash <b32> bytes <n> leases <l> clients <c> dummies <d>`
//! (`p4-stand.sh` matches them against the router's F-12 accept lines).
//! Test tool: never part of a release.

use std::io::Write;
use std::process::ExitCode;

use inim_els::{Input, OsRandom, build};
use inim_i2cp::LocalKeys;
use inim_i2cp::base::{b32_encode, b64_decode};
use inim_i2cp::msg::Lease;
use zeroize::Zeroizing;

fn fail(msg: &str) -> ExitCode {
    eprintln!("stand-build-els: {msg}");
    ExitCode::from(1)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 6
        || args.len() > 7
        || args[1] != "build-els"
        || args.get(6).is_some_and(|m| m != "dh")
    {
        return fail(
            "usage: build-els <keys-file> <ls-priv-hex32> <leases-hex|-> <auth-pubs-b64,...|-> [dh]",
        );
    }
    let Ok(file) = std::fs::read(&args[2]).map(Zeroizing::new) else {
        return fail("cannot read the keys file");
    };
    let Ok(keys) = LocalKeys::from_i2pd_keys(&file) else {
        return fail("bad keys file");
    };
    let Some(ls_private) = hex::decode(&args[3])
        .ok()
        .and_then(|v| <[u8; 32]>::try_from(v).ok())
        .map(Zeroizing::new)
    else {
        return fail("ls-priv must be 32 bytes hex");
    };
    let leases: Vec<Lease> = if args[4] == "-" {
        Vec::new()
    } else {
        match hex::decode(&args[4]) {
            Ok(b) if b.len() % 44 == 0 => {
                match b.chunks(44).map(Lease::parse).collect::<Result<_, _>>() {
                    Ok(l) => l,
                    Err(_) => return fail("bad lease"),
                }
            }
            _ => return fail("leases must be n*44 bytes hex"),
        }
    };
    let mut clients = Vec::new();
    if args[5] != "-" {
        for s in args[5].split(',').filter(|s| !s.is_empty()) {
            match b64_decode(s)
                .ok()
                .and_then(|v| <[u8; 32]>::try_from(v).ok())
            {
                Some(k) => clients.push(k),
                None => return fail("bad auth pub"),
            }
        }
    }
    let published = match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => u32::try_from(d.as_secs()).unwrap_or(u32::MAX),
        Err(_) => return fail("clock before 1970"),
    };
    let input = Input {
        keys: &keys,
        ls_private: &ls_private,
        leases: &leases,
        clients: &clients,
        published,
        last_published: None,
    };
    let built = match build(&input, &mut OsRandom) {
        Ok(b) => b,
        Err(e) => return fail(&e.to_string()),
    };
    if let Ok(path) = std::env::var("INIM_ELS_LOG") {
        let line = format!(
            "published {} store_hash {} bytes {} leases {} clients {} dummies {}\n",
            built.published,
            b32_encode(&built.store_hash),
            built.leaseset.len() - 1,
            built.leases,
            clients.len(),
            built.dummies
        );
        let ok = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut f| f.write_all(line.as_bytes()));
        if ok.is_err() {
            return fail("cannot append to INIM_ELS_LOG");
        }
    }
    let body = built.create_leaseset2_body(&ls_private);
    let out = Zeroizing::new(hex::encode(&body[..]));
    println!("{}", *out);
    ExitCode::SUCCESS
}
