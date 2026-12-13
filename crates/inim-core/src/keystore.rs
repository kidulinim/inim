//! Key protection — the "Keystore abstraction" of spec §13 Phase 2 and §9.3.
//!
//! The SQLCipher database key (DEK) is 32 random bytes generated once per
//! profile. It is never stored in clear: one **protector** wraps it, and the
//! wrapped form lives in the profile header (`profile.cbor`). The protector
//! is the profile's explicit unlock mode (§9.3, shown in `info`):
//!
//! | mode         | key-encryption key (KEK)                       | unlock                    |
//! |--------------|------------------------------------------------|---------------------------|
//! | `passphrase` | Argon2id(passphrase, salt, params)             | `inim unlock` (prompt)    |
//! | `keyfile`    | 32 random bytes in a key file (mode 0600)      | automatic at daemon start |
//! | `fd`         | the same key-file content, read from an fd     | `inimd --unlock-fd N`     |
//! | `platform`   | the platform keystore wraps the DEK itself     | the app (Android Keystore, OS keyring) |
//!
//! `passphrase`, `keyfile` and `fd` wrap the DEK with XChaCha20-Poly1305. The
//! associated data binds the wrap to the profile id, the mode and the KDF
//! parameters, so an edited header fails closed (`bad_secret`), never opens
//! with weaker parameters. Environment-variable secrets are not offered
//! (§9.3 discourages them).
//!
//! `platform` is the seam for Android Keystore (Phase 7, via UniFFI) and OS
//! keyrings: the core calls [`PlatformKeystore`]; biometrics only authorize
//! use of the platform key (§9.3), they are not the key.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use inim_cbor::Value;
use zeroize::Zeroizing;

use crate::secret::{Key32, SecretString};
use crate::{CoreError, Result};

/// Domain separation for the wrap's associated data (ADR-003 style).
pub const WRAP_DOMAIN: &str = "INIM/dbkey-wrap/v1";
/// Key file / fd content: this prefix, 64 lowercase hex digits, one newline.
pub const KEK_FILE_PREFIX: &str = "INIM-KEK-V1:";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnlockMode {
    Passphrase,
    KeyFile,
    Fd,
    Platform,
}

impl UnlockMode {
    pub fn as_str(self) -> &'static str {
        match self {
            UnlockMode::Passphrase => "passphrase",
            UnlockMode::KeyFile => "keyfile",
            UnlockMode::Fd => "fd",
            UnlockMode::Platform => "platform",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "passphrase" => UnlockMode::Passphrase,
            "keyfile" => UnlockMode::KeyFile,
            "fd" => UnlockMode::Fd,
            "platform" => UnlockMode::Platform,
            _ => return None,
        })
    }

    /// Modes the daemon may unlock without a human (§9.3 headless/agent).
    pub fn is_unattended(self) -> bool {
        !matches!(self, UnlockMode::Passphrase)
    }
}

/// Argon2id parameters (RFC 9106). Stored in the header with the salt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KdfParams {
    pub m_kib: u32,
    pub t: u32,
    pub p: u32,
    pub salt: [u8; 16],
}

impl KdfParams {
    /// Defaults for new profiles: 64 MiB, 3 passes, 1 lane (RFC 9106 §4
    /// second recommendation, memory-constrained variant; fits mid-range phones).
    pub const DEFAULT_M_KIB: u32 = 64 * 1024;
    pub const DEFAULT_T: u32 = 3;
    pub const DEFAULT_P: u32 = 1;
    /// Floor for parameters chosen at creation (OWASP 2023 minimum).
    pub const MIN_M_KIB: u32 = 19 * 1024;
    pub const MIN_T: u32 = 2;
    /// Ceilings checked before every derivation: a header must not be able to
    /// make the daemon allocate gigabytes.
    pub const MAX_M_KIB: u32 = 1024 * 1024;
    pub const MAX_T: u32 = 16;
    pub const MAX_P: u32 = 8;

