use super::*;

impl ProviderApiKeyRepository {
    #[cfg(any(test, feature = "test-support"))]
    pub async fn insert(
        database: &DatabaseRuntime,
        new_key: &NewProviderApiKey,
    ) -> DbResult<ProviderCredentialSummary> {
        Self::insert_write(database, new_key, MutationAudit::HistoricalFixture).await
    }

    pub async fn insert_audited(
        database: &DatabaseRuntime,
        new_key: &NewProviderApiKey,
        audit: DatabaseMutationAudit,
    ) -> DbResult<ProviderCredentialSummary> {
        Self::insert_write(database, new_key, MutationAudit::Required(audit)).await
    }

    pub(crate) async fn insert_write(
        database: &DatabaseRuntime,
        new_key: &NewProviderApiKey,
        audit: MutationAudit,
    ) -> DbResult<ProviderCredentialSummary> {
        audit.require(
            OperationKind::ProviderCredentialCreate,
            OperationTarget::ProviderCredential {
                provider_id: new_key.provider_id,
                id: new_key.id,
            },
            None,
        )?;
        let new_key = new_key.clone();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let owner = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    provider::table
                                        .filter(provider::dsl::id.eq(new_key.provider_id))
                                        .filter(provider::dsl::deleted_at.is_null()),
                                )
                                .set(provider::dsl::id.eq(new_key.provider_id)),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            if owner != 1 {
                                return Err(PersistenceError::NotFound(Some(
                                    "live Provider credential owner not found".into(),
                                )));
                            }
                            use provider_credential as provider_api_key;
                            let query = diesel::insert_into(provider_api_key::table)
                                .values((
                                    provider_api_key::dsl::id.eq(new_key.id),
                                    provider_api_key::dsl::provider_id.eq(new_key.provider_id),
                                    provider_api_key::dsl::description.eq(new_key.description),
                                    provider_api_key::dsl::key_prefix.eq(new_key.key_prefix),
                                    provider_api_key::dsl::key_last4.eq(new_key.key_last4),
                                    provider_api_key::dsl::secret_ciphertext
                                        .eq(Some(new_key.encrypted_secret.ciphertext().to_vec())),
                                    provider_api_key::dsl::secret_nonce
                                        .eq(Some(new_key.encrypted_secret.nonce().to_vec())),
                                    provider_api_key::dsl::secret_format_version
                                        .eq(Some(new_key.encrypted_secret.format_version())),
                                    provider_api_key::dsl::secret_key_fingerprint.eq(Some(
                                        new_key.encrypted_secret.key_fingerprint().to_string(),
                                    )),
                                    provider_api_key::dsl::secret_hmac
                                        .eq(Some(new_key.secret_hmac)),
                                    provider_api_key::dsl::is_enabled.eq(new_key.is_enabled),
                                    provider_api_key::dsl::created_at.eq(new_key.created_at),
                                    provider_api_key::dsl::updated_at.eq(new_key.updated_at),
                                    provider_api_key::dsl::credential_form
                                        .eq(DbChannelCredentialForm::from(new_key.credential_form)),
                                ))
                                .returning((
                                    provider_api_key::dsl::id,
                                    provider_api_key::dsl::provider_id,
                                    provider_api_key::dsl::description,
                                    provider_api_key::dsl::key_prefix,
                                    provider_api_key::dsl::key_last4,
                                    provider_api_key::dsl::is_enabled,
                                    provider_api_key::dsl::created_at,
                                    provider_api_key::dsl::updated_at,
                                    provider_api_key::dsl::credential_form,
                                ));
                            let created = diesel_async::RunQueryDsl::get_result::<
                                ProviderApiKeySummaryTuple,
                            >(query, &mut *conn)
                            .await
                            .map(provider_api_key_summary_from_tuple)
                            .map_err(|error| map_provider_api_key_write_error("insert", error))?;
                            append_mutation_audit!(conn, audit);
                            Ok(created)
                        })
                        .await
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn update_metadata(
        database: &DatabaseRuntime,
        provider_id_value: i64,
        key_id: i64,
        update: &UpdateProviderApiKeyMetadata,
    ) -> DbResult<ProviderCredentialSummary> {
        Self::update_metadata_write(
            database,
            provider_id_value,
            key_id,
            update,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn update_metadata_audited(
        database: &DatabaseRuntime,
        provider_id_value: i64,
        key_id: i64,
        update: &UpdateProviderApiKeyMetadata,
        audit: DatabaseMutationAudit,
    ) -> DbResult<ProviderCredentialSummary> {
        Self::update_metadata_write(
            database,
            provider_id_value,
            key_id,
            update,
            MutationAudit::Required(audit),
        )
        .await
    }

    pub(crate) async fn update_metadata_write(
        database: &DatabaseRuntime,
        provider_id_value: i64,
        key_id: i64,
        update: &UpdateProviderApiKeyMetadata,
        audit: MutationAudit,
    ) -> DbResult<ProviderCredentialSummary> {
        audit.require(
            OperationKind::ProviderCredentialUpdate,
            OperationTarget::ProviderCredential {
                provider_id: provider_id_value,
                id: key_id,
            },
            None,
        )?;
        let current_time = Utc::now().timestamp_millis();
        let update = update.clone();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    provider_async_transaction!(connection as conn, {
                        use provider_credential as provider_api_key;
                        let query = diesel::update(
                            provider_api_key::table.filter(
                                provider_api_key::dsl::id
                                    .eq(key_id)
                                    .and(
                                        provider_api_key::dsl::provider_id.eq(provider_id_value),
                                    )
                                    .and(provider_api_key::dsl::deleted_at.is_null()),
                            ),
                        )
                        .set((
                            provider_api_key::dsl::description.eq(update.description),
                            provider_api_key::dsl::is_enabled.eq(update.is_enabled),
                            provider_api_key::dsl::updated_at.eq(current_time),
                        ))
                        .returning((
                            provider_api_key::dsl::id,
                            provider_api_key::dsl::provider_id,
                            provider_api_key::dsl::description,
                            provider_api_key::dsl::key_prefix,
                            provider_api_key::dsl::key_last4,
                            provider_api_key::dsl::is_enabled,
                            provider_api_key::dsl::created_at,
                            provider_api_key::dsl::updated_at,
                                provider_api_key::dsl::credential_form,
                        ));
                        let updated = diesel_async::RunQueryDsl::get_result::<ProviderApiKeySummaryTuple>(
                            query,
                            &mut *conn,
                        )
                        .await
                        .map(provider_api_key_summary_from_tuple)
                        .map_err(|error| match error {
                            diesel::result::Error::NotFound => PersistenceError::NotFound(Some(format!(
                                "Provider API key {key_id} not found for provider {provider_id_value}"
                            ))),
                            other => {
                                map_provider_api_key_write_error("update metadata for", other)
                            }
                        })?;
                        append_mutation_audit!(conn, audit);
                        Ok(updated)
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn soft_delete(
        database: &DatabaseRuntime,
        provider_id_value: i64,
        key_id: i64,
    ) -> DbResult<usize> {
        Self::soft_delete_write(
            database,
            provider_id_value,
            key_id,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn soft_delete_audited(
        database: &DatabaseRuntime,
        provider_id_value: i64,
        key_id: i64,
        audit: DatabaseMutationAudit,
    ) -> DbResult<usize> {
        Self::soft_delete_write(
            database,
            provider_id_value,
            key_id,
            MutationAudit::Required(audit),
        )
        .await
    }

    pub(crate) async fn soft_delete_write(
        database: &DatabaseRuntime,
        provider_id_value: i64,
        key_id: i64,
        audit: MutationAudit,
    ) -> DbResult<usize> {
        audit.require(
            OperationKind::ProviderCredentialDelete,
            OperationTarget::ProviderCredential {
                provider_id: provider_id_value,
                id: key_id,
            },
            None,
        )?;
        let current_time = Utc::now().timestamp_millis();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    provider_async_transaction!(connection as conn, {
                        use provider_credential as provider_api_key;
                        let query = diesel::update(
                            provider_api_key::table.filter(
                                provider_api_key::dsl::id
                                    .eq(key_id)
                                    .and(provider_api_key::dsl::provider_id.eq(provider_id_value))
                                    .and(provider_api_key::dsl::deleted_at.is_null()),
                            ),
                        )
                        .set((
                            provider_api_key::dsl::deleted_at.eq(Some(current_time)),
                            provider_api_key::dsl::is_enabled.eq(false),
                            provider_api_key::dsl::secret_ciphertext.eq(Option::<Vec<u8>>::None),
                            provider_api_key::dsl::secret_nonce.eq(Option::<Vec<u8>>::None),
                            provider_api_key::dsl::secret_format_version.eq(Option::<i32>::None),
                            provider_api_key::dsl::secret_key_fingerprint
                                .eq(Option::<String>::None),
                            provider_api_key::dsl::secret_hmac.eq(Option::<String>::None),
                            provider_api_key::dsl::updated_at.eq(current_time),
                        ));
                        let changed = diesel_async::RunQueryDsl::execute(query, &mut *conn)
                            .await
                            .map_err(|error| map_provider_api_key_write_error("delete", error))?;
                        if changed != 0 {
                            append_mutation_audit!(conn, audit);
                        }
                        Ok(changed)
                    })
                })
            })
            .await
    }

    pub async fn get_summary_by_id(
        database: &DatabaseRuntime,
        provider_id_value: i64,
        key_id: i64,
    ) -> DbResult<ProviderCredentialSummary> {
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
                            .select((
                                provider_api_key::dsl::id,
                                provider_api_key::dsl::provider_id,
                                provider_api_key::dsl::description,
                                provider_api_key::dsl::key_prefix,
                                provider_api_key::dsl::key_last4,
                                provider_api_key::dsl::is_enabled,
                                provider_api_key::dsl::created_at,
                                provider_api_key::dsl::updated_at,
                                provider_api_key::dsl::credential_form,
                            ));
                        diesel_async::RunQueryDsl::first::<ProviderApiKeySummaryTuple>(
                            query,
                            &mut **conn,
                        )
                        .await
                        .map(provider_api_key_summary_from_tuple)
                        .map_err(|error| match error {
                            diesel::result::Error::NotFound => PersistenceError::NotFound(Some(format!(
                                "Provider API key {key_id} not found for provider {provider_id_value}"
                            ))),
                            other => PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to load provider API key summary: {other}"
                            ))),
                        })
                    })
                })
            })
            .await
    }

    pub async fn list_summaries_by_provider_id(
        database: &DatabaseRuntime,
        provider_id_value: i64,
    ) -> DbResult<Vec<ProviderCredentialSummary>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use provider_credential as provider_api_key;
                        let query = provider_api_key::table
                            .filter(
                                provider_api_key::dsl::provider_id
                                    .eq(provider_id_value)
                                    .and(provider_api_key::dsl::deleted_at.is_null()),
                            )
                            .order(provider_api_key::dsl::created_at.desc())
                            .select((
                                provider_api_key::dsl::id,
                                provider_api_key::dsl::provider_id,
                                provider_api_key::dsl::description,
                                provider_api_key::dsl::key_prefix,
                                provider_api_key::dsl::key_last4,
                                provider_api_key::dsl::is_enabled,
                                provider_api_key::dsl::created_at,
                                provider_api_key::dsl::updated_at,
                                provider_api_key::dsl::credential_form,
                            ));
                        diesel_async::RunQueryDsl::load::<ProviderApiKeySummaryTuple>(
                            query,
                            &mut **conn,
                        )
                        .await
                        .map(|rows| {
                            rows.into_iter()
                                .map(provider_api_key_summary_from_tuple)
                                .collect()
                        })
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to list provider API key summaries: {error}"
                            )))
                        })
                    })
                })
            })
            .await
    }

    pub async fn list_all_summaries(
        database: &DatabaseRuntime,
    ) -> DbResult<Vec<ProviderCredentialSummary>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use provider_credential as provider_api_key;
                        let query = provider_api_key::table
                            .filter(provider_api_key::dsl::deleted_at.is_null())
                            .order(provider_api_key::dsl::created_at.desc())
                            .select((
                                provider_api_key::dsl::id,
                                provider_api_key::dsl::provider_id,
                                provider_api_key::dsl::description,
                                provider_api_key::dsl::key_prefix,
                                provider_api_key::dsl::key_last4,
                                provider_api_key::dsl::is_enabled,
                                provider_api_key::dsl::created_at,
                                provider_api_key::dsl::updated_at,
                                provider_api_key::dsl::credential_form,
                            ));
                        let rows = diesel_async::RunQueryDsl::load::<ProviderApiKeySummaryTuple>(
                            query,
                            &mut **conn,
                        )
                        .await
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to list provider API key summaries: {error}"
                            )))
                        })?;
                        Ok(rows
                            .into_iter()
                            .map(provider_api_key_summary_from_tuple)
                            .collect())
                    })
                })
            })
            .await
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
                                provider_api_key::dsl::key_prefix,
                                provider_api_key::dsl::key_last4,
                                provider_api_key::dsl::secret_ciphertext,
                                provider_api_key::dsl::secret_nonce,
                                provider_api_key::dsl::secret_format_version,
                                provider_api_key::dsl::secret_key_fingerprint,
                                provider_api_key::dsl::secret_hmac,
                                provider_api_key::dsl::credential_form,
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
                                provider_api_key::dsl::key_prefix,
                                provider_api_key::dsl::key_last4,
                                provider_api_key::dsl::secret_ciphertext,
                                provider_api_key::dsl::secret_nonce,
                                provider_api_key::dsl::secret_format_version,
                                provider_api_key::dsl::secret_key_fingerprint,
                                provider_api_key::dsl::secret_hmac,
                                provider_api_key::dsl::credential_form,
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
