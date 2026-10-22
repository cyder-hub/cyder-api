use super::{EvidenceV22Error, invalid};
use serde::{Deserialize, Serialize};

pub const MAX_SAFE_INTEGER_V22: i64 = 9_007_199_254_740_991;

macro_rules! exact_integer {
    ($name:ident, $minimum:expr) => {
        #[derive(
            Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
        )]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(i64);
        impl $name {
            pub fn try_new(value: i64) -> Result<Self, EvidenceV22Error> {
                if value < $minimum {
                    Err(invalid(stringify!($name), "outside permitted i64 range"))
                } else {
                    Ok(Self(value))
                }
            }
            pub const fn get(self) -> i64 {
                self.0
            }
        }
        impl TryFrom<String> for $name {
            type Error = EvidenceV22Error;
            fn try_from(value: String) -> Result<Self, Self::Error> {
                let integer = value
                    .parse::<i64>()
                    .map_err(|_| invalid(stringify!($name), "expected exact decimal string"))?;
                if integer.to_string() != value {
                    return Err(invalid(
                        stringify!($name),
                        "expected canonical decimal string",
                    ));
                }
                Self::try_new(integer)
            }
        }
        impl From<$name> for String {
            fn from(value: $name) -> Self {
                value.0.to_string()
            }
        }
    };
}
exact_integer!(FactIdV22, 1);
exact_integer!(NonnegativeV22, 0);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum MoneyCurrencyV22 {
    Usd,
    Cny,
}

/// A full, redacted captured URL/path. No truncation or original-byte duplicate.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct CapturedUrlV22(String);
impl CapturedUrlV22 {
    pub(super) fn owned_capacity(&self) -> usize {
        self.0.capacity()
    }
    pub fn capture(value: &str) -> Result<Self, EvidenceV22Error> {
        if value.len() > super::MAX_TERMINAL_V22_BYTES || value.trim() != value || value.is_empty()
        {
            return Err(invalid("url", "empty, noncanonical or over budget"));
        }
        let relative = value.starts_with('/') && !value.starts_with("//");
        let mut parsed = if relative {
            url::Url::parse("https://captured.invalid")
                .unwrap()
                .join(value)
        } else {
            url::Url::parse(value)
        }
        .map_err(|_| invalid("url", "invalid captured HTTP URL/path"))?;
        if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
            return Err(invalid("url", "expected HTTP URL/path"));
        }
        if relative && parsed.host_str() != Some("captured.invalid") {
            return Err(invalid(
                "url",
                "relative path cannot introduce an authority",
            ));
        }
        let _ = parsed.set_username("");
        let _ = parsed.set_password(None);
        parsed.set_fragment(None);
        if parsed.query().is_some() {
            let pairs = parsed
                .query_pairs()
                .map(|(name, value)| {
                    let secret = ["key", "api_key", "access_token", "token"]
                        .iter()
                        .any(|key| name.eq_ignore_ascii_case(key));
                    (
                        name.into_owned(),
                        if secret {
                            "[REDACTED]".to_owned()
                        } else {
                            value.into_owned()
                        },
                    )
                })
                .collect::<Vec<_>>();
            parsed.query_pairs_mut().clear().extend_pairs(pairs);
        }
        let value = if relative {
            parsed[url::Position::BeforePath..].to_string()
        } else {
            parsed.to_string()
        };
        Ok(Self(value))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
    pub fn is_absolute(&self) -> bool {
        !self.0.starts_with('/')
    }
}
impl TryFrom<String> for CapturedUrlV22 {
    type Error = EvidenceV22Error;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        let expected = Self::capture(&value)?;
        if expected.0 != value {
            return Err(invalid("url", "stored URL is not fully redacted/canonical"));
        }
        Ok(expected)
    }
}
impl From<CapturedUrlV22> for String {
    fn from(value: CapturedUrlV22) -> Self {
        value.0
    }
}