    pub fn new_default() -> Result<Self> {
        Ok(KdfParams {
            m_kib: Self::DEFAULT_M_KIB,
            t: Self::DEFAULT_T,
            p: Self::DEFAULT_P,
            salt: random_array()?,
        })
    }

    /// Cheap parameters for tests only. Production code never constructs them.
    #[cfg(any(test, feature = "test-support"))]
    pub fn insecure_for_tests() -> Self {
        KdfParams {
            m_kib: 64,
            t: 1,
            p: 1,
            salt: [0x5a; 16],
        }
    }

    fn check_ceiling(&self) -> Result<()> {
        if self.m_kib > Self::MAX_M_KIB || self.t > Self::MAX_T || self.p > Self::MAX_P {
            return Err(CoreError::Header(
                "Argon2id parameters above the ceiling".into(),
            ));
        }
        Ok(())
    }

    /// Creation-time floor (not checked at unlock: weaker header parameters
    /// cannot open the wrap anyway, the associated data covers them).
    pub fn check_floor(&self) -> Result<()> {
        if self.m_kib < Self::MIN_M_KIB || self.t < Self::MIN_T || self.p < 1 {
            return Err(CoreError::InvalidArgument(
                "Argon2id parameters below the floor".into(),
            ));
        }
        Ok(())
    }

    pub fn to_cbor(&self) -> Value {
        Value::map([
            ("alg", Value::text("argon2id-v19")),
            ("m_kib", Value::Uint(self.m_kib.into())),
            ("t", Value::Uint(self.t.into())),
            ("p", Value::Uint(self.p.into())),
            ("salt", Value::bytes(self.salt.to_vec())),
        ])
    }

    pub fn from_cbor(v: &Value) -> Result<Self> {
        let bad = |w: &str| CoreError::Header(format!("kdf: {w}"));
        if v.get("alg").and_then(Value::as_text) != Some("argon2id-v19") {
            return Err(bad("unknown algorithm"));
        }
        let num = |k: &str| -> Result<u32> {
            v.get(k)
                .and_then(Value::as_uint)
                .and_then(|x| u32::try_from(x).ok())
                .ok_or_else(|| bad(k))
        };
        let salt: [u8; 16] = v
            .get("salt")
            .and_then(Value::as_bytes)
            .and_then(|b| b.try_into().ok())
            .ok_or_else(|| bad("salt"))?;
        let p = KdfParams {
            m_kib: num("m_kib")?,
            t: num("t")?,
            p: num("p")?,
            salt,
        };
        p.check_ceiling()?;
        Ok(p)
    }

    /// Derives the passphrase KEK. Slow on purpose (≈0.3–1 s with defaults).
    pub fn derive(&self, passphrase: &SecretString) -> Result<Key32> {
        self.check_ceiling()?;
        let params = argon2::Params::new(self.m_kib, self.t, self.p, Some(32))
            .map_err(|e| CoreError::Header(format!("kdf: {e}")))?;
        let a = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
        let mut out = Zeroizing::new([0u8; 32]);
        a.hash_password_into(passphrase.expose().as_bytes(), &self.salt, out.as_mut())
            .map_err(|e| CoreError::Internal(format!("argon2: {e}")))?;
        Ok(Key32::from_bytes(*out))
    }
}

/// How the DEK is protected; one per profile (stored in the header).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Protector {
    pub mode: UnlockMode,
    /// `passphrase` only.
    pub kdf: Option<KdfParams>,
    /// `keyfile` only: where the key file lives.
    pub keyfile: Option<PathBuf>,
    /// `platform` only: the platform key alias.
    pub platform_alias: Option<String>,
    /// XChaCha20-Poly1305 nonce (all modes except `platform`).
    pub nonce: Option<[u8; 24]>,
    /// The wrapped DEK: AEAD ciphertext, or the platform's opaque blob.
    pub wrapped: Vec<u8>,
}

