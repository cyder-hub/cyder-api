use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use thiserror::Error;

/// Publication date declared by the authoritative SIX ISO 4217 List One XML.
pub const CURRENCY_REGISTRY_PUBLISHED_AT: &str = "2026-01-01";

/// Date on which R7.3 froze the authoritative List One snapshot in source.
pub const CURRENCY_REGISTRY_SNAPSHOT_AT: &str = "2026-08-23";

/// Active ISO 4217 currency, fund, and precious-metal codes frozen from SIX
/// "List One: Current Currency & Funds" (published 2026-01-01).
///
/// SIX is the ISO 4217 Maintenance Agency. The special-purpose testing code
/// `XTS` and no-currency code `XXX` occur in List One but are intentionally
/// excluded from the Rate Card registry. Historical List Three codes are not
/// accepted. The array is sorted so lookup is deterministic and allocation-free.
pub const ACTIVE_CURRENCY_CODES: &[&str] = &[
    "AED", "AFN", "ALL", "AMD", "AOA", "ARS", "AUD", "AWG", "AZN", "BAM", "BBD", "BDT", "BHD",
    "BIF", "BMD", "BND", "BOB", "BOV", "BRL", "BSD", "BTN", "BWP", "BYN", "BZD", "CAD", "CDF",
    "CHE", "CHF", "CHW", "CLF", "CLP", "CNY", "COP", "COU", "CRC", "CUP", "CVE", "CZK", "DJF",
    "DKK", "DOP", "DZD", "EGP", "ERN", "ETB", "EUR", "FJD", "FKP", "GBP", "GEL", "GHS", "GIP",
    "GMD", "GNF", "GTQ", "GYD", "HKD", "HNL", "HTG", "HUF", "IDR", "ILS", "INR", "IQD", "IRR",
    "ISK", "JMD", "JOD", "JPY", "KES", "KGS", "KHR", "KMF", "KPW", "KRW", "KWD", "KYD", "KZT",
    "LAK", "LBP", "LKR", "LRD", "LSL", "LYD", "MAD", "MDL", "MGA", "MKD", "MMK", "MNT", "MOP",
    "MRU", "MUR", "MVR", "MWK", "MXN", "MXV", "MYR", "MZN", "NAD", "NGN", "NIO", "NOK", "NPR",
    "NZD", "OMR", "PAB", "PEN", "PGK", "PHP", "PKR", "PLN", "PYG", "QAR", "RON", "RSD", "RUB",
    "RWF", "SAR", "SBD", "SCR", "SDG", "SEK", "SGD", "SHP", "SLE", "SOS", "SRD", "SSP", "STN",
    "SVC", "SYP", "SZL", "THB", "TJS", "TMT", "TND", "TOP", "TRY", "TTD", "TWD", "TZS", "UAH",
    "UGX", "USD", "USN", "UYI", "UYU", "UYW", "UZS", "VED", "VES", "VND", "VUV", "WST", "XAD",
    "XAF", "XAG", "XAU", "XBA", "XBB", "XBC", "XBD", "XCD", "XCG", "XDR", "XOF", "XPD", "XPF",
    "XPT", "XSU", "XUA", "YER", "ZAR", "ZMW", "ZWG",
];

/// A normalized code guaranteed to belong to the frozen active registry.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CurrencyCode(String);

impl CurrencyCode {
    pub fn parse(value: &str) -> Result<Self, CurrencyCodeError> {
        let normalized = value.trim().to_ascii_uppercase();
        if ACTIVE_CURRENCY_CODES
            .binary_search(&normalized.as_str())
            .is_err()
        {
            return Err(CurrencyCodeError);
        }
        Ok(Self(normalized))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CurrencyCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for CurrencyCode {
    type Err = CurrencyCodeError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

impl Serialize for CurrencyCode {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for CurrencyCode {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        String::deserialize(deserializer)?
            .parse()
            .map_err(de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
#[error("currency code is not in the frozen active ISO 4217 registry")]
pub struct CurrencyCodeError;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_registry_is_sorted_unique_and_excludes_reserved_codes() {
        assert_eq!(ACTIVE_CURRENCY_CODES.len(), 176);
        assert!(
            ACTIVE_CURRENCY_CODES
                .windows(2)
                .all(|pair| pair[0] < pair[1])
        );
        assert!(!ACTIVE_CURRENCY_CODES.contains(&"XTS"));
        assert!(!ACTIVE_CURRENCY_CODES.contains(&"XXX"));
    }

    #[test]
    fn currency_normalizes_active_currency_fund_and_metal_codes() {
        for (input, expected) in [
            (" cny ", "CNY"),
            ("usd", "USD"),
            ("xau", "XAU"),
            ("xad", "XAD"),
            ("xdr", "XDR"),
        ] {
            assert_eq!(CurrencyCode::parse(input).unwrap().as_str(), expected);
        }
    }

    #[test]
    fn currency_rejects_reserved_historical_and_arbitrary_codes() {
        for input in ["XTS", "XXX", "BGN", "ZWL", "ABC", "", "US"] {
            assert_eq!(
                CurrencyCode::parse(input),
                Err(CurrencyCodeError),
                "{input}"
            );
        }
    }

    #[test]
    fn serde_cannot_bypass_currency_registry() {
        assert_eq!(
            serde_json::from_str::<CurrencyCode>(r#"" usd ""#)
                .unwrap()
                .as_str(),
            "USD"
        );
        assert!(serde_json::from_str::<CurrencyCode>(r#""BGN""#).is_err());
    }
}
