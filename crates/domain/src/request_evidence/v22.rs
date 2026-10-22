//! Format 22 is one terminal input, four row shapes and two bounded JSON bodies.
//! It has no component entity, terminal hash, per-body schema or runtime I/O.
mod billing;
mod fields;
pub(crate) mod memory;
mod patch;
mod projection;
mod rows;
mod scalar;
mod validate;

pub use billing::*;
pub use fields::*;
pub use patch::*;
pub use projection::*;
pub use rows::*;
pub use scalar::*;

use crate::canonical::{CanonicalJsonCodec, MAX_CANONICAL_JSON_DEPTH};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const RECORD_FORMAT_VERSION_V22: u32 = 22;
// Preserve the existing terminal buffer ceiling without depending on V21 DTOs.
pub const MAX_TERMINAL_V22_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_PRICING_ISSUES_V22: usize = crate::cost::rating::v4::MAX_COST_ISSUES_V4;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("invalid V22 {field}: {reason}")]
pub struct EvidenceV22Error {
    pub field: &'static str,
    pub reason: &'static str,
}
pub(super) fn invalid(field: &'static str, reason: &'static str) -> EvidenceV22Error {
    EvidenceV22Error { field, reason }
}
fn codec() -> CanonicalJsonCodec {
    CanonicalJsonCodec::try_new(MAX_TERMINAL_V22_BYTES, MAX_CANONICAL_JSON_DEPTH)
        .expect("fixed V22 codec limits are positive")
}

fn decode_object(input: &[u8]) -> Result<serde_json::Value, EvidenceV22Error> {
    let value: serde_json::Value = codec()
        .decode(input)
        .map_err(|_| invalid("terminal", "invalid closed JSON, duplicate key or bounds"))?;
    // Serde struct visitors also accept positional arrays. Stored bodies
    // and references are objects; arrays are only the named collections.
    fn arrays(value: &serde_json::Value, field: Option<&str>) -> bool {
        match value {
            serde_json::Value::Array(items) => {
                matches!(
                    field,
                    Some(
                        "usage"
                            | "images"
                            | "issues"
                            | "fx"
                            | "uses"
                            | "version_ids"
                            | "planned_rules"
                            | "overrides"
                            | "conflicts"
                            | "artifacts"
                    )
                ) && items.iter().all(|item| arrays(item, None))
            }
            serde_json::Value::Object(fields) => {
                fields.iter().all(|(name, value)| arrays(value, Some(name)))
            }
            _ => true,
        }
    }
    if !value.is_object() || !arrays(&value, None) {
        return Err(invalid(
            "terminal",
            "bodies and historical references require object shapes",
        ));
    }
    Ok(value)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalRecordInputV22 {
    pub record: RequestRecordV22,
    pub data: RequestRecordDataV22,
    pub tool: Option<RequestRecordToolV22>,
    pub artifacts: Vec<RequestArtifactV22>,
}

/// Only this validated, immutable value may cross the future Writer boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalRecordV22(TerminalRecordInputV22, usize);

impl TerminalRecordV22 {
    pub fn try_new(mut input: TerminalRecordInputV22) -> Result<Self, EvidenceV22Error> {
        // The fixed UUID is copied into its exact canonical representation;
        // callers cannot hide an unrelated oversized String capacity here.
        input.record.request_id = super::RequestRecordId::parse(input.record.request_id.as_str())
            .map_err(|_| invalid("request_id", "invalid UUID"))?;
        validate::terminal(&input)?;
        let bytes = codec()
            .encode(&input)
            .map_err(|_| invalid("terminal", "JSON exceeds byte/depth bounds"))?;
        Ok(Self(input, bytes.len()))
    }
    pub fn canonical_size_bytes(&self) -> usize {
        self.1
    }
    pub fn decode(input: &[u8]) -> Result<Self, EvidenceV22Error> {
        let value = decode_object(input)?;
        let input = serde_json::from_value(value)
            .map_err(|_| invalid("terminal", "invalid closed JSON field type"))?;
        Self::try_new(input)
    }
    pub fn encode(&self) -> Result<Vec<u8>, EvidenceV22Error> {
        codec()
            .encode(&self.0)
            .map(|b| b.into_vec())
            .map_err(|_| invalid("terminal", "JSON exceeds byte/depth bounds"))
    }
    pub fn input(&self) -> &TerminalRecordInputV22 {
        &self.0
    }
    pub fn into_input(self) -> TerminalRecordInputV22 {
        self.0
    }
    pub fn detail_json(&self) -> String {
        String::from_utf8(
            codec()
                .encode(&self.0.data.detail_json)
                .expect("validated detail")
                .into_vec(),
        )
        .expect("JSON is UTF-8")
    }
    pub fn billing_json(&self) -> String {
        String::from_utf8(
            codec()
                .encode(&self.0.data.billing_json)
                .expect("validated billing")
                .into_vec(),
        )
        .expect("JSON is UTF-8")
    }
    /// Batch lookup plan only, never a persisted generic reference table.
    pub fn historical_references(&self) -> HistoricalReferencesV22 {
        let b = &self.0.data.billing_json;
        HistoricalReferencesV22 {
            primary: OwnerHistoricalReferencesV22 {
                model_version_id: self.0.record.model_version_id,
                billing_profile_version_id: b.billing_profile_version_id,
                rate_card_version_id: b.rate_card_version_id,
                schedule_version_id: b.schedule.as_ref().map(|s| s.schedule_version_id),
                pricing_adjustment_id: b.pricing_adjustment_id,
            },
            tool: b.tool.as_ref().zip(self.0.tool.as_ref()).map(|(b, row)| {
                OwnerHistoricalReferencesV22 {
                    model_version_id: Some(row.tool_model_version_id),
                    billing_profile_version_id: b.billing_profile_version_id,
                    rate_card_version_id: b.rate_card_version_id,
                    schedule_version_id: b.schedule.as_ref().map(|s| s.schedule_version_id),
                    pricing_adjustment_id: b.pricing_adjustment_id,
                }
            }),
            patch_version_ids: self
                .0
                .data
                .detail_json
                .patch
                .as_ref()
                .map(|p| p.version_ids.clone())
                .unwrap_or_default(),
            fx_rate_fact_ids: b.fx.iter().map(|r| r.fx_rate_fact_id).collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnerHistoricalReferencesV22 {
    pub model_version_id: Option<FactIdV22>,
    pub billing_profile_version_id: Option<FactIdV22>,
    pub rate_card_version_id: Option<FactIdV22>,
    pub schedule_version_id: Option<FactIdV22>,
    pub pricing_adjustment_id: Option<FactIdV22>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoricalReferencesV22 {
    pub primary: OwnerHistoricalReferencesV22,
    pub tool: Option<OwnerHistoricalReferencesV22>,
    pub patch_version_ids: Vec<FactIdV22>,
    pub fx_rate_fact_ids: Vec<FactIdV22>,
}

#[cfg(test)]
mod tests;