impl Protector {
    /// Associated data: binds the wrap to profile id, mode and KDF parameters.
    fn aad(profile_id: &[u8; 16], mode: UnlockMode, kdf: Option<&KdfParams>) -> Result<Vec<u8>> {
        let v = Value::map([
            ("d", Value::text(WRAP_DOMAIN)),
            ("pid", Value::bytes(profile_id.to_vec())),
            ("mode", Value::text(mode.as_str())),
            ("kdf", kdf.map_or(Value::Null, KdfParams::to_cbor)),
        ]);
        inim_cbor::encode(&v).map_err(|e| CoreError::Internal(format!("cbor: {e}")))
    }

    /// Wraps `dek` under `kek` for a passphrase / keyfile / fd protector.
    pub fn seal(
        profile_id: &[u8; 16],
        mode: UnlockMode,
        kdf: Option<KdfParams>,
        keyfile: Option<PathBuf>,
        kek: &Key32,
        dek: &Key32,
    ) -> Result<Self> {
        if mode == UnlockMode::Platform {
            return Err(CoreError::Internal(
                "seal: platform mode wraps itself".into(),
            ));
        }
        let aad = Self::aad(profile_id, mode, kdf.as_ref())?;
        let nonce: [u8; 24] = random_array()?;
        let cipher = XChaCha20Poly1305::new(chacha20poly1305::Key::from_slice(kek.expose()));
        let wrapped = cipher
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: dek.expose(),
                    aad: &aad,
                },
            )
            .map_err(|_| CoreError::Internal("aead seal failed".into()))?;
        Ok(Protector {
            mode,
            kdf,
            keyfile,
            platform_alias: None,
            nonce: Some(nonce),
            wrapped,
        })
    }

    /// Unwraps the DEK with `kek`. Any mismatch (wrong secret, edited header)
    /// is `BadSecret`; no partial result is ever returned.
    pub fn open(&self, profile_id: &[u8; 16], kek: &Key32) -> Result<Key32> {
        let nonce = self
            .nonce
            .ok_or_else(|| CoreError::Header("protector without nonce".into()))?;
        let aad = Self::aad(profile_id, self.mode, self.kdf.as_ref())?;
        let cipher = XChaCha20Poly1305::new(chacha20poly1305::Key::from_slice(kek.expose()));
        let pt = Zeroizing::new(
            cipher
                .decrypt(
                    XNonce::from_slice(&nonce),
                    Payload {
                        msg: &self.wrapped,
                        aad: &aad,
                    },
                )
                .map_err(|_| CoreError::BadSecret)?,
        );
        Key32::try_from_slice(&pt).ok_or(CoreError::BadSecret)
    }

    /// Platform protector: the platform keystore wraps the DEK.
    pub fn seal_platform(ks: &dyn PlatformKeystore, alias: &str, dek: &Key32) -> Result<Self> {
        let wrapped = ks.wrap(alias, dek.expose())?;
        Ok(Protector {
            mode: UnlockMode::Platform,
            kdf: None,
            keyfile: None,
            platform_alias: Some(alias.to_owned()),
            nonce: None,
            wrapped,
        })
    }

    pub fn open_platform(&self, ks: &dyn PlatformKeystore) -> Result<Key32> {
        let alias = self
            .platform_alias
            .as_deref()
            .ok_or_else(|| CoreError::Header("platform protector without alias".into()))?;
        let pt = ks.unwrap(alias, &self.wrapped)?;
        Key32::try_from_slice(&pt).ok_or(CoreError::BadSecret)
    }

    pub fn to_cbor(&self) -> Value {
        let mut m = vec![
            ("mode", Value::text(self.mode.as_str())),
            ("wrapped", Value::bytes(self.wrapped.clone())),
        ];
        if let Some(k) = &self.kdf {
            m.push(("kdf", k.to_cbor()));
        }
        if let Some(p) = &self.keyfile {
            m.push(("keyfile", Value::text(p.to_string_lossy().into_owned())));
        }
        if let Some(a) = &self.platform_alias {
            m.push(("alias", Value::text(a.clone())));
        }
        if let Some(n) = &self.nonce {
            m.push(("nonce", Value::bytes(n.to_vec())));
        }
        Value::map(m)
    }

    pub fn from_cbor(v: &Value) -> Result<Self> {
        let bad = |w: &str| CoreError::Header(format!("unlock: {w}"));
        let mode = v
            .get("mode")
            .and_then(Value::as_text)
            .and_then(UnlockMode::parse)
            .ok_or_else(|| bad("mode"))?;
        let wrapped = v
            .get("wrapped")
            .and_then(Value::as_bytes)
            .ok_or_else(|| bad("wrapped"))?
            .to_vec();
        let kdf = v.get("kdf").map(KdfParams::from_cbor).transpose()?;
        let keyfile = v
            .get("keyfile")
            .map(|x| x.as_text().map(PathBuf::from).ok_or_else(|| bad("keyfile")))
            .transpose()?;
        let platform_alias = v
            .get("alias")
            .map(|x| x.as_text().map(str::to_owned).ok_or_else(|| bad("alias")))
            .transpose()?;
        let nonce = v
            .get("nonce")
            .map(|x| {
                x.as_bytes()
                    .and_then(|b| <[u8; 24]>::try_from(b).ok())
                    .ok_or_else(|| bad("nonce"))
            })
            .transpose()?;
        let p = Protector {
            mode,
            kdf,
            keyfile,
            platform_alias,
            nonce,
            wrapped,
        };
        // Each mode carries exactly its own fields.
        let shape_ok = match mode {
            UnlockMode::Passphrase => {
                p.kdf.is_some()
                    && p.nonce.is_some()
                    && p.keyfile.is_none()
                    && p.platform_alias.is_none()
            }
            UnlockMode::KeyFile => {
                p.kdf.is_none()
                    && p.nonce.is_some()
                    && p.keyfile.is_some()
                    && p.platform_alias.is_none()
            }
            UnlockMode::Fd => {
                p.kdf.is_none()
                    && p.nonce.is_some()
                    && p.keyfile.is_none()
                    && p.platform_alias.is_none()
            }
            UnlockMode::Platform => {
                p.kdf.is_none()
                    && p.nonce.is_none()
                    && p.keyfile.is_none()
                    && p.platform_alias.is_some()
            }
        };
        if !shape_ok {
            return Err(bad("fields do not match the mode"));
        }
        Ok(p)
    }
}

