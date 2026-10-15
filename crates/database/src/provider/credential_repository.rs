use super::*;
use cyder_domain::{
    operation_audit::AuditSummary,
    provider::{ProviderContractError, ProviderCredentialIdentity, ProviderCredentialMetadata},
};
use diesel::sql_types::{BigInt, Binary, Bool, Integer, Nullable, Text};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ProviderCredentialRepositoryError {
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error(transparent)]
    Contract(#[from] ProviderContractError),
    #[error("Provider credential revision changed before commit")]
    RevisionConflict {
        provider_id: i64,
        id: i64,
        expected_revision: i64,
        actual_revision: i64,
    },
}

impl From<diesel::result::Error> for ProviderCredentialRepositoryError {
    fn from(error: diesel::result::Error) -> Self {
        Self::Persistence(error.into())
    }
}

#[derive(Clone)]
pub struct NewProviderCredential {
    pub id: i64,
    pub provider_id: i64,
    pub credential_form: ChannelCredentialForm,
    pub description: Option<String>,
    pub key_mask: String,
    pub encrypted_secret: StoredSecretEnvelope,
    pub secret_hmac: String,
    pub is_enabled: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

impl std::fmt::Debug for NewProviderCredential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewProviderCredential")
            .field("id", &self.id)
            .field("provider_id", &self.provider_id)
            .field("credential_form", &self.credential_form)
            .field("key_mask", &self.key_mask)
            .field("secret_material", &"<redacted>")
            .finish()
    }
}

#[derive(Clone, Debug)]
pub struct UpdateProviderCredentialMetadata {
    pub expected_revision: i64,
    pub description: Option<String>,
    pub is_enabled: bool,
}

#[derive(QueryableByName)]
struct CredentialRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    provider_id: i64,
    #[diesel(sql_type = Text)]
    credential_form: DbChannelCredentialForm,
    #[diesel(sql_type = Nullable<Text>)]
    description: Option<String>,
    #[diesel(sql_type = Text)]
    key_mask: String,
    #[diesel(sql_type = BigInt)]
    revision: i64,
    #[diesel(sql_type = Bool)]
    is_enabled: bool,
    #[diesel(sql_type = Nullable<BigInt>)]
    deleted_at: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    secret_hmac: Option<String>,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
}

