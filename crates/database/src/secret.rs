use std::{error::Error, fmt};

#[derive(Clone, PartialEq, Eq)]
pub struct StoredSecretEnvelope {
    ciphertext: Vec<u8>,
    nonce: Vec<u8>,

    key_fingerprint: String,
}

impl StoredSecretEnvelope {
    pub fn new(ciphertext: Vec<u8>, nonce: Vec<u8>, key_fingerprint: String) -> Self {
        Self {
            ciphertext,
            nonce,

            key_fingerprint,
        }
    }

    pub fn try_from_optional_parts(
        ciphertext: Option<Vec<u8>>,
        nonce: Option<Vec<u8>>,

        key_fingerprint: Option<String>,
    ) -> Result<Option<Self>, IncompleteStoredSecret> {
        match (ciphertext, nonce, key_fingerprint) {
            (None, None, None) => Ok(None),
            (Some(ciphertext), Some(nonce), Some(key_fingerprint)) => {
                Ok(Some(Self::new(ciphertext, nonce, key_fingerprint)))
            }
            _ => Err(IncompleteStoredSecret),
        }
    }

    pub fn ciphertext(&self) -> &[u8] {
        &self.ciphertext
    }

    pub fn nonce(&self) -> &[u8] {
        &self.nonce
    }

    pub fn key_fingerprint(&self) -> &str {
        &self.key_fingerprint
    }

    pub fn into_parts(self) -> (Vec<u8>, Vec<u8>, String) {
        (self.ciphertext, self.nonce, self.key_fingerprint)
    }
}

impl fmt::Debug for StoredSecretEnvelope {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("StoredSecretEnvelope(<redacted>)")
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct StoredProviderSecretEnvelope {
    secret: StoredSecretEnvelope,
    hmac: String,
}

impl StoredProviderSecretEnvelope {
    pub fn new(secret: StoredSecretEnvelope, hmac: String) -> Self {
        Self { secret, hmac }
    }

    pub fn try_from_optional_parts(
        ciphertext: Option<Vec<u8>>,
        nonce: Option<Vec<u8>>,

        key_fingerprint: Option<String>,
        hmac: Option<String>,
    ) -> Result<Option<Self>, IncompleteStoredSecret> {
        let secret =
            StoredSecretEnvelope::try_from_optional_parts(ciphertext, nonce, key_fingerprint)?;
        match (secret, hmac) {
            (None, None) => Ok(None),
            (Some(secret), Some(hmac)) => Ok(Some(Self::new(secret, hmac))),
            _ => Err(IncompleteStoredSecret),
        }
    }

    pub fn secret(&self) -> &StoredSecretEnvelope {
        &self.secret
    }

    pub fn hmac(&self) -> &str {
        &self.hmac
    }

