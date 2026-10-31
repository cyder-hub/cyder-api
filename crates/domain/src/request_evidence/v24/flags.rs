use super::{EvidenceV24Error, UsageStatusV22, invalid};
use serde::{Deserialize, Serialize};

macro_rules! flags {
    ($name:ident, $mask:expr) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(try_from = "u32", into = "u32")]
        pub struct $name(u32);
        impl $name {
            pub fn try_new(bits: u32) -> Result<Self, EvidenceV24Error> {
                if bits & !$mask != 0 {
                    Err(invalid(stringify!($name), "undefined bits"))
                } else {
                    Ok(Self(bits))
                }
            }
            pub const fn bits(self) -> u32 {
                self.0
            }
            pub const fn contains(self, bit: u32) -> bool {
                self.0 & bit == bit
            }
        }
        impl TryFrom<u32> for $name {
            type Error = EvidenceV24Error;
            fn try_from(bits: u32) -> Result<Self, Self::Error> {
                Self::try_new(bits)
            }
        }
        impl From<$name> for u32 {
            fn from(value: $name) -> Self {
                value.0
            }
        }
    };
}
flags!(AccountingFlagsV24, 0b111);
impl AccountingFlagsV24 {
    pub const COST_INCLUDED: u32 = 1;
    pub const WALLET_REQUIRED: u32 = 2;
    pub const WALLET_USD_INCLUDED: u32 = 4;

    pub fn validate_wallet(self, wallet_picos: i64) -> Result<(), EvidenceV24Error> {
        if wallet_picos < 0
            || self.contains(Self::WALLET_USD_INCLUDED) != (wallet_picos > 0)
            || wallet_picos > 0 && !self.contains(Self::WALLET_REQUIRED)
        {
            return Err(invalid(
                "accounting_flags",
                "wallet participation disagrees with actual debit",
            ));
        }
        Ok(())
    }
}
flags!(PricingFlagsV24, 0b111);
impl PricingFlagsV24 {
    pub const UNPRICED: u32 = 1;
    pub const UNKNOWN_USAGE: u32 = 2;
    pub const ADJUSTMENT: u32 = 4;
    pub const fn has_issue(self) -> bool {
        self.0 & 3 != 0
    }
}
flags!(UsageFlagsV24, (1 << 20) - 1);
impl UsageFlagsV24 {
    pub const CATEGORY_UNCACHED: u32 = 1 << 10;
    pub const CATEGORY_READ: u32 = 1 << 11;
    pub const CATEGORY_WRITE: u32 = 1 << 12;
    pub const CATEGORY_OUTPUT: u32 = 1 << 13;
    pub const INPUT_APPLICABLE: u32 = 1 << 14;
    pub const CACHE_PAIR_COMPLETE: u32 = 1 << 15;
    pub const SPEED_OUTPUT_COMPLETE: u32 = 1 << 16;
    pub const CALL_COUNT_KNOWN: u32 = 1 << 19;
    pub const REQUEST_STATUS_MASK: u32 = 3 << 17;

    pub const fn known_bit(index: usize) -> u32 {
        1 << (2 + index)
    }
    pub const fn known(self, index: usize) -> bool {
        self.contains(Self::known_bit(index))
    }
    pub const fn status(self) -> Option<UsageStatusV22> {
        decode_status(self.0 & 3)
    }
    pub const fn request_status(self) -> Option<UsageStatusV22> {
        decode_status((self.0 >> 17) & 3)
    }
    pub fn with_status(self, status: Option<UsageStatusV22>) -> Self {
        Self((self.0 & !3) | encode_status(status))
    }
    pub fn with_request_status(self, status: Option<UsageStatusV22>) -> Self {
        Self((self.0 & !Self::REQUEST_STATUS_MASK) | (encode_status(status) << 17))
    }
    pub fn validate_location(self, tool: bool) -> Result<(), EvidenceV24Error> {
        if tool && self.0 & Self::REQUEST_STATUS_MASK != 0
            || !tool && self.contains(Self::CALL_COUNT_KNOWN)
        {
            return Err(invalid("usage_flags", "flag belongs to the other row kind"));
        }
        Ok(())
    }
}
const fn encode_status(status: Option<UsageStatusV22>) -> u32 {
    match status {
        None => 0,
        Some(UsageStatusV22::NonFinal) => 1,
        Some(UsageStatusV22::FinalPartial) => 2,
        Some(UsageStatusV22::FinalComplete) => 3,
    }
}
const fn decode_status(bits: u32) -> Option<UsageStatusV22> {
    match bits {
        1 => Some(UsageStatusV22::NonFinal),
        2 => Some(UsageStatusV22::FinalPartial),
        3 => Some(UsageStatusV22::FinalComplete),
        _ => None,
    }
}
