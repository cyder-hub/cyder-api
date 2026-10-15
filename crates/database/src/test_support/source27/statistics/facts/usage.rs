use cyder_domain::{
    statistics::self_statistics::{SelfStatisticsUsageQuantity, SelfStatisticsUsageRole},
    usage::v2::{UsageQuantityKey, UsageQuantitySource, UsageQuantityValue, UsageUnknownReason},
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};

use super::{PersistenceError, integrity};

#[derive(QueryableByName)]
pub(in crate::source27_statistics) struct QuantityRow {
    #[diesel(sql_type = BigInt)]
    pub component_ordinal: i64,
    #[diesel(sql_type = Text)]
    measure: String,
    #[diesel(sql_type = Text)]
    direction: String,
    #[diesel(sql_type = Text)]
    modality: String,
    #[diesel(sql_type = Text)]
    cache_kind: String,
    #[diesel(sql_type = Text)]
    purpose: String,
    #[diesel(sql_type = Text)]
    observation_scope: String,
    #[diesel(sql_type = Text)]
    accounting_role: String,
    #[diesel(sql_type = Text)]
    availability: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    quantity: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    source: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    unknown_reason: Option<String>,
}

impl QuantityRow {
    pub(in crate::source27_statistics) fn quantity(
        &self,
    ) -> Result<SelfStatisticsUsageQuantity, PersistenceError> {
        let key: UsageQuantityKey = serde_json::from_value(serde_json::json!({
            "measure": self.measure, "direction": self.direction,
            "modality": self.modality, "cache": self.cache_kind,
            "purpose": self.purpose, "scope": self.observation_scope,
        }))
        .map_err(|_| integrity("invalid retained quantity key"))?;
        key.validate().map_err(integrity)?;
        let role = match self.accounting_role.as_str() {
            "CHARGEABLE" => SelfStatisticsUsageRole::Chargeable,
            "BILLABLE_LEAF" => SelfStatisticsUsageRole::BillableLeaf,
            "BILLABLE_CONTAINER" => SelfStatisticsUsageRole::BillableContainer,
            "RECONCILIATION_TOTAL" => SelfStatisticsUsageRole::ReconciliationTotal,
            "DETAIL" => SelfStatisticsUsageRole::Detail,
            _ => return Err(integrity("invalid retained accounting role")),
        };
        let value = match (self.availability.as_str(), self.quantity) {
            ("KNOWN", Some(value)) if value >= 0 && self.unknown_reason.is_none() => {
                let source = match self.source.as_deref() {
                    Some("PROVIDER_REPORTED") => UsageQuantitySource::ProviderReported,
                    Some("GATEWAY_OBSERVED") => UsageQuantitySource::GatewayObserved,
                    Some("CONTRACT_GUARANTEED") => UsageQuantitySource::ContractGuaranteed,
                    Some("CALCULATED_RESIDUAL") => UsageQuantitySource::CalculatedResidual,
                    _ => return Err(integrity("invalid retained quantity source")),
                };
                UsageQuantityValue::Known {
                    quantity: value as u64,
                    source,
                }
            }
            ("UNKNOWN", None) if self.source.is_none() => {
                let reason = match self.unknown_reason.as_deref() {
                    Some("NOT_OBSERVED") => UsageUnknownReason::NotObserved,
                    Some("MISSING_PARTITION_MEMBER") => UsageUnknownReason::MissingPartitionMember,
                    Some("CONFLICTING_OBSERVATION") => UsageUnknownReason::ConflictingObservation,
                    Some("ARITHMETIC_OVERFLOW") => UsageUnknownReason::ArithmeticOverflow,
                    Some("SNAPSHOT_REGRESSION") => UsageUnknownReason::SnapshotRegression,
                    Some("TERMINAL_NOT_OBSERVED") => UsageUnknownReason::TerminalNotObserved,
                    _ => return Err(integrity("invalid retained unknown reason")),
                };
                UsageQuantityValue::Unknown { reason }
            }
            ("NOT_APPLICABLE", None) if self.source.is_none() && self.unknown_reason.is_none() => {
                UsageQuantityValue::NotApplicable
            }
            _ => return Err(integrity("invalid retained quantity availability")),
        };
        Ok(SelfStatisticsUsageQuantity {
            component_ordinal: u16::try_from(self.component_ordinal)
                .map_err(|_| integrity("invalid component ordinal"))?,
            key,
            role,
            value,
        })
    }
}