    pub fn into_parts(self) -> (StoredSecretEnvelope, String) {
        (self.secret, self.hmac)
    }
}

impl fmt::Debug for StoredProviderSecretEnvelope {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("StoredProviderSecretEnvelope(<redacted>)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IncompleteStoredSecret;

impl fmt::Display for IncompleteStoredSecret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("stored secret fields are incomplete")
    }
}

impl Error for IncompleteStoredSecret {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoredSecretEnvelopeState {
    Absent,
    Complete(StoredSecretEnvelope),
    Incomplete,
}

impl StoredSecretEnvelopeState {
    pub fn classify(
        ciphertext: Option<Vec<u8>>,
        nonce: Option<Vec<u8>>,

        key_fingerprint: Option<String>,
    ) -> Self {
        match StoredSecretEnvelope::try_from_optional_parts(ciphertext, nonce, key_fingerprint) {
            Ok(None) => Self::Absent,
            Ok(Some(secret)) => Self::Complete(secret),
            Err(IncompleteStoredSecret) => Self::Incomplete,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoredProviderSecretEnvelopeState {
    Absent,
    Complete(StoredProviderSecretEnvelope),
    Incomplete,
}

impl StoredProviderSecretEnvelopeState {
    pub fn classify(
        ciphertext: Option<Vec<u8>>,
        nonce: Option<Vec<u8>>,

        key_fingerprint: Option<String>,
        hmac: Option<String>,
    ) -> Self {
        match StoredProviderSecretEnvelope::try_from_optional_parts(
            ciphertext,
            nonce,
            key_fingerprint,
            hmac,
        ) {
            Ok(None) => Self::Absent,
            Ok(Some(secret)) => Self::Complete(secret),
            Err(IncompleteStoredSecret) => Self::Incomplete,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(mask: u8) -> Result<Option<StoredSecretEnvelope>, IncompleteStoredSecret> {
        StoredSecretEnvelope::try_from_optional_parts(
            (mask & 1 != 0).then(|| vec![1, 2, 3]),
            (mask & 2 != 0).then(|| vec![4; 24]),
            (mask & 4 != 0).then(|| "a".repeat(64)),
        )
    }
    #[test]
    fn stored_secret_requires_three_fields_or_no_fields() {
        assert_eq!(parts(0), Ok(None));
        for mask in 1..7 {
            assert_eq!(parts(mask), Err(IncompleteStoredSecret));
        }
        let secret = parts(7).unwrap().unwrap();
        assert_eq!(secret.ciphertext(), &[1, 2, 3]);
        assert_eq!(secret.nonce(), &[4; 24]);
        assert_eq!(secret.key_fingerprint(), "a".repeat(64));
        assert_eq!(
            secret.into_parts(),
            (vec![1, 2, 3], vec![4; 24], "a".repeat(64))
        );
    }
    #[test]
    fn provider_secret_requires_hmac_to_share_the_envelope_lifecycle() {
        for mask in 0..16 {
            let result = StoredProviderSecretEnvelope::try_from_optional_parts(
                (mask & 1 != 0).then(|| vec![1]),
                (mask & 2 != 0).then(|| vec![2; 24]),
                (mask & 4 != 0).then(|| "a".repeat(64)),
                (mask & 8 != 0).then(|| "b".repeat(64)),
            );
            match mask {
                0 => assert_eq!(result, Ok(None)),
                15 => assert_eq!(result.unwrap().unwrap().hmac(), "b".repeat(64)),
                _ => assert_eq!(result, Err(IncompleteStoredSecret)),
            }
        }
    }
    #[test]
    fn classification_retains_absent_complete_and_incomplete_states() {
        assert_eq!(
            StoredSecretEnvelopeState::classify(None, None, None),
            StoredSecretEnvelopeState::Absent
        );
        assert!(matches!(
            StoredSecretEnvelopeState::classify(
                Some(vec![1]),
                Some(vec![2; 24]),
                Some("a".repeat(64))
            ),
            StoredSecretEnvelopeState::Complete(_)
        ));
        assert_eq!(
            StoredSecretEnvelopeState::classify(Some(vec![1]), None, None),
            StoredSecretEnvelopeState::Incomplete
        );
        assert_eq!(
            StoredProviderSecretEnvelopeState::classify(None, None, None, None),
            StoredProviderSecretEnvelopeState::Absent
        );
        assert!(matches!(
            StoredProviderSecretEnvelopeState::classify(
                Some(vec![1]),
                Some(vec![2; 24]),
                Some("a".repeat(64)),
                Some("b".repeat(64))
            ),
            StoredProviderSecretEnvelopeState::Complete(_)
        ));
        assert_eq!(
            StoredProviderSecretEnvelopeState::classify(
                Some(vec![1]),
                Some(vec![2; 24]),
                Some("a".repeat(64)),
                None
            ),
            StoredProviderSecretEnvelopeState::Incomplete
        );
    }
    #[test]
    fn debug_output_never_contains_stored_secret_material() {
        let secret = StoredSecretEnvelope::new(
            b"ciphertext-private".to_vec(),
            b"nonce-private".to_vec(),
            "fingerprint-private".into(),
        );
        let provider = StoredProviderSecretEnvelope::new(secret.clone(), "hmac-private".into());
        let debug = format!("{secret:?} {provider:?}");
        for value in [
            "ciphertext-private",
            "nonce-private",
            "fingerprint-private",
            "hmac-private",
        ] {
            assert!(!debug.contains(value));
        }
    }
}
