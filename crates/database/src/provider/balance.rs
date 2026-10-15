use std::collections::BTreeMap;

use cyder_domain::provider::balance::ProviderBalanceStrategy;

use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderBalanceCredentialTarget {
    pub credential_id: i64,
    pub description: Option<String>,
    pub key_mask: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderBalanceQueryTarget {
    pub provider_id: i64,
    pub provider_revision: i64,
    pub strategy: ProviderBalanceStrategy,
    pub credentials: Vec<ProviderBalanceCredentialTarget>,
}

type BalanceTargetRow = (i64, i64, DbChannelType, i64, Option<String>, String);

pub struct AvailableProviderBalanceCredential {
    pub stored: StoredProviderApiKey,
    pub use_proxy: bool,
}

pub struct ProviderBalanceQueryRepository;

impl ProviderBalanceQueryRepository {
    /// Return only Provider identities that can currently participate in a
    /// balance query, using the same eligibility query as batch execution.
    pub async fn list_available_provider_ids(database: &DatabaseRuntime) -> DbResult<Vec<i64>> {
        Ok(Self::list_targets(database)
            .await?
            .into_iter()
            .map(|target| target.provider_id)
            .collect())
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
                        let rows =
                            diesel_async::RunQueryDsl::load::<BalanceTargetRow>(
                                provider::table
                                    .inner_join(
                                        provider_version::table.on(provider_version::dsl::id
                                            .eq(provider::dsl::current_version_id)
                                            .and(
                                                provider_version::dsl::provider_id
                                                    .eq(provider::dsl::id),
                                            )),
                                    )
                                    .inner_join(provider_credential::table.on(
                                        provider_credential::dsl::provider_id.eq(provider::dsl::id),
                                    ))
                                    .filter(provider::dsl::deleted_at.is_null())
                                    .filter(provider_version::dsl::is_enabled.eq(true))
                                    .filter(provider_version::dsl::channel_type.eq_any(
                                        ProviderBalanceStrategy::ALL.map(|strategy| {
                                            DbChannelType::from(strategy.channel())
                                        }),
                                    ))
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
                                        provider_version::dsl::channel_type,
                                        provider_credential::dsl::id,
                                        provider_credential::dsl::description,
                                        diesel::dsl::sql::<diesel::sql_types::Text>(
                                            "provider_credential.key_mask",
                                        ),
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
                                ProviderBalanceStrategy,
                                Vec<ProviderBalanceCredentialTarget>,
                            ),
                        >::new();
                        for row in rows {
                            let strategy = ProviderBalanceStrategy::for_channel(row.2.into())
                                .ok_or_else(|| {
                                    PersistenceError::DatabaseFatal(Some(
                                        "Unregistered balance strategy projection".into(),
                                    ))
                                })?;
                            let entry = grouped
                                .entry(row.0)
                                .or_insert_with(|| (row.1, strategy, Vec::new()));
                            entry.2.push(ProviderBalanceCredentialTarget {
                                credential_id: row.3,
                                description: row.4,
                                key_mask: row.5,
                            });
                        }
                        Ok(grouped
                            .into_iter()
                            .map(
                                |(provider_id, (provider_revision, strategy, credentials))| {
                                    ProviderBalanceQueryTarget {
                                        provider_id,
                                        provider_revision,
                                        strategy,
                                        credentials,
                                    }
                                },
                            )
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
        strategy: ProviderBalanceStrategy,
    ) -> DbResult<Option<AvailableProviderBalanceCredential>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let result = diesel_async::RunQueryDsl::first::<(
                            StoredProviderApiKeyTuple,
                            DbChannelType,
                            i32,
                            String,
                        )>(
                            provider_credential::table
                                .inner_join(provider::table.on(
                                    provider::dsl::id.eq(provider_credential::dsl::provider_id),
                                ))
                                .inner_join(
                                    provider_version::table.on(provider_version::dsl::id
                                        .eq(provider::dsl::current_version_id)
                                        .and(
                                            provider_version::dsl::provider_id
                                                .eq(provider::dsl::id),
                                        )),
                                )
                                .filter(provider::dsl::id.eq(provider_id_value))
                                .filter(provider::dsl::deleted_at.is_null())
                                .filter(provider_version::dsl::is_enabled.eq(true))
                                .filter(
                                    provider_version::dsl::channel_type
                                        .eq(DbChannelType::from(strategy.channel())),
                                )
                                .filter(provider_credential::dsl::id.eq(credential_id))
                                .filter(provider_credential::dsl::deleted_at.is_null())
                                .filter(provider_credential::dsl::is_enabled.eq(true))
                                .select((
                                    stored_provider_key_columns!(),
                                    provider_version::dsl::channel_type,
                                    provider_version::dsl::config_structure_version,
                                    provider_version::dsl::config_json,
                                )),
                            &mut **conn,
                        )
                        .await;
                        let row = result.optional().map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to load Provider balance credential: {error}"
                            )))
                        })?;
                        row.map(|(stored, channel, version, json)| {
                            let version = u32::try_from(version).map_err(|_| {
                                PersistenceError::DatabaseFatal(Some(
                                    "Invalid current balance channel version".into(),
                                ))
                            })?;
                            let config = ChannelConfig::from_json(channel.into(), version, &json)
                                .map_err(|_| {
                                PersistenceError::DatabaseFatal(Some(
                                    "Invalid current balance channel config".into(),
                                ))
                            })?;
                            Ok(AvailableProviderBalanceCredential {
                                stored: stored_provider_api_key_from_tuple(stored),
                                use_proxy: config.use_proxy(),
                            })
                        })
                        .transpose()
                    })
                })
            })
            .await
    }
}
