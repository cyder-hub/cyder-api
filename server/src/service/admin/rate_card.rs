use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use chrono::Utc;
use serde::Serialize;
use thiserror::Error;

use crate::{
    controller::BaseError,
    cost::rate_card::{
        CardState, CurrencyCode, PricingInput, PricingInputError, PricingPreviewResult,
        PricingUsage, PublishedTimelineEntry, PublishedVersionSnapshot, RateCardConfigCandidate,
        RateCardValidationIssues, RequestOutcome, Revision, ValidatedPublishedConfig, VersionPhase,
        VersionState, derive_version_phase, price, resolve_published_version,
        validate_card_metadata,
    },
    database::{
        rate_card::{
            CreateEmptyRateCardInput, PersistedRateCardVersion, RateCardAggregate,
            RateCardListFilter, RateCardRepository,
        },
        rate_card_lifecycle::{
            CopyRateCardInput, RateCardLifecycleError, RateCardLifecycleRepository,
            RateCardRevisionTarget, RateCardWriteReceipt,
        },
    },
    schema::enum_def::ModelKind,
    usage::UsageMeter,
    utils::ID_GENERATOR,
};

use super::{
    audit::{AdminAuditEvent, AdminAuditField},
    mutation::{AdminCatalogInvalidation, AdminMutationEffect, AdminMutationRunner},
};

