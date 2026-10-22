use std::sync::Arc;

use cyder_tools::log::{info, warn};

use crate::logging::event_message_with_fields;
use crate::service::catalog::CatalogSyncError;
use crate::service::runtime::credit::CreditRuntimeService;
use crate::service::secret_encryption::{
    EncryptedSecret, SecretDomain, SecretEncryptionService, SensitiveSecret,
};
use cyder_database::api_key::{
    ApiKeyDetail, ApiKeyDetailWithSecret, ApiKeyIssuance, ApiKeyReveal, ApiKeySummary,
    CreateApiKeyPayload, UpdateApiKeyMetadataPayload, build_reveal, generate_api_key_secret,
};
use cyder_database::credit_account::CreditAccountRepository;
use cyder_database::error::PersistenceError;

use super::await_cancellation_safe;
use super::event::{AdminMutationEvent, AdminMutationEventField};
use super::mutation::{AdminCatalogInvalidation, AdminMutationEffect, AdminMutationRunner};

#[derive(Debug, thiserror::Error)]
pub enum ApiKeyAdminError {
    #[error("API key persistence operation failed")]
    Persistence(#[from] PersistenceError),
    #[error("credit runtime operation failed")]
    CreditRuntime(Option<String>),
    #[error("API key secret is unavailable")]
    SecretUnavailable,
    #[error("API key secret is invalid")]
    InvalidSecret(Option<String>),
    #[error("API key administration invariant failed")]
    Internal(Option<String>),
    #[error("API key ACL was committed, but its runtime snapshot could not be synchronized")]
    RuntimeSync {
        id: i64,
        updated_at: i64,
        #[source]
        source: CatalogSyncError,
    },
}

#[derive(Clone)]
pub struct ApiKeyAdminService {
    mutation_runner: Arc<AdminMutationRunner>,
    secret_encryption: Arc<SecretEncryptionService>,
    replenishment_timezone: chrono_tz::Tz,
    credit_runtime: Arc<CreditRuntimeService>,
}

impl ApiKeyAdminService {
    pub(crate) fn new(
        mutation_runner: Arc<AdminMutationRunner>,
        secret_encryption: Arc<SecretEncryptionService>,
        replenishment_timezone: chrono_tz::Tz,
        credit_runtime: Arc<CreditRuntimeService>,
    ) -> Self {
        Self {
            mutation_runner,
            secret_encryption,
            replenishment_timezone,
            credit_runtime,
        }
    }

    #[cfg(test)]
    pub(crate) fn mutation_runner(&self) -> &Arc<AdminMutationRunner> {
        &self.mutation_runner
    }

    #[cfg(test)]
    pub(crate) fn secret_encryption(&self) -> &Arc<SecretEncryptionService> {
        &self.secret_encryption
    }

    pub async fn list_api_keys(&self) -> Result<Vec<ApiKeySummary>, ApiKeyAdminError> {
        let database = self.mutation_runner.database();
        let mut summaries =
            cyder_database::api_key::ApiKeyRepository::list_summary(&database).await?;
        let metadata =
            cyder_database::api_key::ApiKeyRepository::list_reveal_metadata(&database).await?;
        let in_flight_counts = futures::future::join_all(summaries.iter().map(|summary| {
            let credit_runtime = Arc::clone(&self.credit_runtime);
            let account_id = summary.credit_account.id;
            async move { credit_runtime.in_flight_count(account_id).await }
        }))
        .await;
        for (summary, in_flight_count) in summaries.iter_mut().zip(in_flight_counts) {
            summary.credit_account.in_flight_count =
                u64::from(in_flight_count.map_err(|error| {
                    ApiKeyAdminError::CreditRuntime(Some(format!(
                        "failed to load credit runtime count for account {}: {error}",
                        summary.credit_account.id
                    )))
                })?);
            if let Some(secret) = metadata.iter().find(|secret| secret.id == summary.id) {
                summary.can_reveal = self.secret_encryption.can_reveal(
                    secret.secret_tuple_complete,
                    secret.secret_key_fingerprint.as_deref(),
                );
            }
        }
        Ok(summaries)
    }

