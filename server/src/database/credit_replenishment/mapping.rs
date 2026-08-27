use super::*;

pub(super) fn decode_version(
    row: CreditReplenishmentPlanVersionRow,
) -> Result<CreditReplenishmentPlanVersionSnapshot, CreditReplenishmentRepositoryError> {
    let terms = match row.mode {
        CreditReplenishmentMode::FixedGrant => CreditReplenishmentTerms::fixed_grant(
            row.amount_picos,
            row.cap_amount_picos.ok_or_else(|| {
                CreditReplenishmentRepositoryError::Integrity(
                    "FIXED_GRANT version is missing cap".to_string(),
                )
            })?,
        ),
        CreditReplenishmentMode::TopUpTo => {
            if row.cap_amount_picos.is_some() {
                return Err(CreditReplenishmentRepositoryError::Integrity(
                    "TOP_UP_TO version has a cap".to_string(),
                ));
            }
            CreditReplenishmentTerms::top_up_to(row.amount_picos)
        }
    }?;
    if terms.mode() != row.mode
        || row.id <= 0
        || row.plan_id <= 0
        || row.version <= 0
        || row.effective_from < 0
        || row.created_at < 0
        || row.timezone.trim() != row.timezone
        || row.timezone.parse::<Tz>().ok().map(|value| value.name()) != Some(row.timezone.as_str())
    {
        return Err(CreditReplenishmentRepositoryError::Integrity(
            "invalid replenishment plan version".to_string(),
        ));
    }
    Ok(CreditReplenishmentPlanVersionSnapshot {
        id: row.id,
        version: row.version,
        mode: row.mode,
        amount_picos: row.amount_picos,
        cap_amount_picos: row.cap_amount_picos,
        interval: row.interval_kind,
        timezone: row.timezone,
        effective_from: row.effective_from,
        created_at: row.created_at,
    })
}

pub(super) fn decode_plan(
    row: CreditReplenishmentPlanRow,
    version: CreditReplenishmentPlanVersionRow,
) -> Result<CreditReplenishmentPlanSnapshot, CreditReplenishmentRepositoryError> {
    if row.id <= 0
        || row.credit_account_id <= 0
        || row.revision <= 0
        || row.created_at < 0
        || row.updated_at < row.created_at
        || row.next_scheduled_at.is_some_and(|value| value < 0)
        || row.enabled != row.next_scheduled_at.is_some()
        || version.plan_id != row.id
    {
        return Err(CreditReplenishmentRepositoryError::Integrity(
            "invalid replenishment plan header".to_string(),
        ));
    }
    Ok(CreditReplenishmentPlanSnapshot {
        id: row.id,
        credit_account_id: row.credit_account_id,
        revision: row.revision,
        enabled: row.enabled,
        next_scheduled_at: row.next_scheduled_at,
        created_at: row.created_at,
        updated_at: row.updated_at,
        current_version: decode_version(version)?,
    })
}

pub(super) fn terms_for_version(
    version: &CreditReplenishmentPlanVersionSnapshot,
) -> Result<CreditReplenishmentTerms, CreditReplenishmentRepositoryError> {
    match version.mode {
        CreditReplenishmentMode::FixedGrant => CreditReplenishmentTerms::fixed_grant(
            version.amount_picos,
            version.cap_amount_picos.ok_or_else(|| {
                CreditReplenishmentRepositoryError::Integrity(
                    "FIXED_GRANT version is missing cap".to_string(),
                )
            })?,
        ),
        CreditReplenishmentMode::TopUpTo => {
            CreditReplenishmentTerms::top_up_to(version.amount_picos)
        }
    }
    .map_err(Into::into)
}

pub(super) fn boundary_for_version(
    version: &CreditReplenishmentPlanVersionSnapshot,
    scheduled_at: i64,
) -> Result<crate::domain::credit::CreditCycleBoundary, CreditReplenishmentRepositoryError> {
    let timezone = version.timezone.parse::<Tz>().map_err(|_| {
        CreditReplenishmentRepositoryError::Integrity(
            "persisted replenishment timezone is invalid".to_string(),
        )
    })?;
    let instant = Utc
        .timestamp_millis_opt(scheduled_at)
        .single()
        .ok_or_else(|| {
            CreditReplenishmentRepositoryError::Integrity(
                "persisted replenishment schedule is outside calendar range".to_string(),
            )
        })?;
    let boundary = cycle_containing(version.interval, timezone, instant)?;
    if boundary.scheduled_at_ms != scheduled_at {
        return Err(CreditReplenishmentRepositoryError::Integrity(
            "replenishment header is not on its version calendar boundary".to_string(),
        ));
    }
    Ok(boundary)
}

pub(super) fn applicable_version(
    versions: &[CreditReplenishmentPlanVersionSnapshot],
    scheduled_at: i64,
) -> Result<&CreditReplenishmentPlanVersionSnapshot, CreditReplenishmentRepositoryError> {
    versions
        .iter()
        .filter(|version| version.effective_from <= scheduled_at)
        .max_by_key(|version| (version.effective_from, version.version))
        .ok_or_else(|| {
            CreditReplenishmentRepositoryError::Integrity(
                "no replenishment plan version applies to the scheduled cycle".to_string(),
            )
        })
}

pub(super) fn next_schedule_after(
    versions: &[CreditReplenishmentPlanVersionSnapshot],
    current_boundary: &crate::domain::credit::CreditCycleBoundary,
) -> Result<i64, CreditReplenishmentRepositoryError> {
    let mut next_scheduled_at = next_cycle(current_boundary)?.scheduled_at_ms;
    if let Some(transition_at) = versions
        .iter()
        .filter(|version| version.effective_from > current_boundary.scheduled_at_ms)
        .map(|version| version.effective_from)
        .min()
    {
        next_scheduled_at = next_scheduled_at.min(transition_at);
    }
    let next_version = applicable_version(versions, next_scheduled_at)?;
    let _ = boundary_for_version(next_version, next_scheduled_at)?;
    Ok(next_scheduled_at)
}

pub(super) fn decode_projection_for_cycle(
    row: CreditBalanceProjectionRow,
) -> Result<CreditBalanceProjectionRow, CreditReplenishmentRepositoryError> {
    if row.credit_account_id <= 0
        || row.revision < 0
        || row.consumed_amount_picos < 0
        || row.unknown_exposure_count < 0
        || row.updated_at < 0
        || (row.revision == 0) != row.last_transaction_id.is_none()
    {
        return Err(CreditReplenishmentRepositoryError::Integrity(
            "invalid credit balance projection for replenishment".to_string(),
        ));
    }
    Ok(row)
}
