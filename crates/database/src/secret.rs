use std::{error::Error, fmt};

#[derive(Clone, PartialEq, Eq)]
pub struct StoredSecretEnvelope {
    ciphertext: Vec<u8>,
    nonce: Vec<u8>,
    format_version: i32,
    key_fingerprint: String,
}

impl StoredSecretEnvelope {
    pub fn new(
        ciphertext: Vec<u8>,
        nonce: Vec<u8>,
        format_version: i32,
        key_fingerprint: String,
    ) -> Self {
        Self {
            ciphertext,
            nonce,
            format_version,
            key_fingerprint,
        }
    }

    pub fn try_from_optional_parts(
        ciphertext: Option<Vec<u8>>,
        nonce: Option<Vec<u8>>,
        format_version: Option<i32>,
        key_fingerprint: Option<String>,
    ) -> Result<Option<Self>, IncompleteStoredSecret> {
        match (ciphertext, nonce, format_version, key_fingerprint) {
            (None, None, None, None) => Ok(None),
            (Some(ciphertext), Some(nonce), Some(format_version), Some(key_fingerprint)) => {
                Ok(Some(Self::new(
                    ciphertext,
                    nonce,
                    format_version,
                    key_fingerprint,
                )))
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

    pub const fn format_version(&self) -> i32 {
        self.format_version
    }

    pub fn key_fingerprint(&self) -> &str {
        &self.key_fingerprint
    }

    pub fn into_parts(self) -> (Vec<u8>, Vec<u8>, i32, String) {
        (
            self.ciphertext,
            self.nonce,
            self.format_version,
            self.key_fingerprint,
        )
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
        format_version: Option<i32>,
        key_fingerprint: Option<String>,
        hmac: Option<String>,
    ) -> Result<Option<Self>, IncompleteStoredSecret> {
        let secret = StoredSecretEnvelope::try_from_optional_parts(
            ciphertext,
            nonce,
            format_version,
            key_fingerprint,
        )?;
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
        format_version: Option<i32>,
        key_fingerprint: Option<String>,
    ) -> Self {
        match StoredSecretEnvelope::try_from_optional_parts(
            ciphertext,
            nonce,
            format_version,
            key_fingerprint,
        ) {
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
        format_version: Option<i32>,
        key_fingerprint: Option<String>,
        hmac: Option<String>,
    ) -> Self {
        match StoredProviderSecretEnvelope::try_from_optional_parts(
            ciphertext,
            nonce,
            format_version,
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

    fn optional_secret_parts(
        mask: u8,
    ) -> Result<Option<StoredSecretEnvelope>, IncompleteStoredSecret> {
        StoredSecretEnvelope::try_from_optional_parts(
            (mask & 0b0001 != 0).then(|| vec![1, 2, 3]),
            (mask & 0b0010 != 0).then(|| vec![4, 5]),
            (mask & 0b0100 != 0).then_some(1),
            (mask & 0b1000 != 0).then(|| "a".repeat(64)),
        )
    }

    #[test]
    fn stored_secret_requires_all_fields_or_no_fields() {
        assert_eq!(optional_secret_parts(0), Ok(None));
        let complete = optional_secret_parts(0b1111)
            .expect("complete fields should validate")
            .expect("complete fields should produce an envelope");
        assert_eq!(complete.ciphertext(), &[1, 2, 3]);
        assert_eq!(complete.nonce(), &[4, 5]);
        assert_eq!(complete.format_version(), 1);
        assert_eq!(complete.key_fingerprint(), "a".repeat(64));

        for mask in 1..0b1111 {
            assert_eq!(optional_secret_parts(mask), Err(IncompleteStoredSecret));
        }
    }

    #[test]
    fn provider_secret_requires_hmac_to_share_the_envelope_lifecycle() {
        assert_eq!(
            StoredProviderSecretEnvelope::try_from_optional_parts(None, None, None, None, None),
            Ok(None)
        );
        let complete = StoredProviderSecretEnvelope::try_from_optional_parts(
            Some(vec![1]),
            Some(vec![2]),
            Some(1),
            Some("a".repeat(64)),
            Some("b".repeat(64)),
        )
        .expect("complete provider fields should validate")
        .expect("complete provider fields should produce an envelope");
        assert_eq!(complete.hmac(), "b".repeat(64));

        assert_eq!(
            StoredProviderSecretEnvelope::try_from_optional_parts(
                None,
                None,
                None,
                None,
                Some("b".repeat(64)),
            ),
            Err(IncompleteStoredSecret)
        );
        assert_eq!(
            StoredProviderSecretEnvelope::try_from_optional_parts(
                Some(vec![1]),
                Some(vec![2]),
                Some(1),
                Some("a".repeat(64)),
                None,
            ),
            Err(IncompleteStoredSecret)
        );
    }

    #[test]
    fn classification_retains_absent_complete_and_incomplete_states() {
        assert_eq!(
            StoredSecretEnvelopeState::classify(None, None, None, None),
            StoredSecretEnvelopeState::Absent
        );
        assert!(matches!(
            StoredSecretEnvelopeState::classify(
                Some(vec![1]),
                Some(vec![2]),
                Some(1),
                Some("a".repeat(64)),
            ),
            StoredSecretEnvelopeState::Complete(_)
        ));
        assert_eq!(
            StoredSecretEnvelopeState::classify(Some(vec![1]), None, None, None),
            StoredSecretEnvelopeState::Incomplete
        );

        assert_eq!(
            StoredProviderSecretEnvelopeState::classify(None, None, None, None, None),
            StoredProviderSecretEnvelopeState::Absent
        );
        assert!(matches!(
            StoredProviderSecretEnvelopeState::classify(
                Some(vec![1]),
                Some(vec![2]),
                Some(1),
                Some("a".repeat(64)),
                Some("b".repeat(64)),
            ),
            StoredProviderSecretEnvelopeState::Complete(_)
        ));
        assert_eq!(
            StoredProviderSecretEnvelopeState::classify(
                Some(vec![1]),
                Some(vec![2]),
                Some(1),
                Some("a".repeat(64)),
                None,
            ),
            StoredProviderSecretEnvelopeState::Incomplete
        );
    }

    #[test]
    fn debug_output_never_contains_stored_secret_material() {
        let secret = StoredSecretEnvelope::new(
            b"ciphertext-private".to_vec(),
            b"nonce-private".to_vec(),
            1,
            "fingerprint-private".to_string(),
        );
        let provider =
            StoredProviderSecretEnvelope::new(secret.clone(), "hmac-private".to_string());
        let debug = format!("{secret:?} {provider:?}");
        for private in [
            "ciphertext-private",
            "nonce-private",
            "fingerprint-private",
            "hmac-private",
        ] {
            assert!(!debug.contains(private));
        }
    }
}
