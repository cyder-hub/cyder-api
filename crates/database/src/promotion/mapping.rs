use super::*;

pub(super) fn target_columns(target: PromotionTarget) -> (&'static str, Option<i64>, Option<i64>) {
    match target {
        PromotionTarget::Provider { provider_id } => ("PROVIDER", Some(provider_id), None),
        PromotionTarget::Model { model_id } => ("MODEL", None, Some(model_id)),
    }
}

pub(super) fn decode_row(
    row: PromotionRow,
) -> Result<PersistedPromotion, PromotionRepositoryError> {
    let target = match (row.scope.as_str(), row.provider_id, row.model_id) {
        ("PROVIDER", Some(provider_id), None) => PromotionTarget::provider(provider_id)?,
        ("MODEL", None, Some(model_id)) => PromotionTarget::model(model_id)?,
        _ => {
            return Err(PromotionRepositoryError::StateConflict {
                operation: "decode persisted Promotion",
                reason: "invalid target discriminator",
            });
        }
    };
    let multiplier = PromotionMultiplier::from_ppm(row.multiplier_ppm).map_err(|_| {
        PromotionRepositoryError::StateConflict {
            operation: "decode persisted Promotion",
            reason: "invalid multiplier",
        }
    })?;
    let persisted = PersistedPromotion {
        id: row.id,
        name: row.name,
        description: row.description,
        target,
        multiplier,
        starts_at: row.starts_at,
        ends_at: row.ends_at,
        revision: row.revision,
        cancelled_at: row.cancelled_at,
        terminated_at: row.terminated_at,
        created_at: row.created_at,
        updated_at: row.updated_at,
    };
    PromotionMetadata::try_new(persisted.name.clone(), persisted.description.clone())?;
    let _ = persisted.snapshot();
    Ok(persisted)
}

pub(super) fn validate_interval(
    promotion_id: i64,
    target: PromotionTarget,
    multiplier: PromotionMultiplier,
    starts_at: i64,
    ends_at: Option<i64>,
) -> Result<(), PromotionRepositoryError> {
    PromotionSnapshot::try_new(
        promotion_id,
        0,
        target,
        multiplier,
        starts_at,
        ends_at,
        None,
        None,
    )?;
    Ok(())
}
