//! `inim-els`: the Encrypted LeaseSet2 of an INIM Destination (ADR-018,
//! Phase 4 WP2). The core builds, encrypts and signs it; the router checks
//! it (F-12) and publishes it.
//!
//! [`build`] applies ADR-018 C-1 … C-3 and ADR-023:
//! - **C-1** inner standard LeaseSet2 signed with the Destination key, flag
//!   "published encrypted", one ECIES-X25519 key (the session's), at most
//!   [`L_MAX`] leases (the latest-ending ones the router offered);
//! - **C-2** blinded for the UTC day of `published` (RedDSA, type 11), both
//!   layers, DH client authorisation; the entries are the authorised
//!   clients, the **self entry** (the LeaseSet key's public half, so the
//!   router can read the inner layer) and **dummies**, in random order, so
//!   that entries + leases are always [`T_BUCKET`] = 82 (F-3: every INIM
//!   LeaseSet is [`LEASESET_LEN`] bytes; App. E item 3). A dummy is the entry
//!   of a random key nobody holds;
//! - **C-3** `published + expires ≤ min(last lease end, next 00:00 UTC)`;
//!   `published` is the caller's and must be newer than the last one
//!   ([`earliest_published`]).
//!
//! [`record`] makes and opens the records of the request box (ADR-024): the
//! outer layer alone, under a slot's key.
//!
//! No I/O; randomness comes from a [`Random`] the caller gives ([`OsRandom`]
//! in production).

pub mod blind;
pub mod layers;
pub mod record;
pub mod reddsa;

use inim_i2cp::LocalKeys;
use inim_i2cp::keys::x25519_public;
use inim_i2cp::ls2::{FLAG_PUBLISHED_ENCRYPTED, leaseset2};
use inim_i2cp::msg::Lease;
use zeroize::Zeroizing;

/// Entries + leases of every INIM Encrypted LeaseSet (one bucket; E-6: the
/// largest T i2pd floodfills flood on the pinned fork).
pub const T_BUCKET: usize = 82;
/// Most leases in an INIM LeaseSet (ADR-023: 82 − 1 − 3 = 78 peers per lane).
pub const L_MAX: usize = 3;
/// Most authorised clients: `T_BUCKET − 1 (self) − L_MAX` (ADR-023: a lane
/// holds 78 peers). Fixed, not dependent on how many leases the router
/// offers at the moment, so a list that was taken once is always taken.
pub const MAX_CLIENTS: usize = T_BUCKET - 1 - L_MAX;
/// Length of every INIM Encrypted LeaseSet2 without its store type byte
/// (`711 + 40·T`, E-6).
pub const LEASESET_LEN: usize = 711 + 40 * T_BUCKET;
/// `expires` when the router offered no lease (no tunnel yet).
pub const NO_LEASE_EXPIRES: u32 = 600;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("more than {max} authorised clients for one LeaseSet (a lane holds 78 peers, ADR-023)")]
    TooManyClients { max: usize },
    #[error("a client key appears twice or equals the self entry")]
    DuplicateClient,
    #[error("bad key: {0}")]
    BadKey(&'static str),
    #[error("'published' is not newer than the last LeaseSet's (ADR-018 C-3)")]
    NotNewer,
    #[error("no time left before the leases end or 00:00 UTC")]
    NoTime,
    #[error("LeaseSet too large")]
    TooLarge,
    #[error("malformed: {0}")]
    Malformed(&'static str),
    #[error("unsupported: {0}")]
    Unsupported(&'static str),
    #[error("this client is not authorised")]
    NotAuthorised,
    #[error("randomness unavailable")]
    Rng,
}

/// A source of random bytes.
pub trait Random {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), Error>;
}

/// The operating system's randomness.
#[derive(Debug, Default, Clone, Copy)]
pub struct OsRandom;

impl Random for OsRandom {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), Error> {
        getrandom::fill(out).map_err(|_| Error::Rng)
    }
}

/// What [`build`] needs.
#[derive(Debug, Clone, Copy)]
pub struct Input<'a> {
    pub keys: &'a LocalKeys,
    /// The session's ECIES-X25519 private key (handed to the router in
    /// CreateLeaseSet2; its public half is in the inner LeaseSet2 and is the
    /// self entry).
    pub ls_private: &'a [u8; 32],
    /// The leases of the router's last RequestVariableLeaseSet.
    pub leases: &'a [Lease],
    /// The authorised clients' X25519 public keys (the self entry is added).
    pub clients: &'a [[u8; 32]],
    /// Seconds since the epoch; its UTC day is the blinding day.
    pub published: u32,
    /// The last `published` handed to the router for this Destination.
    pub last_published: Option<u32>,
}

