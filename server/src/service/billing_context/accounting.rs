//! Native admission. Governance precedes this resolver in transport;
//! only the component policy decides whether it may touch the wallet.

use super::{BillingPreflightFailure, BillingPreflightFailureKind};
use crate::service::rating_context::accounting::ComponentPrice;
use crate::service::{
    app_state::AppState,
    catalog::CatalogService,
    rating_context::accounting::{
        AccountingRatingDispatchTarget, resolve_dispatch_accounting_rating_context,
    },
};
use cyder_database::{
    credit_account::{WalletRepository, WalletRepositoryError},
    credit_replenishment::PlanRepository,
    user::{UserKeyRepository, UserRepositoryError},
};
use cyder_domain::{
    cost::{
        rate_card::CurrencyCode,
        rating::KnownDispatchPriceFact,
        rating::{FrozenAccountingProfile, PricingUnavailableReason},
    },
    fx::FxRateFact,
};
mod pricing;
pub(crate) use pricing::{FrozenDispatchPricing, FrozenUserCreditAdmission};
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
    profile: Option<&FrozenAccountingProfile>,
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
    pub(crate) subject: AccountingSubject,
    pub(crate) components: Vec<AccountingRatingDispatchTarget>,
    pub(crate) known_price_facts: Vec<KnownDispatchPriceFact>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AccountingSubject {
    ConsumerKey(i64),
    Diagnostic,
}

pub(crate) struct AccountingContextResolution {
    pricing: FrozenDispatchPricing,
    pricing_generation: u64,
    accounting_generation: u64,
    lookup_deadline: Instant,
}

pub(crate) struct AccountingDispatchResolution {
    pub(crate) pricing_at: i64,
    pub(crate) snapshot: Option<FrozenDispatchPricing>,
    _publication_guard: Option<tokio::sync::OwnedRwLockReadGuard<()>>,
    _accounting_guard: Option<tokio::sync::OwnedRwLockReadGuard<()>>,
}

