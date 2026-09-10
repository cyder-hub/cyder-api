use super::*;

impl RequestRecordRepository {
    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn get_artifacts_by_request_id(
        database: &DatabaseRuntime,
        request_id: &str,
    ) -> DbResult<Vec<PersistedRequestArtifactV4>> {
        Ok(Self::get_artifact_record_context(database, request_id)
            .await?
            .artifacts)
    }

    pub async fn get_artifact_record_context(
        database: &DatabaseRuntime,
        request_id: &str,
    ) -> DbResult<RequestArtifactRecordContext> {
        let request_id = request_id.to_string();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(artifact_postgres_model, artifact_sqlite_model),
                        {
                            let record_query = request_record::table
                                .inner_join(request_record_detail::table)
                                .filter(request_record::dsl::request_id.eq(&request_id))
                                .select((
                                    request_record::dsl::record_id,
                                    request_record::dsl::operation,
                                    request_record_detail::dsl::actual_response_mode,
                                    request_record_detail::dsl::downstream_http_status,
                                ));
                            let (
                                request_record_id,
                                operation,
                                actual_response_mode,
                                downstream_http_status,
                            ) = diesel_async::RunQueryDsl::first::<(
                                i64,
                                DbRequestOperation,
                                DbActualResponseMode,
                                Option<i32>,
                            )>(record_query, &mut **conn)
                            .await
                            .map_err(|error| match error {
                                diesel::result::Error::NotFound => PersistenceError::NotFound(
                                    Some(format!("RequestRecord {request_id} was not found")),
                                ),
                                other => PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to resolve request Artifact owner {request_id}: {other}"
                                ))),
                            })?;
                            let operation = operation.into();
                            let actual_response_mode = actual_response_mode.into();
                            let artifact_query = request_artifact::table
                                .filter(
                                    request_artifact::dsl::request_record_id.eq(request_record_id),
                                )
                                .order(request_artifact::dsl::artifact_kind.asc())
                                .select(RequestArtifactRowDb::as_select());
                            let mut artifacts = diesel_async::RunQueryDsl::load::<
                                RequestArtifactRowDb,
                            >(
                                artifact_query, &mut **conn
                            )
                            .await
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to read request Artifact metadata {request_id}: {error}"
                                )))
                            })?
                            .into_iter()
                            .map(|row| {
                                row.from_db()
                                    .try_into_persisted(request_id.clone())
                                    .map_err(|_| {
                                        PersistenceError::DatabaseFatal(Some(format!(
                                            "Request Artifact metadata {request_id} is invalid"
                                        )))
                                    })
                            })
                            .collect::<Result<Vec<_>, _>>()?;
                            artifacts.sort_by_key(|artifact| {
                                artifact.initial_manifest.artifact_kind().canonical_order()
                            });
                            Ok(RequestArtifactRecordContext {
                                operation,
                                actual_response_mode,
                                downstream_http_status,
                                artifacts,
                            })
                        }
                    )
                })
            })
            .await
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn get_artifact_by_request_and_kind(
        database: &DatabaseRuntime,
        request_id: &RequestRecordId,
        artifact_kind: ArtifactKindV4,
    ) -> DbResult<Option<PersistedRequestArtifactV4>> {
        let request_id = request_id.as_str().to_string();
        let artifacts = Self::get_artifacts_by_request_id(database, &request_id).await?;
        Ok(artifacts
            .into_iter()
            .find(|artifact| artifact.initial_manifest.artifact_kind() == artifact_kind))
    }

    pub async fn final_artifact_reference_exists(
        database: &DatabaseRuntime,
        request_id: &RequestRecordId,
        artifact_kind: ArtifactKindV4,
    ) -> DbResult<bool> {
        let request_id = request_id.as_str().to_string();
        database
            .run_db(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(artifact_postgres_model, artifact_sqlite_model),
                        {
                            let record_id = diesel_async::RunQueryDsl::first::<i64>(
                                request_record::table
                                    .filter(request_record::dsl::request_id.eq(&request_id))
                                    .select(request_record::dsl::record_id),
                                &mut **conn,
                            )
                            .await
                            .optional()
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to resolve request Artifact owner: {error}"
                                )))
                            })?;
                            let Some(record_id) = record_id else {
                                return Ok(false);
                            };
                            diesel_async::RunQueryDsl::first::<i64>(
                                request_artifact::table
                                    .filter(request_artifact::dsl::request_record_id.eq(record_id))
                                    .filter(
                                        request_artifact::dsl::artifact_kind
                                            .eq(artifact_kind.as_str()),
                                    )
                                    .filter(request_artifact::dsl::capture_outcome.eq_any([
                                        ArtifactCaptureOutcomeV4::Complete.as_str(),
                                        ArtifactCaptureOutcomeV4::Partial.as_str(),
                                    ]))
                                    .select(request_artifact::dsl::request_record_id),
                                &mut **conn,
                            )
                            .await
                            .optional()
                            .map(|value| value.is_some())
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to check request Artifact ownership: {error}"
                                )))
                            })
                        }
                    )
                })
            })
            .await
    }

    pub async fn transition_artifact_state(
        database: &DatabaseRuntime,
        request_id: &RequestRecordId,
        artifact_kind: ArtifactKindV4,
        expected_state: ArtifactObjectStateV4,
        next_state: ArtifactObjectStateV4,
        updated_at: i64,
    ) -> DbResult<bool> {
        if !expected_state.can_transition_to(next_state) || updated_at < 0 {
            return Err(PersistenceError::InternalServerError(Some(
                "Request Artifact lifecycle transition is invalid".to_string(),
            )));
        }
        let request_id = request_id.as_str().to_string();
        database
            .run_db(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let record_id = diesel_async::RunQueryDsl::first::<i64>(
                            request_record::table
                                .filter(request_record::dsl::request_id.eq(&request_id))
                                .select(request_record::dsl::record_id),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to resolve request Artifact lifecycle owner: {error}"
                            )))
                        })?;
                        let Some(record_id) = record_id else {
                            return Ok(false);
                        };
                        diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                request_artifact::table
                                    .filter(request_artifact::dsl::request_record_id.eq(record_id))
                                    .filter(
                                        request_artifact::dsl::artifact_kind
                                            .eq(artifact_kind.as_str()),
                                    )
                                    .filter(
                                        request_artifact::dsl::object_state
                                            .eq(expected_state.as_str()),
                                    )
                                    .filter(
                                        request_artifact::dsl::object_state_updated_at
                                            .le(updated_at),
                                    ),
                            )
                            .set((
                                request_artifact::dsl::object_state.eq(next_state.as_str()),
                                request_artifact::dsl::object_state_updated_at.eq(updated_at),
                            )),
                            &mut **conn,
                        )
                        .await
                        .map(|updated| updated == 1)
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to update request Artifact lifecycle: {error}"
                            )))
                        })
                    })
                })
            })
            .await
    }

    pub async fn verify_artifact_state(
        database: &DatabaseRuntime,
        request_id: &RequestRecordId,
        artifact_kind: ArtifactKindV4,
        expected_state: ArtifactObjectStateV4,
        verified_at: i64,
    ) -> DbResult<bool> {
        if !matches!(
            expected_state,
            ArtifactObjectStateV4::Present | ArtifactObjectStateV4::Missing
        ) || verified_at < 0
        {
            return Err(PersistenceError::InternalServerError(Some(
                "Request Artifact verification transition is invalid".to_string(),
            )));
        }
        let request_id = request_id.as_str().to_string();
        database
            .run_db(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let record_id = diesel_async::RunQueryDsl::first::<i64>(
                            request_record::table
                                .filter(request_record::dsl::request_id.eq(&request_id))
                                .select(request_record::dsl::record_id),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to resolve request Artifact verification owner: {error}"
                            )))
                        })?;
                        let Some(record_id) = record_id else {
                            return Ok(false);
                        };
                        let target = request_artifact::table
                            .filter(request_artifact::dsl::request_record_id.eq(record_id))
                            .filter(request_artifact::dsl::artifact_kind.eq(artifact_kind.as_str()))
                            .filter(request_artifact::dsl::object_state.eq(expected_state.as_str()))
                            .filter(
                                request_artifact::dsl::last_verified_at
                                    .is_null()
                                    .or(request_artifact::dsl::last_verified_at.le(verified_at)),
                            );
                        let updated = if expected_state == ArtifactObjectStateV4::Missing {
                            diesel_async::RunQueryDsl::execute(
                                diesel::update(target.filter(
                                    request_artifact::dsl::object_state_updated_at.le(verified_at),
                                ))
                                .set((
                                    request_artifact::dsl::object_state
                                        .eq(ArtifactObjectStateV4::Present.as_str()),
                                    request_artifact::dsl::object_state_updated_at.eq(verified_at),
                                    request_artifact::dsl::last_verified_at.eq(Some(verified_at)),
                                )),
                                &mut **conn,
                            )
                            .await
                        } else {
                            diesel_async::RunQueryDsl::execute(
                                diesel::update(target).set(
                                    request_artifact::dsl::last_verified_at.eq(Some(verified_at)),
                                ),
                                &mut **conn,
                            )
                            .await
                        };
                        updated.map(|updated| updated == 1).map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to verify request Artifact lifecycle: {error}"
                            )))
                        })
                    })
                })
            })
            .await
    }

    pub async fn list_present_artifacts(
        database: &DatabaseRuntime,
        cursor: Option<ArtifactLifecycleCursor>,
        limit: usize,
    ) -> DbResult<Vec<ArtifactLifecycleRecord>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let limit = i64::try_from(limit).map_err(|_| {
            PersistenceError::InternalServerError(Some(
                "Request Artifact lifecycle batch is too large".to_string(),
            ))
        })?;
        database
            .run_db(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(artifact_postgres_model, artifact_sqlite_model),
                        {
                            let mut query = request_artifact::table
                                .filter(
                                    request_artifact::dsl::object_state
                                        .eq(ArtifactObjectStateV4::Present.as_str()),
                                )
                                .order((
                                    request_artifact::dsl::request_record_id.asc(),
                                    request_artifact::dsl::artifact_kind.asc(),
                                ))
                                .into_boxed();
                            if let Some(cursor) = cursor {
                                query = query.filter(
                                    request_artifact::dsl::request_record_id
                                        .gt(cursor.request_record_id)
                                        .or(request_artifact::dsl::request_record_id
                                            .eq(cursor.request_record_id)
                                            .and(
                                                request_artifact::dsl::artifact_kind
                                                    .gt(cursor.artifact_kind.as_str()),
                                            )),
                                );
                            }
                            let rows = diesel_async::RunQueryDsl::load::<RequestArtifactRowDb>(
                                query.limit(limit).select(RequestArtifactRowDb::as_select()),
                                &mut **conn,
                            )
                            .await
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to list request Artifact lifecycle rows: {error}"
                                )))
                            })?
                            .into_iter()
                            .map(RequestArtifactRowDb::from_db)
                            .collect::<Vec<_>>();
                            if rows.is_empty() {
                                return Ok(Vec::new());
                            }
                            let record_ids = rows
                                .iter()
                                .map(|row| row.request_record_id)
                                .collect::<BTreeSet<_>>();
                            let request_ids = diesel_async::RunQueryDsl::load::<(i64, String)>(
                                request_record::table
                                    .filter(request_record::dsl::record_id.eq_any(record_ids))
                                    .select((
                                        request_record::dsl::record_id,
                                        request_record::dsl::request_id,
                                    )),
                                &mut **conn,
                            )
                                .await
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to batch-resolve request Artifact lifecycle identities: {error}"
                                    )))
                                })?
                                .into_iter()
                                .collect::<BTreeMap<_, _>>();
                            let mut result = Vec::with_capacity(rows.len());
                            for row in rows {
                                let request_id = request_ids
                                    .get(&row.request_record_id)
                                    .cloned()
                                    .ok_or_else(|| {
                                        PersistenceError::DatabaseFatal(Some(
                                            "Request Artifact lifecycle owner is missing".to_string(),
                                        ))
                                    })?;
                                let request_id =
                                    RequestRecordId::parse(request_id).map_err(|_| {
                                        PersistenceError::DatabaseFatal(Some(
                                            "Request Artifact lifecycle identity is invalid"
                                                .to_string(),
                                        ))
                                    })?;
                                let artifact = row
                                    .try_into_persisted(request_id.as_str().to_string())
                                    .map_err(|_| {
                                        PersistenceError::DatabaseFatal(Some(
                                            "Request Artifact lifecycle metadata is invalid"
                                                .to_string(),
                                        ))
                                    })?;
                                result.push(ArtifactLifecycleRecord {
                                    request_id,
                                    artifact,
                                });
                            }
                            Ok(result)
                        }
                    )
                })
            })
            .await
    }

    pub async fn artifact_backend_mismatch_exists(
        database: &DatabaseRuntime,
        selected_backend: ArtifactStorageBackendV4,
    ) -> DbResult<bool> {
        let selected_backend = selected_backend.as_str().to_string();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::first::<i64>(
                            request_artifact::table
                                .filter(request_artifact::dsl::storage_backend.is_not_null())
                                .filter(
                                    request_artifact::dsl::storage_backend
                                        .ne(Some(selected_backend)),
                                )
                                .select(request_artifact::dsl::request_record_id),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map(|row| row.is_some())
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to validate request Artifact backend consistency: {error}"
                            )))
                        })
                    })
                })
            })
            .await
    }
}
