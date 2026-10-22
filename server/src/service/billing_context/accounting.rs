//! Native V22 admission. Governance precedes this resolver in transport;
//! only the component policy decides whether it may touch the wallet.

use super::{BillingPreflightFailure, BillingPreflightFailureKind, map_credit_failure};
use crate::service::rating_context::accounting::ComponentPriceV22;
use crate::service::{
    app_state::AppState,
    catalog::CatalogService,
    rating_context::accounting::{
        AccountingRatingDispatchTarget, resolve_dispatch_accounting_rating_context,
    },
    runtime::credit::CreditRuntimeLease,
};
use cyder_database::{
    credit_account::v2::{WalletRepositoryErrorV2, WalletRepositoryV2},
    credit_replenishment::v2::PlanRepositoryV2,
    fx_rate::v2::FxRateRepositoryV2,
    user::{UserKeyRepository, UserRepositoryError},
};
use cyder_domain::{
    cost::{
        preflight::KnownDispatchPriceFactV3,
        rate_card::CurrencyCode,
        rating::v6::{FrozenAccountingProfileV1, PricingUnavailableReason},
    },
    fx::v2::FxRateFactV2,
};
mod pricing;
pub(crate) use pricing::{FrozenDispatchPricingV22, FrozenUserCreditAdmissionV22};
use serde::Serialize;
use tokio::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ModelAccountingReadiness {
    NonWallet,
    WalletReady,
    MissingRateCardBinding,
}

