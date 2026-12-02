use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageStatus {
    FinalComplete,
    FinalPartial,
    NonFinal,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PricingStatus {
    Rated,
    PartiallyRated,
    Unrated,
    RatingFailed,
    NotBillable,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WalletSettlementStatus {
    NotRequired,
    Settled,
    PartiallySettled,
    Unsettled,
}

/// Selected by the authenticated gateway entry, independently of the consumer Key.
/// This saved-row type is not a client request option.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RequestSource {
    #[default]
    Standard,
    AdminDiagnostic,
}
impl RequestSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "STANDARD",
            Self::AdminDiagnostic => "ADMIN_DIAGNOSTIC",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TransformStatus {
    NotExecuted,
    Passthrough,
    Converted,
    Lossy,
    Rejected,
    Error,
    Unknown,
}
impl TransformStatus {
    pub const ALL: [Self; 7] = [
        Self::NotExecuted,
        Self::Passthrough,
        Self::Converted,
        Self::Lossy,
        Self::Rejected,
        Self::Error,
        Self::Unknown,
    ];
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotExecuted => "NOT_EXECUTED",
            Self::Passthrough => "PASSTHROUGH",
            Self::Converted => "CONVERTED",
            Self::Lossy => "LOSSY",
            Self::Rejected => "REJECTED",
            Self::Error => "ERROR",
            Self::Unknown => "UNKNOWN",
        }
    }
}
