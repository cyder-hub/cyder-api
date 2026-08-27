use std::sync::Arc;

use crate::database::error::PersistenceError;
use crate::database::request_patch::{
    RequestPatchVariantAggregate as PersistedRequestPatchVariantAggregate,
    RequestPatchVariantRepository,
};
use crate::domain::request_patch::RequestPatchVariantInput;

use super::audit::{AdminAuditEvent, AdminAuditField};
use super::mutation::{AdminCatalogInvalidation, AdminMutationEffect, AdminMutationRunner};

mod view;

pub use view::{RequestPatchAdminVariantAggregate, RequestPatchAdminVariantPreview};

#[derive(Debug, thiserror::Error)]
pub enum RequestPatchAdminError {
    #[error("Request Patch persistence operation failed")]
    Persistence(#[from] PersistenceError),
    #[error("Request Patch input is invalid")]
    InvalidInput(Option<String>),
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

    fn fields(self) -> [AdminAuditField; 2] {
        match self {
            Self::Source { source_id } => [
                AdminAuditField::new("source_id", source_id),
                AdminAuditField::new("model_id", "none"),
            ],
            Self::ModelSource {
                model_id,
                source_id,
            } => [
                AdminAuditField::new("source_id", source_id),
                AdminAuditField::new("model_id", model_id),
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
            crate::database::provider::UpstreamSourceRepository::get_active_by_id_for_provider(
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
        let aggregate = RequestPatchVariantRepository::create(&database, &input).await?;
        self.run_saved_effects(
            RequestPatchAdminOwner::Source { source_id },
            "create",
            &aggregate,
        )
        .await;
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
        let aggregate =
            RequestPatchVariantRepository::replace(&database, variant_id, &input).await?;
        self.run_saved_effects(
            RequestPatchAdminOwner::Source { source_id },
            "update",
            &aggregate,
        )
        .await;
        Ok(aggregate.into())
    }

    pub async fn delete_source_variant(
        &self,
        source_id: i64,
        variant_id: i64,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        let database = self.mutation_runner.database();
        let aggregate = RequestPatchVariantRepository::get(&database, variant_id).await?;
        validate_owner_input(
            RequestPatchAdminOwner::Source { source_id },
            &RequestPatchVariantInput {
                source_id: aggregate.variant.source_id,
                model_id: aggregate.variant.model_id,
                suffix: aggregate.variant.suffix.clone(),
                enabled: aggregate.variant.enabled,
                expose_in_models: aggregate.variant.expose_in_models,
                rules: Vec::new(),
            },
        )?;
        let deleted = RequestPatchVariantRepository::soft_delete(&database, variant_id).await?;
        self.run_saved_effects(
            RequestPatchAdminOwner::Source { source_id },
            "delete",
            &deleted,
        )
        .await;
        Ok(deleted.into())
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
        let database = self.mutation_runner.database();
        let aggregate = RequestPatchVariantRepository::create(&database, &input).await?;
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
        let database = self.mutation_runner.database();
        let aggregate =
            RequestPatchVariantRepository::replace(&database, variant_id, &input).await?;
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

    pub async fn delete_model_source_variant(
        &self,
        model_id: i64,
        source_id: i64,
        variant_id: i64,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        let database = self.mutation_runner.database();
        let aggregate = RequestPatchVariantRepository::get(&database, variant_id).await?;
        validate_owner_input(
            RequestPatchAdminOwner::ModelSource {
                model_id,
                source_id,
            },
            &RequestPatchVariantInput {
                source_id: aggregate.variant.source_id,
                model_id: aggregate.variant.model_id,
                suffix: aggregate.variant.suffix.clone(),
                enabled: aggregate.variant.enabled,
                expose_in_models: aggregate.variant.expose_in_models,
                rules: Vec::new(),
            },
        )?;
        let deleted = RequestPatchVariantRepository::soft_delete(&database, variant_id).await?;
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

    async fn run_saved_effects(
        &self,
        owner: RequestPatchAdminOwner,
        action: &'static str,
        aggregate: &PersistedRequestPatchVariantAggregate,
    ) {
        let mut fields = owner.fields().to_vec();
        fields.push(AdminAuditField::new("variant_id", aggregate.variant.id));
        fields.extend(AdminAuditField::optional(
            "suffix",
            aggregate.variant.suffix.as_deref(),
        ));
        fields.push(AdminAuditField::new("enabled", aggregate.variant.enabled));
        fields.push(AdminAuditField::new(
            "expose_in_models",
            aggregate.variant.expose_in_models,
        ));
        fields.push(AdminAuditField::new("rule_count", aggregate.rules.len()));
        self.run_post_commit_effects(vec![
            AdminMutationEffect::catalog_invalidation(owner.invalidation()),
            AdminMutationEffect::audit(AdminAuditEvent::with_fields(
                request_patch_event_name(owner, action),
                fields,
            )),
        ])
        .await;
    }

    async fn run_post_commit_effects(&self, effects: Vec<AdminMutationEffect>) {
        let _ = self.mutation_runner.execute(&effects).await;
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
        _ => unreachable!("unsupported request patch Variant audit action"),
    }
}

#[cfg(test)]
mod tests;