/// Platform key storage (Android Keystore through UniFFI in Phase 7, an OS
/// keyring on desktop). The implementation keeps a non-exportable key under
/// `alias` and encrypts/decrypts small blobs with it.
pub trait PlatformKeystore: Send + Sync + std::fmt::Debug {
    /// Short name shown in `info` (e.g. "android-keystore").
    fn name(&self) -> &'static str;
    fn wrap(&self, alias: &str, plaintext: &[u8]) -> Result<Vec<u8>>;
    /// Must fail (never return garbage) if the blob was not made under `alias`.
    fn unwrap(&self, alias: &str, blob: &[u8]) -> Result<Zeroizing<Vec<u8>>>;
}

/// Software stand-in for tests: XChaCha20-Poly1305 under an in-memory key.
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug)]
pub struct SoftwareKeystore {
    key: Key32,
}

#[cfg(any(test, feature = "test-support"))]
impl SoftwareKeystore {
    pub fn new() -> Self {
        SoftwareKeystore {
            key: Key32::random().expect("rng"),
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Default for SoftwareKeystore {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(any(test, feature = "test-support"))]
impl PlatformKeystore for SoftwareKeystore {
    fn name(&self) -> &'static str {
        "software-test"
    }
    fn wrap(&self, alias: &str, plaintext: &[u8]) -> Result<Vec<u8>> {
        let nonce: [u8; 24] = random_array()?;
        let c = XChaCha20Poly1305::new(chacha20poly1305::Key::from_slice(self.key.expose()));
        let mut out = nonce.to_vec();
        out.extend(
            c.encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: plaintext,
                    aad: alias.as_bytes(),
                },
            )
            .map_err(|_| CoreError::Internal("seal".into()))?,
        );
        Ok(out)
    }
    fn unwrap(&self, alias: &str, blob: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        if blob.len() < 24 {
            return Err(CoreError::BadSecret);
        }
        let c = XChaCha20Poly1305::new(chacha20poly1305::Key::from_slice(self.key.expose()));
        c.decrypt(
            XNonce::from_slice(&blob[..24]),
            Payload {
                msg: &blob[24..],
                aad: alias.as_bytes(),
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| CoreError::BadSecret)
    }
}

/// HKDF labels for the per-database keys (spec v0.12 §9.3).
pub const DB_LABEL_CORE: &str = "INIM/db/core/v1";
pub const DB_LABEL_ENGINE: &str = "INIM/db/engine/v1";

/// Derives a per-database key from the profile root key:
/// HKDF-SHA256(salt = none, IKM = root, info = label), 32 bytes.
pub fn derive_db_key(root: &Key32, label: &str) -> Key32 {
    let hk = hkdf::Hkdf::<sha2::Sha256>::new(None, root.expose());
    let mut out = Zeroizing::new([0u8; 32]);
    // 32 bytes is far below HKDF-SHA256's 8160-byte limit: cannot fail.
    hk.expand(label.as_bytes(), out.as_mut())
        .expect("HKDF output length is valid");
    Key32::from_bytes(*out)
}

fn random_array<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| CoreError::Internal(format!("getrandom: {e}")))?;
    Ok(b)
}

