//! Master passphrase handling.
//!
//! The passphrase itself is never written anywhere. The master stores only a random salt
//! and a verifier derived with PBKDF2-HMAC-SHA256, so Gecko can tell a wrong passphrase
//! apart from a right one. Encrypted content is written as standard AES-256 ZIP entries
//! (WinZip AE-2), readable by 7-Zip, WinZip, Keka, PeaZip and similar tools.

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// OWASP 2023+ recommendation for PBKDF2-HMAC-SHA256.
pub const PBKDF2_ROUNDS: u32 = 600_000;
const VERIFIER_CONTEXT: &[u8] = b"gecko-backup-consolidator verifier v1";

/// Stored in `.gecko/crypto.json` on the master. Contains no secret material.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CryptoFile {
    pub version: u32,
    pub kdf: String,
    pub rounds: u32,
    pub salt: String,
    pub verifier: String,
    pub created: i64,
}

/// The unlocked passphrase plus a derived key, wiped from memory on drop.
pub struct MasterKey {
    key: Zeroizing<[u8; 32]>,
    passphrase: Zeroizing<String>,
}

impl std::fmt::Debug for MasterKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MasterKey(<redacted>)")
    }
}

#[derive(Debug)]
pub enum CryptoError {
    WeakPassphrase(&'static str),
    WrongPassphrase,
    Random,
    Corrupt,
}

impl std::fmt::Display for CryptoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CryptoError::WeakPassphrase(why) => write!(f, "Passphrase too weak: {why}"),
            CryptoError::WrongPassphrase => f.write_str("Incorrect passphrase"),
            CryptoError::Random => f.write_str("System random number generator unavailable"),
            CryptoError::Corrupt => f.write_str("Encryption settings on the master are damaged"),
        }
    }
}

impl std::error::Error for CryptoError {}

fn derive(passphrase: &str, salt: &[u8], rounds: u32) -> Zeroizing<[u8; 32]> {
    let mut out = Zeroizing::new([0u8; 32]);
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(passphrase.as_bytes(), salt, rounds, &mut *out);
    out
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

/// Basic strength check. Long passphrases beat complexity rules, so we only enforce
/// length and reject the most obvious choices.
pub fn check_strength(passphrase: &str) -> Result<(), CryptoError> {
    if passphrase.chars().count() < 10 {
        return Err(CryptoError::WeakPassphrase("use at least 10 characters"));
    }
    let lower = passphrase.to_lowercase();
    if ["password", "1234567890", "qwertyuiop", "letmein", "gecko"]
        .iter()
        .any(|w| lower.contains(w))
        && passphrase.chars().count() < 16
    {
        return Err(CryptoError::WeakPassphrase("avoid common words"));
    }
    Ok(())
}

impl MasterKey {
    /// Creates new encryption settings for a master from a passphrase.
    pub fn create(passphrase: &str) -> Result<(CryptoFile, MasterKey), CryptoError> {
        check_strength(passphrase)?;
        let mut salt = [0u8; 16];
        getrandom::fill(&mut salt).map_err(|_| CryptoError::Random)?;
        let key = derive(passphrase, &salt, PBKDF2_ROUNDS);
        let verifier = blake3::keyed_hash(&key, VERIFIER_CONTEXT);
        let file = CryptoFile {
            version: 1,
            kdf: "pbkdf2-hmac-sha256".into(),
            rounds: PBKDF2_ROUNDS,
            salt: hex(&salt),
            verifier: verifier.to_hex().to_string(),
            created: crate::util::now_unix(),
        };
        Ok((
            file,
            MasterKey {
                key,
                passphrase: Zeroizing::new(passphrase.to_string()),
            },
        ))
    }

    /// Unlocks an existing master. Takes about half a second by design.
    pub fn unlock(file: &CryptoFile, passphrase: &str) -> Result<MasterKey, CryptoError> {
        let salt = unhex(&file.salt).ok_or(CryptoError::Corrupt)?;
        if file.rounds < 100_000 {
            return Err(CryptoError::Corrupt);
        }
        let key = derive(passphrase, &salt, file.rounds);
        let verifier = blake3::keyed_hash(&key, VERIFIER_CONTEXT);
        let expected = blake3::Hash::from_hex(&file.verifier).map_err(|_| CryptoError::Corrupt)?;
        // blake3::Hash equality is constant-time.
        if verifier != expected {
            return Err(CryptoError::WrongPassphrase);
        }
        Ok(MasterKey {
            key,
            passphrase: Zeroizing::new(passphrase.to_string()),
        })
    }

    /// Hides a content hash so the catalog cannot be used to confirm the presence of a
    /// known file inside encrypted content.
    pub fn keyed(&self, content_hash: &[u8; 32]) -> [u8; 32] {
        *blake3::keyed_hash(&self.key, content_hash).as_bytes()
    }

    /// Passphrase for the AES ZIP writer.
    pub fn zip_password(&self) -> &str {
        &self.passphrase
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_and_unlock() {
        let (file, key) = MasterKey::create("correct horse battery staple").unwrap();
        let again = MasterKey::unlock(&file, "correct horse battery staple").unwrap();
        let h = [7u8; 32];
        assert_eq!(key.keyed(&h), again.keyed(&h));
        assert!(matches!(
            MasterKey::unlock(&file, "wrong passphrase!!"),
            Err(CryptoError::WrongPassphrase)
        ));
    }

    #[test]
    fn strength() {
        assert!(check_strength("short").is_err());
        assert!(check_strength("password123").is_err());
        assert!(check_strength("a long and unusual phrase").is_ok());
    }
}