/// A built Encrypted LeaseSet2.
#[derive(Debug, Clone)]
pub struct Built {
    /// Store type 5 ‖ the LeaseSet ([`LEASESET_LEN`] + 1 bytes).
    pub leaseset: Vec<u8>,
    pub store_hash: [u8; 32],
    pub published: u32,
    pub expires: u16,
    pub leases: usize,
    pub dummies: usize,
}

impl Built {
    /// The body of CreateLeaseSet2 after the session id: the LeaseSet, then
    /// the session's X25519 private key (the router decrypts New Sessions
    /// and the self entry with it). Secret.
    pub fn create_leaseset2_body(&self, ls_private: &[u8; 32]) -> Zeroizing<Vec<u8>> {
        let mut v = Zeroizing::new(Vec::with_capacity(self.leaseset.len() + 37));
        v.extend_from_slice(&self.leaseset);
        v.push(1);
        v.extend_from_slice(&4u16.to_be_bytes());
        v.extend_from_slice(&32u16.to_be_bytes());
        v.extend_from_slice(ls_private);
        v
    }
}

/// The earliest `published` allowed after `last` (ADR-018 C-3: strictly
/// newer; the router may ask twice within one second, the core then waits).
pub fn earliest_published(last: Option<u32>) -> u32 {
    last.map_or(0, |l| l.saturating_add(1))
}

/// The leases an INIM LeaseSet lists: the [`L_MAX`] latest-ending ones of
/// the router's offer, in the router's order.
pub fn select_leases(offered: &[Lease]) -> Vec<Lease> {
    let mut idx: Vec<usize> = (0..offered.len()).collect();
    idx.sort_by(|&a, &b| offered[b].end_ms.cmp(&offered[a].end_ms).then(a.cmp(&b)));
    idx.truncate(L_MAX);
    idx.sort_unstable();
    idx.into_iter().map(|i| offered[i]).collect()
}

/// `expires` by ADR-018 C-3 for `published` and the selected leases.
pub fn expires_for(published: u32, leases: &[Lease]) -> Result<u16, Error> {
    let midnight = blind::next_midnight(published);
    let until = match leases.iter().map(|l| l.end_ms / 1000).max() {
        Some(end) => end.min(midnight),
        None => (u64::from(published) + u64::from(NO_LEASE_EXPIRES)).min(midnight),
    };
    if until <= u64::from(published) {
        return Err(Error::NoTime);
    }
    Ok((until - u64::from(published)).min(u64::from(u16::MAX)) as u16)
}

fn below(rng: &mut dyn Random, n: usize) -> Result<usize, Error> {
    // uniform in 0..n by rejection (n ≤ 82)
    let n32 = n as u32;
    let zone = u32::MAX - u32::MAX % n32;
    loop {
        let mut b = [0u8; 4];
        rng.fill(&mut b)?;
        let v = u32::from_le_bytes(b);
        if v < zone {
            return Ok((v % n32) as usize);
        }
    }
}

/// The client keys of the LeaseSet in their published order: the clients,
/// the self entry and the dummies up to `T_BUCKET − leases`, shuffled.
pub fn entries(
    clients: &[[u8; 32]],
    self_pub: &[u8; 32],
    leases: usize,
    rng: &mut dyn Random,
) -> Result<Vec<[u8; 32]>, Error> {
    if clients.len() > MAX_CLIENTS {
        return Err(Error::TooManyClients { max: MAX_CLIENTS });
    }
    let capacity = T_BUCKET - leases.min(L_MAX);
    let mut all: Vec<[u8; 32]> = Vec::with_capacity(capacity);
    for c in clients.iter().chain(std::iter::once(self_pub)) {
        if c[31] & 0x80 != 0 {
            return Err(Error::BadKey(
                "X25519 key with the top bit set (i2pd refuses it)",
            ));
        }
        if all.contains(c) {
            return Err(Error::DuplicateClient);
        }
        all.push(*c);
    }
    while all.len() < capacity {
        let mut d = [0u8; 32];
        rng.fill(&mut d)?;
        d[31] &= 0x7f; // a valid X25519 key for i2pd, like every real entry
        all.push(d);
    }
    for i in (1..all.len()).rev() {
        let j = below(rng, i + 1)?;
        all.swap(i, j);
    }
    Ok(all)
}

