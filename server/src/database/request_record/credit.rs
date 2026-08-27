use super::{error::EvidenceTransactionError, *};

#[allow(clippy::too_many_arguments)]
pub(super) fn validate_credit_persistence_basis(
    request_api_key_id: i64,
    context: &BillingContextSnapshot,
    settlement: &CreditSettlementDraft,
    transaction: Option<&CreditTransactionDraft>,
    mutation: &CreditProjectionMutationDraft,
    account: &CreditAccountRow,
    projection: &CreditBalanceProjectionRow,
    fx_fact: &FxRateFactRow,
    fx_observation: &FxRateObservationRow,
) -> Result<(), EvidenceTransactionError> {
    let credit = context
        .credit
        .as_ref()
        .ok_or(EvidenceTransactionError::Injected)?;
    let fx = context
        .fx
        .as_ref()
        .ok_or(EvidenceTransactionError::Injected)?;
    let frozen_unknown = i64::try_from(credit.facts.unknown_exposure_count)
        .map_err(|_| EvidenceTransactionError::Injected)?;
    let account_lifecycle_matches_admission = credit.facts.status == CreditAccountStatus::Open
        && match account.status {
            CreditAccountStatus::Open => {
                account.revision == credit.facts.revision.account && account.closed_at.is_none()
            }
            CreditAccountStatus::Closed => {
                credit.facts.revision.account.checked_add(1) == Some(account.revision)
                    && account.closed_at.is_some()
            }
        };
    if context.billing_mode != crate::schema::enum_def::BillingMode::Metered
        || account.id != settlement.credit_account_id
        || account.id != credit.facts.account_id
        || account.api_key_id != request_api_key_id
        || account.api_key_id != credit.facts.api_key_id
        || account.currency != settlement.account_currency
        || account.currency != credit.facts.currency
        || !account_lifecycle_matches_admission
        || projection.credit_account_id != account.id
        || projection.revision < 0
        || projection.revision < credit.facts.revision.projection
        || projection.consumed_amount_picos < 0
        || projection.unknown_exposure_count < 0
        || (projection.revision == 0 && projection.last_transaction_id.is_some())
        || (projection.revision == credit.facts.revision.projection
            && (projection.available_amount_picos != credit.facts.available_amount_picos
                || projection.consumed_amount_picos != credit.facts.consumed_amount_picos
                || projection.unknown_exposure_count != frozen_unknown))
    {
        return Err(EvidenceTransactionError::Injected);
    }

    let expected_transaction_amount = settlement
        .converted_amount_picos
        .filter(|amount| *amount > 0)
        .and_then(|amount| amount.checked_neg());
    if transaction.map(|draft| (draft.kind, draft.amount_picos))
        != expected_transaction_amount.map(|amount| (CreditTransactionKind::CostDebit, amount))
        || mutation.available_amount_delta_picos
            != settlement
                .converted_amount_picos
                .unwrap_or_default()
                .checked_neg()
                .ok_or(EvidenceTransactionError::Injected)?
        || mutation.consumed_amount_delta_picos
            != settlement.converted_amount_picos.unwrap_or_default()
        || mutation.unknown_exposure_delta != settlement.unknown_exposure_delta
    {
        return Err(EvidenceTransactionError::Injected);
    }

    if fx.fact_id != settlement.fx_rate_fact_id
        || fx_fact.id != fx.fact_id
        || fx_fact.observation_id != fx.observation_id
        || fx_observation.id != fx.observation_id
        || fx_observation.provider != fx.provider
        || fx_observation.provider_date != fx.provider_date
        || fx_observation.published_at != fx.published_at
        || fx_observation.fetched_at != fx.fetched_at
        || fx_observation.created_at != fx.created_at
        || fx_fact.provider_date != fx.provider_date
        || fx_fact.published_at != fx.published_at
        || fx_fact.effective_at != fx.effective_at
        || fx.published_at > context.pricing_at
        || fx.fetched_at > context.pricing_at
        || fx.effective_at > context.pricing_at
        || fx.created_at > context.pricing_at
        || fx.account_currency.as_str() != account.currency.as_str()
    {
        return Err(EvidenceTransactionError::Injected);
    }
    if fx.readiness_anchor_only {
        if fx.source_currency != fx.account_currency
            || fx.ratio.numerator() != 1
            || fx.ratio.denominator() != 1
            || fx.derivation.is_some()
        {
            return Err(EvidenceTransactionError::Injected);
        }
    } else if fx_fact.base_currency != fx.source_currency.as_str()
        || fx_fact.quote_currency != fx.account_currency.as_str()
        || fx_fact.rate_numerator != fx.ratio.numerator()
        || fx_fact.rate_denominator != fx.ratio.denominator()
        || fx.derivation != Some(fx_fact.derivation)
    {
        return Err(EvidenceTransactionError::Injected);
    }
    Ok(())
}

pub(super) fn apply_credit_projection_mutation(
    projection: &mut CreditBalanceProjectionRow,
    mutation: &CreditProjectionMutationDraft,
    transaction_id: Option<i64>,
    persisted_at: i64,
) -> Result<(), EvidenceTransactionError> {
    projection.revision = projection
        .revision
        .checked_add(1)
        .ok_or(EvidenceTransactionError::Injected)?;
    projection.available_amount_picos = projection
        .available_amount_picos
        .checked_add(mutation.available_amount_delta_picos)
        .ok_or(EvidenceTransactionError::Injected)?;
    projection.consumed_amount_picos = projection
        .consumed_amount_picos
        .checked_add(mutation.consumed_amount_delta_picos)
        .ok_or(EvidenceTransactionError::Injected)?;
    projection.unknown_exposure_count = projection
        .unknown_exposure_count
        .checked_add(
            i64::try_from(mutation.unknown_exposure_delta)
                .map_err(|_| EvidenceTransactionError::Injected)?,
        )
        .ok_or(EvidenceTransactionError::Injected)?;
    if projection.consumed_amount_picos < 0 || projection.unknown_exposure_count < 0 {
        return Err(EvidenceTransactionError::Injected);
    }
    if let Some(transaction_id) = transaction_id {
        projection.last_transaction_id = Some(transaction_id);
    }
    projection.updated_at = projection.updated_at.max(persisted_at);
    Ok(())
}

pub(super) fn credit_account_snapshot(
    account: CreditAccountRow,
    projection: CreditBalanceProjectionRow,
) -> Result<CreditAccountSnapshot, EvidenceTransactionError> {
    if account.id <= 0
        || account.api_key_id <= 0
        || account.revision < 0
        || account.created_at < 0
        || account.updated_at < account.created_at
        || projection.credit_account_id != account.id
        || projection.revision < 0
        || projection.consumed_amount_picos < 0
        || projection.updated_at < 0
        || (projection.revision == 0 && projection.last_transaction_id.is_some())
    {
        return Err(EvidenceTransactionError::Injected);
    }
    Ok(CreditAccountSnapshot {
        id: account.id,
        api_key_id: account.api_key_id,
        currency: account.currency,
        status: account.status,
        revision: account.revision,
        created_at: account.created_at,
        updated_at: account.updated_at,
        closed_at: account.closed_at,
        projection: CreditProjectionSnapshot {
            credit_account_id: projection.credit_account_id,
            revision: projection.revision,
            available_amount_picos: projection.available_amount_picos,
            consumed_amount_picos: projection.consumed_amount_picos,
            unknown_exposure_count: u64::try_from(projection.unknown_exposure_count)
                .map_err(|_| EvidenceTransactionError::Injected)?,
            last_transaction_id: projection.last_transaction_id,
            updated_at: projection.updated_at,
        },
    })
}
