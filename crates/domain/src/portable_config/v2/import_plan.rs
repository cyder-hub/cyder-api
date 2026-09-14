use chrono::{DateTime, Utc};
use thiserror::Error;

use super::{V2Manifest, ValidatedV2Manifest};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CurrentImportPlanDisposition {
    ExpiredApiKeyDiscarded { count: usize },
    ExpiredPricingAdjustmentDiscarded { count: usize },
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum CurrentImportPlanError {
    #[error("Portable import evaluation timestamp is invalid")]
    InvalidEvaluationTimestamp,
}

#[derive(Clone, PartialEq, Eq)]
pub struct CurrentImportPlan {
    manifest: V2Manifest,
    dispositions: Vec<CurrentImportPlanDisposition>,
}

impl CurrentImportPlan {
    pub fn from_v2(
        manifest: ValidatedV2Manifest,
        evaluated_at: i64,
    ) -> Result<Self, CurrentImportPlanError> {
        validate_evaluation_timestamp(evaluated_at)?;
        let mut manifest = manifest.into_manifest();
        let original_key_count = manifest.modules.downstream_api_key.api_keys.len();
        manifest.modules.downstream_api_key.api_keys.retain(|key| {
            key.expires_at
                .is_none_or(|expires_at| expires_at > evaluated_at)
        });
        let original_adjustment_count = manifest
            .modules
            .cost_configuration
            .pricing_adjustments
            .len();
        manifest
            .modules
            .cost_configuration
            .pricing_adjustments
            .retain(|adjustment| {
                adjustment.stopped_at.unwrap_or(adjustment.ends_at) > evaluated_at
            });

        let mut dispositions = Vec::new();
        let expired_keys = original_key_count - manifest.modules.downstream_api_key.api_keys.len();
        if expired_keys > 0 {
            dispositions.push(CurrentImportPlanDisposition::ExpiredApiKeyDiscarded {
                count: expired_keys,
            });
        }
        let expired_adjustments = original_adjustment_count
            - manifest
                .modules
                .cost_configuration
                .pricing_adjustments
                .len();
        if expired_adjustments > 0 {
            dispositions.push(
                CurrentImportPlanDisposition::ExpiredPricingAdjustmentDiscarded {
                    count: expired_adjustments,
                },
            );
        }

        Ok(Self {
            manifest,
            dispositions,
        })
    }

    pub fn manifest(&self) -> &V2Manifest {
        &self.manifest
    }

    pub fn dispositions(&self) -> &[CurrentImportPlanDisposition] {
        &self.dispositions
    }

    pub fn into_parts(self) -> (V2Manifest, Vec<CurrentImportPlanDisposition>) {
        (self.manifest, self.dispositions)
    }
}

fn validate_evaluation_timestamp(value: i64) -> Result<(), CurrentImportPlanError> {
    if value < 0 || DateTime::<Utc>::from_timestamp_millis(value).is_none() {
        Err(CurrentImportPlanError::InvalidEvaluationTimestamp)
    } else {
        Ok(())
    }
}
