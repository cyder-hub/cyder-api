use std::collections::BTreeMap;

use cyder_domain::provider::balance::ProviderBalanceQueryConfig;

use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderBalanceCredentialTarget {
    pub credential_id: i64,
    pub description: Option<String>,
    pub key_prefix: String,
    pub key_last4: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderBalanceQueryTarget {
    pub provider_id: i64,
    pub provider_revision: i64,
    pub config: ProviderBalanceQueryConfig,
    pub credentials: Vec<ProviderBalanceCredentialTarget>,
}

type BalanceTargetRow = (i64, i64, String, i64, Option<String>, String, String);

pub struct ProviderBalanceQueryRepository;

impl ProviderBalanceQueryRepository {
    /// Return only Provider identities that can currently participate in a
    /// balance query. This keeps summary projection lightweight and avoids
    /// exposing configuration or Credential metadata to list callers.
    pub async fn list_available_provider_ids(database: &DatabaseRuntime) -> DbResult<Vec<i64>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::load::<i64>(
                            provider::table
                                .inner_join(provider_version::table.on(
                                    provider_version::dsl::id.eq(provider::dsl::current_version_id),
                                ))
                                .inner_join(provider_credential::table.on(
                                    provider_credential::dsl::provider_id.eq(provider::dsl::id),
                                ))
                                .filter(provider::dsl::deleted_at.is_null())
                                .filter(provider_version::dsl::is_enabled.eq(true))
                                .filter(provider::dsl::balance_query_config_json.is_not_null())
                                .filter(provider_credential::dsl::deleted_at.is_null())
                                .filter(provider_credential::dsl::is_enabled.eq(true))
                                .select(provider::dsl::id)
                                .distinct()
                                .order(provider::dsl::id.asc()),
                            &mut **conn,
                        )
                        .await
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to list available Provider balance queries: {error}"
                            )))
                        })
                    })
                })
            })
            .await
    }

    /// Load the complete eligible Provider/Credential target set in one SQL
    /// statement so the batch owns one coherent current-state snapshot.
    pub async fn list_targets(
        database: &DatabaseRuntime,
    ) -> DbResult<Vec<ProviderBalanceQueryTarget>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let rows = diesel_async::RunQueryDsl::load::<BalanceTargetRow>(
                            provider::table
                                .inner_join(provider_version::table.on(
                                    provider_version::dsl::id.eq(provider::dsl::current_version_id),
                                ))
                                .inner_join(provider_credential::table.on(
                                    provider_credential::dsl::provider_id.eq(provider::dsl::id),
                                ))
                                .filter(provider::dsl::deleted_at.is_null())
                                .filter(provider_version::dsl::is_enabled.eq(true))
                                .filter(provider::dsl::balance_query_config_json.is_not_null())
                                .filter(provider_credential::dsl::deleted_at.is_null())
                                .filter(provider_credential::dsl::is_enabled.eq(true))
                                .order((
                                    provider::dsl::id.asc(),
                                    provider_credential::dsl::created_at.asc(),
                                    provider_credential::dsl::id.asc(),
                                ))
                                .select((
                                    provider::dsl::id,
                                    provider::dsl::revision,
                                    provider::dsl::balance_query_config_json.assume_not_null(),
                                    provider_credential::dsl::id,
                                    provider_credential::dsl::description,
                                    provider_credential::dsl::key_prefix,
                                    provider_credential::dsl::key_last4,
                                )),
                            &mut **conn,
                        )
                        .await
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to list Provider balance query targets: {error}"
                            )))
                        })?;

                        let mut grouped = BTreeMap::<
                            i64,
                            (
                                i64,
                                ProviderBalanceQueryConfig,
                                Vec<ProviderBalanceCredentialTarget>,
                            ),
                        >::new();
                        for row in rows {
                            let config = deserialize_balance_query_config(Some(row.2))?
                                .expect("non-null balance config projection");
                            let entry = grouped
                                .entry(row.0)
                                .or_insert_with(|| (row.1, config, Vec::new()));
                            entry.2.push(ProviderBalanceCredentialTarget {
                                credential_id: row.3,
                                description: row.4,
                                key_prefix: row.5,
                                key_last4: row.6,
                            });
                        }
                        Ok(grouped
                            .into_iter()
                            .map(|(provider_id, (provider_revision, config, credentials))| {
                                ProviderBalanceQueryTarget {
                                    provider_id,
                                    provider_revision,
                                    config,
                                    credentials,
                                }
                            })
                            .collect())
                    })
                })
            })
            .await
    }

    /// Re-read only current lifecycle and encrypted credential material before
    /// a queued balance work item starts. A missing row means it became
    /// unavailable after the target snapshot and must not be sent upstream.
    pub async fn load_available_credential(
        database: &DatabaseRuntime,
        provider_id_value: i64,
        credential_id: i64,
    ) -> DbResult<Option<StoredProviderApiKey>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let result = diesel_async::RunQueryDsl::first::<StoredProviderApiKeyTuple>(
                            provider_credential::table
                                .inner_join(provider::table.on(
                                    provider::dsl::id.eq(provider_credential::dsl::provider_id),
                                ))
                                .inner_join(provider_version::table.on(
                                    provider_version::dsl::id.eq(provider::dsl::current_version_id),
                                ))
                                .filter(provider::dsl::id.eq(provider_id_value))
                                .filter(provider::dsl::deleted_at.is_null())
                                .filter(provider_version::dsl::is_enabled.eq(true))
                                .filter(provider_credential::dsl::id.eq(credential_id))
                                .filter(provider_credential::dsl::deleted_at.is_null())
                                .filter(provider_credential::dsl::is_enabled.eq(true))
                                .select(stored_provider_key_columns!()),
                            &mut **conn,
                        )
                        .await;
                        result
                            .optional()
                            .map(|row| row.map(stored_provider_api_key_from_tuple))
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to load Provider balance credential: {error}"
                                )))
                            })
                    })
                })
            })
            .await
    }
}
