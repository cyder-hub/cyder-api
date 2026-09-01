use serde::{Deserialize, Deserializer, Serialize, de};
use thiserror::Error;

use crate::logical_model::{RequestedModelNamespace, RequestedModelVariant};

use super::CostAnalysisFilter;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum CostAnalysisFilterValidationError {
    #[error("logical_model_id must be a positive integer")]
    InvalidLogicalModelId,
    #[error("logical_model_id conflicts with requested_model_namespace {namespace:?}")]
    LogicalModelNamespaceConflict { namespace: RequestedModelNamespace },
    #[error("logical_model_id conflicts with requested_model_variant UNKNOWN")]
    LogicalModelUnknownVariantConflict,
    #[error("requested_model_namespace UNKNOWN conflicts with requested_model_variant {variant:?}")]
    UnknownNamespaceVariantConflict { variant: RequestedModelVariant },
}

impl CostAnalysisFilter {
    pub fn validate(&self) -> Result<(), CostAnalysisFilterValidationError> {
        if self.logical_model_id.is_some_and(|id| id <= 0) {
            return Err(CostAnalysisFilterValidationError::InvalidLogicalModelId);
        }

        if self.logical_model_id.is_some() {
            if let Some(
                namespace @ (RequestedModelNamespace::Direct | RequestedModelNamespace::Unknown),
            ) = self.requested_model_namespace
            {
                return Err(
                    CostAnalysisFilterValidationError::LogicalModelNamespaceConflict { namespace },
                );
            }
            if self.requested_model_variant == Some(RequestedModelVariant::Unknown) {
                return Err(CostAnalysisFilterValidationError::LogicalModelUnknownVariantConflict);
            }
        }

        if self.requested_model_namespace == Some(RequestedModelNamespace::Unknown) {
            if let Some(variant @ (RequestedModelVariant::Base | RequestedModelVariant::Suffix)) =
                self.requested_model_variant
            {
                return Err(
                    CostAnalysisFilterValidationError::UnknownNamespaceVariantConflict { variant },
                );
            }
        }

        Ok(())
    }
}