    pub async fn get_api_key_detail(&self, id: i64) -> Result<ApiKeyDetail, ApiKeyAdminError> {
        let database = self.mutation_runner.database();
        let mut detail =
            cyder_database::api_key::ApiKeyRepository::get_detail(&database, id).await?;
        self.apply_can_reveal(&mut detail).await?;
        Ok(detail)
    }

    pub async fn ensure_api_key_exists(&self, id: i64) -> Result<(), ApiKeyAdminError> {
        let database = self.mutation_runner.database();
        Ok(
            cyder_database::api_key::ApiKeyRepository::get_historical_by_id(&database, id)
                .await
                .map(|_| ())?,
        )
    }

    pub async fn create_api_key(
        &self,
        payload: CreateApiKeyPayload,
    ) -> Result<ApiKeyDetailWithSecret, ApiKeyAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move { service.create_api_key_owned(payload).await })
            .await
            .map_err(api_key_mutation_task_error)?
    }

    async fn create_api_key_owned(
        &self,
        payload: CreateApiKeyPayload,
    ) -> Result<ApiKeyDetailWithSecret, ApiKeyAdminError> {
        let _lifecycle_key_guard = if payload.acl_rules.is_some() {
            Some(
                self.mutation_runner
                    .catalog()
                    .begin_lifecycle_key_coordination()
                    .await,
            )
        } else {
            None
        };
        let secret = SensitiveSecret::new(generate_api_key_secret());
        let id = crate::service::id_generator::generate_id();
        let encrypted = self.encrypt_for_current_mode(id, &secret)?;
        let issuance = ApiKeyIssuance::new(
            id,
            secret.expose(),
            encrypted.as_ref().map(EncryptedSecret::to_stored_envelope),
        );
        let database = self.mutation_runner.database();
        let mut detail = cyder_database::api_key::ApiKeyRepository::create_issued(
            &database,
            &payload,
            &issuance,
            self.replenishment_timezone,
        )
        .await?;
        detail.can_reveal = issuance.has_encrypted_secret();
        let reveal = ApiKeyReveal {
            id: detail.id,
            credential_id: detail.credential_id,
            revision: detail.revision,
            name: detail.name.clone(),
            key_mask: format!("{}****{}", detail.key_prefix, detail.key_last4),
            api_key: secret.to_unprotected_string(),
            updated_at: detail.updated_at,
            can_reveal: detail.can_reveal,
        };
        let created = ApiKeyDetailWithSecret { detail, reveal };
        self.publish_credit_runtime(created.detail.id).await;
        self.run_post_commit_effects(vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::ApiKeyId {
                id: created.detail.id,
            }),
            AdminMutationEffect::event(api_key_create_mutation_event(&created.detail)),
        ])
        .await;
        Ok(created)
    }

    pub async fn update_api_key(
        &self,
        id: i64,
        payload: UpdateApiKeyMetadataPayload,
    ) -> Result<ApiKeyDetail, ApiKeyAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move { service.update_api_key_owned(id, payload).await })
            .await
            .map_err(api_key_mutation_task_error)?
    }

    async fn update_api_key_owned(
        &self,
        id: i64,
        payload: UpdateApiKeyMetadataPayload,
    ) -> Result<ApiKeyDetail, ApiKeyAdminError> {
        let database = self.mutation_runner.database();
        let _lifecycle_key_guard = if payload.acl_rules.is_some() {
            Some(
                self.mutation_runner
                    .catalog()
                    .begin_lifecycle_key_coordination()
                    .await,
            )
        } else {
            None
        };
        let acl_fence = if payload.acl_rules.is_some() {
            let existing =
                cyder_database::api_key::ApiKeyRepository::get_historical_by_id(&database, id)
                    .await?;
            Some(
                self.mutation_runner
                    .catalog()
                    .begin_api_key_snapshot_mutation(id, &existing.api_key_hash)
                    .await,
            )
        } else {
            None
        };
        let update_result =
            cyder_database::api_key::ApiKeyRepository::update_metadata(&database, id, &payload)
                .await;
        let mut updated = match update_result {
            Ok(updated) => updated,
            Err(error) => {
                if let Some(fence) = acl_fence {
                    if let Err(sync_error) = self
                        .mutation_runner
                        .catalog()
                        .finish_api_key_snapshot_mutation_uncommitted(fence)
                        .await
                    {
                        crate::warn_event!(
                            "cache.api_key_snapshot_uncommitted_recovery_failed",
                            api_key_id = id,
                            failure_stage = sync_error.stage.as_str(),
                        );
                    }
                }
                return Err(error.into());
            }
        };
        if let Some(fence) = acl_fence {
            let sync_result = self
                .mutation_runner
                .catalog()
                .finish_api_key_snapshot_mutation_committed(fence, updated.updated_at)
                .await;
            self.run_post_commit_effects(vec![AdminMutationEffect::event(api_key_mutation_event(
                "update",
                updated.id,
                Some(updated.is_enabled),
            ))])
            .await;
            if let Err(source) = sync_result {
                return Err(ApiKeyAdminError::RuntimeSync {
                    id: updated.id,
                    updated_at: updated.updated_at,
                    source,
                });
            }
            self.apply_can_reveal(&mut updated).await?;
            return Ok(updated);
        }
        self.apply_can_reveal(&mut updated).await?;
        self.run_post_commit_effects(vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::ApiKeyId { id }),
            AdminMutationEffect::event(api_key_mutation_event(
                "update",
                updated.id,
                Some(updated.is_enabled),
            )),
        ])
        .await;
        Ok(updated)
    }

    pub async fn rotate_api_key(&self, id: i64) -> Result<ApiKeyReveal, ApiKeyAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move { service.rotate_api_key_owned(id).await })
            .await
            .map_err(api_key_mutation_task_error)?
    }

    async fn rotate_api_key_owned(&self, id: i64) -> Result<ApiKeyReveal, ApiKeyAdminError> {
        self.replace_api_key_secret_owned(
            id,
            SensitiveSecret::new(generate_api_key_secret()),
            "rotate",
        )
        .await
    }

    /// Temporarily allows an operator rebuilding an installation to preserve a
    /// known downstream credential. The replacement still uses the normal
    /// Credential transaction, encryption mode, cache invalidation, and audit event.
    pub async fn set_api_key_secret(
        &self,
        id: i64,
        api_key: String,
    ) -> Result<ApiKeyReveal, ApiKeyAdminError> {
        if api_key.is_empty() {
            return Err(ApiKeyAdminError::InvalidSecret(Some(
                "API key secret must not be empty".to_string(),
            )));
        }
        let service = self.clone();
        await_cancellation_safe(async move {
            service
                .replace_api_key_secret_owned(id, SensitiveSecret::new(api_key), "set_secret")
                .await
        })
        .await
        .map_err(api_key_mutation_task_error)?
    }

    async fn replace_api_key_secret_owned(
        &self,
        id: i64,
        secret: SensitiveSecret,
        mutation: &'static str,
    ) -> Result<ApiKeyReveal, ApiKeyAdminError> {
        let database = self.mutation_runner.database();
        let existing =
            cyder_database::api_key::ApiKeyRepository::get_historical_by_id(&database, id).await?;
        let old_hash = existing.api_key_hash.clone();
        let encrypted = self.encrypt_for_current_mode(id, &secret)?;
        let issuance = ApiKeyIssuance::new(
            crate::service::id_generator::generate_id(),
            secret.expose(),
            encrypted.as_ref().map(EncryptedSecret::to_stored_envelope),
        );
        let rotated =
            cyder_database::api_key::ApiKeyRepository::rotate_issued(&database, id, &issuance)
                .await?;
        let reveal = build_reveal(
            &rotated,
            secret.to_unprotected_string(),
            issuance.has_encrypted_secret(),
        );

        self.run_post_commit_effects(vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::ApiKeyHash {
                api_key_hash: old_hash,
            }),
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::ApiKeyId {
                id: rotated.id,
            }),
            AdminMutationEffect::event(api_key_mutation_event(
                mutation,
                rotated.id,
                Some(existing.is_enabled),
            )),
        ])
        .await;
        Ok(reveal)
    }

    pub async fn reveal_api_key(&self, id: i64) -> Result<ApiKeyReveal, ApiKeyAdminError> {
        let database = self.mutation_runner.database();
        let metadata =
            cyder_database::api_key::ApiKeyRepository::get_reveal_metadata(&database, id).await?;
        if !self.secret_encryption.can_reveal(
            metadata.secret_tuple_complete,
            metadata.secret_key_fingerprint.as_deref(),
        ) {
            self.log_reveal_unavailable(id, "not_current_or_recoverable");
            return Err(ApiKeyAdminError::SecretUnavailable);
        }

        let stored =
            cyder_database::api_key::ApiKeyRepository::get_stored_secret(&database, id).await?;
        let encrypted = EncryptedSecret::from_stored_envelope(stored.envelope).map_err(|_| {
            self.log_reveal_unavailable(id, "invalid_stored_format");
            ApiKeyAdminError::SecretUnavailable
        })?;
        let plaintext = self
            .secret_encryption
            .decrypt_current(SecretDomain::DownstreamApiKey(id), &encrypted)
            .map_err(|_| {
                self.log_reveal_unavailable(id, "authentication_failed");
                ApiKeyAdminError::SecretUnavailable
            })?;
        info!(
            "{}",
            event_message_with_fields(
                "manager.api_key_revealed",
                &[("api_key_id", Some(id.to_string()))],
            )
        );
        Ok(ApiKeyReveal {
            id: stored.id,
            credential_id: stored.credential_id,
            revision: stored.revision,
            name: stored.name,
            key_mask: stored.key_mask,
            api_key: plaintext.to_unprotected_string(),
            updated_at: stored.updated_at,
            can_reveal: true,
        })
    }

    pub async fn delete_api_key(&self, id: i64) -> Result<(), ApiKeyAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move { service.delete_api_key_owned(id).await })
            .await
            .map_err(api_key_mutation_task_error)?
    }

    async fn delete_api_key_owned(&self, id: i64) -> Result<(), ApiKeyAdminError> {
        let database = self.mutation_runner.database();
        let existing =
            cyder_database::api_key::ApiKeyRepository::get_historical_by_id(&database, id).await?;
        let account = CreditAccountRepository::load_by_api_key(&database, id)
            .await
            .map_err(|error| {
                ApiKeyAdminError::Persistence(PersistenceError::DatabaseFatal(Some(
                    error.to_string(),
                )))
            })?
            .ok_or_else(|| {
                ApiKeyAdminError::Persistence(PersistenceError::DatabaseFatal(Some(format!(
                    "API key {id} is missing its required credit account"
                ))))
            })?;
        let api_key_hash = existing.api_key_hash.clone();
        let acl_fence = self
            .mutation_runner
            .catalog()
            .begin_api_key_snapshot_mutation(id, &api_key_hash)
            .await;
        if let Err(error) = cyder_database::api_key::ApiKeyRepository::delete(&database, id).await {
            if let Err(sync_error) = self
                .mutation_runner
                .catalog()
                .finish_api_key_snapshot_mutation_uncommitted(acl_fence)
                .await
            {
                crate::warn_event!(
                    "cache.api_key_snapshot_uncommitted_recovery_failed",
                    api_key_id = id,
                    failure_stage = sync_error.stage.as_str(),
                );
            }
            return Err(error.into());
        }
        let committed_at = chrono::Utc::now()
            .timestamp_millis()
            .max(existing.updated_at);
        let sync_result = self
            .mutation_runner
            .catalog()
            .finish_api_key_snapshot_mutation_committed(acl_fence, committed_at)
            .await;
        self.publish_credit_runtime(account.api_key_id).await;

        self.run_post_commit_effects(vec![AdminMutationEffect::event(api_key_mutation_event(
            "delete",
            existing.id,
            Some(existing.is_enabled),
        ))])
        .await;
        if let Err(source) = sync_result {
            return Err(ApiKeyAdminError::RuntimeSync {
                id,
                updated_at: committed_at,
                source,
            });
        }
        Ok(())
    }

    async fn run_post_commit_effects(&self, effects: Vec<AdminMutationEffect>) {
        let _ = self.mutation_runner.execute(&effects).await;
    }

    async fn publish_credit_runtime(&self, api_key_id: i64) {
        let result = async {
            let key = cyder_database::api_key::ApiKeyRepository::get_by_id(
                &self.mutation_runner.database(),
                api_key_id,
            )
            .await
            .map_err(|error| {
                crate::service::runtime::credit::CreditRuntimeStoreError::Unavailable(
                    error.to_string(),
                )
            })?;
            self.credit_runtime.publish_user(key.user_id).await
        }
        .await;
        if let Err(_error) = result {
            crate::warn_event!(
                "credit_runtime.post_commit_publish_failed",
                source = "manager_api_key",
                api_key_id = api_key_id
            );
        }
    }

    async fn apply_can_reveal(&self, detail: &mut ApiKeyDetail) -> Result<(), ApiKeyAdminError> {
        let database = self.mutation_runner.database();
        let metadata =
            cyder_database::api_key::ApiKeyRepository::get_reveal_metadata(&database, detail.id)
                .await?;
        detail.can_reveal = self.secret_encryption.can_reveal(
            metadata.secret_tuple_complete,
            metadata.secret_key_fingerprint.as_deref(),
        );
        Ok(())
    }

    fn encrypt_for_current_mode(
        &self,
        id: i64,
        secret: &SensitiveSecret,
    ) -> Result<Option<EncryptedSecret>, ApiKeyAdminError> {
        if self.secret_encryption.downstream_mode() == crate::config::DownstreamSecretMode::OneTime
        {
            return Ok(None);
        }
        self.secret_encryption
            .encrypt_current(SecretDomain::DownstreamApiKey(id), secret)
            .map(Some)
            .map_err(|_| {
                ApiKeyAdminError::Internal(Some("failed to protect api key secret".to_string()))
            })
    }

    fn log_reveal_unavailable(&self, id: i64, reason_code: &'static str) {
        warn!(
            "{}",
            event_message_with_fields(
                "manager.api_key_reveal_unavailable",
                &[
                    ("api_key_id", Some(id.to_string())),
                    ("reason_code", Some(reason_code.to_string())),
                ],
            )
        );
    }
}