impl AccountingContextResolution {
    pub(crate) fn frozen_fx(&self) -> FxRateFact {
        self.pricing.fx_fact.clone()
    }
    #[cfg(test)]
    pub(crate) fn snapshot(&self) -> &FrozenDispatchPricing {
        &self.pricing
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
                if !matches!(component.pricing, ComponentPrice::CostDisabled) {
                    component.pricing =
                        ComponentPrice::Unavailable(if component.profile.rate_card_id.is_none() {
                            PricingUnavailableReason::MissingBinding
                        } else {
                            PricingUnavailableReason::LookupTimeout
                        });
                }
                component
            })
            .collect();
        let snapshot = FrozenDispatchPricing::try_new(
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
            chrono::Utc::now().timestamp_millis()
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
                ComponentPrice::Ready(price) => match (
                    price.rate_card.pricing().schedule_id(),
                    price.schedule().cloned(),
                ) {
                    (Some(id), Some(reference)) => Some((id, reference)),
                    (None, None) => None,
                    _ => {
                        return Err(failure(
                            BillingPreflightFailureKind::InvalidRateCardSnapshot,
                        ));
                    }
                },
                ComponentPrice::Unavailable(_) | ComponentPrice::CostDisabled => None,
            };
            let Some((schedule_id, selection)) = selection else {
                continue;
            };
            let timeline = tokio::time::timeout_at(
                self.lookup_deadline,
                catalog.get_pricing_schedule_timeline(schedule_id, pricing_at),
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
                    if component.requires_wallet() {
                        return Err(failure(
                            crate::service::rating_context::accounting::admission_failure(reason),
                        ));
                    }
                    component.pricing = ComponentPrice::Unavailable(reason);
                    continue;
                }
            };
            let Ok(version) = timeline.effective_version(pricing_at) else {
                if component.diagnostic {
                    component.pricing = ComponentPrice::Unavailable(
                        PricingUnavailableReason::MissingEffectiveScheduleVersion,
                    );
                    continue;
                }
                return Ok(self.expired(clock()));
            };
            if version.id != selection.schedule_version_id.get() {
                return Ok(self.expired(clock()));
            }
            let preview = match version.preview_at(pricing_at) {
                Ok(preview) => preview,
                Err(_) => {
                    if component.requires_wallet() {
                        return Err(failure(BillingPreflightFailureKind::ScheduleUnavailable));
                    }
                    component.pricing =
                        ComponentPrice::Unavailable(PricingUnavailableReason::ScheduleUnavailable);
                    continue;
                }
            };
            if preview.matched != selection.matched {
                return Ok(self.expired(clock()));
            }
        }
        let pricing_at = clock();
        // No await after this clock check and before the caller freezes dispatch.
        if pricing_at < self.pricing.fx_fact.effective_at() {
            return Err(failure(BillingPreflightFailureKind::FxIntegrity));
        }
        if self.pricing.requires_refresh(pricing_at) {
            if self.pricing.request.is_diagnostic() && Instant::now() >= self.lookup_deadline {
                return self.unavailable_after_budget(pricing_at, accounting_guard);
            }
            return Ok(self.expired(pricing_at));
        }
        for component in &mut components {
            if let ComponentPrice::Ready(price) = &mut component.pricing {
                price.rate_card = price
                    .rate_card
                    .at(pricing_at)
                    .map_err(|_| failure(BillingPreflightFailureKind::InvalidRateCardSnapshot))?;
            }
        }
        let snapshot = FrozenDispatchPricing::try_new(
            self.pricing.rating.request_id().to_owned(),
            pricing_at,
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
    target: AccountingDispatchTarget,
    lookup_deadline: Instant,
) -> Result<AccountingContextResolution, BillingPreflightFailure> {
    resolve_current_accounting_context_with_fx(app_state, target, lookup_deadline, None).await
}
pub(crate) async fn resolve_current_accounting_context_with_fx(
    app_state: &AppState,
    mut target: AccountingDispatchTarget,
    lookup_deadline: Instant,
    frozen_fx: Option<FxRateFact>,
) -> Result<AccountingContextResolution, BillingPreflightFailure> {
    let generation = app_state.catalog().pricing_generation();
    let accounting_generation = app_state.catalog().accounting_generation();
    for component in &mut target.components {
        let profiles = tokio::time::timeout_at(
            lookup_deadline,
            cyder_database::catalog::CatalogRepository::list_accounting_profiles(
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
        component.profile = FrozenAccountingProfile {
            profile_id: profile.root.id,
            profile_version_id: profile.current.id,
            model_id: profile.root.model_id,
            scene: profile.root.scene,
            accounting_mode: profile.current.accounting_mode,
            rate_card_id: profile.current.rate_card_id,
        };
    }
    let mut resolution =
        resolve_dispatch_accounting_context_with_fx(app_state, target, lookup_deadline, frozen_fx)
            .await?;
    // Include policy reads in the generation interval checked at dispatch.
    resolution.pricing_generation = generation;
    resolution.accounting_generation = accounting_generation;
    Ok(resolution)
}

#[cfg(test)]
pub(crate) async fn resolve_dispatch_accounting_context(
    app_state: &AppState,
    target: AccountingDispatchTarget,
    lookup_deadline: Instant,
) -> Result<AccountingContextResolution, BillingPreflightFailure> {
    resolve_dispatch_accounting_context_with_fx(app_state, target, lookup_deadline, None).await
}
async fn resolve_dispatch_accounting_context_with_fx(
    app_state: &AppState,
    target: AccountingDispatchTarget,
    lookup_deadline: Instant,
    frozen_fx: Option<FxRateFact>,
) -> Result<AccountingContextResolution, BillingPreflightFailure> {
    let generation = app_state.catalog().pricing_generation();
    let accounting_generation = app_state.catalog().accounting_generation();
    let diagnostic = target.subject == AccountingSubject::Diagnostic;
    if matches!(target.subject, AccountingSubject::ConsumerKey(id) if id <= 0)
        || target.components.is_empty()
    {
        return Err(failure(BillingPreflightFailureKind::InvalidRatingContext));
    }
    for component in &target.components {
        component
            .profile
            .validate_for(&component.identity)
            .map_err(|_| failure(BillingPreflightFailureKind::InvalidRateCardBinding))?;
        if !diagnostic
            && project_model_accounting_readiness(Some(&component.profile))
                == ModelAccountingReadiness::MissingRateCardBinding
        {
            return Err(failure(BillingPreflightFailureKind::MissingRateCardBinding));
        }
    }
    let credit = if let AccountingSubject::ConsumerKey(api_key_id) = target.subject
        && target
            .components
            .iter()
            .any(|v| v.profile.accounting_mode.requires_wallet())
    {
        if Instant::now() >= lookup_deadline {
            return Err(failure(BillingPreflightFailureKind::LookupTimeout));
        }
        let frozen = tokio::time::timeout_at(
            lookup_deadline,
            resolve_wallet_admission(app_state, api_key_id),
        )
        .await
        .map_err(|_| failure(BillingPreflightFailureKind::LookupTimeout))??;
        Some(frozen)
    } else {
        None
    };
    let result = async {
        // Wallet admission precedes the one FX/clock capture. Boundary reloads keep that fact.
        let (pricing_at, fx_fact) = match frozen_fx {
            Some(fact) => (app_state.fx_rate().now_ms(), fact),
            None => tokio::time::timeout_at(lookup_deadline, app_state.fx_rate().freeze())
                .await
                .map_err(|_| failure(BillingPreflightFailureKind::LookupTimeout))?
                .map_err(|error| {
                    failure(match error {
                        crate::service::fx_rate::FxSnapshotError::Missing => {
                            BillingPreflightFailureKind::GlobalFxMissing
                        }
                        crate::service::fx_rate::FxSnapshotError::Unavailable => {
                            BillingPreflightFailureKind::FxUnavailable
                        }
                        crate::service::fx_rate::FxSnapshotError::ClockRollback => {
                            BillingPreflightFailureKind::FxIntegrity
                        }
                    })
                })?,
        };
        cyder_domain::cost::rating::FrozenRequestFx::from_fact(&fx_fact, pricing_at)
            .map_err(|_| failure(BillingPreflightFailureKind::FxIntegrity))?;
        let mut components = Vec::with_capacity(target.components.len());
        let mut valid_until = None;
        // Resolve mandatory wallet prices before optional valuation work can
        // consume the shared lookup budget. RatingContext restores ID order.
        let mut targets = target.components;
        targets.sort_by_key(|component| {
            (
                diagnostic || !component.profile.accounting_mode.requires_wallet(),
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
                diagnostic,
            )
            .await?;
            valid_until = valid_until.into_iter().chain(resolved.valid_until).min();
            components.push(resolved.component);
        }
        FrozenDispatchPricing::try_new(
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
            pricing_generation: generation,
            accounting_generation,
            lookup_deadline,
        }),
        Err(error) => Err(error),
    }
}

async fn resolve_wallet_admission(
    app_state: &AppState,
    api_key_id: i64,
) -> Result<FrozenUserCreditAdmission, BillingPreflightFailure> {
    let key = UserKeyRepository::get_by_id(app_state.database(), api_key_id)
        .await
        .map_err(|error| match error {
            UserRepositoryError::NotFound(_) => {
                failure(BillingPreflightFailureKind::CreditAccountMissing)
            }
            _ => failure(BillingPreflightFailureKind::CreditUnavailable),
        })?;
    let wallet = WalletRepository::get(app_state.database(), key.user_id)
        .await
        .map_err(|error| {
            failure(match error {
                WalletRepositoryError::NotFound(_) => {
                    BillingPreflightFailureKind::CreditAccountMissing
                }
                WalletRepositoryError::Domain(_) => BillingPreflightFailureKind::CreditIntegrity,
                _ => BillingPreflightFailureKind::CreditUnavailable,
            })
        })?;
    if wallet.user_id() != key.user_id {
        return Err(failure(BillingPreflightFailureKind::CreditIntegrity));
    }
    let currency = CurrencyCode::parse(wallet.currency().as_str())
        .map_err(|_| failure(BillingPreflightFailureKind::CreditCurrencyMismatch))?;
    if wallet.amounts().available() <= 0 {
        let next = PlanRepository::get(app_state.database(), key.user_id)
            .await
            .ok()
            .flatten()
            .and_then(|p| {
                p.plan
                    .enabled()
                    .then_some(p.plan.next_scheduled_at())
                    .flatten()
            });
        return Err(BillingPreflightFailure::with_credit(
            BillingPreflightFailureKind::CreditBalanceExhausted,
            wallet,
        )
        .with_next_replenishment_at(next));
    }
    Ok(FrozenUserCreditAdmission {
        user_id: key.user_id,
        api_key_id,
        currency,
    })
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
