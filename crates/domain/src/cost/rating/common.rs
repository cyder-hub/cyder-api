//! Source-free rating outcome and SHA-256 value contracts shared with USD/Credit.
//! Canonical input computation and engine versions are deliberately not shared.

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use std::fmt;
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RatingStatus {
    Rated,
    PartiallyRated,
    Unrated,
    RatingFailed,
    NotBillable,
}

impl RatingStatus {
    pub const ALL: [Self; 5] = [
        Self::Rated,
        Self::PartiallyRated,
        Self::Unrated,
        Self::RatingFailed,
        Self::NotBillable,
    ];
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct RatingFingerprint([u8; 32]);

impl RatingFingerprint {
    pub const fn from_bytes(value: [u8; 32]) -> Self {
        Self(value)
    }

    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn as_hex(&self) -> String {
        format!("{:x}", self)
    }

    pub fn parse_hex(value: &str) -> Result<Self, RatingFingerprintError> {
        if value.len() != 64 {
            return Err(RatingFingerprintError::InvalidHex);
        }
        let mut bytes = [0_u8; 32];
        for (index, pair) in value.as_bytes().chunks_exact(2).enumerate() {
            bytes[index] = (decode_nibble(pair[0])? << 4) | decode_nibble(pair[1])?;
        }
        Ok(Self(bytes))
    }
}

impl fmt::Debug for RatingFingerprint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("RatingFingerprint")
            .field(&self.as_hex())
            .finish()
    }
}

impl fmt::LowerHex for RatingFingerprint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            write!(formatter, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl Serialize for RatingFingerprint {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.as_hex())
    }
}

impl<'de> Deserialize<'de> for RatingFingerprint {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Self::parse_hex(&String::deserialize(deserializer)?).map_err(de::Error::custom)
    }
}

#[derive(Debug, Error)]
pub enum RatingFingerprintError {
    #[error("rating engine version must be positive")]
    InvalidEngineVersion,
    #[error("rating fingerprint must be 64 lowercase hexadecimal characters")]
    InvalidHex,
    #[error("rating fingerprint canonical serialization failed")]
    Serialize(#[source] serde_json::Error),
}

fn decode_nibble(value: u8) -> Result<u8, RatingFingerprintError> {
    match value {
        b'0'..=b'9' => Ok(value - b'0'),
        b'a'..=b'f' => Ok(value - b'a' + 10),
        _ => Err(RatingFingerprintError::InvalidHex),
    }
}
