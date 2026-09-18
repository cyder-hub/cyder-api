use bincode::{Decode, Encode};
use serde::{Deserialize, Serialize};

/// Historical reported-value discriminator. Not a channel configuration option.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default, Encode, Decode,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReportedCostProfile {
    #[default]
    None,
    OpenrouterUsageCostUsd,
}

impl ReportedCostProfile {
    pub const ALL: [Self; 2] = [Self::None, Self::OpenrouterUsageCostUsd];
}