impl CredentialRow {
    fn identity(&self) -> ProviderCredentialIdentity {
        ProviderCredentialIdentity {
            id: self.id,
            provider_id: self.provider_id,
            credential_form: self.credential_form.clone().into(),
            key_mask: self.key_mask.clone(),
            revision: self.revision,
            description: self.description.clone(),
            is_enabled: self.is_enabled,
            deleted_at: self.deleted_at,
            secret_hmac: self.secret_hmac.clone(),
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
    fn metadata(self) -> ProviderCredentialMetadata {
        ProviderCredentialMetadata {
            id: self.id,
            provider_id: self.provider_id,
            credential_form: self.credential_form.into(),
            description: self.description,
            key_mask: self.key_mask,
            revision: self.revision,
            is_enabled: self.is_enabled,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

const COLUMNS: &str = "id,provider_id,credential_form,description,key_mask,revision,is_enabled,deleted_at,secret_hmac,created_at,updated_at";

pub struct ProviderCredentialRepository;
impl ProviderCredentialRepository {
    #[cfg(any(test, feature = "test-support"))]
    pub async fn create(
        database: &DatabaseRuntime,
        input: &NewProviderCredential,
    ) -> Result<ProviderCredentialMetadata, ProviderCredentialRepositoryError> {
        Self::create_write(database, input, MutationAudit::HistoricalFixture).await
    }
    pub async fn create_audited(
        database: &DatabaseRuntime,
        input: &NewProviderCredential,
        audit: DatabaseMutationAudit,
    ) -> Result<ProviderCredentialMetadata, ProviderCredentialRepositoryError> {
        Self::create_write(database, input, MutationAudit::Required(audit)).await
    }
    async fn create_write(
        database: &DatabaseRuntime,
        input: &NewProviderCredential,
        audit: MutationAudit,
    ) -> Result<ProviderCredentialMetadata, ProviderCredentialRepositoryError> {
        if input.id <= 0
            || input.provider_id <= 0
            || input.key_mask.is_empty()
            || input.key_mask.chars().count() > 128
            || input.updated_at < input.created_at
        {
            return Err(ProviderContractError::InvalidValue.into());
        }
        let state = ProviderCredentialIdentity {
            id: input.id,
            provider_id: input.provider_id,
            credential_form: input.credential_form,
            key_mask: input.key_mask.clone(),
            revision: 1,
            description: input.description.clone(),
            is_enabled: input.is_enabled,
            deleted_at: None,
            secret_hmac: Some(input.secret_hmac.clone()),
            created_at: input.created_at,
            updated_at: input.updated_at,
        };
        // Apply the domain's description validation before any database mutation.
        ProviderCredentialIdentity::validate_description(input.description.as_deref())?;
        audit.require(
            OperationKind::ProviderCredentialCreate,
            OperationTarget::ProviderCredential {
                provider_id: input.provider_id,
                id: input.id,
            },
            Some(1),
        )?;
        audit.require_summary(&credential_summary(input.is_enabled))?;
        let input = input.clone();
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            provider_async_transaction!(connection as conn, no_models, {
                let owner = diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE provider SET revision=revision WHERE id=$1 AND deleted_at IS NULL").bind::<BigInt,_>(input.provider_id), &mut *conn).await?;
                if owner != 1 { return Err(PersistenceError::NotFound(Some("live Provider credential owner not found".into())).into()); }
                #[derive(QueryableByName)]
                struct ChannelRow { #[diesel(sql_type = Text)] channel_type: DbChannelType }
                let channel = diesel_async::RunQueryDsl::get_result::<ChannelRow>(diesel::sql_query("SELECT v.channel_type FROM provider p JOIN provider_version v ON v.id=p.current_version_id AND v.provider_id=p.id WHERE p.id=$1 AND p.deleted_at IS NULL").bind::<BigInt,_>(input.provider_id), &mut *conn).await?;
                state.validate_channel_applicability(channel.channel_type.into()).map_err(|_| ProviderContractError::InvalidValue)?;
                let row = diesel_async::RunQueryDsl::get_result::<CredentialRow>(diesel::sql_query(format!("INSERT INTO provider_credential(id,provider_id,credential_form,description,key_mask,revision,is_enabled,created_at,updated_at,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,secret_hmac) VALUES($1,$2,$3,$4,$5,1,$6,$7,$8,$9,$10,$11,$12,$13) RETURNING {COLUMNS}"))
                    .bind::<BigInt,_>(input.id).bind::<BigInt,_>(input.provider_id)
                    .bind::<Text,_>(DbChannelCredentialForm::from(input.credential_form))
                    .bind::<Nullable<Text>,_>(input.description).bind::<Text,_>(input.key_mask)
                    .bind::<Bool,_>(input.is_enabled).bind::<BigInt,_>(input.created_at).bind::<BigInt,_>(input.updated_at)
                    .bind::<Binary,_>(input.encrypted_secret.ciphertext().to_vec()).bind::<Binary,_>(input.encrypted_secret.nonce().to_vec())
                    .bind::<Integer,_>(input.encrypted_secret.format_version()).bind::<Text,_>(input.encrypted_secret.key_fingerprint())
                    .bind::<Text,_>(input.secret_hmac), &mut *conn).await.map_err(|error| map_provider_api_key_write_error("insert", error))?;
                append_mutation_audit!(conn, audit);
                Ok(row.metadata())
            })
        })).await
    }

    /// Historical references may read a deleted row's mask; management uses `get`.
    pub async fn get_historical(
        database: &DatabaseRuntime,
        provider_id: i64,
        id: i64,
    ) -> Result<ProviderCredentialMetadata, ProviderCredentialRepositoryError> {
        Self::get_inner(database, provider_id, id, false).await
    }
    pub async fn get(
        database: &DatabaseRuntime,
        provider_id: i64,
        id: i64,
    ) -> Result<ProviderCredentialMetadata, ProviderCredentialRepositoryError> {
        Self::get_inner(database, provider_id, id, true).await
    }
    async fn get_inner(
        database: &DatabaseRuntime,
        provider_id: i64,
        id: i64,
        live: bool,
    ) -> Result<ProviderCredentialMetadata, ProviderCredentialRepositoryError> {
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, {
                let suffix = if live { " AND deleted_at IS NULL" } else { "" };
                diesel_async::RunQueryDsl::get_result::<CredentialRow>(diesel::sql_query(format!("SELECT {COLUMNS} FROM provider_credential WHERE id=$1 AND provider_id=$2{suffix}"))
                    .bind::<BigInt,_>(id).bind::<BigInt,_>(provider_id), &mut **conn).await
                    .map(CredentialRow::metadata).map_err(|error| match error {
                        diesel::result::Error::NotFound => PersistenceError::NotFound(Some("Provider credential not found".into())).into(),
                        other => ProviderCredentialRepositoryError::from(other),
                    })
            })
        })).await
    }
    pub async fn list(
        database: &DatabaseRuntime,
        provider_id: i64,
    ) -> Result<Vec<ProviderCredentialMetadata>, ProviderCredentialRepositoryError> {
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, {
                Ok(diesel_async::RunQueryDsl::load::<CredentialRow>(diesel::sql_query(format!("SELECT {COLUMNS} FROM provider_credential WHERE provider_id=$1 AND deleted_at IS NULL ORDER BY created_at DESC,id DESC"))
                    .bind::<BigInt,_>(provider_id), &mut **conn).await?.into_iter().map(CredentialRow::metadata).collect())
            })
        })).await
    }

    pub async fn list_all(
        database: &DatabaseRuntime,
    ) -> Result<Vec<ProviderCredentialMetadata>, ProviderCredentialRepositoryError> {
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, {
                Ok(diesel_async::RunQueryDsl::load::<CredentialRow>(diesel::sql_query(format!("SELECT {COLUMNS} FROM provider_credential WHERE deleted_at IS NULL ORDER BY created_at DESC,id DESC")), &mut **conn).await?.into_iter().map(CredentialRow::metadata).collect())
            })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn update(
        database: &DatabaseRuntime,
        provider_id: i64,
        id: i64,
        input: &UpdateProviderCredentialMetadata,
    ) -> Result<ProviderCredentialMetadata, ProviderCredentialRepositoryError> {
        Self::mutate(
            database,
            provider_id,
            id,
            input.expected_revision,
            Some(input.clone()),
            MutationAudit::HistoricalFixture,
        )
        .await
    }
    pub async fn update_audited(
        database: &DatabaseRuntime,
        provider_id: i64,
        id: i64,
        input: &UpdateProviderCredentialMetadata,
        audit: DatabaseMutationAudit,
    ) -> Result<ProviderCredentialMetadata, ProviderCredentialRepositoryError> {
        Self::mutate(
            database,
            provider_id,
            id,
            input.expected_revision,
            Some(input.clone()),
            MutationAudit::Required(audit),
        )
        .await
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn delete(
        database: &DatabaseRuntime,
        provider_id: i64,
        id: i64,
        expected_revision: i64,
    ) -> Result<ProviderCredentialMetadata, ProviderCredentialRepositoryError> {
        Self::mutate(
            database,
            provider_id,
            id,
            expected_revision,
            None,
            MutationAudit::HistoricalFixture,
        )
        .await
    }
    pub async fn delete_audited(
        database: &DatabaseRuntime,
        provider_id: i64,
        id: i64,
        expected_revision: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<ProviderCredentialMetadata, ProviderCredentialRepositoryError> {
        Self::mutate(
            database,
            provider_id,
            id,
            expected_revision,
            None,
            MutationAudit::Required(audit),
        )
        .await
    }
    async fn mutate(
        database: &DatabaseRuntime,
        provider_id: i64,
        id: i64,
        expected_revision: i64,
        update: Option<UpdateProviderCredentialMetadata>,
        audit: MutationAudit,
    ) -> Result<ProviderCredentialMetadata, ProviderCredentialRepositoryError> {
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            provider_async_transaction!(connection as conn, no_models, {
                // A write lock also linearizes no-op reads against concurrent writers.
                let locked = diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE provider_credential SET revision=revision WHERE id=$1 AND provider_id=$2 AND deleted_at IS NULL AND revision=$3")
                    .bind::<BigInt,_>(id).bind::<BigInt,_>(provider_id).bind::<BigInt,_>(expected_revision), &mut *conn).await?;
                let row = diesel_async::RunQueryDsl::get_result::<CredentialRow>(diesel::sql_query(format!("SELECT {COLUMNS} FROM provider_credential WHERE id=$1 AND provider_id=$2"))
                    .bind::<BigInt,_>(id).bind::<BigInt,_>(provider_id), &mut *conn).await.map_err(|error| match error {
                        diesel::result::Error::NotFound => PersistenceError::NotFound(Some("live Provider credential not found".into())),
                        other => PersistenceError::from(other),
                    })?;
                if locked != 1 {
                    if row.revision != expected_revision {
                        return Err(ProviderCredentialRepositoryError::RevisionConflict { provider_id, id, expected_revision, actual_revision: row.revision });
                    }
                    return Err(PersistenceError::NotFound(Some("live Provider credential not found".into())).into());
                }
                let state = row.identity();
                let now = Utc::now().timestamp_millis();
                let (next, kind) = if let Some(input) = update {
                    let planned = state.plan_metadata_update(expected_revision, input.description, input.is_enabled, now)?;
                    let revision = planned.as_ref().map_or(state.revision, |next| next.revision);
                    audit.require(OperationKind::ProviderCredentialUpdate, OperationTarget::ProviderCredential { provider_id, id }, Some(revision))?;
                    let Some(next) = planned else { return Ok(row.metadata()); };
                    (next, OperationKind::ProviderCredentialUpdate)
                } else {
                    let next = state.plan_delete(expected_revision, now)?;
                    (next, OperationKind::ProviderCredentialDelete)
                };
                audit.require(kind, OperationTarget::ProviderCredential { provider_id, id }, Some(next.revision))?;
                audit.require_summary(&credential_summary(next.is_enabled))?;
                let sql = if next.deleted_at.is_some() {
                    format!("UPDATE provider_credential SET description=$1,is_enabled=$2,revision=$3,updated_at=$4,deleted_at=$4,secret_ciphertext=NULL,secret_nonce=NULL,secret_format_version=NULL,secret_key_fingerprint=NULL,secret_hmac=NULL WHERE id=$5 AND provider_id=$6 AND revision=$7 AND deleted_at IS NULL RETURNING {COLUMNS}")
                } else {
                    format!("UPDATE provider_credential SET description=$1,is_enabled=$2,revision=$3,updated_at=$4 WHERE id=$5 AND provider_id=$6 AND revision=$7 AND deleted_at IS NULL RETURNING {COLUMNS}")
                };
                let result = diesel_async::RunQueryDsl::get_result::<CredentialRow>(diesel::sql_query(sql)
                    .bind::<Nullable<Text>,_>(next.description).bind::<Bool,_>(next.is_enabled)
                    .bind::<BigInt,_>(next.revision).bind::<BigInt,_>(next.updated_at)
                    .bind::<BigInt,_>(id).bind::<BigInt,_>(provider_id).bind::<BigInt,_>(expected_revision), &mut *conn).await?;
                append_mutation_audit!(conn, audit);
                Ok(result.metadata())
            })
        })).await
    }
}

fn credential_summary(is_enabled: bool) -> AuditSummary {
    AuditSummary::ProviderConfig {
        is_enabled: Some(is_enabled),
        channel: None,
        credential_changed: true,
        name_changed: false,
        config_changed: false,
    }
}
