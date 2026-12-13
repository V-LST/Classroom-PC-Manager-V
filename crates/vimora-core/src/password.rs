//! Salted Argon2id password verifiers. Passwords are never retained or logged.

use std::fmt;

use argon2::{
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier as _, SaltString},
    Algorithm, Argon2, Params, Version,
};
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};

// OWASP's Argon2id baseline: 19 MiB, two iterations, one lane. Accept only this
// fixed profile, including salt/output lengths, before any expensive operation.
const MEMORY_KIB: u32 = 19 * 1024;
const ITERATIONS: u32 = 2;
const LANES: u32 = 1;
const SALT_BYTES: usize = 16;
const HASH_BYTES: usize = 32;
const MAX_PASSWORD_BYTES: usize = 256;
const PHC_PREFIX: &str = "$argon2id$v=19$m=19456,t=2,p=1$";
const PHC_LENGTH: usize = PHC_PREFIX.len() + 22 + 1 + 43;

/// A PHC-encoded verifier, not a plaintext password.
///
/// The public field supports storage and transport; untrusted values must pass
/// [`Self::valid`]. [`Self::verify`] always performs that validation itself.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PasswordVerifier {
    pub encoded: String,
}

impl fmt::Debug for PasswordVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PasswordVerifier")
            .field("encoded", &"[REDACTED]")
            .finish()
    }
}

impl PasswordVerifier {
    /// Hash a UTF-8 password of 1–256 bytes with a fresh cryptographic salt.
    pub fn new(password: &str) -> anyhow::Result<Self> {
        anyhow::ensure!(
            valid_input(password),
            "Password must contain 1–256 UTF-8 bytes"
        );
        let mut salt = [0u8; SALT_BYTES];
        OsRng
            .try_fill_bytes(&mut salt)
            .map_err(|_| anyhow::anyhow!("Password salt generation failed"))?;
        let salt = SaltString::encode_b64(&salt)
            .map_err(|_| anyhow::anyhow!("Password salt encoding failed"))?;
        let encoded = kdf()
            .hash_password(password.as_bytes(), &salt)
            .map_err(|_| anyhow::anyhow!("Password hashing failed"))?
            .to_string();
        Ok(Self { encoded })
    }

    /// Check the encoding and fixed resource bounds without running the KDF.
    pub fn valid(&self) -> bool {
        self.parsed().is_some()
    }

    /// Verify without accepting caller-controlled KDF work or oversized inputs.
    pub fn verify(&self, password: &str) -> bool {
        if !valid_input(password) {
            return false;
        }
        let Some(parsed) = self.parsed() else {
            return false;
        };
        // The library compares the derived hash in constant time.
        kdf().verify_password(password.as_bytes(), &parsed).is_ok()
    }

    fn parsed(&self) -> Option<PasswordHash<'_>> {
        // Only accept our canonical PHC profile. Bound the string before parsing
        // so even malformed/hostile values cannot impose unbounded parser work.
        if self.encoded.len() != PHC_LENGTH || !self.encoded.starts_with(PHC_PREFIX) {
            return None;
        }
        let parsed = PasswordHash::new(&self.encoded).ok()?;
        let mut salt = [0u8; SALT_BYTES];
        if parsed.salt?.decode_b64(&mut salt).ok()?.len() != SALT_BYTES
            || parsed.hash?.len() != HASH_BYTES
        {
            return None;
        }
        Some(parsed)
    }
}

fn valid_input(password: &str) -> bool {
    (1..=MAX_PASSWORD_BYTES).contains(&password.len())
}

fn kdf() -> Argon2<'static> {
    let params = Params::new(MEMORY_KIB, ITERATIONS, LANES, Some(HASH_BYTES))
        .expect("fixed Argon2id parameters are valid");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

#[cfg(test)]
mod tests {
    use super::*;

    // A well-formed profile with zero-filled salt and output, not a real password.
    fn fixture() -> PasswordVerifier {
        PasswordVerifier {
            encoded: format!("{PHC_PREFIX}{}${}", "A".repeat(22), "A".repeat(43)),
        }
    }

