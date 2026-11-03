//! Request-local current configuration and credential identity snapshots.
use diesel::sql_types::{BigInt, Bool, Integer, Nullable, Text};

use super::*;
use cyder_domain::provider::balance::AllowanceStrategy;

#[derive(Clone, Copy)]
pub enum AllowanceQueryScope {
    All,
    Provider(i64),
}

// Neither Debug nor Serialize: fingerprints and account identity stay server-side.
#[derive(Clone)]
pub struct AllowanceCredentialTarget {
    pub credential_id: i64,
    pub revision: i64,
    pub secret_hmac: Option<String>,
    pub description: Option<String>,
    pub key_mask: String,
}

#[derive(Clone)]
pub struct AllowanceQueryTarget {
    pub provider_id: i64,
    pub provider_revision: i64,
    pub provider_version_id: i64,
    pub is_enabled: bool,
    pub channel_config: ChannelConfig,
    pub credentials: Vec<AllowanceCredentialTarget>,
}

#[derive(QueryableByName)]
struct TargetRow {
    #[diesel(sql_type = BigInt)]
    provider_id: i64,
    #[diesel(sql_type = BigInt)]
    provider_revision: i64,
    #[diesel(sql_type = BigInt)]
    provider_version_id: i64,
    #[diesel(sql_type = Bool)]
    is_enabled: bool,
    #[diesel(sql_type = Text)]
    channel_type: DbChannelType,
    #[diesel(sql_type = Integer)]
    config_structure_version: i32,
    #[diesel(sql_type = Text)]
    config_json: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    credential_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    credential_revision: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    secret_hmac: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    description: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    key_mask: Option<String>,
}

pub struct AllowanceQueryRepository;

impl AllowanceQueryRepository {
    pub async fn list_targets(
        database: &DatabaseRuntime,
        scope: AllowanceQueryScope,
    ) -> DbResult<Vec<AllowanceQueryTarget>> {
        let provider_id = match scope {
            AllowanceQueryScope::All => None,
            AllowanceQueryScope::Provider(id) => Some(id),
        };
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, {
                let rows = diesel_async::RunQueryDsl::load::<TargetRow>(diesel::sql_query(
                    "SELECT p.id AS provider_id,p.revision AS provider_revision,v.id AS provider_version_id,v.is_enabled,v.channel_type,v.config_structure_version,v.config_json,c.id AS credential_id,c.revision AS credential_revision,c.secret_hmac,c.description,c.key_mask FROM provider p JOIN provider_version v ON v.id=p.current_version_id AND v.provider_id=p.id LEFT JOIN provider_credential c ON c.provider_id=p.id AND c.deleted_at IS NULL AND c.is_enabled=TRUE WHERE p.deleted_at IS NULL AND ($1 IS NULL OR p.id=$1) ORDER BY p.id,c.created_at,c.id"
                ).bind::<Nullable<BigInt>,_>(provider_id), &mut **conn).await
                    .map_err(|_| PersistenceError::DatabaseFatal(Some("Failed to load allowance query targets".into())))?;
                let mut targets = std::collections::BTreeMap::<i64,AllowanceQueryTarget>::new();
                for row in rows {
                    let target = match targets.entry(row.provider_id) {
                        std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                        std::collections::btree_map::Entry::Vacant(entry) => {
                            let version = u32::try_from(row.config_structure_version).map_err(|_| PersistenceError::DatabaseFatal(Some("Invalid allowance config version".into())))?;
                            let channel_config = ChannelConfig::from_json(row.channel_type.into(), version, &row.config_json).map_err(|_| PersistenceError::DatabaseFatal(Some("Invalid allowance channel config".into())))?;
                            entry.insert(AllowanceQueryTarget { provider_id: row.provider_id, provider_revision: row.provider_revision, provider_version_id: row.provider_version_id, is_enabled: row.is_enabled, channel_config, credentials: vec![] })
                        }
                    };
                    if let Some(credential_id) = row.credential_id {
                        target.credentials.push(AllowanceCredentialTarget { credential_id, revision: row.credential_revision.ok_or_else(|| PersistenceError::DatabaseFatal(Some("Missing allowance credential revision".into())))?, secret_hmac: row.secret_hmac, description: row.description, key_mask: row.key_mask.unwrap_or_default() });
                    }
                }
                Ok(targets.into_values().filter(|target| provider_id.is_some() || (target.is_enabled && !target.credentials.is_empty() && AllowanceStrategy::for_channel(target.channel_config.channel_type()).is_some())).collect())
            })
        })).await
    }
}
