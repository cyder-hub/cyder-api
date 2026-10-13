use crate::service::{
    operation_audit::{OperationAuditService, OperationAuditServiceError, VerifiedOperationActor},
    secret_encryption::{EncryptedSecret, SecretDomain, SecretEncryptionService, SensitiveSecret},
};
use cyder_database::{
    StoredSecretEnvelope,
    operation_audit::DatabaseMutationAudit,
    operations::{
        NotificationSecretField, NotificationSecrets, OperationsRepository,
        OperationsRepositoryError, StoredNotificationSettings,
    },
    runtime::DatabaseRuntime,
};
use cyder_domain::{
    operation_audit::{AuditSummary, OperationKind, OperationLinks, OperationTarget},
    operations::*,
    user::UserOperation,
};
use serde::{Deserialize, Serialize};
use std::{fmt, sync::Arc};
use thiserror::Error;

pub(crate) fn validate_secret(
    field: NotificationSecretField,
    value: &str,
) -> Result<(), OperationsSettingsError> {
    let valid = match field {
        NotificationSecretField::WebhookUrl => WebhookEndpoint::parse(value).is_ok(),
        NotificationSecretField::WebhookSigningKey => {
            (32..=256).contains(&value.len()) && !value.bytes().any(|b| b.is_ascii_control())
        }
        NotificationSecretField::SmtpUsername => {
            (1..=256).contains(&value.len()) && !value.bytes().any(|b| b.is_ascii_control())
        }
        NotificationSecretField::SmtpPassword => {
            (1..=2048).contains(&value.len()) && !value.bytes().any(|b| b.is_ascii_control())
        }
    };
    valid
        .then_some(())
        .ok_or(OperationsSettingsError::InvalidInput)
}