    #[test]
    fn unicode_password_and_wrong_password() {
        let password = "O‘quvchi 密碼 🔐";
        let verifier = PasswordVerifier::new(password).unwrap();
        assert!(verifier.valid());
        assert!(verifier.verify(password));
        assert!(!verifier.verify("O‘quvchi 密碼 🔓"));
        assert!(!verifier.verify(""));
        assert!(!verifier.encoded.contains(password));
    }

    #[test]
    fn passwords_are_exact_utf8_without_normalization() {
        let verifier = PasswordVerifier::new("é \0").unwrap();
        assert!(verifier.verify("é \0"));
        assert!(!verifier.verify("e\u{301} \0"));
        assert!(!verifier.verify("é"));
    }

    #[test]
    fn password_byte_limits() {
        assert!(PasswordVerifier::new("").is_err());
        assert!(PasswordVerifier::new(&"x".repeat(257)).is_err());
        assert!(PasswordVerifier::new(&"密".repeat(86)).is_err());
        let shortest = PasswordVerifier::new("x").unwrap();
        assert!(shortest.verify("x"));
        let longest = "🔐".repeat(64);
        assert_eq!(longest.len(), 256);
        let verifier = PasswordVerifier::new(&longest).unwrap();
        assert!(verifier.verify(&longest));
        assert!(!verifier.verify(&(longest + "x")));
        assert!(!verifier.verify(&"x".repeat(257)));
    }

    #[test]
    fn fresh_random_salts() {
        let first = PasswordVerifier::new("same password").unwrap();
        let second = PasswordVerifier::new("same password").unwrap();
        assert_ne!(first, second);
        let first_hash = PasswordHash::new(&first.encoded).unwrap();
        let second_hash = PasswordHash::new(&second.encoded).unwrap();
        assert_ne!(first_hash.salt, second_hash.salt);
        assert!(first.verify("same password"));
        assert!(second.verify("same password"));
    }

    #[test]
    fn malformed_and_unbounded_profiles_are_rejected() {
        let baseline = fixture();
        assert!(baseline.valid());
        let mut invalid = vec![
            String::new(),
            "not a password hash".into(),
            "x".repeat(1_000_000),
            baseline.encoded.replace("argon2id", "argon2i"),
            baseline.encoded.replace("v=19", "v=16"),
            baseline.encoded.replace("m=19456", "m=99999"),
            baseline.encoded.replace("m=19456", "m=8"),
            baseline.encoded.replace("t=2", "t=9"),
            baseline.encoded.replace("p=1", "p=9"),
            baseline
                .encoded
                .replace("m=19456,t=2,p=1", "t=2,m=19456,p=1"),
            baseline.encoded.replace("p=1$", "p=1,keyid=AAAA$"),
            baseline.encoded.replace('A', "!"),
            baseline.encoded.replace(&"A".repeat(22), &"A".repeat(21)),
            baseline.encoded.replace(&"A".repeat(43), &"A".repeat(42)),
        ];
        invalid.push(format!("{}$extra", baseline.encoded));
        for encoded in invalid {
            let verifier = PasswordVerifier { encoded };
            assert!(!verifier.valid());
            assert!(!verifier.verify("test"));
        }
    }

    #[test]
    fn serde_roundtrips_and_debug_is_redacted() {
        let verifier = fixture();
        let cloned = verifier.clone();
        assert_eq!(cloned, verifier);
        let json = serde_json::to_string(&verifier).unwrap();
        let decoded: PasswordVerifier = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, verifier);
        let binary = bincode::serialize(&verifier).unwrap();
        let decoded: PasswordVerifier = bincode::deserialize(&binary).unwrap();
        assert_eq!(decoded, verifier);
        assert_eq!(
            format!("{verifier:?}"),
            "PasswordVerifier { encoded: \"[REDACTED]\" }"
        );
        assert!(!format!("{verifier:#?}").contains(&verifier.encoded));
        let hostile: PasswordVerifier = serde_json::from_str(r#"{"encoded":"untrusted"}"#).unwrap();
        assert!(!hostile.valid());
        assert!(!hostile.verify("test"));
    }
}
