use super::*;

impl ProviderApiKeyRepository {
    #[cfg(any(test, feature = "test-support"))]
    pub async fn insert(
        database: &DatabaseRuntime,
        input: &NewProviderApiKey,
    ) -> Result<ProviderCredentialSummary, ProviderCredentialRepositoryError> {
        ProviderCredentialRepository::create(database, input).await
    }
    pub async fn insert_audited(
        database: &DatabaseRuntime,
        input: &NewProviderApiKey,
        audit: DatabaseMutationAudit,
    ) -> Result<ProviderCredentialSummary, ProviderCredentialRepositoryError> {
        ProviderCredentialRepository::create_audited(database, input, audit).await
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn update_metadata(
        database: &DatabaseRuntime,
        provider_id: i64,
        id: i64,
        input: &UpdateProviderApiKeyMetadata,
    ) -> Result<ProviderCredentialSummary, ProviderCredentialRepositoryError> {
        ProviderCredentialRepository::update(database, provider_id, id, input).await
    }
    pub async fn update_metadata_audited(
        database: &DatabaseRuntime,
        provider_id: i64,
        id: i64,
        input: &UpdateProviderApiKeyMetadata,
        audit: DatabaseMutationAudit,
    ) -> Result<ProviderCredentialSummary, ProviderCredentialRepositoryError> {
        ProviderCredentialRepository::update_audited(database, provider_id, id, input, audit).await
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn soft_delete(
        database: &DatabaseRuntime,
        provider_id: i64,
        id: i64,
        expected_revision: i64,
    ) -> Result<ProviderCredentialSummary, ProviderCredentialRepositoryError> {
        ProviderCredentialRepository::delete(database, provider_id, id, expected_revision).await
    }
    pub async fn soft_delete_audited(
        database: &DatabaseRuntime,
        provider_id: i64,
        id: i64,
        expected_revision: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<ProviderCredentialSummary, ProviderCredentialRepositoryError> {
        ProviderCredentialRepository::delete_audited(
            database,
            provider_id,
            id,
            expected_revision,
            audit,
        )
        .await
    }
    pub async fn get_summary_by_id(
        database: &DatabaseRuntime,
        provider_id: i64,
        id: i64,
    ) -> DbResult<ProviderCredentialSummary> {
        ProviderCredentialRepository::get(database, provider_id, id)
            .await
            .map_err(map_credential_read_error)
    }
    pub async fn get_historical_summary_by_id(
        database: &DatabaseRuntime,
        provider_id: i64,
        id: i64,
    ) -> DbResult<ProviderCredentialSummary> {
        ProviderCredentialRepository::get_historical(database, provider_id, id)
            .await
            .map_err(map_credential_read_error)
    }
    pub async fn list_summaries_by_provider_id(
        database: &DatabaseRuntime,
        provider_id: i64,
    ) -> DbResult<Vec<ProviderCredentialSummary>> {
        ProviderCredentialRepository::list(database, provider_id)
            .await
            .map_err(map_credential_read_error)
    }
    pub async fn list_all_summaries(
        database: &DatabaseRuntime,
    ) -> DbResult<Vec<ProviderCredentialSummary>> {
        ProviderCredentialRepository::list_all(database)
            .await
            .map_err(map_credential_read_error)
    }
    pub async fn get_stored_by_id(
        database: &DatabaseRuntime,
        provider_id_value: i64,
        key_id: i64,
    ) -> DbResult<StoredProviderApiKey> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use provider_credential as provider_api_key;
                        let query = provider_api_key::table
                            .filter(
                                provider_api_key::dsl::id
                                    .eq(key_id)
                                    .and(
                                        provider_api_key::dsl::provider_id.eq(provider_id_value),
                                    )
                                    .and(provider_api_key::dsl::deleted_at.is_null()),
                            )
                            .select(stored_provider_key_columns!());
                        diesel_async::RunQueryDsl::first::<StoredProviderApiKeyTuple>(
                            query,
                            &mut **conn,
                        )
                        .await
                        .map(stored_provider_api_key_from_tuple)
                        .map_err(|error| match error {
                            diesel::result::Error::NotFound => PersistenceError::NotFound(Some(format!(
                                "Provider API key {key_id} not found for provider {provider_id_value}"
                            ))),
                            other => PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to load provider API key secret: {other}"
                            ))),
                        })
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn set_secret_hmac_for_test(
        database: &DatabaseRuntime,
        provider_id_value: i64,
        key_id: i64,
        secret_hmac: String,
    ) -> DbResult<()> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use provider_credential as provider_api_key;
                        let query = diesel::update(provider_api_key::table.filter(
                            provider_api_key::dsl::id
                                .eq(key_id)
                                .and(provider_api_key::dsl::provider_id.eq(provider_id_value)),
                        ))
                        .set(provider_api_key::dsl::secret_hmac.eq(Some(secret_hmac)));
                        let updated = diesel_async::RunQueryDsl::execute(query, &mut **conn)
                            .await
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to update provider API key test HMAC: {error}"
                                )))
                            })?;
                        if updated == 1 {
                            Ok(())
                        } else {
                            Err(PersistenceError::NotFound(Some(format!(
                                "Provider API key {key_id} not found for provider {provider_id_value}"
                            ))))
                        }
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn corrupt_secret_ciphertext_for_test(
        database: &DatabaseRuntime,
        provider_id_value: i64,
        key_id: i64,
    ) -> DbResult<()> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use provider_credential as provider_api_key;
                        let query = diesel::update(provider_api_key::table.filter(
                            provider_api_key::dsl::id
                                .eq(key_id)
                                .and(provider_api_key::dsl::provider_id.eq(provider_id_value)),
                        ))
                        .set(
                            provider_api_key::dsl::secret_ciphertext
                                .eq(Some(vec![0_u8])),
                        );
                        let updated = diesel_async::RunQueryDsl::execute(query, &mut **conn)
                            .await
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to corrupt provider API key test ciphertext: {error}"
                                )))
                            })?;
                        if updated == 1 {
                            Ok(())
                        } else {
                            Err(PersistenceError::NotFound(Some(format!(
                                "Provider API key {key_id} not found for provider {provider_id_value}"
                            ))))
                        }
                    })
                })
            })
            .await
    }

    pub async fn list_selections_by_provider_id(
        database: &DatabaseRuntime,
        provider_id_value: i64,
    ) -> DbResult<Vec<ProviderApiKeySelection>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use provider_credential as provider_api_key;
                        let query = provider_api_key::table
                            .filter(
                                provider_api_key::dsl::provider_id
                                    .eq(provider_id_value)
                                    .and(provider_api_key::dsl::deleted_at.is_null())
                                    .and(provider_api_key::dsl::is_enabled.eq(true)),
                            )
                            .order((
                                provider_api_key::dsl::created_at.asc(),
                                provider_api_key::dsl::id.asc(),
                            ))
                            .select((
                                provider_api_key::dsl::id,
                                provider_api_key::dsl::provider_id,
                                diesel::dsl::sql::<diesel::sql_types::Text>(
                                    "provider_credential.key_mask",
                                ),
                                diesel::dsl::sql::<diesel::sql_types::BigInt>(
                                    "provider_credential.revision",
                                ),
                                provider_api_key::dsl::secret_ciphertext,
                                provider_api_key::dsl::secret_nonce,
                                provider_api_key::dsl::secret_format_version,
                                provider_api_key::dsl::secret_key_fingerprint,
                                provider_api_key::dsl::secret_hmac,
                                provider_api_key::dsl::credential_form,
                                provider_api_key::dsl::description,
                                provider_api_key::dsl::is_enabled,
                                provider_api_key::dsl::created_at,
                                provider_api_key::dsl::updated_at,
                            ));
                        let rows: Vec<ProviderApiKeySelectionTuple> =
                            diesel_async::RunQueryDsl::load(query, &mut **conn)
                                .await
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to list provider API key selections: {error}"
                                    )))
                                })?;

                        rows.into_iter()
                            .map(provider_api_key_selection_from_row)
                            .collect()
                    })
                })
            })
            .await
    }

    pub async fn list_all_selections(
        database: &DatabaseRuntime,
    ) -> DbResult<Vec<ProviderApiKeySelection>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use provider_credential as provider_api_key;
                        let query = provider_api_key::table
                            .filter(
                                provider_api_key::dsl::deleted_at
                                    .is_null()
                                    .and(provider_api_key::dsl::is_enabled.eq(true)),
                            )
                            .order((
                                provider_api_key::dsl::provider_id.asc(),
                                provider_api_key::dsl::created_at.asc(),
                                provider_api_key::dsl::id.asc(),
                            ))
                            .select((
                                provider_api_key::dsl::id,
                                provider_api_key::dsl::provider_id,
                                diesel::dsl::sql::<diesel::sql_types::Text>(
                                    "provider_credential.key_mask",
                                ),
                                diesel::dsl::sql::<diesel::sql_types::BigInt>(
                                    "provider_credential.revision",
                                ),
                                provider_api_key::dsl::secret_ciphertext,
                                provider_api_key::dsl::secret_nonce,
                                provider_api_key::dsl::secret_format_version,
                                provider_api_key::dsl::secret_key_fingerprint,
                                provider_api_key::dsl::secret_hmac,
                                provider_api_key::dsl::credential_form,
                                provider_api_key::dsl::description,
                                provider_api_key::dsl::is_enabled,
                                provider_api_key::dsl::created_at,
                                provider_api_key::dsl::updated_at,
                            ));
                        let rows: Vec<ProviderApiKeySelectionTuple> =
                            diesel_async::RunQueryDsl::load(query, &mut **conn)
                                .await
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to list provider API key selections: {error}"
                                    )))
                                })?;

                        rows.into_iter()
                            .map(provider_api_key_selection_from_row)
                            .collect()
                    })
                })
            })
            .await
    }
}

fn map_credential_read_error(error: ProviderCredentialRepositoryError) -> PersistenceError {
    match error {
        ProviderCredentialRepositoryError::Persistence(error) => error,
        other => PersistenceError::InternalServerError(Some(other.to_string())),
    }
}
