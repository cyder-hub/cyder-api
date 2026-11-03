use super::*;

pub struct AvailableProviderBalanceCredential {
    pub stored: StoredProviderApiKey,
    pub use_proxy: bool,
    pub channel_config: ChannelConfig,
    pub provider_revision: i64,
    pub provider_version_id: i64,
}

pub struct ProviderBalanceQueryRepository;
impl ProviderBalanceQueryRepository {
    pub async fn list_available_provider_ids(database: &DatabaseRuntime) -> DbResult<Vec<i64>> {
        Ok(Self::list_targets(database)
            .await?
            .into_iter()
            .map(|target| target.provider_id)
            .collect())
    }
    pub async fn list_targets(database: &DatabaseRuntime) -> DbResult<Vec<AllowanceQueryTarget>> {
        AllowanceQueryRepository::list_targets(database, AllowanceQueryScope::All).await
    }
    pub async fn load_current_credential(
        database: &DatabaseRuntime,
        provider_id_value: i64,
        credential_id: i64,
    ) -> DbResult<Option<AvailableProviderBalanceCredential>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let result = diesel_async::RunQueryDsl::first::<(
                            StoredProviderApiKeyTuple,
                            i64,
                            i64,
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
                                .filter(provider_credential::dsl::id.eq(credential_id))
                                .filter(provider_credential::dsl::deleted_at.is_null())
                                .filter(provider_credential::dsl::is_enabled.eq(true))
                                .select((
                                    stored_provider_key_columns!(),
                                    provider::dsl::revision,
                                    provider_version::dsl::id,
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
                        row.map(
                            |(
                                stored,
                                provider_revision,
                                provider_version_id,
                                channel,
                                version,
                                json,
                            )| {
                                let version = u32::try_from(version).map_err(|_| {
                                    PersistenceError::DatabaseFatal(Some(
                                        "Invalid current balance channel version".into(),
                                    ))
                                })?;
                                let config =
                                    ChannelConfig::from_json(channel.into(), version, &json)
                                        .map_err(|_| {
                                            PersistenceError::DatabaseFatal(Some(
                                                "Invalid current balance channel config".into(),
                                            ))
                                        })?;
                                if cyder_domain::provider::balance::AllowanceStrategy::for_channel(
                                    config.channel_type(),
                                )
                                .is_none()
                                {
                                    return Ok(None);
                                }
                                Ok(Some(AvailableProviderBalanceCredential {
                                    stored: stored_provider_api_key_from_tuple(stored),
                                    use_proxy: config.use_proxy(),
                                    channel_config: config,
                                    provider_revision,
                                    provider_version_id,
                                }))
                            },
                        )
                        .transpose()
                        .map(Option::flatten)
                    })
                })
            })
            .await
    }
}