/// Key-file text for a KEK.
pub fn format_kek(kek: &Key32) -> Zeroizing<String> {
    let mut s = Zeroizing::new(String::with_capacity(KEK_FILE_PREFIX.len() + 65));
    s.push_str(KEK_FILE_PREFIX);
    s.push_str(&Zeroizing::new(hex::encode(kek.expose())));
    s.push('\n');
    s
}

/// Parses key-file text strictly: prefix, 64 lowercase hex, optional final
/// newline. Anything else (an nsec, a passphrase, a different file) is refused.
pub fn parse_kek(raw: &[u8]) -> Result<Key32> {
    let bad = || CoreError::InvalidArgument("not an INIM key file (INIM-KEK-V1)".into());
    let raw = raw.strip_suffix(b"\n").unwrap_or(raw);
    let hexpart = raw
        .strip_prefix(KEK_FILE_PREFIX.as_bytes())
        .ok_or_else(bad)?;
    if hexpart.len() != 64
        || !hexpart
            .iter()
            .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(bad());
    }
    let mut out = Zeroizing::new([0u8; 32]);
    hex::decode_to_slice(hexpart, out.as_mut()).map_err(|_| bad())?;
    Ok(Key32::from_bytes(*out))
}

const NOFOLLOW: i32 = rustix::fs::OFlags::NOFOLLOW.bits() as i32;
const MAX_KEK_FILE: u64 = 256;

/// Creates a new key file (never overwrites; mode 0600; no symlink follow).
pub fn create_kek_file(path: &Path) -> Result<Key32> {
    let kek = Key32::random()?;
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(NOFOLLOW)
        .open(path)?;
    f.write_all(format_kek(&kek).as_bytes())?;
    f.sync_all()?;
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        File::open(dir)?.sync_all()?;
    }
    Ok(kek)
}

/// Reads a key file after checking it is a regular file owned by this user
/// with no group/other permissions (§9.3: key file mode 0600).
pub fn read_kek_file(path: &Path) -> Result<Key32> {
    let insecure = |reason: &str| CoreError::KeyFileInsecure {
        path: path.to_owned(),
        reason: reason.to_owned(),
    };
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(NOFOLLOW)
        .open(path)
        .map_err(|e| match e.raw_os_error() {
            Some(code) if code == rustix::io::Errno::LOOP.raw_os_error() => {
                insecure("is a symbolic link")
            }
            _ => CoreError::Io(e),
        })?;
    let md = f.metadata()?;
    if !md.is_file() {
        return Err(insecure("not a regular file"));
    }
    if md.uid() != rustix::process::geteuid().as_raw() {
        return Err(insecure("owned by another user"));
    }
    if md.permissions().mode() & 0o077 != 0 {
        return Err(insecure("readable or writable by group/others (need 0600)"));
    }
    if md.len() > MAX_KEK_FILE {
        return Err(insecure("too large"));
    }
    read_kek_from(f)
}

