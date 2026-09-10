use std::sync::Arc;

use cyder_database::error::PersistenceError;
use cyder_database::request_patch::{
    RequestPatchMutationError,
    RequestPatchVariantAggregate as PersistedRequestPatchVariantAggregate,
    RequestPatchVariantRepository,
};
use cyder_domain::logical_model::LogicalPublicNameImpactFingerprint;
use cyder_domain::request_patch::RequestPatchVariantInput;

use super::event::{AdminMutationEvent, AdminMutationEventField};
use super::mutation::{
    AdminCatalogInvalidation, AdminCatalogWriteError, AdminModelsCatalogWriter,
    AdminMutationEffect, AdminMutationRunner,
};
use crate::service::catalog::ModelsCatalogCommittedResource;

mod view;

pub use view::{
    RequestPatchAdminPublicNameMutationPreview, RequestPatchAdminVariantAggregate,
    RequestPatchAdminVariantPreview,
};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RequestPatchAdminCommitReceipt {
    pub resource_kind: &'static str,
    pub resource_id: i64,
    pub revision: Option<i64>,
}

#[derive(Debug, thiserror::Error)]
pub enum RequestPatchAdminError {
    #[error("Request Patch persistence operation failed")]
    Persistence(#[from] PersistenceError),
    #[error(transparent)]
    Mutation(#[from] RequestPatchMutationError),
    #[error("Request Patch input is invalid")]
    InvalidInput(Option<String>),
    #[error("Request Patch mutation committed but Models Catalog synchronization failed")]
    RuntimeSync {
        receipt: RequestPatchAdminCommitReceipt,
    },
    #[error("Request Patch administration task failed")]
    Internal,
}

#[derive(Clone, Copy)]
enum RequestPatchAdminOwner {
    Source { source_id: i64 },
    ModelSource { model_id: i64, source_id: i64 },
}

impl RequestPatchAdminOwner {
    fn invalidation(self) -> AdminCatalogInvalidation {
        match self {
            Self::Source { source_id } => {
                AdminCatalogInvalidation::RequestPatchSource { source_id }
            }
            Self::ModelSource { model_id, .. } => {
                AdminCatalogInvalidation::RequestPatchModel { model_id }
            }
        }
    }

    fn catalog_writer(self) -> AdminModelsCatalogWriter {
        match self {
            Self::Source { source_id } => {
                AdminModelsCatalogWriter::RequestPatchSource { source_id }
            }
            Self::ModelSource { model_id, .. } => {
                AdminModelsCatalogWriter::RequestPatchModel { model_id }
            }
        }
    }

    fn fields(self) -> Vec<AdminMutationEventField> {
        match self {
            Self::Source { source_id } => vec![AdminMutationEventField::new(
                "upstream_source_id",
                source_id,
            )],
            Self::ModelSource {
                model_id,
                source_id,
            } => vec![
                AdminMutationEventField::new("upstream_source_id", source_id),
                AdminMutationEventField::new("model_id", model_id),
            ],
        }
    }
}

pub struct RequestPatchAdminService {
    mutation_runner: Arc<AdminMutationRunner>,
}

impl RequestPatchAdminService {
    pub(crate) fn new(mutation_runner: Arc<AdminMutationRunner>) -> Self {
        Self { mutation_runner }
    }

    #[cfg(test)]
    pub(crate) fn mutation_runner(&self) -> &Arc<AdminMutationRunner> {
        &self.mutation_runner
    }

    pub async fn list_source_variants(
        &self,
        source_id: i64,
    ) -> Result<Vec<RequestPatchAdminVariantAggregate>, RequestPatchAdminError> {
        let database = self.mutation_runner.database();
        Ok(
            RequestPatchVariantRepository::list_by_source(&database, source_id)
                .await?
                .into_iter()
                .map(Into::into)
                .collect(),
        )
    }

    pub async fn validate_source_route(
        &self,
        provider_id: i64,
        source_id: i64,
    ) -> Result<(), RequestPatchAdminError> {
        let database = self.mutation_runner.database();
        Ok(
            cyder_database::provider::UpstreamSourceRepository::get_active_by_id_for_provider(
                &database,
                source_id,
                provider_id,
            )
            .await
            .map(|_| ())?,
        )
    }

    pub async fn list_model_source_variants(
        &self,
        model_id: i64,
        source_id: i64,
    ) -> Result<Vec<RequestPatchAdminVariantAggregate>, RequestPatchAdminError> {
        let database = self.mutation_runner.database();
        Ok(
            RequestPatchVariantRepository::list_by_model_source(&database, model_id, source_id)
                .await?
                .into_iter()
                .map(Into::into)
                .collect(),
        )
    }

    pub async fn list_model_variants(
        &self,
        model_id: i64,
    ) -> Result<Vec<RequestPatchAdminVariantAggregate>, RequestPatchAdminError> {
        let database = self.mutation_runner.database();
        Ok(
            RequestPatchVariantRepository::list_by_model_ids(&database, &[model_id])
                .await?
                .into_iter()
                .map(Into::into)
                .collect(),
        )
    }

    pub async fn preview_source_variant(
        &self,
        source_id: i64,
        input: RequestPatchVariantInput,
        exclude_variant_id: Option<i64>,
    ) -> Result<RequestPatchAdminVariantPreview, RequestPatchAdminError> {
        validate_owner_input(RequestPatchAdminOwner::Source { source_id }, &input)?;
        let database = self.mutation_runner.database();
        Ok(
            RequestPatchVariantRepository::preview(&database, &input, exclude_variant_id)
                .await?
                .into(),
        )
    }

    pub async fn preview_model_source_variant(
        &self,
        model_id: i64,
        source_id: i64,
        input: RequestPatchVariantInput,
        exclude_variant_id: Option<i64>,
    ) -> Result<RequestPatchAdminVariantPreview, RequestPatchAdminError> {
        validate_owner_input(
            RequestPatchAdminOwner::ModelSource {
                model_id,
                source_id,
            },
            &input,
        )?;
        let database = self.mutation_runner.database();
        Ok(
            RequestPatchVariantRepository::preview(&database, &input, exclude_variant_id)
                .await?
                .into(),
        )
    }

    pub async fn create_source_variant(
        &self,
        source_id: i64,
        input: RequestPatchVariantInput,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        validate_owner_input(RequestPatchAdminOwner::Source { source_id }, &input)?;
        let database = self.mutation_runner.database();
        let aggregate = self
            .run_variant_write(RequestPatchAdminOwner::Source { source_id }, async move {
                Ok(RequestPatchVariantRepository::create(&database, &input).await?)
            })
            .await?;
        self.run_saved_effects(
            RequestPatchAdminOwner::Source { source_id },
            "create",
            &aggregate,
        )
        .await;
        Ok(aggregate.into())
    }

    pub async fn preview_source_variant_creation(
        &self,
        source_id: i64,
        input: RequestPatchVariantInput,
    ) -> Result<RequestPatchAdminPublicNameMutationPreview, RequestPatchAdminError> {
        validate_owner_input(RequestPatchAdminOwner::Source { source_id }, &input)?;
        Ok(RequestPatchVariantRepository::preview_create_public_names(
            &self.mutation_runner.database(),
            &input,
        )
        .await?
        .into())
    }

    pub async fn apply_source_variant_creation(
        &self,
        source_id: i64,
        variant_id: i64,
        input: RequestPatchVariantInput,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        let owner = RequestPatchAdminOwner::Source { source_id };
        validate_owner_input(owner, &input)?;
        let database = self.mutation_runner.database();
        let aggregate = self
            .run_variant_write(owner, async move {
                Ok(RequestPatchVariantRepository::apply_create(
                    &database,
                    variant_id,
                    &input,
                    contract_version,
                    state_fingerprint,
                )
                .await?)
            })
            .await?;
        self.run_saved_effects(owner, "create", &aggregate).await;
        Ok(aggregate.into())
    }

    pub async fn update_source_variant(
        &self,
        source_id: i64,
        variant_id: i64,
        input: RequestPatchVariantInput,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        validate_owner_input(RequestPatchAdminOwner::Source { source_id }, &input)?;
        let database = self.mutation_runner.database();
        let aggregate = self
            .run_variant_write(RequestPatchAdminOwner::Source { source_id }, async move {
                Ok(RequestPatchVariantRepository::replace(&database, variant_id, &input).await?)
            })
            .await?;
        self.run_saved_effects(
            RequestPatchAdminOwner::Source { source_id },
            "update",
            &aggregate,
        )
        .await;
        Ok(aggregate.into())
    }

    pub async fn preview_source_variant_public_name_mutation(
        &self,
        source_id: i64,
        variant_id: i64,
        input: RequestPatchVariantInput,
    ) -> Result<RequestPatchAdminPublicNameMutationPreview, RequestPatchAdminError> {
        validate_owner_input(RequestPatchAdminOwner::Source { source_id }, &input)?;
        Ok(RequestPatchVariantRepository::preview_replace_public_names(
            &self.mutation_runner.database(),
            variant_id,
            &input,
        )
        .await?
        .into())
    }

    pub async fn apply_source_variant_public_name_mutation(
        &self,
        source_id: i64,
        variant_id: i64,
        input: RequestPatchVariantInput,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        let owner = RequestPatchAdminOwner::Source { source_id };
        validate_owner_input(owner, &input)?;
        let database = self.mutation_runner.database();
        let aggregate = self
            .run_variant_write(owner, async move {
                Ok(RequestPatchVariantRepository::apply_replace(
                    &database,
                    variant_id,
                    &input,
                    contract_version,
                    state_fingerprint,
                )
                .await?)
            })
            .await?;
        self.run_saved_effects(owner, "update", &aggregate).await;
        Ok(aggregate.into())
    }

    pub async fn delete_source_variant(
        &self,
        source_id: i64,
        variant_id: i64,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        let owner = RequestPatchAdminOwner::Source { source_id };
        let database = self.mutation_runner.database();
        let deleted = self
            .run_variant_write(owner, async move {
                let aggregate = RequestPatchVariantRepository::get(&database, variant_id).await?;
                validate_owner_input(
                    owner,
                    &RequestPatchVariantInput {
                        source_id: aggregate.variant.source_id,
                        model_id: aggregate.variant.model_id,
                        suffix: aggregate.variant.current_suffix.clone(),
                        enabled: aggregate.variant.is_enabled,
                        expose_in_models: aggregate.variant.expose_in_models,
                        rules: Vec::new(),
                    },
                )?;
                Ok(RequestPatchVariantRepository::soft_delete(&database, variant_id).await?)
            })
            .await?;
        self.run_saved_effects(
            RequestPatchAdminOwner::Source { source_id },
            "delete",
            &deleted,
        )
        .await;
        Ok(deleted.into())
    }

    pub async fn preview_source_variant_deletion(
        &self,
        source_id: i64,
        variant_id: i64,
    ) -> Result<RequestPatchAdminPublicNameMutationPreview, RequestPatchAdminError> {
        let aggregate =
            RequestPatchVariantRepository::get(&self.mutation_runner.database(), variant_id)
                .await?;
        validate_owner_input(
            RequestPatchAdminOwner::Source { source_id },
            &input_from_aggregate(&aggregate),
        )?;
        Ok(RequestPatchVariantRepository::preview_delete_public_names(
            &self.mutation_runner.database(),
            variant_id,
        )
        .await?
        .into())
    }

    pub async fn apply_source_variant_deletion(
        &self,
        source_id: i64,
        variant_id: i64,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        self.apply_variant_deletion(
            RequestPatchAdminOwner::Source { source_id },
            variant_id,
            contract_version,
            state_fingerprint,
        )
        .await
    }

    pub async fn create_model_source_variant(
        &self,
        model_id: i64,
        source_id: i64,
        input: RequestPatchVariantInput,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        validate_owner_input(
            RequestPatchAdminOwner::ModelSource {
                model_id,
                source_id,
            },
            &input,
        )?;
        let owner = RequestPatchAdminOwner::ModelSource {
            model_id,
            source_id,
        };
        let database = self.mutation_runner.database();
        let aggregate = self
            .run_variant_write(owner, async move {
                Ok(RequestPatchVariantRepository::create(&database, &input).await?)
            })
            .await?;
        self.run_saved_effects(
            RequestPatchAdminOwner::ModelSource {
                model_id,
                source_id,
            },
            "create",
            &aggregate,
        )
        .await;
        Ok(aggregate.into())
    }

    pub async fn preview_model_source_variant_creation(
        &self,
        model_id: i64,
        source_id: i64,
        input: RequestPatchVariantInput,
    ) -> Result<RequestPatchAdminPublicNameMutationPreview, RequestPatchAdminError> {
        let owner = RequestPatchAdminOwner::ModelSource {
            model_id,
            source_id,
        };
        validate_owner_input(owner, &input)?;
        Ok(RequestPatchVariantRepository::preview_create_public_names(
            &self.mutation_runner.database(),
            &input,
        )
        .await?
        .into())
    }

    pub async fn apply_model_source_variant_creation(
        &self,
        model_id: i64,
        source_id: i64,
        variant_id: i64,
        input: RequestPatchVariantInput,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        let owner = RequestPatchAdminOwner::ModelSource {
            model_id,
            source_id,
        };
        validate_owner_input(owner, &input)?;
        let database = self.mutation_runner.database();
        let aggregate = self
            .run_variant_write(owner, async move {
                Ok(RequestPatchVariantRepository::apply_create(
                    &database,
                    variant_id,
                    &input,
                    contract_version,
                    state_fingerprint,
                )
                .await?)
            })
            .await?;
        self.run_saved_effects(owner, "create", &aggregate).await;
        Ok(aggregate.into())
    }

    pub async fn update_model_source_variant(
        &self,
        model_id: i64,
        source_id: i64,
        variant_id: i64,
        input: RequestPatchVariantInput,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        validate_owner_input(
            RequestPatchAdminOwner::ModelSource {
                model_id,
                source_id,
            },
            &input,
        )?;
        let owner = RequestPatchAdminOwner::ModelSource {
            model_id,
            source_id,
        };
        let database = self.mutation_runner.database();
        let aggregate = self
            .run_variant_write(owner, async move {
                Ok(RequestPatchVariantRepository::replace(&database, variant_id, &input).await?)
            })
            .await?;
        self.run_saved_effects(
            RequestPatchAdminOwner::ModelSource {
                model_id,
                source_id,
            },
            "update",
            &aggregate,
        )
        .await;
        Ok(aggregate.into())
    }

    pub async fn preview_model_source_variant_public_name_mutation(
        &self,
        model_id: i64,
        source_id: i64,
        variant_id: i64,
        input: RequestPatchVariantInput,
    ) -> Result<RequestPatchAdminPublicNameMutationPreview, RequestPatchAdminError> {
        let owner = RequestPatchAdminOwner::ModelSource {
            model_id,
            source_id,
        };
        validate_owner_input(owner, &input)?;
        Ok(RequestPatchVariantRepository::preview_replace_public_names(
            &self.mutation_runner.database(),
            variant_id,
            &input,
        )
        .await?
        .into())
    }

    pub async fn apply_model_source_variant_public_name_mutation(
        &self,
        model_id: i64,
        source_id: i64,
        variant_id: i64,
        input: RequestPatchVariantInput,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        let owner = RequestPatchAdminOwner::ModelSource {
            model_id,
            source_id,
        };
        validate_owner_input(owner, &input)?;
        let database = self.mutation_runner.database();
        let aggregate = self
            .run_variant_write(owner, async move {
                Ok(RequestPatchVariantRepository::apply_replace(
                    &database,
                    variant_id,
                    &input,
                    contract_version,
                    state_fingerprint,
                )
                .await?)
            })
            .await?;
        self.run_saved_effects(owner, "update", &aggregate).await;
        Ok(aggregate.into())
    }

    pub async fn delete_model_source_variant(
        &self,
        model_id: i64,
        source_id: i64,
        variant_id: i64,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        let owner = RequestPatchAdminOwner::ModelSource {
            model_id,
            source_id,
        };
        let database = self.mutation_runner.database();
        let deleted = self
            .run_variant_write(owner, async move {
                let aggregate = RequestPatchVariantRepository::get(&database, variant_id).await?;
                validate_owner_input(
                    owner,
                    &RequestPatchVariantInput {
                        source_id: aggregate.variant.source_id,
                        model_id: aggregate.variant.model_id,
                        suffix: aggregate.variant.current_suffix.clone(),
                        enabled: aggregate.variant.is_enabled,
                        expose_in_models: aggregate.variant.expose_in_models,
                        rules: Vec::new(),
                    },
                )?;
                Ok(RequestPatchVariantRepository::soft_delete(&database, variant_id).await?)
            })
            .await?;
        self.run_saved_effects(
            RequestPatchAdminOwner::ModelSource {
                model_id,
                source_id,
            },
            "delete",
            &deleted,
        )
        .await;
        Ok(deleted.into())
    }

    pub async fn preview_model_source_variant_deletion(
        &self,
        model_id: i64,
        source_id: i64,
        variant_id: i64,
    ) -> Result<RequestPatchAdminPublicNameMutationPreview, RequestPatchAdminError> {
        let owner = RequestPatchAdminOwner::ModelSource {
            model_id,
            source_id,
        };
        let aggregate =
            RequestPatchVariantRepository::get(&self.mutation_runner.database(), variant_id)
                .await?;
        validate_owner_input(owner, &input_from_aggregate(&aggregate))?;
        Ok(RequestPatchVariantRepository::preview_delete_public_names(
            &self.mutation_runner.database(),
            variant_id,
        )
        .await?
        .into())
    }

    pub async fn apply_model_source_variant_deletion(
        &self,
        model_id: i64,
        source_id: i64,
        variant_id: i64,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        self.apply_variant_deletion(
            RequestPatchAdminOwner::ModelSource {
                model_id,
                source_id,
            },
            variant_id,
            contract_version,
            state_fingerprint,
        )
        .await
    }

    async fn apply_variant_deletion(
        &self,
        owner: RequestPatchAdminOwner,
        variant_id: i64,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        let database = self.mutation_runner.database();
        let aggregate = RequestPatchVariantRepository::get(&database, variant_id).await?;
        validate_owner_input(owner, &input_from_aggregate(&aggregate))?;
        let deleted = self
            .run_variant_write(owner, async move {
                Ok(RequestPatchVariantRepository::apply_soft_delete(
                    &database,
                    variant_id,
                    contract_version,
                    state_fingerprint,
                )
                .await?)
            })
            .await?;
        self.run_saved_effects(owner, "delete", &deleted).await;
        Ok(deleted.into())
    }

    async fn run_saved_effects(
        &self,
        owner: RequestPatchAdminOwner,
        action: &'static str,
        aggregate: &PersistedRequestPatchVariantAggregate,
    ) {
        let mut fields = owner.fields();
        fields.push(AdminMutationEventField::new(
            "variant_id",
            aggregate.variant.id,
        ));
        fields.push(AdminMutationEventField::new(
            "rule_count",
            aggregate.rules.len(),
        ));
        self.run_post_commit_effects(vec![
            AdminMutationEffect::catalog_invalidation(owner.invalidation()),
            AdminMutationEffect::event(AdminMutationEvent::with_fields(
                request_patch_event_name(owner, action),
                fields,
            )),
        ])
        .await;
    }

    async fn run_variant_write<F>(
        &self,
        owner: RequestPatchAdminOwner,
        operation: F,
    ) -> Result<PersistedRequestPatchVariantAggregate, RequestPatchAdminError>
    where
        F: std::future::Future<
                Output = Result<PersistedRequestPatchVariantAggregate, RequestPatchAdminError>,
            > + Send
            + 'static,
    {
        self.mutation_runner
            .run_models_catalog_write(
                owner.catalog_writer(),
                operation,
                |_| true,
                |aggregate| {
                    ModelsCatalogCommittedResource::new(
                        "request_patch_variant",
                        aggregate.variant.id,
                        None,
                    )
                },
            )
            .await
            .map_err(|error| match error {
                AdminCatalogWriteError::Operation(error) => error,
                AdminCatalogWriteError::RuntimeSync {
                    committed_resource, ..
                } => RequestPatchAdminError::RuntimeSync {
                    receipt: RequestPatchAdminCommitReceipt {
                        resource_kind: committed_resource.resource_kind,
                        resource_id: committed_resource.resource_id,
                        revision: committed_resource.revision,
                    },
                },
                AdminCatalogWriteError::Internal(_) => RequestPatchAdminError::Internal,
            })
    }

    async fn run_post_commit_effects(&self, effects: Vec<AdminMutationEffect>) {
        let _ = self.mutation_runner.execute(&effects).await;
    }
}

fn input_from_aggregate(
    aggregate: &PersistedRequestPatchVariantAggregate,
) -> RequestPatchVariantInput {
    RequestPatchVariantInput {
        source_id: aggregate.variant.source_id,
        model_id: aggregate.variant.model_id,
        suffix: aggregate.variant.current_suffix.clone(),
        enabled: aggregate.variant.is_enabled,
        expose_in_models: aggregate.variant.expose_in_models,
        rules: Vec::new(),
    }
}

fn validate_owner_input(
    owner: RequestPatchAdminOwner,
    input: &RequestPatchVariantInput,
) -> Result<(), RequestPatchAdminError> {
    match owner {
        RequestPatchAdminOwner::Source { source_id }
            if input.source_id == source_id && input.model_id.is_none() =>
        {
            Ok(())
        }
        RequestPatchAdminOwner::ModelSource {
            model_id,
            source_id,
        } if input.source_id == source_id && input.model_id == Some(model_id) => Ok(()),
        _ => Err(RequestPatchAdminError::InvalidInput(Some(
            "request patch Variant owner does not match route".to_string(),
        ))),
    }
}

fn request_patch_event_name(owner: RequestPatchAdminOwner, action: &'static str) -> &'static str {
    match (owner, action) {
        (RequestPatchAdminOwner::Source { .. }, "create") => {
            "manager.source_request_patch_variant_created"
        }
        (RequestPatchAdminOwner::Source { .. }, "update") => {
            "manager.source_request_patch_variant_updated"
        }
        (RequestPatchAdminOwner::Source { .. }, "delete") => {
            "manager.source_request_patch_variant_deleted"
        }
        (RequestPatchAdminOwner::ModelSource { .. }, "create") => {
            "manager.model_source_request_patch_variant_created"
        }
        (RequestPatchAdminOwner::ModelSource { .. }, "update") => {
            "manager.model_source_request_patch_variant_updated"
        }
        (RequestPatchAdminOwner::ModelSource { .. }, "delete") => {
            "manager.model_source_request_patch_variant_deleted"
        }
        _ => unreachable!("unsupported request patch Variant event action"),
    }
}

#[cfg(test)]
mod tests;