/// Builds the Encrypted LeaseSet2 (ADR-018 C-1 … C-3, F-3).
pub fn build(input: &Input<'_>, rng: &mut dyn Random) -> Result<Built, Error> {
    if input.published < earliest_published(input.last_published) {
        return Err(Error::NotNewer);
    }
    let leases = select_leases(input.leases);
    let expires = expires_for(input.published, &leases)?;
    let ls_public = x25519_public(input.ls_private);
    let inner = leaseset2(
        input.keys,
        &ls_public,
        &leases,
        input.published,
        expires,
        FLAG_PUBLISHED_ENCRYPTED,
    );
    let list = entries(input.clients, &ls_public, leases.len(), rng)?;
    let sealed = layers::seal(input.keys, input.published, expires, &inner, &list, rng)?;
    debug_assert_eq!(sealed.leaseset.len(), LEASESET_LEN + 1);
    Ok(Built {
        leaseset: sealed.leaseset,
        store_hash: sealed.store_hash,
        published: input.published,
        expires,
        leases: leases.len(),
        dummies: list.len() - input.clients.len() - 1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A deterministic byte stream for tests.
    pub(crate) struct Counter(u8);
    impl Random for Counter {
        fn fill(&mut self, out: &mut [u8]) -> Result<(), Error> {
            for b in out {
                *b = self.0;
                self.0 = self.0.wrapping_add(1);
            }
            Ok(())
        }
    }

    fn keys() -> LocalKeys {
        LocalKeys::from_parts(&[3; 32], &[4; 32], &[5; 32])
    }

    fn lease(end_s: u64, tid: u32) -> Lease {
        Lease {
            gateway: [tid as u8; 32],
            tunnel_id: tid,
            end_ms: end_s * 1000 + 123,
        }
    }

    fn client(i: u8) -> ([u8; 32], [u8; 32]) {
        let mut p = [0xa5; 32];
        p[1] = i;
        (p, x25519_public(&p))
    }

    const NOW: u32 = 1_893_400_000; // 2029-12-31 08:26:40 UTC

    #[test]
    fn size_is_one_bucket_whatever_the_counts() {
        let k = keys();
        let ls = [7u8; 32];
        for nl in 0..=5usize {
            for nc in [0usize, 1, 10, MAX_CLIENTS] {
                let leases: Vec<Lease> = (0..nl)
                    .map(|i| lease(u64::from(NOW) + 500 + i as u64, i as u32))
                    .collect();
                let clients: Vec<[u8; 32]> = (0..nc).map(|i| client(i as u8 + 1).1).collect();
                let b = build(
                    &Input {
                        keys: &k,
                        ls_private: &ls,
                        leases: &leases,
                        clients: &clients,
                        published: NOW,
                        last_published: None,
                    },
                    &mut Counter(0),
                )
                .expect("build");
                assert_eq!(
                    b.leaseset.len(),
                    LEASESET_LEN + 1,
                    "leases {nl} clients {nc}"
                );
                assert_eq!(b.leases, nl.min(L_MAX));
                assert_eq!(b.dummies + nc + 1 + b.leases, T_BUCKET);
            }
        }
        assert_eq!(LEASESET_LEN, 3991);
    }

    #[test]
    fn every_client_and_the_self_entry_open_it_nobody_else() {
        let k = keys();
        let ls = [7u8; 32];
        let cs: Vec<([u8; 32], [u8; 32])> = (1..=5).map(client).collect();
        let clients: Vec<[u8; 32]> = cs.iter().map(|c| c.1).collect();
        let leases = [
            lease(u64::from(NOW) + 600, 1),
            lease(u64::from(NOW) + 640, 2),
        ];
        let b = build(
            &Input {
                keys: &k,
                ls_private: &ls,
                leases: &leases,
                clients: &clients,
                published: NOW,
                last_published: Some(NOW - 1),
            },
            &mut OsRandom,
        )
        .expect("build");
        let a = k.destination().signing_key();
        let want = leaseset2(
            &k,
            &x25519_public(&ls),
            &leases,
            NOW,
            640,
            FLAG_PUBLISHED_ENCRYPTED,
        );
        for (p, _) in &cs {
            let o = layers::open(&b.leaseset, &a, p).expect("client opens");
            assert_eq!(o.inner, want);
            assert_eq!(
                (o.published, o.expires, o.entries),
                (NOW, 640, T_BUCKET - 2)
            );
        }
        assert_eq!(
            layers::open(&b.leaseset, &a, &ls).expect("self").inner,
            want
        );
        assert_eq!(
            layers::open(&b.leaseset, &a, &client(99).0),
            Err(Error::NotAuthorised)
        );
        let other = LocalKeys::from_parts(&[6; 32], &[4; 32], &[5; 32]);
        assert!(layers::open(&b.leaseset, &other.destination().signing_key(), &cs[0].0).is_err());
        let mut t = b.leaseset.clone();
        t[100] ^= 1;
        assert!(
            layers::open(&t, &a, &cs[0].0).is_err(),
            "signature covers the ciphertext"
        );
    }

    #[test]
    fn c3_rules() {
        let k = keys();
        let ls = [7u8; 32];
        let mk = |published, last, leases: &[Lease]| {
            build(
                &Input {
                    keys: &k,
                    ls_private: &ls,
                    leases,
                    clients: &[],
                    published,
                    last_published: last,
                },
                &mut Counter(0),
            )
        };
        assert_eq!(mk(NOW, Some(NOW), &[]).err(), Some(Error::NotNewer));
        assert_eq!(mk(NOW - 1, Some(NOW), &[]).err(), Some(Error::NotNewer));
        assert!(mk(NOW + 1, Some(NOW), &[]).is_ok());
        // no lease: 600 s, capped at midnight
        assert_eq!(mk(NOW, None, &[]).expect("ok").expires, 600);
        let late = 1_893_455_900; // 23:58:20 UTC
        assert_eq!(mk(late, None, &[]).expect("ok").expires, 100);
        // leases: the last end, capped at midnight
        assert_eq!(
            mk(
                NOW,
                None,
                &[
                    lease(u64::from(NOW) + 300, 1),
                    lease(u64::from(NOW) + 500, 2)
                ]
            )
            .expect("ok")
            .expires,
            500
        );
        assert_eq!(
            mk(late, None, &[lease(u64::from(late) + 600, 1)])
                .expect("ok")
                .expires,
            100
        );
        assert_eq!(
            mk(NOW, None, &[lease(u64::from(NOW) - 1, 1)]).err(),
            Some(Error::NoTime)
        );
        // the latest-ending L_MAX leases, in the router's order
        let offered: Vec<Lease> = [500u64, 900, 100, 800, 700]
            .iter()
            .enumerate()
            .map(|(i, &d)| lease(u64::from(NOW) + d, i as u32))
            .collect();
        let tids: Vec<u32> = select_leases(&offered)
            .iter()
            .map(|l| l.tunnel_id)
            .collect();
        assert_eq!(tids, vec![1, 3, 4]);
    }

    #[test]
    fn client_list_limits() {
        let me = client(200).1;
        let many: Vec<[u8; 32]> = (0..=MAX_CLIENTS).map(|i| client(i as u8 + 1).1).collect();
        for leases in 0..=L_MAX {
            assert_eq!(
                entries(&many, &me, leases, &mut Counter(0)).err(),
                Some(Error::TooManyClients { max: MAX_CLIENTS }),
                "79 refused with {leases} leases: the cap does not follow the router's offer"
            );
            assert_eq!(
                entries(&many[..MAX_CLIENTS], &me, leases, &mut Counter(0))
                    .expect("78 fit")
                    .len(),
                T_BUCKET - leases
            );
        }
        let c = client(1).1;
        assert_eq!(
            entries(&[c, c], &me, 1, &mut Counter(0)).err(),
            Some(Error::DuplicateClient)
        );
        assert_eq!(
            entries(&[me], &me, 1, &mut Counter(0)).err(),
            Some(Error::DuplicateClient)
        );
        let mut bad = c;
        bad[31] |= 0x80;
        assert!(entries(&[bad], &me, 1, &mut Counter(0)).is_err());
        // dummies are valid keys for i2pd; the order is shuffled
        let e = entries(&[c], &me, 1, &mut OsRandom).expect("ok");
        assert!(e.iter().all(|k| k[31] & 0x80 == 0));
        assert!(e.contains(&c) && e.contains(&me));
        let positions: std::collections::BTreeSet<usize> = (0..20)
            .map(|_| {
                entries(&[c], &me, 1, &mut OsRandom)
                    .expect("ok")
                    .iter()
                    .position(|k| *k == me)
                    .unwrap_or(0)
            })
            .collect();
        assert!(positions.len() > 1, "the self entry has no fixed place");
    }

    #[test]
    fn create_leaseset2_body_layout() {
        let k = keys();
        let ls = [7u8; 32];
        let b = build(
            &Input {
                keys: &k,
                ls_private: &ls,
                leases: &[],
                clients: &[],
                published: NOW,
                last_published: None,
            },
            &mut Counter(0),
        )
        .expect("build");
        let body = b.create_leaseset2_body(&ls);
        assert_eq!(body[0], 5);
        assert_eq!(&body[body.len() - 37..body.len() - 32], &[1, 0, 4, 0, 32]);
        assert_eq!(&body[body.len() - 32..], &ls);
        assert_eq!(
            b.store_hash,
            blind::store_hash(&b.leaseset[3..35].try_into().expect("32"))
        );
    }
}