#[derive(Debug, Error)]
pub enum RateCardAdminError {
    #[error(transparent)]
    Validation(#[from] RateCardValidationIssues),
    #[error("invalid ISO 4217 currency code")]
    InvalidCurrency,
    #[error(transparent)]
    PricingInput(#[from] PricingInputError),
    #[error(transparent)]
    Lifecycle(#[from] RateCardLifecycleError),
    #[error("Rate Card {target} was not found")]
    NotFound { target: String },
    #[error("expected_draft_revision is required for Draft Preview")]
    DraftRevisionRequired,
    #[error("expected_draft_revision is only valid for Draft Preview")]
    UnexpectedDraftRevision,
    #[error("Rate Card database operation {operation} failed: {message}")]
    Database {
        operation: &'static str,
        message: String,
    },
}

#[derive(Clone, Debug)]
pub struct CreateRateCardCommand {
    pub name: String,
    pub description: Option<String>,
    pub model_kind: ModelKind,
    pub currency_code: String,
}

#[derive(Clone, Debug)]
pub struct UpdateRateCardMetadataCommand {
    pub rate_card_id: i64,
    pub expected_card_revision: i64,
    pub name: String,
    pub description: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ReplaceRateCardDraftCommand {
    pub rate_card_id: i64,
    pub expected_draft_revision: i64,
    pub config: RateCardConfigCandidate,
}

#[derive(Clone, Debug)]
pub struct CreateRateCardDraftCommand {
    pub rate_card_id: i64,
    pub source_version_id: i64,
    pub expected_card_revision: i64,
}

#[derive(Clone, Debug)]
pub struct RateCardDraftLifecycleCommand {
    pub rate_card_id: i64,
    pub expected_card_revision: i64,
    pub expected_draft_revision: i64,
}

#[derive(Clone, Debug)]
pub struct RateCardCardLifecycleCommand {
    pub rate_card_id: i64,
    pub expected_card_revision: i64,
}

#[derive(Clone, Debug)]
pub struct CancelRateCardVersionCommand {
    pub rate_card_id: i64,
    pub version_id: i64,
    pub expected_card_revision: i64,
}

#[derive(Clone, Debug)]
pub struct CopyRateCardVersionCommand {
    pub source_version_id: i64,
    pub expected_source_draft_revision: Option<i64>,
    pub name: String,
    pub description: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RateCardWarning {
    Archived,
    NoCurrentVersion,
    FutureOnly,
    DraftPresent,
    ReloadOnRevisionConflict,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RateCardVersionSummary {
    pub id: i64,
    pub version_number: i64,
    pub state: VersionState,
    pub phase: VersionPhase,
    pub revision: i64,
    pub effective_from: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RateCardSummary {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub model_kind: ModelKind,
    pub currency_code: String,
    pub state: CardState,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub binding_count: usize,
    pub current_version: Option<RateCardVersionSummary>,
    pub next_future_version: Option<RateCardVersionSummary>,
    pub draft: Option<RateCardVersionSummary>,
    pub warnings: Vec<RateCardWarning>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RateCardVersionDetail {
    #[serde(flatten)]
    pub summary: RateCardVersionSummary,
    pub config: RateCardConfigCandidate,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RateCardBindingDetail {
    pub model_id: i64,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RateCardDetail {
    #[serde(flatten)]
    pub summary: RateCardSummary,
    pub versions: Vec<RateCardVersionDetail>,
    pub bindings: Vec<RateCardBindingDetail>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RateCardListPage {
    pub total: i64,
    pub items: Vec<RateCardSummary>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardPreviewSnapshot {
    pub version_state: VersionState,
    pub snapshot: PublishedVersionSnapshot,
}

#[derive(Clone, Debug)]
pub enum RateCardPreviewSourceCommand {
    PersistedVersion {
        version_id: i64,
        expected_draft_revision: Option<i64>,
    },
    InlineDraft {
        rate_card_id: i64,
        version_id: i64,
        version_number: i64,
        version_revision: i64,
        model_kind: ModelKind,
        currency_code: String,
        config: RateCardConfigCandidate,
    },
}

#[derive(Clone, Debug)]
pub struct PreviewRateCardCommand {
    pub source: RateCardPreviewSourceCommand,
    pub usage: BTreeMap<UsageMeter, Option<i64>>,
    pub pricing_at: i64,
    pub request_outcome: RequestOutcome,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RateCardPreview {
    pub version_state: VersionState,
    pub result: PricingPreviewResult,
}

pub struct RateCardAdminService {
    mutation_runner: Arc<AdminMutationRunner>,
}

impl RateCardAdminService {
    pub(crate) fn new(mutation_runner: Arc<AdminMutationRunner>) -> Self {
        Self { mutation_runner }
    }

    #[cfg(test)]
    pub(crate) fn mutation_runner(&self) -> &Arc<AdminMutationRunner> {
        &self.mutation_runner
    }

    pub async fn create(
        &self,
        command: CreateRateCardCommand,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        let metadata = validate_card_metadata(command.name, command.description)?;
        let currency = CurrencyCode::parse(&command.currency_code)
            .map_err(|_| RateCardAdminError::InvalidCurrency)?;
        let rate_card_id = ID_GENERATOR.generate_id();
        let draft_version_id = ID_GENERATOR.generate_id();
        let now = Utc::now().timestamp_millis().max(0);
        let receipt = RateCardLifecycleRepository::create_empty(
            &self.database(),
            CreateEmptyRateCardInput {
                rate_card_id,
                draft_version_id,
                metadata,
                model_kind: command.model_kind,
                currency,
                created_at: now,
            },
        )
        .await?;
        let mut effects = vec![AdminMutationEffect::catalog_invalidation(
            AdminCatalogInvalidation::RateCardTimeline { rate_card_id },
        )];
        effects.extend(rate_card_effects(
            "create",
            receipt,
            None,
            Some(CardState::Active),
            false,
        ));
        self.run_effects(effects).await;
        self.detail(rate_card_id).await
    }

    pub async fn update_metadata(
        &self,
        command: UpdateRateCardMetadataCommand,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        let metadata = validate_card_metadata(command.name, command.description)?;
        let receipt = RateCardLifecycleRepository::update_metadata(
            &self.database(),
            command.rate_card_id,
            revision(command.expected_card_revision)?,
            metadata,
        )
        .await?;
        self.run_effects(rate_card_effects(
            "update_metadata",
            receipt,
            None,
            None,
            false,
        ))
        .await;
        self.detail(command.rate_card_id).await
    }

    pub async fn archive(
        &self,
        command: RateCardCardLifecycleCommand,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        self.set_archived(command, true).await
    }

    pub async fn restore(
        &self,
        command: RateCardCardLifecycleCommand,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        self.set_archived(command, false).await
    }

    async fn set_archived(
        &self,
        command: RateCardCardLifecycleCommand,
        archived: bool,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        let receipt = RateCardLifecycleRepository::set_archived(
            &self.database(),
            command.rate_card_id,
            revision(command.expected_card_revision)?,
            archived,
        )
        .await?;
        let (action, before, after) = if archived {
            ("archive", CardState::Active, CardState::Archived)
        } else {
            ("restore", CardState::Archived, CardState::Active)
        };
        let mut effects = vec![AdminMutationEffect::catalog_invalidation(
            AdminCatalogInvalidation::RateCardTimeline {
                rate_card_id: command.rate_card_id,
            },
        )];
        effects.extend(rate_card_effects(
            action,
            receipt,
            Some(before),
            Some(after),
            false,
        ));
        self.run_effects(effects).await;
        self.detail(command.rate_card_id).await
    }

    pub async fn replace_draft(
        &self,
        command: ReplaceRateCardDraftCommand,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        let receipt = RateCardLifecycleRepository::replace_draft(
            &self.database(),
            command.rate_card_id,
            revision(command.expected_draft_revision)?,
            command.config,
        )
        .await?;
        self.run_effects(rate_card_effects(
            "replace_draft",
            receipt,
            None,
            None,
            false,
        ))
        .await;
        self.detail(command.rate_card_id).await
    }

    pub async fn create_draft(
        &self,
        command: CreateRateCardDraftCommand,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        let receipt = RateCardLifecycleRepository::create_draft_from_version(
            &self.database(),
            command.rate_card_id,
            command.source_version_id,
            ID_GENERATOR.generate_id(),
            revision(command.expected_card_revision)?,
        )
        .await?;
        self.run_effects(rate_card_effects(
            "create_draft",
            receipt,
            None,
            None,
            false,
        ))
        .await;
        self.detail(command.rate_card_id).await
    }

    pub async fn discard_draft(
        &self,
        command: RateCardDraftLifecycleCommand,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        let receipt = RateCardLifecycleRepository::discard_draft(
            &self.database(),
            command.rate_card_id,
            revision(command.expected_card_revision)?,
            revision(command.expected_draft_revision)?,
        )
        .await?;
        self.run_effects(rate_card_effects(
            "discard_draft",
            receipt,
            None,
            None,
            false,
        ))
        .await;
        self.detail(command.rate_card_id).await
    }

    pub async fn publish_draft(
        &self,
        command: RateCardDraftLifecycleCommand,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        let receipt = RateCardLifecycleRepository::publish_draft(
            &self.database(),
            command.rate_card_id,
            revision(command.expected_card_revision)?,
            revision(command.expected_draft_revision)?,
        )
        .await?;
        let version_id = receipt
            .version_id
            .expect("publish receipt always identifies the published version");
        let mut effects = version_change_invalidations(command.rate_card_id, version_id);
        effects.extend(rate_card_effects(
            "publish",
            receipt,
            None,
            None,
            receipt
                .effective_from
                .is_some_and(|at| at <= Utc::now().timestamp_millis().max(0)),
        ));
        self.run_effects(effects).await;
        self.detail(command.rate_card_id).await
    }

    pub async fn cancel_future_version(
        &self,
        command: CancelRateCardVersionCommand,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        let receipt = RateCardLifecycleRepository::cancel_future_version(
            &self.database(),
            command.rate_card_id,
            command.version_id,
            revision(command.expected_card_revision)?,
        )
        .await?;
        let mut effects = version_change_invalidations(command.rate_card_id, command.version_id);
        effects.extend(rate_card_effects("cancel", receipt, None, None, false));
        self.run_effects(effects).await;
        self.detail(command.rate_card_id).await
    }

    pub async fn copy_version(
        &self,
        command: CopyRateCardVersionCommand,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        let metadata = validate_card_metadata(command.name, command.description)?;
        let target_rate_card_id = ID_GENERATOR.generate_id();
        let receipt = RateCardLifecycleRepository::copy_version_to_new_card(
            &self.database(),
            CopyRateCardInput {
                source_version_id: command.source_version_id,
                expected_source_draft_revision: command
                    .expected_source_draft_revision
                    .map(revision)
                    .transpose()?,
                target_rate_card_id,
                target_draft_version_id: ID_GENERATOR.generate_id(),
                metadata,
            },
        )
        .await?;
        let mut effects = vec![AdminMutationEffect::catalog_invalidation(
            AdminCatalogInvalidation::RateCardTimeline {
                rate_card_id: target_rate_card_id,
            },
        )];
        effects.extend(rate_card_effects(
            "copy",
            receipt,
            None,
            Some(CardState::Active),
            false,
        ));
        self.run_effects(effects).await;
        self.detail(target_rate_card_id).await
    }

    pub async fn delete(
        &self,
        command: RateCardCardLifecycleCommand,
    ) -> Result<RateCardWriteReceipt, RateCardAdminError> {
        let receipt = RateCardLifecycleRepository::delete_never_published_card(
            &self.database(),
            command.rate_card_id,
            revision(command.expected_card_revision)?,
        )
        .await?;
        let mut effects = vec![AdminMutationEffect::catalog_invalidation(
            AdminCatalogInvalidation::RateCardTimeline {
                rate_card_id: command.rate_card_id,
            },
        )];
        effects.extend(rate_card_effects(
            "delete",
            receipt,
            Some(CardState::Active),
            None,
            false,
        ));
        self.run_effects(effects).await;
        Ok(receipt)
    }

    pub async fn detail(&self, rate_card_id: i64) -> Result<RateCardDetail, RateCardAdminError> {
        self.detail_at(rate_card_id, Utc::now().timestamp_millis().max(0))
            .await
    }

    pub(crate) async fn detail_at(
        &self,
        rate_card_id: i64,
        now: i64,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        let aggregate = RateCardRepository::load(&self.database(), rate_card_id)
            .await
            .map_err(|error| repository_error("load detail", error))?
            .ok_or_else(|| RateCardAdminError::NotFound {
                target: format!("card:{rate_card_id}"),
            })?;
        Ok(project_detail(&aggregate, now))
    }

    pub async fn list(
        &self,
        filter: RateCardListFilter,
    ) -> Result<RateCardListPage, RateCardAdminError> {
        self.list_at(filter, Utc::now().timestamp_millis().max(0))
            .await
    }

    pub(crate) async fn list_at(
        &self,
        filter: RateCardListFilter,
        now: i64,
    ) -> Result<RateCardListPage, RateCardAdminError> {
        let page = RateCardRepository::list(&self.database(), filter, now)
            .await
            .map_err(|error| repository_error("list", error))?;
        Ok(RateCardListPage {
            total: page.total,
            items: page
                .items
                .iter()
                .map(|aggregate| project_summary(aggregate, now))
                .collect(),
        })
    }

    pub async fn preview(
        &self,
        command: PreviewRateCardCommand,
    ) -> Result<RateCardPreview, RateCardAdminError> {
        let preview_snapshot = match command.source {
            RateCardPreviewSourceCommand::PersistedVersion {
                version_id,
                expected_draft_revision,
            } => {
                self.load_preview_snapshot(version_id, expected_draft_revision, command.pricing_at)
                    .await?
            }
            RateCardPreviewSourceCommand::InlineDraft {
                rate_card_id,
                version_id,
                version_number,
                version_revision,
                model_kind,
                currency_code,
                mut config,
            } => {
                let currency = CurrencyCode::parse(&currency_code)
                    .map_err(|_| RateCardAdminError::InvalidCurrency)?;
                let effective_from = config.effective_from.unwrap_or(command.pricing_at);
                config.effective_from = Some(effective_from);
                let config = ValidatedPublishedConfig::try_new(model_kind, config)?;
                RateCardPreviewSnapshot {
                    version_state: VersionState::Draft,
                    snapshot: PublishedVersionSnapshot::try_new(
                        rate_card_id,
                        version_id,
                        version_number,
                        version_revision,
                        model_kind,
                        currency,
                        effective_from,
                        config,
                    )?,
                }
            }
        };
        let mut usage = PricingUsage::all_known_zero();
        for (meter, quantity) in command.usage {
            match quantity {
                Some(quantity) => usage.set_known(meter, quantity)?,
                None => usage.set_unavailable(meter),
            }
        }
        let input = PricingInput::try_new(
            usage,
            command.pricing_at,
            command.request_outcome,
            crate::cost::rate_card::MULTIPLIER_SCALE,
        )?;
        Ok(RateCardPreview {
            version_state: preview_snapshot.version_state,
            result: price(&preview_snapshot.snapshot, &input),
        })
    }

    pub async fn load_preview_snapshot(
        &self,
        version_id: i64,
        expected_draft_revision: Option<i64>,
        pricing_at: i64,
    ) -> Result<RateCardPreviewSnapshot, RateCardAdminError> {
        let aggregate = RateCardRepository::load_by_version_id(&self.database(), version_id)
            .await
            .map_err(|error| repository_error("load Preview version", error))?
            .ok_or_else(|| RateCardAdminError::NotFound {
                target: format!("version:{version_id}"),
            })?;
        let version = aggregate
            .versions
            .iter()
            .find(|version| version.id == version_id)
            .ok_or_else(|| RateCardAdminError::NotFound {
                target: format!("version:{version_id}"),
            })?;
        match version.state {
            VersionState::Draft => {
                let expected = expected_draft_revision
                    .ok_or(RateCardAdminError::DraftRevisionRequired)
                    .and_then(revision)?;
                if version.revision != expected {
                    return Err(RateCardLifecycleError::RateCardRevisionConflict {
                        target: RateCardRevisionTarget::Draft(version.id),
                        expected: expected.get(),
                    }
                    .into());
                }
            }
            VersionState::Published | VersionState::Cancelled => {
                if expected_draft_revision.is_some() {
                    return Err(RateCardAdminError::UnexpectedDraftRevision);
                }
            }
        }
        let mut config = version.config_candidate();
        let effective_from = match version.state {
            VersionState::Draft => config.effective_from.unwrap_or(pricing_at),
            VersionState::Published | VersionState::Cancelled => {
                version.effective_from.ok_or_else(|| {
                    repository_error_message("immutable version has no effective time")
                })?
            }
        };
        config.effective_from = Some(effective_from);
        let config = ValidatedPublishedConfig::try_new(aggregate.card.model_kind, config)?;
        let snapshot = PublishedVersionSnapshot::try_new(
            aggregate.card.id,
            version.id,
            version.version_number.get(),
            version.revision.get(),
            aggregate.card.model_kind,
            aggregate.card.currency.clone(),
            effective_from,
            config,
        )?;
        Ok(RateCardPreviewSnapshot {
            version_state: version.state,
            snapshot,
        })
    }

    fn database(&self) -> Arc<crate::database::runtime::DatabaseRuntime> {
        self.mutation_runner.database()
    }

    async fn run_effects(&self, effects: Vec<AdminMutationEffect>) {
        let _ = self.mutation_runner.execute(&effects).await;
    }
}

fn revision(value: i64) -> Result<Revision, RateCardAdminError> {
    Revision::new(value).map_err(Into::into)
}

fn repository_error(operation: &'static str, error: BaseError) -> RateCardAdminError {
    RateCardAdminError::Database {
        operation,
        message: format!("{error:?}"),
    }
}

fn repository_error_message(message: impl Into<String>) -> RateCardAdminError {
    RateCardAdminError::Database {
        operation: "decode persisted snapshot",
        message: message.into(),
    }
}

fn current_version_id(aggregate: &RateCardAggregate, now: i64) -> Option<i64> {
    let timeline = aggregate
        .versions
        .iter()
        .filter(|version| version.state == VersionState::Published)
        .filter_map(|version| {
            version
                .effective_from
                .map(|effective_from| PublishedTimelineEntry {
                    rate_card_id: aggregate.card.id,
                    version_id: version.id,
                    effective_from,
                })
        })
        .collect::<Vec<_>>();
    resolve_published_version(aggregate.card.id, &timeline, now)
        .ok()
        .map(|entry| entry.version_id)
}

fn version_summary(
    version: &PersistedRateCardVersion,
    current_version_id: Option<i64>,
    now: i64,
) -> RateCardVersionSummary {
    RateCardVersionSummary {
        id: version.id,
        version_number: version.version_number.get(),
        state: version.state,
        phase: derive_version_phase(
            version.state,
            version.id,
            version.effective_from,
            current_version_id,
            now,
        ),
        revision: version.revision.get(),
        effective_from: version.effective_from,
    }
}

pub(crate) fn project_summary(aggregate: &RateCardAggregate, now: i64) -> RateCardSummary {
    let current_version_id = current_version_id(aggregate, now);
    let current_version = current_version_id.and_then(|id| {
        aggregate
            .versions
            .iter()
            .find(|version| version.id == id)
            .map(|version| version_summary(version, current_version_id, now))
    });
    let next_future_version = aggregate
        .versions
        .iter()
        .filter(|version| version.state == VersionState::Published)
        .filter(|version| version.effective_from.is_some_and(|at| at > now))
        .min_by_key(|version| (version.effective_from, version.id))
        .map(|version| version_summary(version, current_version_id, now));
    let draft = aggregate
        .draft()
        .map(|version| version_summary(version, current_version_id, now));
    let mut warnings = BTreeSet::new();
    if aggregate.card.state == CardState::Archived {
        warnings.insert(RateCardWarning::Archived);
    }
    if current_version.is_none() {
        warnings.insert(RateCardWarning::NoCurrentVersion);
        if next_future_version.is_some() {
            warnings.insert(RateCardWarning::FutureOnly);
        }
    }
    if draft.is_some() {
        warnings.insert(RateCardWarning::DraftPresent);
        warnings.insert(RateCardWarning::ReloadOnRevisionConflict);
    }
    RateCardSummary {
        id: aggregate.card.id,
        name: aggregate.card.name.clone(),
        description: aggregate.card.description.clone(),
        model_kind: aggregate.card.model_kind,
        currency_code: aggregate.card.currency.as_str().to_string(),
        state: aggregate.card.state,
        revision: aggregate.card.revision.get(),
        created_at: aggregate.card.created_at,
        updated_at: aggregate.card.updated_at,
        binding_count: aggregate.bindings.len(),
        current_version,
        next_future_version,
        draft,
        warnings: warnings.into_iter().collect(),
    }
}

fn project_detail(aggregate: &RateCardAggregate, now: i64) -> RateCardDetail {
    let current_version_id = current_version_id(aggregate, now);
    RateCardDetail {
        summary: project_summary(aggregate, now),
        versions: aggregate
            .versions
            .iter()
            .map(|version| RateCardVersionDetail {
                summary: version_summary(version, current_version_id, now),
                config: version.config_candidate(),
            })
            .collect(),
        bindings: aggregate
            .bindings
            .iter()
            .map(|binding| RateCardBindingDetail {
                model_id: binding.model_id,
                revision: binding.revision.get(),
                created_at: binding.created_at,
                updated_at: binding.updated_at,
            })
            .collect(),
    }
}

fn version_change_invalidations(rate_card_id: i64, version_id: i64) -> Vec<AdminMutationEffect> {
    vec![
        AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::RateCardTimeline {
            rate_card_id,
        }),
        AdminMutationEffect::catalog_invalidation(
            AdminCatalogInvalidation::PublishedRateCardVersion { version_id },
        ),
    ]
}

fn rate_card_effects(
    action: &'static str,
    receipt: RateCardWriteReceipt,
    before_state: Option<CardState>,
    after_state: Option<CardState>,
    immediate: bool,
) -> Vec<AdminMutationEffect> {
    let event_name = match action {
        "create" => "manager.rate_card_created",
        "update_metadata" => "manager.rate_card_metadata_updated",
        "archive" => "manager.rate_card_archived",
        "restore" => "manager.rate_card_restored",
        "replace_draft" => "manager.rate_card_draft_replaced",
        "create_draft" => "manager.rate_card_draft_created",
        "discard_draft" => "manager.rate_card_draft_discarded",
        "publish" => "manager.rate_card_version_published",
        "cancel" => "manager.rate_card_version_cancelled",
        "copy" => "manager.rate_card_copied",
        "delete" => "manager.rate_card_deleted",
        _ => unreachable!("unsupported Rate Card audit action: {action}"),
    };
    let mut fields = vec![
        AdminAuditField::new("action", action),
        AdminAuditField::new("rate_card_id", receipt.rate_card_id),
        AdminAuditField::new("card_revision", receipt.card_revision),
        AdminAuditField::new("immediate", immediate),
    ];
    fields.extend(AdminAuditField::optional("version_id", receipt.version_id));
    fields.extend(AdminAuditField::optional(
        "version_revision",
        receipt.version_revision,
    ));
    fields.extend(AdminAuditField::optional(
        "effective_from",
        receipt.effective_from,
    ));
    fields.extend(AdminAuditField::optional(
        "before_state",
        before_state.map(card_state_name),
    ));
    fields.extend(AdminAuditField::optional(
        "after_state",
        after_state.map(card_state_name),
    ));
    vec![AdminMutationEffect::audit(AdminAuditEvent::with_fields(
        event_name, fields,
    ))]
}

fn card_state_name(state: CardState) -> &'static str {
    match state {
        CardState::Active => "ACTIVE",
        CardState::Archived => "ARCHIVED",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cost::rate_card::{PriceBandCandidate, PriceItemCandidate},
        database::{
            TestDatabase,
            model::Model,
            provider::{NewProvider, Provider},
            runtime::{DatabaseWorkload, RuntimeConnection},
            upstream_source::NewUpstreamSource,
        },
        schema::enum_def::{ProviderApiKeyMode, UpstreamProfileType},
        service::{cache::repository::FailingCacheRepository, catalog::CatalogService},
        usage::UsageMeter,
    };

    const POSTGRES_URL_ENV: &str = "CYDER_TEST_POSTGRES_URL";
    const POSTGRES_DATABASE: &str = "cyder_r73_migration_test";
    const POSTGRES_USER: &str = "postgres";

    fn config(effective_from: Option<i64>, amount_picos: i64) -> RateCardConfigCandidate {
        RateCardConfigCandidate {
            effective_from,
            base: Some(PriceBandCandidate {
                min_total_input_tokens: 0,
                items: vec![PriceItemCandidate {
                    meter: UsageMeter::TokenUncachedInput,
                    amount_picos,
                    pricing_quantity: 1_000,
                    charge_trigger: None,
                }],
            }),
            tiers: vec![],
            tou_windows: vec![],
        }
    }

    async fn service(
        database: &TestDatabase,
    ) -> (
        Arc<CatalogService>,
        Arc<AdminMutationRunner>,
        RateCardAdminService,
    ) {
        let catalog = Arc::new(CatalogService::new(database.runtime(), true).await);
        let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
        let service = RateCardAdminService::new(Arc::clone(&runner));
        (catalog, runner, service)
    }

    async fn seed_summary_binding(database: &TestDatabase, rate_card_id: i64) -> i64 {
        let runtime = database.runtime();
        let provider_id = ID_GENERATOR.generate_id();
        Provider::create(
            &runtime,
            &NewProvider {
                id: provider_id,
                provider_key: format!("rate-card-summary-{provider_id}"),
                name: "Rate Card summary".to_string(),
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
                provider_api_key_mode: ProviderApiKeyMode::Queue,
            },
            &NewUpstreamSource {
                id: ID_GENERATOR.generate_id(),
                provider_id,
                profile_type: UpstreamProfileType::Openai,
                base_url: "https://rate-card-summary.example/v1".to_string(),
                use_proxy: false,
                is_enabled: true,
                is_default: true,
                created_at: 1,
                updated_at: 1,
                ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
            },
        )
        .await
        .unwrap();
        let model = Model::create(
            &runtime,
            provider_id,
            "rate-card-summary",
            None,
            ModelKind::Chat,
            true,
        )
        .await
        .unwrap();
        let model_id = model.id;
        runtime
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let statement = diesel::sql_query(format!(
                        "INSERT INTO model_rate_card_binding (
                            model_id, rate_card_id, revision, created_at, updated_at
                         ) VALUES ({model_id}, {rate_card_id}, 0, 1, 1)"
                    ));
                    match connection {
                        RuntimeConnection::Postgres(conn) => {
                            diesel_async::RunQueryDsl::execute(statement, &mut **conn)
                                .await
                                .map_err(BaseError::from)?;
                        }
                        RuntimeConnection::Sqlite(conn) => {
                            diesel_async::RunQueryDsl::execute(statement, &mut **conn)
                                .await
                                .map_err(BaseError::from)?;
                        }
                    }
                    Ok(())
                })
            })
            .await
            .unwrap();
        model_id
    }

    async fn assert_admin_rate_card_core_contract(database: &TestDatabase) {
        let (catalog, runner, service) = service(database).await;
        assert!(matches!(
            service
                .create(CreateRateCardCommand {
                    name: "   ".to_string(),
                    description: None,
                    model_kind: ModelKind::Chat,
                    currency_code: "USD".to_string(),
                })
                .await,
            Err(RateCardAdminError::Validation(_))
        ));
        assert!(matches!(
            service
                .create(CreateRateCardCommand {
                    name: "Invalid currency".to_string(),
                    description: None,
                    model_kind: ModelKind::Chat,
                    currency_code: "ZZZ".to_string(),
                })
                .await,
            Err(RateCardAdminError::InvalidCurrency)
        ));
        assert!(matches!(
            service.detail(i64::MAX).await,
            Err(RateCardAdminError::NotFound { .. })
        ));
        assert!(matches!(
            service
                .archive(RateCardCardLifecycleCommand {
                    rate_card_id: i64::MAX,
                    expected_card_revision: 0,
                })
                .await,
            Err(RateCardAdminError::Lifecycle(
                RateCardLifecycleError::NotFound(_)
            ))
        ));

        let created = service
            .create(CreateRateCardCommand {
                name: "Admin Rate".to_string(),
                description: Some("operator description".to_string()),
                model_kind: ModelKind::Chat,
                currency_code: "usd".to_string(),
            })
            .await
            .unwrap();
        let card_id = created.summary.id;
        let version_1_id = created.summary.draft.as_ref().unwrap().id;
        assert_eq!(created.summary.currency_code, "USD");
        assert_eq!(created.summary.binding_count, 0);
        assert_eq!(
            created.summary.warnings,
            vec![
                RateCardWarning::NoCurrentVersion,
                RateCardWarning::DraftPresent,
                RateCardWarning::ReloadOnRevisionConflict,
            ]
        );
        assert_eq!(created.versions[0].summary.phase, VersionPhase::Draft);
        assert!(matches!(
            service
                .replace_draft(ReplaceRateCardDraftCommand {
                    rate_card_id: card_id,
                    expected_draft_revision: 0,
                    config: config(None, -1),
                })
                .await,
            Err(RateCardAdminError::Lifecycle(
                RateCardLifecycleError::Validation(_)
            ))
        ));
        assert!(matches!(
            service
                .archive(RateCardCardLifecycleCommand {
                    rate_card_id: card_id,
                    expected_card_revision: 0,
                })
                .await,
            Err(RateCardAdminError::Lifecycle(
                RateCardLifecycleError::StateConflict { .. }
            ))
        ));

        assert!(matches!(
            service
                .create(CreateRateCardCommand {
                    name: " admin rate ".to_string(),
                    description: None,
                    model_kind: ModelKind::Chat,
                    currency_code: "USD".to_string(),
                })
                .await,
            Err(RateCardAdminError::Lifecycle(
                RateCardLifecycleError::NameConflict
            ))
        ));
        assert!(matches!(
            service
                .update_metadata(UpdateRateCardMetadataCommand {
                    rate_card_id: card_id,
                    expected_card_revision: 9,
                    name: "stale".to_string(),
                    description: None,
                })
                .await,
            Err(RateCardAdminError::Lifecycle(
                RateCardLifecycleError::RateCardRevisionConflict { .. }
            ))
        ));
        let updated = service
            .update_metadata(UpdateRateCardMetadataCommand {
                rate_card_id: card_id,
                expected_card_revision: 0,
                name: "Admin Rate Updated".to_string(),
                description: None,
            })
            .await
            .unwrap();
        assert_eq!(updated.summary.revision, 1);

        let replaced = service
            .replace_draft(ReplaceRateCardDraftCommand {
                rate_card_id: card_id,
                expected_draft_revision: 0,
                config: config(None, 10),
            })
            .await
            .unwrap();
        assert_eq!(replaced.summary.draft.as_ref().unwrap().revision, 1);
        assert!(matches!(
            service.load_preview_snapshot(version_1_id, None, 100).await,
            Err(RateCardAdminError::DraftRevisionRequired)
        ));
        assert!(matches!(
            service
                .load_preview_snapshot(version_1_id, Some(0), 100)
                .await,
            Err(RateCardAdminError::Lifecycle(
                RateCardLifecycleError::RateCardRevisionConflict { .. }
            ))
        ));
        let draft_preview = service
            .load_preview_snapshot(version_1_id, Some(1), 100)
            .await
            .unwrap();
        assert_eq!(draft_preview.version_state, VersionState::Draft);
        assert_eq!(draft_preview.snapshot.effective_from(), 100);

        let published = service
            .publish_draft(RateCardDraftLifecycleCommand {
                rate_card_id: card_id,
                expected_card_revision: 1,
                expected_draft_revision: 1,
            })
            .await
            .unwrap();
        assert_eq!(published.summary.revision, 2);
        assert_eq!(
            published.summary.current_version.as_ref().unwrap().id,
            version_1_id
        );
        assert!(published.summary.draft.is_none());
        assert!(matches!(
            service
                .load_preview_snapshot(version_1_id, Some(2), 100)
                .await,
            Err(RateCardAdminError::UnexpectedDraftRevision)
        ));
        assert_eq!(
            service
                .load_preview_snapshot(version_1_id, None, 100)
                .await
                .unwrap()
                .version_state,
            VersionState::Published
        );
        assert!(matches!(
            service
                .cancel_future_version(CancelRateCardVersionCommand {
                    rate_card_id: card_id,
                    version_id: version_1_id,
                    expected_card_revision: 2,
                })
                .await,
            Err(RateCardAdminError::Lifecycle(
                RateCardLifecycleError::StateConflict { .. }
            ))
        ));

        let created_draft = service
            .create_draft(CreateRateCardDraftCommand {
                rate_card_id: card_id,
                source_version_id: version_1_id,
                expected_card_revision: 2,
            })
            .await
            .unwrap();
        let version_2_id = created_draft.summary.draft.as_ref().unwrap().id;
        let future_at = Utc::now().timestamp_millis() + 60_000;
        service
            .replace_draft(ReplaceRateCardDraftCommand {
                rate_card_id: card_id,
                expected_draft_revision: 0,
                config: config(Some(future_at), 20),
            })
            .await
            .unwrap();
        let future = service
            .publish_draft(RateCardDraftLifecycleCommand {
                rate_card_id: card_id,
                expected_card_revision: 3,
                expected_draft_revision: 1,
            })
            .await
            .unwrap();
        assert_eq!(future.summary.revision, 4);
        assert_eq!(
            future.summary.current_version.as_ref().unwrap().id,
            version_1_id
        );
        assert_eq!(
            future.summary.next_future_version.as_ref().unwrap().id,
            version_2_id
        );
        assert_eq!(
            catalog
                .get_rate_card_timeline(card_id)
                .await
                .unwrap()
                .unwrap()
                .versions
                .len(),
            2,
            "publish must invalidate and rebuild the cached timeline"
        );
        let bound_model_id = seed_summary_binding(database, card_id).await;
        let bound_detail = service.detail(card_id).await.unwrap();
        assert_eq!(bound_detail.summary.binding_count, 1);
        assert_eq!(bound_detail.bindings[0].model_id, bound_model_id);
        let page = service
            .list_at(
                RateCardListFilter {
                    name: Some("admin rate updated".to_string()),
                    limit: 20,
                    ..RateCardListFilter::default()
                },
                Utc::now().timestamp_millis(),
            )
            .await
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].binding_count, 1);
        assert_eq!(
            page.items[0].current_version.as_ref().unwrap().id,
            version_1_id
        );
        assert_eq!(
            page.items[0].next_future_version.as_ref().unwrap().id,
            version_2_id
        );

        let cancelled = service
            .cancel_future_version(CancelRateCardVersionCommand {
                rate_card_id: card_id,
                version_id: version_2_id,
                expected_card_revision: 4,
            })
            .await
            .unwrap();
        assert_eq!(cancelled.summary.revision, 5);
        assert!(cancelled.summary.next_future_version.is_none());
        assert_eq!(
            service
                .load_preview_snapshot(version_2_id, None, 100)
                .await
                .unwrap()
                .version_state,
            VersionState::Cancelled
        );
        assert_eq!(
            catalog
                .get_rate_card_timeline(card_id)
                .await
                .unwrap()
                .unwrap()
                .versions
                .len(),
            1,
            "cancel must invalidate both timeline and immutable snapshot entries"
        );

        let source_with_draft = service
            .create_draft(CreateRateCardDraftCommand {
                rate_card_id: card_id,
                source_version_id: version_2_id,
                expected_card_revision: 5,
            })
            .await
            .unwrap();
        let version_3_id = source_with_draft.summary.draft.as_ref().unwrap().id;
        let copied = service
            .copy_version(CopyRateCardVersionCommand {
                source_version_id: version_3_id,
                expected_source_draft_revision: Some(0),
                name: "Copied Rate".to_string(),
                description: Some("must not appear in audit fields".to_string()),
            })
            .await
            .unwrap();
        let copied_card_id = copied.summary.id;
        assert_eq!(copied.summary.currency_code, "USD");
        assert_eq!(copied.summary.revision, 0);
        assert_eq!(copied.summary.draft.as_ref().unwrap().effective_from, None);
        assert_eq!(copied.versions.len(), 1);
        assert!(copied.bindings.is_empty());

        let discarded = service
            .discard_draft(RateCardDraftLifecycleCommand {
                rate_card_id: card_id,
                expected_card_revision: 6,
                expected_draft_revision: 0,
            })
            .await
            .unwrap();
        assert_eq!(discarded.summary.revision, 7);
        assert!(discarded.summary.draft.is_none());
        let archived = service
            .archive(RateCardCardLifecycleCommand {
                rate_card_id: card_id,
                expected_card_revision: 7,
            })
            .await
            .unwrap();
        assert_eq!(archived.summary.state, CardState::Archived);
        assert!(
            archived
                .summary
                .warnings
                .contains(&RateCardWarning::Archived)
        );
        assert_eq!(
            catalog
                .get_rate_card_timeline(card_id)
                .await
                .unwrap()
                .unwrap()
                .state,
            "ARCHIVED"
        );
        let restored = service
            .restore(RateCardCardLifecycleCommand {
                rate_card_id: card_id,
                expected_card_revision: 8,
            })
            .await
            .unwrap();
        assert_eq!(restored.summary.state, CardState::Active);
        assert_eq!(restored.summary.revision, 9);

        service
            .delete(RateCardCardLifecycleCommand {
                rate_card_id: copied_card_id,
                expected_card_revision: 0,
            })
            .await
            .unwrap();
        assert!(matches!(
            service.detail(copied_card_id).await,
            Err(RateCardAdminError::NotFound { .. })
        ));
        assert!(matches!(
            service
                .delete(RateCardCardLifecycleCommand {
                    rate_card_id: card_id,
                    expected_card_revision: 9,
                })
                .await,
            Err(RateCardAdminError::Lifecycle(
                RateCardLifecycleError::StateConflict { .. }
            ))
        ));

        let events = runner.drain_audit_events();
        assert!(
            events
                .iter()
                .any(|event| event.event_name() == "manager.rate_card_version_published")
        );
        assert!(
            events
                .iter()
                .any(|event| event.event_name() == "manager.rate_card_version_cancelled")
        );
        for field in events.iter().flat_map(|event| event.fields()) {
            assert!(!matches!(
                field.key(),
                "description" | "config" | "items" | "amount_picos" | "pricing_quantity"
            ));
        }
    }

    #[tokio::test]
    async fn admin_rate_card_lifecycle_and_query_contract_is_complete_on_sqlite() {
        let database = TestDatabase::new_sqlite_default("admin-rate-card.sqlite").await;
        assert_admin_rate_card_core_contract(&database).await;
    }

    #[tokio::test]
    async fn admin_rate_card_summary_derives_future_only_and_historical_phases() {
        let database = TestDatabase::new_sqlite_default("admin-rate-card-phases.sqlite").await;
        let (_catalog, _runner, service) = service(&database).await;

        let future_card = service
            .create(CreateRateCardCommand {
                name: "Future only".to_string(),
                description: None,
                model_kind: ModelKind::Chat,
                currency_code: "USD".to_string(),
            })
            .await
            .unwrap();
        let future_card_id = future_card.summary.id;
        let future_version_id = future_card.summary.draft.as_ref().unwrap().id;
        service
            .replace_draft(ReplaceRateCardDraftCommand {
                rate_card_id: future_card_id,
                expected_draft_revision: 0,
                config: config(Some(Utc::now().timestamp_millis() + 60_000), 10),
            })
            .await
            .unwrap();
        let future = service
            .publish_draft(RateCardDraftLifecycleCommand {
                rate_card_id: future_card_id,
                expected_card_revision: 0,
                expected_draft_revision: 1,
            })
            .await
            .unwrap();
        assert!(future.summary.current_version.is_none());
        assert_eq!(
            future.summary.next_future_version.as_ref().unwrap().id,
            future_version_id
        );
        assert!(
            future
                .summary
                .warnings
                .contains(&RateCardWarning::NoCurrentVersion)
        );
        assert!(
            future
                .summary
                .warnings
                .contains(&RateCardWarning::FutureOnly)
        );

        let history_card = service
            .create(CreateRateCardCommand {
                name: "Historical phases".to_string(),
                description: None,
                model_kind: ModelKind::Chat,
                currency_code: "USD".to_string(),
            })
            .await
            .unwrap();
        let history_card_id = history_card.summary.id;
        let version_1_id = history_card.summary.draft.as_ref().unwrap().id;
        service
            .replace_draft(ReplaceRateCardDraftCommand {
                rate_card_id: history_card_id,
                expected_draft_revision: 0,
                config: config(None, 10),
            })
            .await
            .unwrap();
        service
            .publish_draft(RateCardDraftLifecycleCommand {
                rate_card_id: history_card_id,
                expected_card_revision: 0,
                expected_draft_revision: 1,
            })
            .await
            .unwrap();
        let draft_2 = service
            .create_draft(CreateRateCardDraftCommand {
                rate_card_id: history_card_id,
                source_version_id: version_1_id,
                expected_card_revision: 1,
            })
            .await
            .unwrap();
        let version_2_id = draft_2.summary.draft.as_ref().unwrap().id;
        service
            .replace_draft(ReplaceRateCardDraftCommand {
                rate_card_id: history_card_id,
                expected_draft_revision: 0,
                config: config(None, 20),
            })
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        let history = service
            .publish_draft(RateCardDraftLifecycleCommand {
                rate_card_id: history_card_id,
                expected_card_revision: 2,
                expected_draft_revision: 1,
            })
            .await
            .unwrap();
        assert_eq!(
            history.summary.current_version.as_ref().unwrap().id,
            version_2_id
        );
        assert_eq!(
            history
                .versions
                .iter()
                .find(|version| version.summary.id == version_1_id)
                .unwrap()
                .summary
                .phase,
            VersionPhase::Historical
        );
    }

    #[tokio::test]
    async fn admin_rate_card_database_failure_rolls_back_and_is_typed() {
        let database = TestDatabase::new_sqlite_default("admin-rate-card-db-failure.sqlite").await;
        let (_catalog, _runner, service) = service(&database).await;
        let created = service
            .create(CreateRateCardCommand {
                name: "Database failure".to_string(),
                description: None,
                model_kind: ModelKind::Chat,
                currency_code: "USD".to_string(),
            })
            .await
            .unwrap();
        let card_id = created.summary.id;
        database
            .execute_sqlite_batch(format!(
                "CREATE TRIGGER fail_rate_card_admin_update
                 BEFORE UPDATE ON rate_card
                 WHEN OLD.id = {card_id}
                 BEGIN
                    SELECT RAISE(ABORT, 'injected Rate Card admin database failure');
                 END;"
            ))
            .await
            .unwrap();

        assert!(matches!(
            service
                .update_metadata(UpdateRateCardMetadataCommand {
                    rate_card_id: card_id,
                    expected_card_revision: 0,
                    name: "must roll back".to_string(),
                    description: None,
                })
                .await,
            Err(RateCardAdminError::Lifecycle(
                RateCardLifecycleError::Database { .. }
            ))
        ));
        let unchanged = service.detail(card_id).await.unwrap();
        assert_eq!(unchanged.summary.name, "Database failure");
        assert_eq!(unchanged.summary.revision, 0);
    }

    #[tokio::test]
    async fn admin_rate_card_invalidation_failure_is_post_commit_and_audited() {
        let database =
            TestDatabase::new_sqlite_default("admin-rate-card-cache-failure.sqlite").await;
        let mut catalog = CatalogService::new(database.runtime(), true).await;
        catalog.set_rate_card_timeline_cache_for_test(Arc::new(FailingCacheRepository));
        let catalog = Arc::new(catalog);
        let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
        let service = RateCardAdminService::new(Arc::clone(&runner));

        let created = service
            .create(CreateRateCardCommand {
                name: "Cache failure".to_string(),
                description: None,
                model_kind: ModelKind::Chat,
                currency_code: "USD".to_string(),
            })
            .await
            .expect("post-commit invalidation failure must not roll back the card");
        assert!(
            RateCardRepository::load(&database.runtime(), created.summary.id)
                .await
                .unwrap()
                .is_some()
        );
        assert!(
            runner
                .drain_audit_events()
                .iter()
                .any(|event| event.event_name() == "manager.rate_card_created")
        );
    }

    #[tokio::test]
    #[ignore = "requires the destructive dedicated R7.3 PostgreSQL 17 database"]
    async fn admin_rate_card_postgres_matches_sqlite_service_contract() {
        let database_url = std::env::var(POSTGRES_URL_ENV).unwrap_or_else(|_| {
            panic!("{POSTGRES_URL_ENV} must point to the dedicated R7.3 PostgreSQL 17 database")
        });
        let version = TestDatabase::reset_dedicated_postgres17_schema(
            &database_url,
            POSTGRES_DATABASE,
            POSTGRES_USER,
        );
        assert!(version.starts_with("170"));
        let database = TestDatabase::new_postgres(&database_url).await;
        assert_admin_rate_card_core_contract(&database).await;
    }
}