pub(crate) fn project_model_accounting_readiness(
    profile: Option<&FrozenAccountingProfileV1>,
) -> ModelAccountingReadiness {
    match profile {
        Some(profile) if !profile.accounting_mode.requires_wallet() => {
            ModelAccountingReadiness::NonWallet
        }
        Some(profile) if profile.rate_card_id.is_some() => ModelAccountingReadiness::WalletReady,
        _ => ModelAccountingReadiness::MissingRateCardBinding,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AccountingDispatchTarget {
    pub(crate) request_id: String,
    pub(crate) api_key_id: i64,
    pub(crate) components: Vec<AccountingRatingDispatchTarget>,
    pub(crate) known_price_facts: Vec<KnownDispatchPriceFactV3>,
}

pub(crate) struct AccountingContextResolution {
    pricing: FrozenDispatchPricingV22,
    credit_lease: Option<CreditRuntimeLease>,
    pricing_generation: u64,
    accounting_generation: u64,
    lookup_deadline: Instant,
}

pub(crate) struct AccountingDispatchResolution {
    pub(crate) pricing_at: i64,
    pub(crate) snapshot: Option<FrozenDispatchPricingV22>,
    _publication_guard: Option<tokio::sync::OwnedRwLockReadGuard<()>>,
    _accounting_guard: Option<tokio::sync::OwnedRwLockReadGuard<()>>,
}

impl AccountingContextResolution {
    pub(crate) fn frozen_fx(&self) -> FxRateFactV2 {
        self.pricing.fx_fact.clone()
    }
    pub(crate) fn snapshot(&self) -> &FrozenDispatchPricingV22 {
        &self.pricing
    }
    pub(crate) fn take_credit_lease(&mut self) -> Option<CreditRuntimeLease> {
        self.credit_lease.take()
    }
    pub(crate) async fn release_credit_lease(&mut self) {
        if let Some(lease) = self.credit_lease.take() {
            lease.release().await;
        }
    }

    fn expired(&self, pricing_at: i64) -> AccountingDispatchResolution {
        AccountingDispatchResolution {
            pricing_at,
            snapshot: None,
            _publication_guard: None,
            _accounting_guard: None,
        }
    }

    // A valuation-only request can outlive the price lookup budget. If the
    // publication fence cannot be acquired, freeze no executable price rather
    // than using a stale price outside that fence. Hard proxy deadlines and
    // cancellation remain the transport owner's responsibility.
    fn unavailable_after_budget(
        &self,
        pricing_at: i64,
        accounting_guard: tokio::sync::OwnedRwLockReadGuard<()>,
    ) -> Result<AccountingDispatchResolution, BillingPreflightFailure> {
        if self.pricing.rating.requires_wallet() {
            return Err(failure(BillingPreflightFailureKind::LookupTimeout));
        }
        let components = self
            .pricing
            .rating
            .components()
            .iter()
            .cloned()
            .map(|mut component| {
                component.pricing =
                    ComponentPriceV22::Unavailable(if component.profile.rate_card_id.is_none() {
                        PricingUnavailableReason::MissingBinding
                    } else {
                        PricingUnavailableReason::LookupTimeout
                    });
                component
            })
            .collect();
        let snapshot = FrozenDispatchPricingV22::try_new(
            self.pricing.rating.request_id().to_owned(),
            pricing_at,
            components,
            None,
            None,
            self.pricing.known_facts(),
            self.pricing.fx_fact.clone(),
        )?;
        Ok(AccountingDispatchResolution {
            pricing_at,
            snapshot: Some(snapshot),
            _publication_guard: None,
            _accounting_guard: Some(accounting_guard),
        })
    }

    pub(crate) async fn at_dispatch_boundary(
        &self,
        catalog: &CatalogService,
        pricing_at: i64,
    ) -> Result<AccountingDispatchResolution, BillingPreflightFailure> {
        self.at_dispatch_boundary_with_clock(catalog, pricing_at, || {
            chrono::Utc::now().timestamp_millis().max(0)
        })
        .await
    }

    async fn at_dispatch_boundary_with_clock(
        &self,
        catalog: &CatalogService,
        pricing_at: i64,
        mut clock: impl FnMut() -> i64,
    ) -> Result<AccountingDispatchResolution, BillingPreflightFailure> {
        let accounting_guard =
            tokio::time::timeout_at(self.lookup_deadline, catalog.lock_accounting_dispatch())
                .await
                .map_err(|_| failure(BillingPreflightFailureKind::LookupTimeout))?;
        // A price outage may degrade valuation, but an unknown/currently
        // mutating wallet policy must be refreshed even after that budget.
        if self.accounting_generation % 2 != 0
            || catalog.accounting_generation() != self.accounting_generation
        {
            return Ok(self.expired(pricing_at));
        }
        if self.pricing.requires_refresh(pricing_at)
            || catalog.pricing_generation() != self.pricing_generation
        {
            if !self.pricing.rating.requires_wallet() && Instant::now() >= self.lookup_deadline {
                return self.unavailable_after_budget(clock(), accounting_guard);
            }
            return Ok(self.expired(pricing_at));
        }
        let guard =
            match tokio::time::timeout_at(self.lookup_deadline, catalog.lock_pricing_dispatch())
                .await
            {
                Ok(guard) => guard,
                Err(_) => return self.unavailable_after_budget(clock(), accounting_guard),
            };
        let pricing_at = clock();
        if catalog.accounting_generation() != self.accounting_generation {
            return Ok(self.expired(pricing_at));
        }
        if self.pricing.requires_refresh(pricing_at)
            || catalog.pricing_generation() != self.pricing_generation
        {
            if !self.pricing.rating.requires_wallet() && Instant::now() >= self.lookup_deadline {
                return self.unavailable_after_budget(clock(), accounting_guard);
            }
            return Ok(self.expired(pricing_at));
        }
        let mut components = self.pricing.rating.components().to_vec();
        for component in &mut components {
            let selection = match &component.pricing {
                ComponentPriceV22::Ready(price) => price.schedule().cloned(),
                ComponentPriceV22::Unavailable(_) => None,
            };
            let Some(selection) = selection else {
                continue;
            };
            let timeline = tokio::time::timeout_at(
                self.lookup_deadline,
                catalog.get_pricing_schedule_timeline(selection.schedule_id, pricing_at),
            )
            .await;
            let timeline = match timeline {
                Ok(Ok((timeline, _))) => timeline,
                failure_result => {
                    let reason = if failure_result.is_err() {
                        PricingUnavailableReason::LookupTimeout
                    } else {
                        PricingUnavailableReason::ScheduleUnavailable
                    };
                    if component.accounting_mode().requires_wallet() {
                        return Err(failure(
                            crate::service::rating_context::accounting::admission_failure(reason),
                        ));
                    }
                    component.pricing = ComponentPriceV22::Unavailable(reason);
                    continue;
                }
            };
            let Ok(version) = timeline.effective_version(pricing_at) else {
                return Ok(self.expired(clock()));
            };
            if version.id != selection.version_id
                || version.payload_digest.to_hex() != selection.digest
            {
                return Ok(self.expired(clock()));
            }
            let preview = match version.preview_at(pricing_at) {
                Ok(preview) => preview,
                Err(_) => {
                    if component.accounting_mode().requires_wallet() {
                        return Err(failure(BillingPreflightFailureKind::ScheduleUnavailable));
                    }
                    component.pricing = ComponentPriceV22::Unavailable(
                        PricingUnavailableReason::ScheduleUnavailable,
                    );
                    continue;
                }
            };
            if preview.matched != selection.matched || preview.reason != selection.reason {
                return Ok(self.expired(clock()));
            }
        }
        let pricing_at = clock();
        // No await after this clock check and before the caller freezes dispatch.
        if self.pricing.requires_refresh(pricing_at) {
            return Ok(self.expired(pricing_at));
        }
        let snapshot = FrozenDispatchPricingV22::try_new(
            self.pricing.rating.request_id().to_owned(),
            self.pricing.rating.pricing_at(),
            components,
            self.pricing.credit.clone(),
            self.pricing.valid_until,
            self.pricing.known_facts(),
            self.pricing.fx_fact.clone(),
        )?;
        Ok(AccountingDispatchResolution {
            pricing_at,
            snapshot: Some(snapshot),
            _publication_guard: Some(guard),
            _accounting_guard: Some(accounting_guard),
        })
    }
}

/// Reload current policy before admission, including boundary refreshes. A
/// cached selection can predate a profile publication; optional valuation must
/// never turn a newly enabled wallet policy into a non-wallet dispatch.
pub(crate) async fn resolve_current_accounting_context(
    app_state: &AppState,
    mut target: AccountingDispatchTarget,
    pricing_at: i64,
    lookup_deadline: Instant,
) -> Result<AccountingContextResolution, BillingPreflightFailure> {
    resolve_current_accounting_context_with_fx(app_state, target, pricing_at, lookup_deadline, None)
        .await
}
pub(crate) async fn resolve_current_accounting_context_with_fx(
    app_state: &AppState,
    mut target: AccountingDispatchTarget,
    pricing_at: i64,
    lookup_deadline: Instant,
    frozen_fx: Option<FxRateFactV2>,
) -> Result<AccountingContextResolution, BillingPreflightFailure> {
    let generation = app_state.catalog().pricing_generation();
    let accounting_generation = app_state.catalog().accounting_generation();
    for component in &mut target.components {
        let profiles = tokio::time::timeout_at(
            lookup_deadline,
            cyder_database::catalog_v2::CatalogV2Repository::list_accounting_profiles(
                &app_state.database(),
                Some(component.identity.model_id),
            ),
        )
        .await
        .map_err(|_| failure(BillingPreflightFailureKind::LookupTimeout))?
        .map_err(|_| failure(BillingPreflightFailureKind::InvalidRateCardBinding))?;
        let profile = profiles
            .into_iter()
            .find(|profile| profile.root.scene == component.identity.scene)
            .ok_or_else(|| failure(BillingPreflightFailureKind::InvalidRateCardBinding))?;
        component.profile = FrozenAccountingProfileV1 {
            profile_id: profile.root.id,
            profile_version_id: profile.current.id,
            model_id: profile.root.model_id,
            scene: profile.root.scene,
            accounting_mode: profile.current.accounting_mode,
            rate_card_id: profile.current.rate_card_id,
        };
    }
    let mut resolution = resolve_dispatch_accounting_context_with_fx(
        app_state,
        target,
        pricing_at,
        lookup_deadline,
        frozen_fx,
    )
    .await?;
    // Include policy reads in the generation interval checked at dispatch.
    resolution.pricing_generation = generation;
    resolution.accounting_generation = accounting_generation;
    Ok(resolution)
}

pub(crate) async fn resolve_dispatch_accounting_context(
    app_state: &AppState,
    target: AccountingDispatchTarget,
    pricing_at: i64,
    lookup_deadline: Instant,
) -> Result<AccountingContextResolution, BillingPreflightFailure> {
    resolve_dispatch_accounting_context_with_fx(
        app_state,
        target,
        pricing_at,
        lookup_deadline,
        None,
    )
    .await
}
async fn resolve_dispatch_accounting_context_with_fx(
    app_state: &AppState,
    target: AccountingDispatchTarget,
    pricing_at: i64,
    lookup_deadline: Instant,
    frozen_fx: Option<FxRateFactV2>,
) -> Result<AccountingContextResolution, BillingPreflightFailure> {
    let generation = app_state.catalog().pricing_generation();
    let accounting_generation = app_state.catalog().accounting_generation();
    if target.api_key_id <= 0 || target.components.is_empty() {
        return Err(failure(BillingPreflightFailureKind::InvalidRatingContext));
    }
    for component in &target.components {
        component
            .profile
            .validate_for(&component.identity)
            .map_err(|_| failure(BillingPreflightFailureKind::InvalidRateCardBinding))?;
        if project_model_accounting_readiness(Some(&component.profile))
            == ModelAccountingReadiness::MissingRateCardBinding
        {
            return Err(failure(BillingPreflightFailureKind::MissingRateCardBinding));
        }
    }
    let needs_wallet = target
        .components
        .iter()
        .any(|v| v.profile.accounting_mode.requires_wallet());
    if needs_wallet && Instant::now() >= lookup_deadline {
        return Err(failure(BillingPreflightFailureKind::LookupTimeout));
    }
    let mut lease = None;
    let mut pricing_at = pricing_at;
    let credit = if needs_wallet {
        let (frozen, wallet_lease) = tokio::time::timeout_at(
            lookup_deadline,
            resolve_wallet_admission(app_state, target.api_key_id),
        )
        .await
        .map_err(|_| failure(BillingPreflightFailureKind::LookupTimeout))??;
        pricing_at = pricing_at.max(frozen.verified_at);
        lease = Some(wallet_lease);
        Some(frozen)
    } else {
        None
    };
    let result = async {
        // Exactly one committed eligible selection for this request. A price
        // boundary reload receives this same fact; refresh health never expires it.
        let fx_fact = match frozen_fx {
            Some(fact) => fact,
            None => tokio::time::timeout_at(
                lookup_deadline,
                FxRateRepositoryV2::effective_at(app_state.database(), pricing_at),
            )
            .await
            .map_err(|_| failure(BillingPreflightFailureKind::LookupTimeout))?
            .map_err(|_| failure(BillingPreflightFailureKind::FxUnavailable))?
            .ok_or_else(|| failure(BillingPreflightFailureKind::GlobalFxMissing))?,
        };
        cyder_domain::cost::rating::v22::FrozenRequestFxV22::from_fact(&fx_fact, pricing_at)
            .map_err(|_| failure(BillingPreflightFailureKind::FxIntegrity))?;
        let mut components = Vec::with_capacity(target.components.len());
        let mut valid_until = None;
        // Resolve mandatory wallet prices before optional valuation work can
        // consume the shared lookup budget. RatingContext restores ID order.
        let mut targets = target.components;
        targets.sort_by_key(|component| {
            (
                !component.profile.accounting_mode.requires_wallet(),
                component.identity.component_id,
            )
        });
        for component in targets {
            let resolved = resolve_dispatch_accounting_rating_context(
                &app_state.catalog(),
                &app_state.database(),
                component,
                pricing_at,
                lookup_deadline,
            )
            .await?;
            valid_until = valid_until.into_iter().chain(resolved.valid_until).min();
            components.push(resolved.component);
        }
        FrozenDispatchPricingV22::try_new(
            target.request_id,
            pricing_at,
            components,
            credit,
            valid_until,
            &target.known_price_facts,
            fx_fact,
        )
    }
    .await;
    match result {
        Ok(pricing) => Ok(AccountingContextResolution {
            pricing,
            credit_lease: lease,
            pricing_generation: generation,
            accounting_generation,
            lookup_deadline,
        }),
        Err(error) => {
            if let Some(lease) = lease {
                lease.release().await;
            }
            Err(error)
        }
    }
}

async fn resolve_wallet_admission(
    app_state: &AppState,
    api_key_id: i64,
) -> Result<(FrozenUserCreditAdmissionV22, CreditRuntimeLease), BillingPreflightFailure> {
    let key = UserKeyRepository::get_by_id(app_state.database(), api_key_id)
        .await
        .map_err(|error| match error {
            UserRepositoryError::NotFound(_) => {
                failure(BillingPreflightFailureKind::CreditAccountMissing)
            }
            _ => failure(BillingPreflightFailureKind::CreditUnavailable),
        })?;
    let wallet = WalletRepositoryV2::get(app_state.database(), key.user_id)
        .await
        .map_err(|error| {
            failure(match error {
                WalletRepositoryErrorV2::NotFound(_) => {
                    BillingPreflightFailureKind::CreditAccountMissing
                }
                WalletRepositoryErrorV2::Domain(_) => BillingPreflightFailureKind::CreditIntegrity,
                _ => BillingPreflightFailureKind::CreditUnavailable,
            })
        })?;
    if wallet.user_id() != key.user_id {
        return Err(failure(BillingPreflightFailureKind::CreditIntegrity));
    }
    let currency = CurrencyCode::parse(wallet.currency().as_str())
        .map_err(|_| failure(BillingPreflightFailureKind::CreditCurrencyMismatch))?;
    let lease = match app_state.credit_runtime().admit(key.user_id).await {
        Ok(lease) => lease,
        Err(error) => {
            let mut failure = map_credit_failure(error);
            if failure.kind == BillingPreflightFailureKind::CreditBalanceExhausted {
                failure.next_replenishment_at =
                    PlanRepositoryV2::get(app_state.database(), key.user_id)
                        .await
                        .ok()
                        .flatten()
                        .and_then(|p| {
                            p.plan
                                .enabled()
                                .then_some(p.plan.next_scheduled_at())
                                .flatten()
                        });
            }
            return Err(failure);
        }
    };
    let snapshot = lease.snapshot();
    if snapshot.facts.user_id != key.user_id || snapshot.facts.currency != wallet.currency() {
        lease.release().await;
        return Err(failure(BillingPreflightFailureKind::CreditIntegrity));
    }
    let frozen = FrozenUserCreditAdmissionV22 {
        user_id: snapshot.facts.user_id,
        api_key_id,
        currency,
        revision: snapshot.facts.revision,
        available_amount_picos: snapshot.facts.available_amount_picos,
        verified_at: snapshot.verified_at,
    };
    Ok((frozen, lease))
}

fn failure(kind: BillingPreflightFailureKind) -> BillingPreflightFailure {
    BillingPreflightFailure::new(kind)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod periodic;

#[cfg(test)]
mod native_tests;
