use super::rows::*;
use super::write::enum_text;
use super::*;
use crate::runtime::statement::Statement;
use cyder_domain::{
    cost::{
        pricing_schedule::PricingScheduleVersion, rate_card::ValidatedPricingPayload,
        rating::DiagnosticCostParticipation,
    },
    request_patch::RequestPatchRulesPayload,
};
use diesel::{
    backend::DieselReserveSpecialization,
    deserialize::FromSql,
    serialize::ToSql,
    sql_types::{BigInt, Binary, Bool, HasSqlType, Integer, SmallInt, Text},
};
use diesel_async::{AsyncConnection, RunQueryDsl};
use std::collections::{BTreeMap, BTreeSet};

fn ids(values: impl IntoIterator<Item = i64>) -> Result<String, TerminalStoreError> {
    serde_json::to_string(&values.into_iter().collect::<BTreeSet<_>>())
        .map_err(|_| TerminalStoreError::InvalidInput)
}

/// A finite batch per entity, independent of usage, image and price-item count.
/// Immutable version IDs are checked against their frozen owners, not current pointers.
pub(super) async fn validate<C>(
    conn: &mut C,
    input: &TerminalRequestInput,
    postgres: bool,
    control: &TerminalWriteControl,
) -> Result<(), TerminalStoreError>
where
    C: AsyncConnection + Send,
    for<'a> &'a mut C: RunQueryDsl<C>,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Integer>
        + HasSqlType<SmallInt>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    i32: ToSql<Integer, C::Backend> + FromSql<Integer, C::Backend>,
    i16: ToSql<SmallInt, C::Backend> + FromSql<SmallInt, C::Backend>,
    bool: ToSql<Bool, C::Backend> + FromSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    String: FromSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend> + FromSql<Binary, C::Backend>,
    ModelRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    ProfileRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    CardRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    ScheduleRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    AdjustmentRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    FxRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    PatchRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
{
    let terminal = input.terminal.input();
    let r = &terminal.record;
    let refs = input.terminal.historical_references();
    let owners = std::iter::once(&refs.primary)
        .chain(refs.tools.iter().map(|t| &t.owner))
        .collect::<Vec<_>>();
    let model_ids = ids(owners
        .iter()
        .filter_map(|o| o.model_version_id.map(|v| v.get())))?;
    // Only these two fixed backend grammars differ. IDs are one bound JSON array.
    let set = if postgres {
        "SELECT CAST(value AS BIGINT) FROM jsonb_array_elements_text($1::jsonb)"
    } else {
        "SELECT CAST(value AS BIGINT) FROM json_each($1)"
    };
    let models = diesel::sql_query(format!(
        "SELECT id,model_id,provider_id FROM model_version WHERE id IN ({set}) ORDER BY model_id,id"
    ))
    .bind::<Text, _>(model_ids)
    .load::<ModelRow>(&mut *conn)
    .await?;
    let models = models
        .into_iter()
        .map(|m| (m.id, m))
        .collect::<BTreeMap<_, _>>();
    for o in &owners {
        if o.model_version_id.is_some_and(|id| {
            models
                .get(&id.get())
                .is_none_or(|m| Some(m.provider_id) != r.provider_id.map(|p| p.get()))
        }) {
            return Err(TerminalStoreError::HistoricalReference("model version"));
        }
    }
    if let Some(id) = r.model_version_id {
        let m = &models[&id.get()];
        if Some(m.model_id) != r.model_id.map(|v| v.get())
            || Some(m.provider_id) != r.provider_id.map(|v| v.get())
        {
            return Err(TerminalStoreError::OwnerMismatch);
        }
    }
    // The exact same model row is written by adjustment deletion. Sorting avoids
    // inversions when the primary and the hosted tool use different models.
    for id in models.values().map(|m| m.model_id).collect::<BTreeSet<_>>() {
        if Statement::new("UPDATE model SET revision=revision WHERE id=$1")
            .bind::<BigInt, _>(id)
            .execute(&mut *conn)
            .await?
            != 1
        {
            return Err(TerminalStoreError::HistoricalReference("model root"));
        }
    }
    control.after_model_locks().await;
    let profiles = ids(owners
        .iter()
        .filter_map(|o| o.billing_profile_version_id.map(|v| v.get())))?;
    let profiles=diesel::sql_query(format!("SELECT v.id,v.model_id,p.billing_scene,v.accounting_mode,v.rate_card_id,v.created_at FROM model_billing_profile_version v JOIN model_billing_profile p ON p.id=v.profile_id AND p.model_id=v.model_id WHERE v.id IN ({set})"))
  .bind::<Text,_>(profiles).load::<ProfileRow>(&mut *conn).await?.into_iter().map(|v|(v.id,v)).collect::<BTreeMap<_,_>>();
    // Card roots also serialize reference creation with future-version cancellation.
    for id in profiles
        .values()
        .filter_map(|p| p.rate_card_id)
        .collect::<BTreeSet<_>>()
    {
        if Statement::new("UPDATE rate_card SET revision=revision WHERE id=$1")
            .bind::<BigInt, _>(id)
            .execute(&mut *conn)
            .await?
            != 1
        {
            return Err(TerminalStoreError::HistoricalReference("rate card root"));
        }
    }
    let cards = ids(owners
        .iter()
        .filter_map(|o| o.rate_card_version_id.map(|v| v.get())))?;
    let cards=diesel::sql_query(format!("SELECT v.id,v.rate_card_id,c.billing_scene,c.currency_code,v.effective_from,v.pricing_payload,v.schedule_id,v.cancelled_at FROM rate_card_version v JOIN rate_card c ON c.id=v.rate_card_id WHERE v.id IN ({set})"))
  .bind::<Text,_>(cards).load::<CardRow>(&mut *conn).await?.into_iter().map(|v|(v.id,v)).collect::<BTreeMap<_,_>>();
    let schedules = ids(owners
        .iter()
        .filter_map(|o| o.schedule_version_id.map(|v| v.get())))?;
    let schedules=diesel::sql_query(format!("SELECT id,schedule_id,effective_from,schedule_payload,cancelled_at,cancellation_reason,created_at FROM pricing_schedule_version WHERE id IN ({set})"))
  .bind::<Text,_>(schedules).load::<ScheduleRow>(&mut *conn).await?.into_iter().map(|v|(v.id,v)).collect::<BTreeMap<_,_>>();
    let adjustments = ids(owners
        .iter()
        .filter_map(|o| o.pricing_adjustment_id.map(|v| v.get())))?;
    let adjustments=diesel::sql_query(format!("SELECT id,model_id,factor_permille,starts_at,ends_at FROM pricing_adjustment WHERE id IN ({set})"))
  .bind::<Text,_>(adjustments).load::<AdjustmentRow>(&mut *conn).await?.into_iter().map(|v|(v.id,v)).collect::<BTreeMap<_,_>>();
    if let Some(context) = input.pricing() {
        for owner in std::iter::once(context.primary()).chain(context.tools().filter(|o| {
            refs.tools.iter().any(|t| {
                t.owner.model_version_id == Some(o.draft().model_version_id)
                    && t.owner.billing_profile_version_id
                        == Some(o.draft().billing_profile_version_id)
                    && t.owner.rate_card_version_id
                        == o.draft().card.as_ref().map(|c| c.version_id())
                    && t.owner.schedule_version_id
                        == o.draft()
                            .card
                            .as_ref()
                            .and_then(|c| c.schedule())
                            .map(|s| s.schedule_version_id)
                    && t.owner.pricing_adjustment_id
                        == o.draft().adjustment.as_ref().map(|a| a.id())
            })
        })) {
            let o = owner.draft();
            let model = models
                .get(&o.model_version_id.get())
                .ok_or(TerminalStoreError::HistoricalReference("pricing model"))?;
            let p = profiles
                .get(&o.billing_profile_version_id.get())
                .ok_or(TerminalStoreError::HistoricalReference("billing profile"))?;
            if p.model_id != model.model_id
                || p.billing_scene != enum_text(&o.scene)?
                || p.accounting_mode != enum_text(&o.mode)?
                || p.created_at > context.pricing_at()
            {
                return Err(TerminalStoreError::HistoricalReference(
                    "billing profile owner/mode/scene",
                ));
            }
            let has_binding = match owner.diagnostic_participation() {
                Some(DiagnosticCostParticipation::MissingBinding) => Some(false),
                Some(
                    DiagnosticCostParticipation::Calculate
                    | DiagnosticCostParticipation::NoEffectiveRateCard
                    | DiagnosticCostParticipation::PriceUnavailable(_),
                ) => Some(true),
                _ => None,
            };
            if has_binding.is_some_and(|expected| p.rate_card_id.is_some() != expected) {
                return Err(TerminalStoreError::HistoricalReference(
                    "diagnostic price binding",
                ));
            }
            if let Some(card) = &o.card {
                let c = cards
                    .get(&card.version_id().get())
                    .ok_or(TerminalStoreError::HistoricalReference("rate card version"))?;
                if Some(c.rate_card_id) != p.rate_card_id
                    || c.billing_scene != enum_text(&o.scene)?
                    || c.currency_code != enum_text(&card.currency())?
                    || c.effective_from > context.pricing_at()
                    || c.cancelled_at.is_some()
                {
                    return Err(TerminalStoreError::HistoricalReference(
                        "rate card binding/time",
                    ));
                }
                let pricing =
                    ValidatedPricingPayload::from_json(o.scene, c.schedule_id, &c.pricing_payload)
                        .map_err(|_| {
                            TerminalStoreError::HistoricalReference("rate card payload")
                        })?;
                if pricing.canonical() != c.pricing_payload {
                    return Err(TerminalStoreError::HistoricalReference(
                        "rate card canonical body",
                    ));
                }
                if &pricing != card.pricing() {
                    return Err(TerminalStoreError::HistoricalReference(
                        "frozen rate card payload",
                    ));
                }
                match (card.schedule(), c.schedule_id) {
                    (None, None) => {}
                    (Some(frozen), Some(schedule_id)) => {
                        let s = schedules
                            .get(&frozen.schedule_version_id.get())
                            .ok_or(TerminalStoreError::HistoricalReference("schedule version"))?;
                        if s.schedule_id != schedule_id
                            || s.effective_from > context.pricing_at()
                            || s.cancelled_at.is_some()
                        {
                            return Err(TerminalStoreError::HistoricalReference(
                                "schedule binding/time",
                            ));
                        }
                        let version = PricingScheduleVersion {
                            id: s.id,
                            schedule_id: s.schedule_id,
                            effective_from: s.effective_from,
                            created_at: s.created_at,
                            cancelled_at: s.cancelled_at,
                            cancellation_reason: s.cancellation_reason.clone(),
                            canonical_payload: s.schedule_payload.clone(),
                        };
                        if version
                            .preview_at(context.pricing_at())
                            .map_err(|_| {
                                TerminalStoreError::HistoricalReference("schedule payload")
                            })?
                            .matched
                            != frozen.matched
                        {
                            return Err(TerminalStoreError::HistoricalReference(
                                "frozen schedule match",
                            ));
                        }
                    }
                    _ => {
                        return Err(TerminalStoreError::HistoricalReference(
                            "frozen schedule binding",
                        ));
                    }
                }
            }
            if let Some(a) = &o.adjustment {
                let stored = adjustments
                    .get(&a.id().get())
                    .ok_or(TerminalStoreError::HistoricalReference("adjustment"))?;
                if stored.model_id != model.model_id
                    || stored.factor_permille != i64::from(a.factor_permille())
                    || stored.starts_at > context.pricing_at()
                    || stored.ends_at <= context.pricing_at()
                {
                    return Err(TerminalStoreError::HistoricalReference(
                        "adjustment owner/factor/time",
                    ));
                }
                // Dispatch froze eligibility already. Later stops cannot change
                // the immutable owner, factor or original interval captured here.
            }
        }
        let fx = context.fx();
        // The pre-dispatch FX fact is required even when no cross-currency amount
        // occurs in billing_json. No latest-rate query runs inside this transaction.
        let facts=diesel::sql_query(format!("SELECT id,quote_currency,rate_numerator,rate_denominator,effective_at FROM fx_rate_fact WHERE id IN ({set})"))
   .bind::<Text,_>(ids([fx.fact_id().get()])?).load::<FxRow>(&mut *conn).await?;
        let [f] = facts.as_slice() else {
            return Err(TerminalStoreError::HistoricalReference("FX fact"));
        };
        if f.id != fx.fact_id().get()
            || f.quote_currency != "CNY"
            || f.rate_numerator != fx.ratio().numerator()
            || f.rate_denominator != fx.ratio().denominator()
            || f.effective_at != fx.effective_at()
            || f.effective_at > context.pricing_at()
            || refs.fx_rate_fact_ids.iter().any(|id| *id != fx.fact_id())
        {
            return Err(TerminalStoreError::HistoricalReference(
                "frozen FX fact/use",
            ));
        }
    }
    let patches = ids(refs.patch_version_ids.iter().map(|v| v.get()))?;
    let patches=diesel::sql_query(format!("SELECT v.id,p.provider_id,p.model_id,p.request_contract,v.suffix,v.rules_payload FROM request_patch_variant_version v JOIN request_patch_variant p ON p.id=v.variant_id WHERE v.id IN ({set})"))
  .bind::<Text,_>(patches).load::<PatchRow>(&mut *conn).await?;
    if patches.len() != refs.patch_version_ids.len() {
        return Err(TerminalStoreError::HistoricalReference("Patch version"));
    }
    if let Some(patch) = &terminal.data.detail_json.patch {
        for p in patches {
            if Some(p.provider_id) != r.provider_id.map(|v| v.get())
                || p.model_id
                    .is_some_and(|id| Some(id) != r.model_id.map(|v| v.get()))
                || Some(p.request_contract)
                    != terminal
                        .data
                        .detail_json
                        .request_contract
                        .as_ref()
                        .map(enum_text)
                        .transpose()?
                || p.suffix
                    .as_ref()
                    .is_some_and(|s| Some(s) != r.resolved_patch_suffix.as_ref())
            {
                return Err(TerminalStoreError::HistoricalReference(
                    "Patch owner/contract/suffix",
                ));
            }
            let contract = terminal
                .data
                .detail_json
                .request_contract
                .ok_or(TerminalStoreError::HistoricalReference("Patch contract"))?;
            let rules = RequestPatchRulesPayload::decode(contract, &p.rules_payload)
                .map_err(|_| TerminalStoreError::HistoricalReference("Patch rules"))?;
            let refs = patch
                .planned_rules
                .iter()
                .flatten()
                .chain(patch.failed_rule.iter())
                .chain(
                    patch
                        .evaluation_issue
                        .iter()
                        .filter_map(|i| i.rule.as_ref()),
                )
                .chain(
                    patch
                        .overrides
                        .iter()
                        .chain(&patch.conflicts)
                        .flat_map(|r| [&r.lower, &r.higher]),
                );
            if refs
                .filter(|r| r.version_id.get() == p.id)
                .any(|r| usize::from(r.rule_ordinal) > rules.rules().len())
            {
                return Err(TerminalStoreError::HistoricalReference("Patch ordinal"));
            }
        }
    }
    control.after_reference_locks().await;
    Ok(())
}