/// Stable identity for the Logical Model Top-N dimension.
///
/// Unit variants keep direct, unresolved Logical, and unknown requests
/// distinct without reserving sentinel IDs.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CostAnalysisLogicalBucket {
    LogicalModel {
        logical_model_id: i64,
        snapshot_label: String,
        exists: bool,
    },
    Direct,
    UnresolvedLogical,
    Unknown,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum CostAnalysisLogicalBucketKind {
    LogicalModel,
    Direct,
    UnresolvedLogical,
    Unknown,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LogicalModelBucketWire {
    kind: CostAnalysisLogicalBucketKind,
    logical_model_id: i64,
    snapshot_label: String,
    exists: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EmptyBucketWire {
    kind: CostAnalysisLogicalBucketKind,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum CostAnalysisLogicalBucketWire {
    LogicalModel(LogicalModelBucketWire),
    Empty(EmptyBucketWire),
}

impl<'de> Deserialize<'de> for CostAnalysisLogicalBucket {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        match CostAnalysisLogicalBucketWire::deserialize(deserializer)? {
            CostAnalysisLogicalBucketWire::LogicalModel(wire) => {
                if !matches!(wire.kind, CostAnalysisLogicalBucketKind::LogicalModel) {
                    return Err(de::Error::custom(
                        "non-LOGICAL_MODEL bucket must not contain Logical fields",
                    ));
                }
                Self::logical_model(wire.logical_model_id, wire.snapshot_label, wire.exists)
                    .map_err(de::Error::custom)
            }
            CostAnalysisLogicalBucketWire::Empty(wire) => match wire.kind {
                CostAnalysisLogicalBucketKind::Direct => Ok(Self::Direct),
                CostAnalysisLogicalBucketKind::UnresolvedLogical => Ok(Self::UnresolvedLogical),
                CostAnalysisLogicalBucketKind::Unknown => Ok(Self::Unknown),
                CostAnalysisLogicalBucketKind::LogicalModel => Err(de::Error::custom(
                    "LOGICAL_MODEL bucket requires id, snapshot label, and exists",
                )),
            },
        }
    }
}

impl CostAnalysisLogicalBucket {
    pub fn logical_model(
        logical_model_id: i64,
        snapshot_label: String,
        exists: bool,
    ) -> Result<Self, CostAnalysisLogicalBucketError> {
        if logical_model_id <= 0 {
            return Err(CostAnalysisLogicalBucketError::InvalidLogicalModelId);
        }
        if snapshot_label.is_empty() {
            return Err(CostAnalysisLogicalBucketError::EmptySnapshotLabel);
        }
        Ok(Self::LogicalModel {
            logical_model_id,
            snapshot_label,
            exists,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum CostAnalysisLogicalBucketError {
    #[error("logical model bucket id must be a positive integer")]
    InvalidLogicalModelId,
    #[error("logical model bucket snapshot label must not be empty")]
    EmptySnapshotLabel,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn r54_cost_filter_conflicts_are_rejected_in_the_domain() {
        let valid = [
            CostAnalysisFilter::default(),
            CostAnalysisFilter {
                logical_model_id: Some(7),
                ..CostAnalysisFilter::default()
            },
            CostAnalysisFilter {
                logical_model_id: Some(7),
                requested_model_namespace: Some(RequestedModelNamespace::Logical),
                requested_model_variant: Some(RequestedModelVariant::Suffix),
                ..CostAnalysisFilter::default()
            },
            CostAnalysisFilter {
                requested_model_namespace: Some(RequestedModelNamespace::Direct),
                requested_model_variant: Some(RequestedModelVariant::Suffix),
                ..CostAnalysisFilter::default()
            },
            CostAnalysisFilter {
                requested_model_namespace: Some(RequestedModelNamespace::Unknown),
                requested_model_variant: Some(RequestedModelVariant::Unknown),
                ..CostAnalysisFilter::default()
            },
        ];
        for filter in valid {
            assert_eq!(
                filter.validate(),
                Ok(()),
                "unexpected invalid filter {filter:?}"
            );
        }

        let invalid = [
            (
                CostAnalysisFilter {
                    logical_model_id: Some(0),
                    ..CostAnalysisFilter::default()
                },
                CostAnalysisFilterValidationError::InvalidLogicalModelId,
            ),
            (
                CostAnalysisFilter {
                    logical_model_id: Some(7),
                    requested_model_namespace: Some(RequestedModelNamespace::Direct),
                    ..CostAnalysisFilter::default()
                },
                CostAnalysisFilterValidationError::LogicalModelNamespaceConflict {
                    namespace: RequestedModelNamespace::Direct,
                },
            ),
            (
                CostAnalysisFilter {
                    logical_model_id: Some(7),
                    requested_model_variant: Some(RequestedModelVariant::Unknown),
                    ..CostAnalysisFilter::default()
                },
                CostAnalysisFilterValidationError::LogicalModelUnknownVariantConflict,
            ),
            (
                CostAnalysisFilter {
                    requested_model_namespace: Some(RequestedModelNamespace::Unknown),
                    requested_model_variant: Some(RequestedModelVariant::Base),
                    ..CostAnalysisFilter::default()
                },
                CostAnalysisFilterValidationError::UnknownNamespaceVariantConflict {
                    variant: RequestedModelVariant::Base,
                },
            ),
        ];
        for (filter, expected) in invalid {
            assert_eq!(filter.validate(), Err(expected));
        }
    }

    #[test]
    fn r54_cost_logical_bucket_is_tagged_without_sentinel_ids() {
        let logical = CostAnalysisLogicalBucket::logical_model(
            7,
            "logical-at-request-time".to_string(),
            false,
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(logical).unwrap(),
            serde_json::json!({
                "kind": "LOGICAL_MODEL",
                "logical_model_id": 7,
                "snapshot_label": "logical-at-request-time",
                "exists": false
            })
        );
        assert_eq!(
            serde_json::to_value(CostAnalysisLogicalBucket::Direct).unwrap(),
            serde_json::json!({"kind": "DIRECT"})
        );
        assert_eq!(
            serde_json::to_value(CostAnalysisLogicalBucket::UnresolvedLogical).unwrap(),
            serde_json::json!({"kind": "UNRESOLVED_LOGICAL"})
        );
        assert_eq!(
            serde_json::to_value(CostAnalysisLogicalBucket::Unknown).unwrap(),
            serde_json::json!({"kind": "UNKNOWN"})
        );
        assert_eq!(
            CostAnalysisLogicalBucket::logical_model(0, "zero".to_string(), true),
            Err(CostAnalysisLogicalBucketError::InvalidLogicalModelId)
        );
        assert_eq!(
            CostAnalysisLogicalBucket::logical_model(7, String::new(), true),
            Err(CostAnalysisLogicalBucketError::EmptySnapshotLabel)
        );
        assert!(
            serde_json::from_value::<CostAnalysisLogicalBucket>(serde_json::json!({
                "kind": "DIRECT",
                "logical_model_id": 0
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<CostAnalysisLogicalBucket>(serde_json::json!({
                "kind": "SENTINEL"
            }))
            .is_err()
        );
    }
}
