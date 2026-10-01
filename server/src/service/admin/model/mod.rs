use std::{collections::BTreeMap, sync::Arc};

use cyder_database::{
    catalog_v2::{CatalogV2PersistenceError, CatalogV2Repository},
    provider::ProviderVersionedRepository,
    request_patch::RequestPatchVariantRepository,
};
use cyder_domain::{
    cost::accounting::AccountingMode,
    enums::RequestOperation,
    model::{
        BillingScene, CapabilityContractError, CapabilityModelDraft, CapabilityModelRoot,
        CapabilityModelVersion, ModelAccountingProfileDraft, ModelAccountingProfileVersion,
        ModelBillingProfileRoot, ModelCapability, ModelCapabilitySet, VersionedCapabilityModel,
        VersionedModelAccountingProfile,
    },
};
use serde::Serialize;

use crate::service::{
    cache::types::{CacheModel, CacheProvider},
    channel_planner::{StaticChannelApiInput, evaluate_static_channel_apis},
};

use super::mutation::{AdminCatalogWriteError, AdminModelsCatalogWriter, AdminMutationRunner};

pub(crate) mod batch;
pub mod capability_v2;
pub(crate) mod import_models;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelAdminCommitReceipt {
    pub resource_kind: &'static str,
    pub resource_id: i64,
    pub revision: Option<i64>,
}