/// Reads key-file content from an inherited file descriptor (`inimd
/// --unlock-fd N`). The descriptor is consumed and closed.
pub fn read_kek_fd(fd: OwnedFd) -> Result<Key32> {
    read_kek_from(File::from(fd))
}

fn read_kek_from(f: File) -> Result<Key32> {
    let mut buf = Zeroizing::new(Vec::with_capacity(MAX_KEK_FILE as usize));
    f.take(MAX_KEK_FILE + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX_KEK_FILE {
        return Err(CoreError::InvalidArgument("key material too large".into()));
    }
    parse_kek(&buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PID: [u8; 16] = [1; 16];

    #[test]
    fn passphrase_wrap_round_trip_and_wrong_secret() {
        let dek = Key32::random().expect("rng");
        let kdf = KdfParams::insecure_for_tests();
        let kek = kdf
            .derive(&SecretString::new("correct horse".into()))
            .expect("kdf");
        let p = Protector::seal(
            &PID,
            UnlockMode::Passphrase,
            Some(kdf.clone()),
            None,
            &kek,
            &dek,
        )
        .expect("seal");
        assert!(p.open(&PID, &kek).expect("open").ct_eq(&dek));
        let wrong = kdf
            .derive(&SecretString::new("battery staple".into()))
            .expect("kdf");
        assert!(matches!(p.open(&PID, &wrong), Err(CoreError::BadSecret)));
    }

    #[test]
    fn header_edits_fail_closed() {
        let dek = Key32::random().expect("rng");
        let kdf = KdfParams::insecure_for_tests();
        let kek = kdf.derive(&SecretString::new("pw".into())).expect("kdf");
        let p = Protector::seal(&PID, UnlockMode::Passphrase, Some(kdf), None, &kek, &dek)
            .expect("seal");
        // Other profile id.
        assert!(matches!(p.open(&[2; 16], &kek), Err(CoreError::BadSecret)));
        // Edited KDF parameters (downgrade attempt).
        let mut q = p.clone();
        if let Some(k) = q.kdf.as_mut() {
            k.t += 1;
        }
        assert!(matches!(q.open(&PID, &kek), Err(CoreError::BadSecret)));
        // Flipped ciphertext bit.
        let mut r = p.clone();
        r.wrapped[0] ^= 1;
        assert!(matches!(r.open(&PID, &kek), Err(CoreError::BadSecret)));
        // Mode swapped.
        let mut s = p;
        s.mode = UnlockMode::Fd;
        s.kdf = None;
        assert!(matches!(s.open(&PID, &kek), Err(CoreError::BadSecret)));
    }

    #[test]
    fn protector_cbor_round_trip_and_shape() {
        let dek = Key32::random().expect("rng");
        let kek = Key32::random().expect("rng");
        let p = Protector::seal(
            &PID,
            UnlockMode::KeyFile,
            None,
            Some(PathBuf::from("/k/inim.kek")),
            &kek,
            &dek,
        )
        .expect("seal");
        let v = p.to_cbor();
        let back = Protector::from_cbor(
            &inim_cbor::decode(&inim_cbor::encode(&v).expect("e")).expect("d"),
        )
        .expect("parse");
        assert_eq!(back, p);
        // keyfile mode without a path is refused.
        let mut bad = p.clone();
        bad.keyfile = None;
        assert!(Protector::from_cbor(&bad.to_cbor()).is_err());
    }

    #[test]
    fn kdf_ceiling_enforced() {
        let mut k = KdfParams::insecure_for_tests();
        k.m_kib = KdfParams::MAX_M_KIB + 1;
        assert!(k.derive(&SecretString::new("x".into())).is_err());
        assert!(KdfParams::from_cbor(&k.to_cbor()).is_err());
        assert!(KdfParams::insecure_for_tests().check_floor().is_err());
        assert!(KdfParams::new_default().expect("rng").check_floor().is_ok());
    }

    /// RFC 5869 test case 3 (SHA-256, empty salt and info), then label
    /// separation: two labels never give the same key.
    #[test]
    fn hkdf_db_keys() {
        let ikm = [0x0bu8; 22];
        let hk = hkdf::Hkdf::<sha2::Sha256>::new(None, &ikm);
        let mut okm = [0u8; 42];
        hk.expand(&[], &mut okm).expect("expand");
        assert_eq!(
            hex::encode(okm),
            "8da4e775a563c18f715f802a063c5a31b8a11f5c5ee1879ec3454e5f3c738d2d9d201395faa4b61a96c8"
        );
        let root = Key32::from_bytes([7; 32]);
        let a = derive_db_key(&root, DB_LABEL_CORE);
        let b = derive_db_key(&root, DB_LABEL_ENGINE);
        assert!(!a.ct_eq(&b));
        assert!(!a.ct_eq(&root));
        assert!(a.ct_eq(&derive_db_key(&root, DB_LABEL_CORE)));
    }

    #[test]
    fn kek_text_format() {
        let k = Key32::from_bytes([0xab; 32]);
        let t = format_kek(&k);
        assert!(t.starts_with("INIM-KEK-V1:abab"));
        assert!(parse_kek(t.as_bytes()).expect("parse").ct_eq(&k));
        assert!(parse_kek(t.trim_end().as_bytes()).is_ok());
        for bad in [
            "INIM-KEK-V1:ABAB".to_string(),
            "nsec1qqqq".into(),
            format!("INIM-KEK-V1:{}", "ab".repeat(31)),
            format!("INIM-KEK-V1:{}\n\n", "ab".repeat(32)),
            format!(" INIM-KEK-V1:{}", "ab".repeat(32)),
        ] {
            assert!(parse_kek(bad.as_bytes()).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn kek_file_permissions() {
        let d = tempfile::tempdir().expect("tmp");
        let p = d.path().join("k");
        let k = create_kek_file(&p).expect("create");
        assert_eq!(
            std::fs::metadata(&p).expect("md").permissions().mode() & 0o777,
            0o600
        );
        assert!(read_kek_file(&p).expect("read").ct_eq(&k));
        assert!(create_kek_file(&p).is_err(), "never overwrites");
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o640)).expect("chmod");
        assert!(matches!(
            read_kek_file(&p),
            Err(CoreError::KeyFileInsecure { .. })
        ));
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).expect("chmod");
        let link = d.path().join("link");
        std::os::unix::fs::symlink(&p, &link).expect("symlink");
        assert!(matches!(
            read_kek_file(&link),
            Err(CoreError::KeyFileInsecure { .. })
        ));
        // Owned by another user: only root can set that up. Not silent: the
        // skip is printed (CI runs unprivileged, see p2-test-matrix row K8).
        if rustix::process::geteuid().is_root() {
            rustix::fs::chown(&p, Some(rustix::process::Uid::from_raw(65534)), None)
                .expect("chown");
            assert!(matches!(
                read_kek_file(&p),
                Err(CoreError::KeyFileInsecure { .. })
            ));
        } else {
            eprintln!("K8 SKIPPED: other-owner key file check needs root");
        }
    }

    #[test]
    fn kek_from_fd() {
        let d = tempfile::tempdir().expect("tmp");
        let p = d.path().join("k");
        let k = create_kek_file(&p).expect("create");
        let f = File::open(&p).expect("open");
        assert!(read_kek_fd(OwnedFd::from(f)).expect("fd").ct_eq(&k));
    }

    #[test]
    fn platform_protector() {
        let ks = SoftwareKeystore::new();
        let dek = Key32::random().expect("rng");
        let p = Protector::seal_platform(&ks, "inim.db.default", &dek).expect("seal");
        assert!(p.open_platform(&ks).expect("open").ct_eq(&dek));
        let other = SoftwareKeystore::new();
        assert!(p.open_platform(&other).is_err());
        let mut q = p.clone();
        q.platform_alias = Some("other".into());
        assert!(q.open_platform(&ks).is_err());
    }
}
