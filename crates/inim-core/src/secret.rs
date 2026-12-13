//! Secret holders: zeroized on drop, redacted in `Debug`, never `Display`.
//!
//! Spec §4 / §14.1: never log secrets. Every passphrase, key and nsec that the
//! core handles lives in one of these types; `tracing` fields must never take
//! their contents.

use std::fmt;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

/// Fixed 32-byte key material (database key, key-encryption key, nsec bytes).
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct Key32([u8; 32]);

impl Key32 {
    pub fn from_bytes(b: [u8; 32]) -> Self {
        Key32(b)
    }

    /// 32 bytes from the operating system's CSPRNG.
    pub fn random() -> crate::Result<Self> {
        let mut b = [0u8; 32];
        getrandom::fill(&mut b)
            .map_err(|e| crate::CoreError::Internal(format!("getrandom: {e}")))?;
        Ok(Key32(b))
    }

    pub fn try_from_slice(s: &[u8]) -> Option<Self> {
        let arr: [u8; 32] = s.try_into().ok()?;
        Some(Key32(arr))
    }

    pub fn expose(&self) -> &[u8; 32] {
        &self.0
    }

    /// Constant-time comparison.
    pub fn ct_eq(&self, other: &Key32) -> bool {
        use subtle::ConstantTimeEq;
        self.0.ct_eq(&other.0).into()
    }
}

impl fmt::Debug for Key32 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key32([REDACTED])")
    }
}

/// A secret UTF-8 string (passphrase, nsec text).
#[derive(Clone)]
pub struct SecretString(Zeroizing<String>);

impl SecretString {
    pub fn new(s: String) -> Self {
        SecretString(Zeroizing::new(s))
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<String> for SecretString {
    fn from(s: String) -> Self {
        SecretString::new(s)
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretString([REDACTED])")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_is_redacted() {
        let k = Key32::from_bytes([7u8; 32]);
        let s = SecretString::new("nsec1secret".into());
        assert!(!format!("{k:?}").contains('7'));
        assert!(!format!("{s:?}").contains("nsec"));
    }

    #[test]
    fn random_keys_differ() {
        let a = Key32::random().expect("rng");
        let b = Key32::random().expect("rng");
        assert!(!a.ct_eq(&b));
        assert!(a.ct_eq(&a.clone()));
    }
}