#[derive(Debug, thiserror::Error)]
pub enum ModelAdminError {
    #[error(transparent)]
    Contract(#[from] CapabilityContractError),
    #[error(transparent)]
    Persistence(#[from] CatalogV2PersistenceError),
    #[error("Model administration invariant failed")]
    Invariant(Option<String>),
    #[error("Model mutation committed but Models Catalog synchronization failed")]
    RuntimeSync { receipt: ModelAdminCommitReceipt },
    #[error("Model administration task failed")]
    Internal,
}

#[derive(Debug, Clone)]
pub struct CreateBillingProfileInput {
    pub scene: BillingScene,
    pub accounting_mode: AccountingMode,
    pub rate_card_id: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct CreateModelInput {
    pub provider_id: i64,
    pub public_name: String,
    pub upstream_model_name: String,
    pub is_enabled: bool,
    pub direct_access_enabled: bool,
    pub capabilities: ModelCapabilitySet,
    pub default_image_tool_model_id: Option<i64>,
    pub billing_profiles: Vec<CreateBillingProfileInput>,
}

#[derive(Debug, Clone)]
pub struct UpdateModelInput {
    pub expected_revision: i64,
    pub draft: CapabilityModelDraft,
}

#[derive(Debug, Clone)]
pub struct UpdateBillingProfileInput {
    pub expected_revision: i64,
    pub draft: ModelAccountingProfileDraft,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BillingProfileView {
    pub id: i64,
    pub version_id: i64,
    pub revision: i64,
    pub scene: BillingScene,
    pub accounting_mode: AccountingMode,
    pub rate_card_id: Option<i64>,
}

impl From<&VersionedModelAccountingProfile> for BillingProfileView {
    fn from(value: &VersionedModelAccountingProfile) -> Self {
        Self {
            id: value.root.id,
            version_id: value.current.id,
            revision: value.root.revision,
            scene: value.root.scene,
            accounting_mode: value.current.accounting_mode,
            rate_card_id: value.current.rate_card_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelChannelOperationView {
    pub operation: RequestOperation,
    pub executable: bool,
    pub failure: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CapabilityModelView {
    pub id: i64,
    pub version_id: i64,
    pub provider_id: i64,
    pub revision: i64,
    pub public_name: String,
    pub upstream_model_name: String,
    pub is_enabled: bool,
    pub direct_access_enabled: bool,
    pub capabilities: Vec<ModelCapability>,
    pub default_image_tool_model_id: Option<i64>,
    pub billing_profiles: Vec<BillingProfileView>,
    pub channel_operations: Vec<ModelChannelOperationView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelDetail {
    #[serde(flatten)]
    pub model: CapabilityModelView,
    pub request_patch_variants: Vec<cyder_database::request_patch::RequestPatchVariantAggregate>,
}

pub struct ModelAdminService {
    mutation_runner: Arc<AdminMutationRunner>,
}

impl ModelAdminService {
    pub(crate) fn new(mutation_runner: Arc<AdminMutationRunner>) -> Self {
        Self { mutation_runner }
    }

    pub(crate) fn mutation_runner(&self) -> &Arc<AdminMutationRunner> {
        &self.mutation_runner
    }

    fn prepare_create_model(
        &self,
        input: CreateModelInput,
    ) -> Result<
        (
            VersionedCapabilityModel,
            Vec<VersionedModelAccountingProfile>,
        ),
        ModelAdminError,
    > {
        let database = self.mutation_runner.database();
        let now = chrono::Utc::now().timestamp_millis().max(0);
        let model_id = database.id_generator().generate_id();
        let version_id = database.id_generator().generate_id();
        let aggregate = VersionedCapabilityModel {
            root: CapabilityModelRoot {
                id: model_id,
                provider_id: input.provider_id,
                current_version_id: version_id,
                current_public_name: input.public_name.clone(),
                revision: 0,
                deleted_at: None,
                created_at: now,
                updated_at: now,
            },
            current: CapabilityModelVersion {
                id: version_id,
                model_id,
                provider_id: input.provider_id,
                version_no: 1,
                public_name: input.public_name,
                upstream_model_name: input.upstream_model_name,
                is_enabled: input.is_enabled,
                direct_access_enabled: input.direct_access_enabled,
                capabilities: input.capabilities,
                default_image_tool_model_id: input.default_image_tool_model_id,
                created_at: now,
            },
        };
        aggregate.validate()?;
        let mut billing_profiles = input.billing_profiles;
        let configured_scenes = billing_profiles
            .iter()
            .map(|profile| profile.scene)
            .collect::<std::collections::BTreeSet<_>>();
        billing_profiles.extend(
            aggregate
                .current
                .capabilities
                .billing_scenes()
                .filter(|scene| !configured_scenes.contains(scene))
                .map(|scene| CreateBillingProfileInput {
                    scene,
                    accounting_mode: AccountingMode::CostOnly,
                    rate_card_id: None,
                }),
        );
        for profile in &billing_profiles {
            ModelAccountingProfileDraft {
                accounting_mode: profile.accounting_mode,
                rate_card_id: profile.rate_card_id,
            }
            .validate_admin_binding()?;
        }
        let profiles = billing_profiles
            .into_iter()
            .map(|input| {
                let id = database.id_generator().generate_id();
                let version_id = database.id_generator().generate_id();
                VersionedModelAccountingProfile {
                    root: ModelBillingProfileRoot {
                        id,
                        model_id,
                        scene: input.scene,
                        current_version_id: version_id,
                        revision: 0,
                        created_at: now,
                        updated_at: now,
                    },
                    current: ModelAccountingProfileVersion {
                        id: version_id,
                        profile_id: id,
                        model_id,
                        version_no: 1,
                        accounting_mode: input.accounting_mode,
                        rate_card_id: input.rate_card_id,
                        created_at: now,
                    },
                }
            })
            .collect::<Vec<_>>();
        Ok((aggregate, profiles))
    }

    pub async fn create_model(
        &self,
        input: CreateModelInput,
    ) -> Result<CapabilityModelView, ModelAdminError> {
        let database = self.mutation_runner.database();
        let provider_id = input.provider_id;
        let (aggregate, profiles) = self.prepare_create_model(input)?;
        self.validate_default_tool(&aggregate).await?;
        let model_id = aggregate.root.id;
        let returned = aggregate.clone();
        let returned_profiles = profiles.clone();
        let (model, profiles) = self
            .run_write(
                AdminModelsCatalogWriter::ModelCreate { provider_id },
                async move {
                    CatalogV2Repository::insert_model_with_accounting_profiles(
                        &database, aggregate, profiles,
                    )
                    .await?;
                    Ok((returned, returned_profiles))
                },
                model_id,
                Some(0),
            )
            .await?;
        self.project_model(model, profiles).await
    }

    pub async fn list_models(&self) -> Result<Vec<CapabilityModelView>, ModelAdminError> {
        let database = self.mutation_runner.database();
        let models = CatalogV2Repository::list_models(&database, false).await?;
        let profiles = CatalogV2Repository::list_accounting_profiles(&database, None).await?;
        let mut grouped = BTreeMap::<i64, Vec<VersionedModelAccountingProfile>>::new();
        for profile in profiles {
            grouped
                .entry(profile.root.model_id)
                .or_default()
                .push(profile);
        }
        let mut views = Vec::with_capacity(models.len());
        for model in models {
            let id = model.root.id;
            views.push(
                self.project_model(model, grouped.remove(&id).unwrap_or_default())
                    .await?,
            );
        }
        Ok(views)
    }

    pub async fn list_models_by_provider_id(
        &self,
        provider_id: i64,
    ) -> Result<Vec<CapabilityModelView>, ModelAdminError> {
        Ok(self
            .list_models()
            .await?
            .into_iter()
            .filter(|model| model.provider_id == provider_id)
            .collect())
    }

    pub async fn get_model_detail(&self, model_id: i64) -> Result<ModelDetail, ModelAdminError> {
        let database = self.mutation_runner.database();
        let model = CatalogV2Repository::get_model(&database, model_id).await?;
        let profiles =
            CatalogV2Repository::list_accounting_profiles(&database, Some(model_id)).await?;
        let request_patch_variants =
            RequestPatchVariantRepository::list_by_provider(&database, model.root.provider_id)
                .await
                .map_err(|error| ModelAdminError::Invariant(Some(error.to_string())))?
                .into_iter()
                .filter(|variant| variant.variant.model_id == Some(model_id))
                .collect();
        Ok(ModelDetail {
            model: self.project_model(model, profiles).await?,
            request_patch_variants,
        })
    }

    pub async fn update_model(
        &self,
        model_id: i64,
        input: UpdateModelInput,
    ) -> Result<CapabilityModelView, ModelAdminError> {
        let database = self.mutation_runner.database();
        let existing = CatalogV2Repository::get_model(&database, model_id).await?;
        let now = chrono::Utc::now().timestamp_millis().max(0);
        let plan = existing.plan_update(
            input.expected_revision,
            database.id_generator().generate_id(),
            now,
            input.draft,
        )?;
        let projected = match &plan {
            cyder_domain::model::CapabilityModelMutationPlan::Noop => existing.clone(),
            cyder_domain::model::CapabilityModelMutationPlan::AppendVersion {
                new_revision,
                version,
                ..
            } => VersionedCapabilityModel {
                root: CapabilityModelRoot {
                    current_version_id: version.id,
                    current_public_name: version.public_name.clone(),
                    revision: *new_revision,
                    updated_at: now,
                    ..existing.root.clone()
                },
                current: version.clone(),
            },
        };
        self.validate_default_tool(&projected).await?;
        let mut profiles =
            CatalogV2Repository::list_accounting_profiles(&database, Some(model_id)).await?;
        let configured_scenes = profiles
            .iter()
            .map(|profile| profile.root.scene)
            .collect::<std::collections::BTreeSet<_>>();
        let new_profiles = projected
            .current
            .capabilities
            .billing_scenes()
            .filter(|scene| !configured_scenes.contains(scene))
            .map(|scene| {
                let id = database.id_generator().generate_id();
                let version_id = database.id_generator().generate_id();
                VersionedModelAccountingProfile {
                    root: ModelBillingProfileRoot {
                        id,
                        model_id,
                        scene,
                        current_version_id: version_id,
                        revision: 0,
                        created_at: now,
                        updated_at: now,
                    },
                    current: ModelAccountingProfileVersion {
                        id: version_id,
                        profile_id: id,
                        model_id,
                        version_no: 1,
                        accounting_mode: AccountingMode::CostOnly,
                        rate_card_id: None,
                        created_at: now,
                    },
                }
            })
            .collect::<Vec<_>>();
        profiles.extend(new_profiles.iter().cloned());
        let returned = projected.clone();
        let revision = returned.root.revision;
        let (model, profiles) = self
            .run_write(
                AdminModelsCatalogWriter::Model { model_id },
                async move {
                    CatalogV2Repository::commit_model_with_accounting_profiles(
                        &database,
                        model_id,
                        plan,
                        new_profiles,
                        now,
                    )
                    .await?;
                    Ok((returned, profiles))
                },
                model_id,
                Some(revision),
            )
            .await?;
        self.project_model(model, profiles).await
    }

    pub async fn update_billing_profile(
        &self,
        model_id: i64,
        scene: BillingScene,
        input: UpdateBillingProfileInput,
    ) -> Result<BillingProfileView, ModelAdminError> {
        input.draft.validate_admin_binding()?;
        let database = self.mutation_runner.database();
        let profile = self
            .mutation_runner
            .run_models_catalog_write(
                AdminModelsCatalogWriter::ModelRateCardGovernance { model_id },
                async move {
                    let model = CatalogV2Repository::get_model(&database, model_id).await?;
                    if !model
                        .current
                        .capabilities
                        .billing_scenes()
                        .any(|value| value == scene)
                    {
                        return Err(CapabilityContractError::InvalidValue.into());
                    }
                    let existing =
                        CatalogV2Repository::list_accounting_profiles(&database, Some(model_id))
                            .await?
                            .into_iter()
                            .find(|profile| profile.root.scene == scene);
                    let now = chrono::Utc::now().timestamp_millis().max(0);
                    match existing {
                        Some(existing) => {
                            let plan = existing.plan_update(
                                input.expected_revision,
                                database.id_generator().generate_id(),
                                now,
                                input.draft,
                            )?;
                            let changed = !matches!(
                                plan,
                                cyder_domain::model::ModelAccountingProfileMutationPlan::Noop
                            );
                            let projected = batch::project_profile(&existing, &plan, now);
                            CatalogV2Repository::commit_accounting_profile(&database, plan, now)
                                .await?;
                            Ok::<_, ModelAdminError>((projected, changed))
                        }
                        None if input.expected_revision == 0 => {
                            let id = database.id_generator().generate_id();
                            let version_id = database.id_generator().generate_id();
                            let profile = VersionedModelAccountingProfile {
                                root: ModelBillingProfileRoot {
                                    id,
                                    model_id,
                                    scene,
                                    current_version_id: version_id,
                                    revision: 0,
                                    created_at: now,
                                    updated_at: now,
                                },
                                current: ModelAccountingProfileVersion {
                                    id: version_id,
                                    profile_id: id,
                                    model_id,
                                    version_no: 1,
                                    accounting_mode: input.draft.accounting_mode,
                                    rate_card_id: input.draft.rate_card_id,
                                    created_at: now,
                                },
                            };
                            profile.validate()?;
                            CatalogV2Repository::insert_accounting_profile(
                                &database,
                                profile.clone(),
                            )
                            .await?;
                            Ok((profile, true))
                        }
                        None => Err(CapabilityContractError::RevisionConflict.into()),
                    }
                },
                |(_, changed)| *changed,
                move |(profile, _)| {
                    crate::service::catalog::ModelsCatalogCommittedResource::new(
                        "model",
                        model_id,
                        Some(profile.root.revision),
                    )
                },
            )
            .await
            .map_err(map_write_error)?;
        Ok(BillingProfileView::from(&profile.0))
    }

    pub async fn delete_model(
        &self,
        model_id: i64,
        expected_revision: i64,
    ) -> Result<(), ModelAdminError> {
        let database = self.mutation_runner.database();
        let now = chrono::Utc::now().timestamp_millis().max(0);
        self.mutation_runner
            .run_models_catalog_write(
                AdminModelsCatalogWriter::Model { model_id },
                async move {
                    CatalogV2Repository::delete_model(&database, model_id, expected_revision, now)
                        .await
                        .map_err(ModelAdminError::from)
                },
                |changed| *changed,
                move |_| {
                    crate::service::catalog::ModelsCatalogCommittedResource::new(
                        "model", model_id, None,
                    )
                },
            )
            .await
            .map_err(map_write_error)?;
        Ok(())
    }

    async fn validate_default_tool(
        &self,
        aggregate: &VersionedCapabilityModel,
    ) -> Result<(), ModelAdminError> {
        let referenced = match aggregate.current.default_image_tool_model_id {
            Some(id) => {
                Some(CatalogV2Repository::get_model(&self.mutation_runner.database(), id).await?)
            }
            None => None,
        };
        aggregate.validate_default_image_tool_reference(referenced.as_ref())?;
        if referenced
            .as_ref()
            .is_some_and(|model| !model.can_participate_as_hosted_image_tool())
        {
            return Err(CapabilityContractError::InvalidDefaultToolOwner.into());
        }
        Ok(())
    }

    async fn project_model(
        &self,
        aggregate: VersionedCapabilityModel,
        profiles: Vec<VersionedModelAccountingProfile>,
    ) -> Result<CapabilityModelView, ModelAdminError> {
        let database = self.mutation_runner.database();
        let provider = ProviderVersionedRepository::get(&database, aggregate.root.provider_id)
            .await
            .map_err(|error| ModelAdminError::Invariant(Some(error.to_string())))?;
        let variants =
            RequestPatchVariantRepository::list_by_provider(&database, aggregate.root.provider_id)
                .await
                .map_err(|error| ModelAdminError::Invariant(Some(error.to_string())))?
                .into_iter()
                .map(crate::service::cache::types::catalog_request_patch_variant)
                .collect::<Vec<_>>();
        let cache_provider = CacheProvider::from(&provider);
        let mut cache_model = CacheModel::from_versioned(&aggregate);
        cache_model.set_billing_profiles(profiles.clone());
        let channel_operations = RequestOperation::EXECUTION_ALL
            .into_iter()
            .map(|operation| {
                let result = evaluate_static_channel_apis(StaticChannelApiInput {
                    provider: &cache_provider,
                    model: &cache_model,
                    request_patch_variants: &variants,
                    requested_patch_suffix: None,
                    operation,
                    is_stream: false,
                });
                ModelChannelOperationView {
                    operation,
                    executable: result.is_ok(),
                    failure: result.err().map(|error| error.failure.as_key()),
                }
            })
            .collect();
        Ok(CapabilityModelView {
            id: aggregate.root.id,
            version_id: aggregate.current.id,
            provider_id: aggregate.root.provider_id,
            revision: aggregate.root.revision,
            public_name: aggregate.current.public_name,
            upstream_model_name: aggregate.current.upstream_model_name,
            is_enabled: aggregate.current.is_enabled,
            direct_access_enabled: aggregate.current.direct_access_enabled,
            capabilities: aggregate.current.capabilities.iter().collect(),
            default_image_tool_model_id: aggregate.current.default_image_tool_model_id,
            billing_profiles: profiles.iter().map(BillingProfileView::from).collect(),
            channel_operations,
        })
    }

    async fn run_write<T, F>(
        &self,
        writer: AdminModelsCatalogWriter,
        operation: F,
        model_id: i64,
        revision: Option<i64>,
    ) -> Result<T, ModelAdminError>
    where
        T: Send + 'static,
        F: std::future::Future<Output = Result<T, ModelAdminError>> + Send + 'static,
    {
        self.mutation_runner
            .run_models_catalog_write(
                writer,
                operation,
                |_| true,
                move |_| {
                    crate::service::catalog::ModelsCatalogCommittedResource::new(
                        "model", model_id, revision,
                    )
                },
            )
            .await
            .map_err(map_write_error)
    }
}

fn map_write_error(error: AdminCatalogWriteError<ModelAdminError>) -> ModelAdminError {
    match error {
        AdminCatalogWriteError::Operation(error) => error,
        AdminCatalogWriteError::RuntimeSync {
            committed_resource, ..
        } => ModelAdminError::RuntimeSync {
            receipt: ModelAdminCommitReceipt {
                resource_kind: committed_resource.resource_kind,
                resource_id: committed_resource.resource_id,
                revision: committed_resource.revision,
            },
        },
        AdminCatalogWriteError::Internal(_) => ModelAdminError::Internal,
    }
}
