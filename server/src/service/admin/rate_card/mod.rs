use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use chrono::Utc;
use serde::Serialize;
use thiserror::Error;

use {
    cyder_database::{
        error::PersistenceError,
        rate_card::lifecycle::{
            CopyRateCardInput, RateCardLifecycleError, RateCardLifecycleRepository,
            RateCardWriteReceipt,
        },
        rate_card::{
            CreateEmptyRateCardInput, PersistedRateCardVersion, RateCardAggregate,
            RateCardRepository,
        },
    },
    cyder_domain::cost::rate_card::{
        CardState, CurrencyCode, PricingInput, PricingInputError, PricingPreviewResult,
        PricingUsage, PublishedTimelineEntry, PublishedVersionSnapshot, RateCardConfigCandidate,
        RateCardListFilter, RateCardRevisionTarget, RateCardValidationIssues, RequestOutcome,
        Revision, ValidatedPublishedConfig, VersionPhase, VersionState, derive_version_phase,
        price, resolve_published_version, validate_card_metadata,
    },
    cyder_domain::enums::ModelKind,
    cyder_domain::usage::UsageMeter,
};

use super::{
    event::{AdminMutationEvent, AdminMutationEventField},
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RateCardAdminMissingKind {
    Card,
    Version,
    Model,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RateCardAdminConflictKind {
    Name,
    Revision,
    Binding,
    State,
    ModelKind,
    NoEffectiveVersion,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RateCardAdminFailure {
    InvalidRequest(String),
    Missing {
        kind: RateCardAdminMissingKind,
        message: String,
    },
    Conflict {
        kind: RateCardAdminConflictKind,
        message: String,
    },
    Internal,
}

impl RateCardAdminError {
    pub fn into_failure(self) -> RateCardAdminFailure {
        match self {
            Self::Validation(error) => RateCardAdminFailure::InvalidRequest(error.to_string()),
            Self::InvalidCurrency => {
                RateCardAdminFailure::InvalidRequest("invalid ISO 4217 currency code".to_string())
            }
            Self::PricingInput(error) => RateCardAdminFailure::InvalidRequest(error.to_string()),
            error @ (Self::DraftRevisionRequired | Self::UnexpectedDraftRevision) => {
                RateCardAdminFailure::InvalidRequest(error.to_string())
            }
            Self::NotFound { target } => RateCardAdminFailure::Missing {
                kind: if target.starts_with("version:") {
                    RateCardAdminMissingKind::Version
                } else {
                    RateCardAdminMissingKind::Card
                },
                message: format!("Rate Card {target} was not found"),
            },
            Self::Database { .. } => RateCardAdminFailure::Internal,
            Self::Lifecycle(error) => match error {
                RateCardLifecycleError::Validation(error) => {
                    RateCardAdminFailure::InvalidRequest(error.to_string())
                }
                RateCardLifecycleError::NotFound(target) => {
                    let (kind, message) = match target {
                        cyder_domain::cost::rate_card::RateCardMissingTarget::Card(id) => (
                            RateCardAdminMissingKind::Card,
                            format!("Rate Card {id} was not found"),
                        ),
                        cyder_domain::cost::rate_card::RateCardMissingTarget::Version(id)
                        | cyder_domain::cost::rate_card::RateCardMissingTarget::Draft(id) => (
                            RateCardAdminMissingKind::Version,
                            format!("Rate Card Version {id} was not found"),
                        ),
                        cyder_domain::cost::rate_card::RateCardMissingTarget::Model(id) => (
                            RateCardAdminMissingKind::Model,
                            format!("Model {id} was not found"),
                        ),
                    };
                    RateCardAdminFailure::Missing { kind, message }
                }
                RateCardLifecycleError::NameConflict => RateCardAdminFailure::Conflict {
                    kind: RateCardAdminConflictKind::Name,
                    message: "Rate Card name is already in use".to_string(),
                },
                RateCardLifecycleError::RateCardRevisionConflict { target, expected } => {
                    let target = match target {
                        RateCardRevisionTarget::Card(id) => format!("card:{id}"),
                        RateCardRevisionTarget::Draft(id) => format!("draft:{id}"),
                    };
                    RateCardAdminFailure::Conflict {
                        kind: RateCardAdminConflictKind::Revision,
                        message: format!(
                            "Rate Card revision conflict for {target}, expected {expected}"
                        ),
                    }
                }
                error @ RateCardLifecycleError::BindingConflict { .. } => {
                    RateCardAdminFailure::Conflict {
                        kind: RateCardAdminConflictKind::Binding,
                        message: error.to_string(),
                    }
                }
                error @ (RateCardLifecycleError::TimelineConflict
                | RateCardLifecycleError::StateConflict { .. }) => RateCardAdminFailure::Conflict {
                    kind: RateCardAdminConflictKind::State,
                    message: error.to_string(),
                },
                error @ RateCardLifecycleError::ModelKindMismatch { .. } => {
                    RateCardAdminFailure::Conflict {
                        kind: RateCardAdminConflictKind::ModelKind,
                        message: error.to_string(),
                    }
                }
                error @ RateCardLifecycleError::NoEffectiveVersion { .. } => {
                    RateCardAdminFailure::Conflict {
                        kind: RateCardAdminConflictKind::NoEffectiveVersion,
                        message: error.to_string(),
                    }
                }
                RateCardLifecycleError::Database { .. }
                | RateCardLifecycleError::Persistence(_) => RateCardAdminFailure::Internal,
            },
        }
    }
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
        let rate_card_id = crate::service::id_generator::generate_id();
        let draft_version_id = crate::service::id_generator::generate_id();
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
            crate::service::id_generator::generate_id(),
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
        let target_rate_card_id = crate::service::id_generator::generate_id();
        let receipt = RateCardLifecycleRepository::copy_version_to_new_card(
            &self.database(),
            CopyRateCardInput {
                source_version_id: command.source_version_id,
                expected_source_draft_revision: command
                    .expected_source_draft_revision
                    .map(revision)
                    .transpose()?,
                target_rate_card_id,
                target_draft_version_id: crate::service::id_generator::generate_id(),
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
            cyder_domain::cost::rate_card::MULTIPLIER_SCALE,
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

    fn database(&self) -> Arc<cyder_database::runtime::DatabaseRuntime> {
        self.mutation_runner.database()
    }

    async fn run_effects(&self, effects: Vec<AdminMutationEffect>) {
        let _ = self.mutation_runner.execute(&effects).await;
    }
}

fn revision(value: i64) -> Result<Revision, RateCardAdminError> {
    Revision::new(value).map_err(Into::into)
}

fn repository_error(operation: &'static str, error: PersistenceError) -> RateCardAdminError {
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
        _ => unreachable!("unsupported Rate Card event action: {action}"),
    };
    let mut fields = vec![
        AdminMutationEventField::new("action", action),
        AdminMutationEventField::new("rate_card_id", receipt.rate_card_id),
        AdminMutationEventField::new("card_revision", receipt.card_revision),
        AdminMutationEventField::new("immediate", immediate),
    ];
    fields.extend(AdminMutationEventField::optional(
        "version_id",
        receipt.version_id,
    ));
    fields.extend(AdminMutationEventField::optional(
        "version_revision",
        receipt.version_revision,
    ));
    fields.extend(AdminMutationEventField::optional(
        "effective_from",
        receipt.effective_from,
    ));
    fields.extend(AdminMutationEventField::optional(
        "before_state",
        before_state.map(card_state_name),
    ));
    fields.extend(AdminMutationEventField::optional(
        "after_state",
        after_state.map(card_state_name),
    ));
    vec![AdminMutationEffect::event(AdminMutationEvent::with_fields(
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
mod tests;