fn api_key_mutation_task_error(_error: tokio::task::JoinError) -> ApiKeyAdminError {
    ApiKeyAdminError::Internal(Some(
        "API key mutation task failed before publishing its state".to_string(),
    ))
}

fn api_key_mutation_event(
    action: &'static str,
    api_key_id: i64,
    is_enabled: Option<bool>,
) -> AdminMutationEvent {
    let event_name = match action {
        "create" => "manager.api_key_created",
        "update" => "manager.api_key_updated",
        "rotate" => "manager.api_key_rotated",
        "set_secret" => "manager.api_key_secret_set",
        "delete" => "manager.api_key_deleted",
        _ => unreachable!("unsupported api key event action: {action}"),
    };
    let mut fields = vec![
        AdminMutationEventField::new("action", action),
        AdminMutationEventField::new("api_key_id", api_key_id),
    ];
    fields.extend(AdminMutationEventField::optional("is_enabled", is_enabled));
    AdminMutationEvent::with_fields(event_name, fields)
}

fn api_key_create_mutation_event(detail: &ApiKeyDetail) -> AdminMutationEvent {
    AdminMutationEvent::with_fields(
        "manager.api_key_created",
        [
            AdminMutationEventField::new("action", "create"),
            AdminMutationEventField::new("api_key_id", detail.id),
            AdminMutationEventField::new("is_enabled", detail.is_enabled),
            AdminMutationEventField::new("credit_account_id", detail.credit_account.id),
            AdminMutationEventField::new(
                "credit_account_currency",
                detail.credit_account.currency_code,
            ),
            AdminMutationEventField::new(
                "opening_available_micros",
                detail.credit_account.available_amount_micros,
            ),
            AdminMutationEventField::new(
                "replenishment_plan_present",
                detail.credit_account.replenishment_plan_revision.is_some(),
            ),
        ],
    )
}

#[cfg(test)]
mod tests;
