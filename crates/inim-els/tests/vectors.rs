//! Byte vectors of i2pd's own Encrypted LeaseSet2 code (the fork's
//! libi2pd.a through `cxx/els-check.cpp`), made by
//! `vectors/gen-els-vectors.sh`: blinding for three days, and two whole
//! LeaseSets of one bucket (T = 82) built from the same keys, entries,
//! leases, time and random bytes. The stand job repeats this with fresh keys
//! (`tests/live.rs`).

mod common;

#[test]
fn i2pd_vectors() {
    common::check(include_str!("vectors/els-i2pd.txt"));
}
