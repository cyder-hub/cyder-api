use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use zeroize::Zeroize;

#[derive(Clone, PartialEq, Eq)]
pub struct V2Secret(String);

impl V2Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_inner(mut self) -> String {
        std::mem::take(&mut self.0)
    }
}

impl fmt::Debug for V2Secret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("<redacted>")
    }
}

impl Serialize for V2Secret {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for V2Secret {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        String::deserialize(deserializer).map(Self)
    }
}

impl Drop for V2Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct V2VerifierDigest(String);

impl V2VerifierDigest {
    pub fn try_new(value: impl Into<String>) -> Result<Self, &'static str> {
        let value = value.into();
        if value.len() != 64
            || !value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
        {
            return Err("verifier digest must be 64 lowercase hexadecimal characters");
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for V2VerifierDigest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("<redacted>")
    }
}

impl Serialize for V2VerifierDigest {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for V2VerifierDigest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Self::try_new(String::deserialize(deserializer)?).map_err(de::Error::custom)
    }
}

impl Drop for V2VerifierDigest {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum V2DownstreamCredential {
    PlaintextSecret {
        secret: V2Secret,
    },
    Sha256VerifierV1 {
        digest_hex: V2VerifierDigest,
        key_prefix: String,
        key_last4: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum V2SecretCredentialKind {
    PlaintextSecret,
    Sha256VerifierV1,
}

impl V2DownstreamCredential {
    pub const fn kind(&self) -> V2SecretCredentialKind {
        match self {
            Self::PlaintextSecret { .. } => V2SecretCredentialKind::PlaintextSecret,
            Self::Sha256VerifierV1 { .. } => V2SecretCredentialKind::Sha256VerifierV1,
        }
    }
}

impl fmt::Debug for V2DownstreamCredential {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PlaintextSecret { .. } => formatter
                .debug_struct("PlaintextSecret")
                .field("secret", &"<redacted>")
                .finish(),
            Self::Sha256VerifierV1 { .. } => formatter
                .debug_struct("Sha256VerifierV1")
                .field("digest_hex", &"<redacted>")
                .field("key_prefix", &"<redacted>")
                .field("key_last4", &"<redacted>")
                .finish(),
        }
    }
}
