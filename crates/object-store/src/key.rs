use std::{fmt, str::FromStr};

use thiserror::Error;

const KEY_MAX_BYTES: usize = 1_024;

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ObjectKey(String);

impl ObjectKey {
    pub fn parse(value: impl Into<String>) -> Result<Self, ObjectKeyError> {
        validate_key(&value.into()).map(Self)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ObjectKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ObjectKey(<validated>)")
    }
}

impl fmt::Display for ObjectKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl FromStr for ObjectKey {
    type Err = ObjectKeyError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StagingObjectKey(String);

impl StagingObjectKey {
    pub fn parse(value: impl Into<String>) -> Result<Self, ObjectKeyError> {
        validate_key(&value.into()).map(Self)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for StagingObjectKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("StagingObjectKey(<validated>)")
    }
}

impl fmt::Display for StagingObjectKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl FromStr for StagingObjectKey {
    type Err = ObjectKeyError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

fn validate_key(value: &str) -> Result<String, ObjectKeyError> {
    if value.is_empty() || value.len() > KEY_MAX_BYTES {
        return Err(ObjectKeyError::Length);
    }
    if !value.is_ascii() {
        return Err(ObjectKeyError::NonAscii);
    }
    if value.starts_with('/') || value.ends_with('/') || value.contains("//") {
        return Err(ObjectKeyError::NotCanonical);
    }
    for segment in value.split('/') {
        if matches!(segment, "." | "..")
            || !segment
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        {
            return Err(ObjectKeyError::NotCanonical);
        }
    }
    Ok(value.to_owned())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ObjectKeyError {
    #[error("object key length is invalid")]
    Length,
    #[error("object key must be ASCII")]
    NonAscii,
    #[error("object key is not canonical")]
    NotCanonical,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generic_keys_accept_nested_canonical_names() {
        let key = ObjectKey::parse("objects/v1/aa/bb/value.body.gz").unwrap();
        let staging = StagingObjectKey::parse("staging/v1/value.part-01.tmp").unwrap();
        assert_eq!(key.as_str(), "objects/v1/aa/bb/value.body.gz");
        assert_eq!(staging.as_str(), "staging/v1/value.part-01.tmp");
    }

    #[test]
    fn generic_keys_reject_traversal_and_ambiguous_forms() {
        for value in [
            "",
            "/absolute",
            "trailing/",
            "double//slash",
            "a/../b",
            "a/./b",
            "space /name",
            "non-ascii-文",
        ] {
            assert!(ObjectKey::parse(value).is_err(), "accepted {value:?}");
            assert!(
                StagingObjectKey::parse(value).is_err(),
                "accepted {value:?}"
            );
        }
    }

    #[test]
    fn key_debug_does_not_disclose_the_value() {
        let key = ObjectKey::parse("private/locator").unwrap();
        let staging = StagingObjectKey::parse("private/staging-locator").unwrap();
        assert_eq!(format!("{key:?}"), "ObjectKey(<validated>)");
        assert_eq!(format!("{staging:?}"), "StagingObjectKey(<validated>)");
    }
}
