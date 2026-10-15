use super::super::audit::BatchAudit;
use cyder_domain::operation_audit::OperationResult;
use std::{collections::BTreeSet, sync::Mutex};

use cyder_database::runtime::DatabaseRuntime;
use cyder_domain::model::{CapabilityModelMutationPlan, ModelAccountingProfileMutationPlan};
use serde::{Deserialize, Deserializer};

use super::*;

pub(crate) const BATCH_REQUEST_BYTES: usize = 256 * 1024;

// A present value must be boolean: null is not the omission sentinel.
fn present_bool<'de, D: Deserializer<'de>>(value: D) -> Result<Option<bool>, D::Error> {
    bool::deserialize(value).map(Some)
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModelTarget {
    pub model_id: i64,
    pub expected_revision: i64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProfileTarget {
    pub model_id: i64,
    pub expected_revision: i64,
    pub expected_profile_revision: i64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StatePatch {
    #[serde(default, deserialize_with = "present_bool")]
    pub is_enabled: Option<bool>,
    #[serde(default, deserialize_with = "present_bool")]
    pub direct_access_enabled: Option<bool>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AccountingPatch {
    #[serde(default, deserialize_with = "present_bool")]
    pub wallet_debit_enabled: Option<bool>,
    #[serde(default, deserialize_with = "present_bool")]
    pub cost_included: Option<bool>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub(crate) enum BatchRequest {
    ModelState {
        targets: Vec<ModelTarget>,
        patch: StatePatch,
    },
    Accounting {
        targets: Vec<ProfileTarget>,
        scene: BillingScene,
        patch: AccountingPatch,
    },
}

impl BatchRequest {
    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        let targets = self.targets();
        let patch_present = match self {
            Self::ModelState { patch, .. } => {
                patch.is_enabled.is_some() || patch.direct_access_enabled.is_some()
            }
            Self::Accounting { patch, targets, .. } => {
                if targets
                    .iter()
                    .any(|item| item.expected_profile_revision < 0)
                {
                    return Err("profile revisions must be nonnegative");
                }
                patch.wallet_debit_enabled.is_some() || patch.cost_included.is_some()
            }
        };
        if targets.is_empty() || targets.len() > 100 || !patch_present {
            return Err("select 1 to 100 models and at least one switch");
        }
        let mut seen = BTreeSet::new();
        for target in targets {
            if target.model_id <= 0 || target.expected_revision < 0 || !seen.insert(target.model_id)
            {
                return Err(
                    "model IDs must be positive, distinct, and include nonnegative revisions",
                );
            }
        }
        Ok(())
    }

    fn targets(&self) -> Vec<ModelTarget> {
        match self {
            Self::ModelState { targets, .. } => targets.clone(),
            Self::Accounting { targets, .. } => targets
                .iter()
                .map(|item| ModelTarget {
                    model_id: item.model_id,
                    expected_revision: item.expected_revision,
                })
                .collect(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum BatchStatus {
    Ready,
    Applied,
    Noop,
    Failed,
    CommittedSyncFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum BatchReason {
    ModelNotFound,
    ModelRevisionConflict,
    ProfileRevisionConflict,
    SceneUnsupported,
    ProfileMissing,
    WalletRequiresRateCard,
    InvalidConfiguration,
    Persistence,
    RuntimeSync,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct BatchProfile {
    pub id: i64,
    pub revision: i64,
    pub scene: BillingScene,
    pub accounting_mode: AccountingMode,
    pub rate_card_id: Option<i64>,
}

impl From<&VersionedModelAccountingProfile> for BatchProfile {
    fn from(value: &VersionedModelAccountingProfile) -> Self {
        Self {
            id: value.root.id,
            revision: value.root.revision,
            scene: value.root.scene,
            accounting_mode: value.current.accounting_mode,
            rate_card_id: value.current.rate_card_id,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct BatchValues {
    pub model_revision: i64,
    pub is_enabled: bool,
    pub direct_access_enabled: bool,
    pub profile: Option<BatchProfile>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct BatchResult {
    pub model_id: i64,
    pub public_name: Option<String>,
    pub provider_id: Option<i64>,
    pub status: BatchStatus,
    pub reason: Option<BatchReason>,
    pub before: Option<BatchValues>,
    pub after: Option<BatchValues>,
}

impl BatchResult {
    fn failed(id: i64, reason: BatchReason) -> Self {
        Self {
            model_id: id,
            public_name: None,
            provider_id: None,
            status: BatchStatus::Failed,
            reason: Some(reason),
            before: None,
            after: None,
        }
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct BatchResponse {
    pub results: Vec<BatchResult>,
}

struct Prepared {
    result: BatchResult,
    model_plan: Option<CapabilityModelMutationPlan>,
    profile_plan: Option<ModelAccountingProfileMutationPlan>,
    now: i64,
}

fn persistence_reason(error: CatalogV2PersistenceError) -> BatchReason {
    match error {
        CatalogV2PersistenceError::Persistence(
            cyder_database::error::PersistenceError::NotFound(_),
        ) => BatchReason::ModelNotFound,
        CatalogV2PersistenceError::RevisionConflict => BatchReason::ModelRevisionConflict,
        _ => BatchReason::Persistence,
    }
}

pub(super) fn project_profile(
    existing: &VersionedModelAccountingProfile,
    plan: &ModelAccountingProfileMutationPlan,
    now: i64,
) -> VersionedModelAccountingProfile {
    match plan {
        ModelAccountingProfileMutationPlan::Noop { .. } => existing.clone(),
        ModelAccountingProfileMutationPlan::AppendVersion {
            new_revision,
            version,
            ..
        } => VersionedModelAccountingProfile {
            root: ModelBillingProfileRoot {
                current_version_id: version.id,
                revision: *new_revision,
                updated_at: now,
                ..existing.root.clone()
            },
            current: version.clone(),
        },
    }
}

async fn prepare(
    database: &DatabaseRuntime,
    request: &BatchRequest,
    index: usize,
) -> Result<Prepared, BatchReason> {
    let target = &request.targets()[index];
    let existing = CatalogV2Repository::get_model(database, target.model_id)
        .await
        .map_err(persistence_reason)?;
    if existing.root.deleted_at.is_some() {
        return Err(BatchReason::ModelNotFound);
    }
    if existing.root.revision != target.expected_revision {
        return Err(BatchReason::ModelRevisionConflict);
    }
    let now = chrono::Utc::now().timestamp_millis().max(0);
    let mut before = BatchValues {
        model_revision: existing.root.revision,
        is_enabled: existing.current.is_enabled,
        direct_access_enabled: existing.current.direct_access_enabled,
        profile: None,
    };
    let mut after = before.clone();
    let mut model_plan = None;
    let mut profile_plan = None;
    match request {
        BatchRequest::ModelState { patch, .. } => {
            let draft = CapabilityModelDraft {
                public_name: existing.current.public_name.clone(),
                upstream_model_name: existing.current.upstream_model_name.clone(),
                is_enabled: patch.is_enabled.unwrap_or(before.is_enabled),
                direct_access_enabled: patch
                    .direct_access_enabled
                    .unwrap_or(before.direct_access_enabled),
                capabilities: existing.current.capabilities.clone(),
                default_image_tool_model_id: existing.current.default_image_tool_model_id,
            };
            let plan = existing
                .plan_update(
                    target.expected_revision,
                    database.id_generator().generate_id(),
                    now,
                    draft,
                )
                .map_err(|_| BatchReason::InvalidConfiguration)?;
            if let CapabilityModelMutationPlan::AppendVersion {
                new_revision,
                version,
                ..
            } = &plan
            {
                after.model_revision = *new_revision;
                after.is_enabled = version.is_enabled;
                after.direct_access_enabled = version.direct_access_enabled;
                model_plan = Some(plan);
            }
        }
        BatchRequest::Accounting {
            scene,
            patch,
            targets,
        } => {
            if !existing
                .current
                .capabilities
                .billing_scenes()
                .any(|value| value == *scene)
            {
                return Err(BatchReason::SceneUnsupported);
            }
            let profile =
                CatalogV2Repository::list_accounting_profiles(database, Some(target.model_id))
                    .await
                    .map_err(persistence_reason)?
                    .into_iter()
                    .find(|profile| profile.root.scene == *scene)
                    .ok_or(BatchReason::ProfileMissing)?;
            if profile.root.revision != targets[index].expected_profile_revision {
                return Err(BatchReason::ProfileRevisionConflict);
            }
            let mode = profile.current.accounting_mode;
            let draft = ModelAccountingProfileDraft {
                accounting_mode: AccountingMode::from_switches(
                    patch.wallet_debit_enabled.unwrap_or(mode.requires_wallet()),
                    patch.cost_included.unwrap_or(mode.includes_cost()),
                ),
                rate_card_id: profile.current.rate_card_id,
            };
            draft
                .validate_admin_binding()
                .map_err(|_| BatchReason::WalletRequiresRateCard)?;
            let plan = profile
                .plan_update(
                    profile.root.revision,
                    database.id_generator().generate_id(),
                    now,
                    draft,
                )
                .map_err(|_| BatchReason::InvalidConfiguration)?;
            before.profile = Some(BatchProfile::from(&profile));
            after.profile = Some(BatchProfile::from(&project_profile(&profile, &plan, now)));
            if !matches!(plan, ModelAccountingProfileMutationPlan::Noop { .. }) {
                profile_plan = Some(plan);
            }
        }
    }
    let status = if model_plan.is_none() && profile_plan.is_none() {
        BatchStatus::Noop
    } else {
        BatchStatus::Ready
    };
    Ok(Prepared {
        result: BatchResult {
            model_id: target.model_id,
            public_name: Some(existing.current.public_name),
            provider_id: Some(existing.root.provider_id),
            status,
            reason: None,
            before: Some(before),
            after: Some(after),
        },
        model_plan,
        profile_plan,
        now,
    })
}

impl ModelAdminService {
    pub(crate) async fn preview_batch(
        &self,
        request: BatchRequest,
    ) -> Result<BatchResponse, &'static str> {
        request.validate()?;
        let database = self.mutation_runner.database();
        let mut results = Vec::new();
        for (index, target) in request.targets().into_iter().enumerate() {
            results.push(match prepare(&database, &request, index).await {
                Ok(value) => value.result,
                Err(reason) => BatchResult::failed(target.model_id, reason),
            });
        }
        Ok(BatchResponse { results })
    }

    #[cfg(test)]
    pub(crate) async fn apply_batch(
        &self,
        request: BatchRequest,
    ) -> Result<BatchResponse, ModelCommandError> {
        self.apply_batch_with_actor(MutationCommandActor::HistoricalFixture, request)
            .await
    }
    pub(crate) async fn apply_batch_audited(
        &self,
        actor: &VerifiedOperationActor,
        request: BatchRequest,
    ) -> Result<BatchResponse, ModelCommandError> {
        actor.mark_command_started();
        super::super::audit::record_failed_command(
            &self.mutation_runner,
            actor,
            OperationKind::ModelBatchCommand,
            None,
            self.apply_batch_with_actor(MutationCommandActor::Verified(actor.clone()), request),
            command_failure,
        )
        .await
    }
    async fn apply_batch_with_actor(
        &self,
        actor: MutationCommandActor,
        request: BatchRequest,
    ) -> Result<BatchResponse, ModelCommandError> {
        request
            .validate()
            .map_err(ModelCommandError::InvalidInput)?;
        let parent = BatchAudit::start(
            &actor,
            &self.mutation_runner,
            OperationKind::ModelBatchCommand,
            OperationTarget::ModelBatch {},
            request.targets().len(),
        )
        .await
        .map_err(|_| ModelCommandError::AuditUnavailable)?;
        let mut results = Vec::new();
        // The caller owns the loop, the existing writer owns each started item.
        for (index, target) in request.targets().into_iter().enumerate() {
            let actor = actor.clone();
            let links = parent.child_links();
            let runner = self.mutation_runner.clone();
            let database = self.mutation_runner.database();
            let request = request.clone();
            let writer = match request {
                BatchRequest::ModelState { .. } => AdminModelsCatalogWriter::Model {
                    model_id: target.model_id,
                },
                BatchRequest::Accounting { .. } => {
                    AdminModelsCatalogWriter::ModelRateCardGovernance {
                        model_id: target.model_id,
                    }
                }
            };
            // Retain the exact committed projection even if cache publication fails.
            let receipt = Arc::new(Mutex::new(None));
            let committed = receipt.clone();
            let outcome = self
                .mutation_runner
                .run_models_catalog_write_audited(
                    writer,
                    async move {
                        let mut prepared = prepare(&database, &request, index).await?;
                        let after = prepared
                            .result
                            .after
                            .as_ref()
                            .ok_or(BatchReason::Unavailable)?;
                        let accounting = matches!(request, BatchRequest::Accounting { .. });
                        let profile = if accounting {
                            after.profile.as_ref()
                        } else {
                            None
                        };
                        let audit = actor
                            .prepare(
                                &runner,
                                OperationKind::ModelBatchUpdate,
                                OperationTarget::PhysicalModel {
                                    provider_id: prepared
                                        .result
                                        .provider_id
                                        .ok_or(BatchReason::Unavailable)?,
                                    id: target.model_id,
                                },
                                AuditSummary::Model {
                                    is_enabled: if accounting {
                                        None
                                    } else {
                                        Some(after.is_enabled)
                                    },
                                    billing_changed: accounting,
                                    public_names_changed: false,
                                    billing_scene: profile.map(|value| value.scene),
                                    billing_profile_id: profile
                                        .map(|value| OperationId::new(value.id))
                                        .transpose()
                                        .map_err(|_| BatchReason::Unavailable)?,
                                },
                                Some(profile.map_or(after.model_revision, |value| value.revision)),
                                links,
                            )
                            .map_err(|_| BatchReason::Persistence)?;
                        if let Some(plan) = prepared.model_plan {
                            audited_repository_write!(
                                audit,
                                CatalogV2Repository,
                                commit_model_with_accounting_profiles,
                                commit_model_with_accounting_profiles_audited,
                                (&database, target.model_id, plan, vec![], prepared.now)
                            )
                            .map_err(persistence_reason)?;
                        }
                        if let Some(plan) = prepared.profile_plan {
                            audited_repository_write!(
                                audit,
                                CatalogV2Repository,
                                commit_accounting_profile,
                                commit_accounting_profile_audited,
                                (&database, plan, prepared.now)
                            )
                            .map_err(|error| match error {
                                CatalogV2PersistenceError::RevisionConflict => {
                                    BatchReason::ProfileRevisionConflict
                                }
                                _ => persistence_reason(error),
                            })?;
                        }
                        if prepared.result.status == BatchStatus::Ready {
                            prepared.result.status = BatchStatus::Applied;
                        }
                        Ok::<_, BatchReason>((prepared.result, audit))
                    },
                    |(result, _)| result.status == BatchStatus::Applied,
                    move |(result, _)| {
                        *committed.lock().expect("batch receipt lock") = Some(result.clone());
                        crate::service::catalog::ModelsCatalogCommittedResource::new(
                            "model",
                            result.model_id,
                            result.after.as_ref().map(|value| value.model_revision),
                        )
                    },
                    |(_, audit)| audit.clone(),
                )
                .await;
            results.push(match outcome {
                Ok((result, _)) => result,
                Err(AdminCatalogWriteError::Operation(reason)) => {
                    BatchResult::failed(target.model_id, reason)
                }
                Err(AdminCatalogWriteError::RuntimeSync { .. }) => {
                    let mut result = receipt
                        .lock()
                        .expect("batch receipt lock")
                        .take()
                        .expect("committed batch receipt");
                    result.status = BatchStatus::CommittedSyncFailed;
                    result.reason = Some(BatchReason::RuntimeSync);
                    result
                }
                Err(AdminCatalogWriteError::Internal(_)) => {
                    BatchResult::failed(target.model_id, BatchReason::Unavailable)
                }
            });
        }
        let failure = if results
            .iter()
            .any(|value| value.status == BatchStatus::CommittedSyncFailed)
        {
            Some(OperationResult::RuntimeSyncFailed)
        } else {
            results
                .iter()
                .find(|value| value.status == BatchStatus::Failed)
                .map(|value| match value.reason {
                    Some(BatchReason::ModelNotFound | BatchReason::ProfileMissing) => {
                        OperationResult::NotFound
                    }
                    Some(
                        BatchReason::ModelRevisionConflict | BatchReason::ProfileRevisionConflict,
                    ) => OperationResult::Conflict,
                    Some(
                        BatchReason::SceneUnsupported
                        | BatchReason::WalletRequiresRateCard
                        | BatchReason::InvalidConfiguration,
                    ) => OperationResult::InvalidInput,
                    _ => OperationResult::StorageUnavailable,
                })
        };
        parent.finish(failure).await;
        Ok(BatchResponse { results })
    }
}

#[cfg(test)]
mod tests;