pub(crate) struct OperationsSecretInput(SensitiveSecret);
impl fmt::Debug for OperationsSecretInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("OperationsSecretInput([REDACTED])")
    }
}
impl<'de> Deserialize<'de> for OperationsSecretInput {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Self(SensitiveSecret::new(String::deserialize(d)?)))
    }
}
#[derive(Debug, Deserialize)]
#[serde(
    tag = "action",
    rename_all = "SCREAMING_SNAKE_CASE",
    deny_unknown_fields
)]
pub(crate) enum NotificationSecretUpdate {
    Keep {},
    Clear {},
    Replace { value: OperationsSecretInput },
}
impl Default for NotificationSecretUpdate {
    fn default() -> Self {
        Self::Keep {}
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SmtpSettingsInput {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub security: SmtpSecurity,
    pub sender: OperationsMailbox,
    pub recipients: Vec<OperationsMailbox>,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NotificationSettingsUpdate {
    pub expected_revision: SettingsRevision,
    pub webhook_enabled: bool,
    pub smtp: Option<SmtpSettingsInput>,
    #[serde(deserialize_with = "deserialize_rules")]
    pub rules: Vec<RuleConfig>,
    #[serde(default)]
    pub webhook_url: NotificationSecretUpdate,
    #[serde(default)]
    pub webhook_signing_key: NotificationSecretUpdate,
    #[serde(default)]
    pub smtp_username: NotificationSecretUpdate,
    #[serde(default)]
    pub smtp_password: NotificationSecretUpdate,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct NotificationSettingsView {
    pub revision: SettingsRevision,
    pub webhook: WebhookSettings,
    pub smtp: Option<SmtpSettings>,
    #[serde(serialize_with = "serialize_rules")]
    pub rules: Vec<RuleConfig>,
    pub updated_at_ms: i64,
}

// Browser callers retain exact scope identities as decimal strings. Integer
// input remains valid for native callers; domain decoding still closes fields.
fn deserialize_rules<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<RuleConfig>, D::Error> {
    use serde::de::Error;
    let values = Vec::<serde_json::Value>::deserialize(deserializer)?;
    if values.len() > 500 {
        return Err(D::Error::custom("operations rule limit exceeded"));
    }
    values
        .into_iter()
        .map(|mut value| {
            if let Some(scope) = value
                .get_mut("scope")
                .and_then(serde_json::Value::as_object_mut)
            {
                for field in ["provider_id", "credential_id"] {
                    if let Some(serde_json::Value::String(text)) = scope.get(field) {
                        let id = text
                            .parse::<i64>()
                            .ok()
                            .filter(|id| *id > 0 && id.to_string() == *text)
                            .ok_or_else(|| D::Error::custom("operations scope identity invalid"))?;
                        scope.insert(field.into(), serde_json::json!(id));
                    }
                }
            }
            serde_json::from_value(value).map_err(|_| D::Error::custom("operations rule invalid"))
        })
        .collect()
}
fn serialize_rules<S: serde::Serializer>(
    rules: &[RuleConfig],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    use serde::ser::Error;
    let values = rules
        .iter()
        .map(|rule| {
            let mut value = serde_json::to_value(rule).map_err(S::Error::custom)?;
            if let Some(scope) = value
                .get_mut("scope")
                .and_then(serde_json::Value::as_object_mut)
            {
                for field in ["provider_id", "credential_id"] {
                    if let Some(id) = scope.get(field).and_then(serde_json::Value::as_i64) {
                        scope.insert(field.into(), serde_json::json!(id.to_string()));
                    }
                }
            }
            Ok(value)
        })
        .collect::<Result<Vec<_>, S::Error>>()?;
    values.serialize(serializer)
}
impl From<StoredNotificationSettings> for NotificationSettingsView {
    fn from(stored: StoredNotificationSettings) -> Self {
        Self {
            revision: stored.settings.revision,
            webhook: stored.settings.webhook,
            smtp: stored.settings.smtp,
            rules: stored.settings.rules,
            updated_at_ms: stored.updated_at_ms,
        }
    }
}
#[derive(Debug, Error)]
pub(crate) enum OperationsSettingsError {
    #[error("notification settings require administrator governance")]
    Forbidden,
    #[error("notification settings revision changed")]
    Conflict,
    #[error("notification settings input is invalid")]
    InvalidInput,
    #[error("notification Secret is unavailable for field={field}")]
    SecretUnavailable { field: &'static str },
    #[error("notification settings storage is unavailable")]
    StorageUnavailable,
    #[error("notification settings write result is unknown")]
    UnknownWriteResult,
    #[error("notification settings command failed")]
    Internal,
}
impl From<OperationsRepositoryError> for OperationsSettingsError {
    fn from(value: OperationsRepositoryError) -> Self {
        match value {
            OperationsRepositoryError::Conflict => Self::Conflict,
            OperationsRepositoryError::Domain(_) => Self::InvalidInput,
            OperationsRepositoryError::Persistence(
                cyder_database::error::PersistenceError::OperationDeadlineExceeded { .. }
                | cyder_database::error::PersistenceError::ResultChannelClosed
                | cyder_database::error::PersistenceError::Execution { .. },
            ) => Self::UnknownWriteResult,
            _ => Self::StorageUnavailable,
        }
    }
}
impl From<OperationAuditServiceError> for OperationsSettingsError {
    fn from(_: OperationAuditServiceError) -> Self {
        Self::StorageUnavailable
    }
}

#[derive(Clone)]
pub(crate) struct OperationsSettingsService {
    database: Arc<DatabaseRuntime>,
    crypto: Arc<SecretEncryptionService>,
    audit: Arc<OperationAuditService>,
    control: Arc<super::control::OperationsControl>,
}
impl OperationsSettingsService {
    pub(crate) async fn test(
        &self,
        actor: &VerifiedOperationActor,
        expected_revision: SettingsRevision,
        request_id: cyder_domain::operations::NotificationSequence,
    ) -> Result<cyder_database::operations::NotificationTestReceipt, OperationsSettingsError> {
        Self::authorize(actor)?;
        let permit = self
            .control
            .admit_command()
            .ok_or(OperationsSettingsError::StorageUnavailable)?;
        actor.mark_command_started();
        let service = self.clone();
        let actor = actor.clone();
        crate::service::admin::await_cancellation_safe(async move {
            let _permit = permit;
            let audit = service.audit.prepare(
                &actor,
                OperationKind::NotificationTest,
                OperationTarget::NotificationSettings {},
                AuditSummary::Execution {},
                Some(expected_revision.get()),
                OperationLinks::default(),
            )?;
            let result = OperationsRepository::admit_notification_test(
                &service.database,
                expected_revision,
                request_id,
                audit,
                chrono::Utc::now().timestamp_millis(),
            )
            .await
            .map_err(OperationsSettingsError::from);
            if let (Some(metrics), Ok(receipt)) = (service.control.metrics(), &result) {
                if !receipt.replayed {
                    for (_, admission) in &receipt.admissions {
                        metrics.observe_operations_admission(admission);
                    }
                }
            }
            let category = match &result {
                Err(OperationsSettingsError::Conflict) => {
                    Some(cyder_domain::operation_audit::OperationResult::Conflict)
                }
                Err(OperationsSettingsError::InvalidInput) => {
                    Some(cyder_domain::operation_audit::OperationResult::InvalidInput)
                }
                Err(OperationsSettingsError::StorageUnavailable) => {
                    Some(cyder_domain::operation_audit::OperationResult::StorageUnavailable)
                }
                _ => None,
            };
            if let Some(category) = category {
                service
                    .audit
                    .record_command_failure(
                        &actor,
                        OperationKind::NotificationTest,
                        None,
                        cyder_domain::operation_audit::OperationPhase::Failed,
                        category,
                    )
                    .await;
            }
            result
        })
        .await
        .map_err(|_| OperationsSettingsError::Internal)?
    }
    pub(crate) fn new(
        database: Arc<DatabaseRuntime>,
        crypto: Arc<SecretEncryptionService>,
        audit: Arc<OperationAuditService>,
    ) -> Self {
        Self {
            database,
            crypto,
            audit,
            control: Arc::new(Default::default()),
        }
    }
    pub(crate) fn with_control(mut self, control: Arc<super::control::OperationsControl>) -> Self {
        self.control = control;
        self
    }
    fn authorize(actor: &VerifiedOperationActor) -> Result<(), OperationsSettingsError> {
        if actor.permission() != UserOperation::SystemGovernance || !actor.actor().role().is_admin()
        {
            return Err(OperationsSettingsError::Forbidden);
        }
        Ok(())
    }
    /// No credentials or secret-bearing URL are ever projected into this view.
    pub(crate) async fn get(
        &self,
        actor: &VerifiedOperationActor,
    ) -> Result<NotificationSettingsView, OperationsSettingsError> {
        Self::authorize(actor)?;
        Ok(OperationsRepository::settings(&self.database)
            .await
            .map_err(|_| OperationsSettingsError::StorageUnavailable)?
            .into())
    }
    /// Admission and COMMITTED belong to the durable repository TX. Reads for
    /// evaluation/delivery always fetch current settings, so no stale config
    /// cache or unbounded publication fanout is introduced.
    pub(crate) async fn save(
        &self,
        actor: &VerifiedOperationActor,
        input: NotificationSettingsUpdate,
    ) -> Result<NotificationSettingsView, OperationsSettingsError> {
        Self::authorize(actor)?;
        let permit = self
            .control
            .admit_command()
            .ok_or(OperationsSettingsError::StorageUnavailable)?;
        actor.mark_command_started();
        let service = self.clone();
        let actor = actor.clone();
        crate::service::admin::await_cancellation_safe(async move {
            let _permit = permit;
            let result = service.save_owned(&actor, input).await;
            if let Err(error) = &result {
                use cyder_domain::operation_audit::{OperationPhase, OperationResult};
                let category = match error {
                    OperationsSettingsError::Conflict => Some(OperationResult::Conflict),
                    OperationsSettingsError::InvalidInput
                    | OperationsSettingsError::SecretUnavailable { .. } => {
                        Some(OperationResult::InvalidInput)
                    }
                    OperationsSettingsError::StorageUnavailable => {
                        Some(OperationResult::StorageUnavailable)
                    }
                    _ => None,
                };
                if let Some(category) = category {
                    service
                        .audit
                        .record_command_failure(
                            &actor,
                            OperationKind::NotificationSettingsUpdate,
                            None,
                            OperationPhase::Failed,
                            category,
                        )
                        .await;
                }
            }
            result
        })
        .await
        .map_err(|_| OperationsSettingsError::Internal)?
    }
    fn prepare_secret(
        &self,
        field: NotificationSecretField,
        update: NotificationSecretUpdate,
        current: Option<&StoredSecretEnvelope>,
    ) -> Result<Option<StoredSecretEnvelope>, OperationsSettingsError> {
        let fail = || OperationsSettingsError::SecretUnavailable {
            field: field.as_str(),
        };
        match update {
            NotificationSecretUpdate::Clear {} => Ok(None),
            NotificationSecretUpdate::Keep {} => {
                if let Some(current) = current {
                    let encrypted = EncryptedSecret::from_stored_envelope(current.clone())
                        .map_err(|_| fail())?;
                    let plaintext = self
                        .crypto
                        .decrypt_current(SecretDomain::OperationsNotification(field), &encrypted)
                        .map_err(|_| fail())?;
                    validate_secret(field, plaintext.expose())?;
                }
                Ok(current.cloned())
            }
            NotificationSecretUpdate::Replace { value } => {
                validate_secret(field, value.0.expose())?;
                self.crypto
                    .encrypt_current(SecretDomain::OperationsNotification(field), &value.0)
                    .map(|encrypted| Some(encrypted.to_stored_envelope()))
                    .map_err(|_| fail())
            }
        }
    }
    async fn save_owned(
        &self,
        actor: &VerifiedOperationActor,
        input: NotificationSettingsUpdate,
    ) -> Result<NotificationSettingsView, OperationsSettingsError> {
        let current = OperationsRepository::settings(&self.database).await?;
        if current.settings.revision != input.expected_revision {
            return Err(OperationsSettingsError::Conflict);
        }
        let mut secrets = NotificationSecrets::default();
        for (field, update) in [
            (NotificationSecretField::WebhookUrl, input.webhook_url),
            (
                NotificationSecretField::WebhookSigningKey,
                input.webhook_signing_key,
            ),
            (NotificationSecretField::SmtpUsername, input.smtp_username),
            (NotificationSecretField::SmtpPassword, input.smtp_password),
        ] {
            secrets.set(
                field,
                self.prepare_secret(field, update, current.secrets.get(field))?,
            );
        }
        let smtp = input.smtp.map(|smtp| SmtpSettings {
            enabled: smtp.enabled,
            host: smtp.host,
            port: smtp.port,
            security: smtp.security,
            sender: smtp.sender,
            recipients: smtp.recipients,
            username_configured: secrets.smtp_username.is_some(),
            password_configured: secrets.smtp_password.is_some(),
        });
        let next_revision = input
            .expected_revision
            .next()
            .map_err(|_| OperationsSettingsError::InvalidInput)?;
        let settings = NotificationSettings {
            revision: input.expected_revision,
            webhook: WebhookSettings {
                enabled: input.webhook_enabled,
                endpoint_configured: secrets.webhook_url.is_some(),
                signing_key_configured: secrets.webhook_signing_key.is_some(),
            },
            smtp,
            rules: input.rules,
        };
        settings
            .validate()
            .map_err(|_| OperationsSettingsError::InvalidInput)?;
        if !cyder_domain::operations::preserves_retired_rules(
            &current.settings.rules,
            &settings.rules,
        ) {
            return Err(OperationsSettingsError::InvalidInput);
        }
        let candidate = StoredNotificationSettings {
            settings,
            secrets,
            updated_at_ms: chrono::Utc::now().timestamp_millis(),
        };
        candidate
            .validate()
            .map_err(|_| OperationsSettingsError::InvalidInput)?;
        let operation = self.audit.prepare(
            actor,
            OperationKind::NotificationSettingsUpdate,
            OperationTarget::NotificationSettings {},
            AuditSummary::NotificationSettings {
                webhook_enabled: candidate.settings.webhook.enabled,
                email_enabled: candidate.settings.smtp.as_ref().is_some_and(|s| s.enabled),
                secret_changed: candidate.secrets != current.secrets,
            },
            Some(next_revision.get()),
            OperationLinks::default(),
        )?;
        let audit = DatabaseMutationAudit::new(operation)
            .map_err(|_| OperationsSettingsError::StorageUnavailable)?;
        let saved = OperationsRepository::update_settings(
            &self.database,
            input.expected_revision,
            candidate,
            audit,
        )
        .await?;
        Ok(saved.into())
    }
}
