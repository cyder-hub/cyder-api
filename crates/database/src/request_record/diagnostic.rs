use super::*;

struct LoadedRequestDiagnosticRows {
    record_context: RequestDiagnosticRecordContext,
    diagnostic: diagnostic_store::RequestDiagnosticRow,
}

impl RequestRecordRepository {
    async fn load_diagnostic_rows(
        database: &DatabaseRuntime,
        request_id: &str,
    ) -> DbResult<LoadedRequestDiagnosticRows> {
        let request_id = request_id.to_string();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(diagnostic_postgres_model, diagnostic_sqlite_model),
                        {
                            let query = request_record::table
                                .inner_join(request_record_detail::table)
                                .filter(request_record::dsl::request_id.eq(&request_id))
                                .select((
                                    request_record::dsl::record_id,
                                    request_record::dsl::downstream_protocol,
                                    request_record_detail::dsl::actual_response_mode,
                                    request_record::dsl::upstream_protocol,
                                    request_record_detail::dsl::upstream_http_status,
                                    request_record::dsl::terminal_stage,
                                ));
                            let (
                                request_record_id,
                                downstream_protocol,
                                actual_response_mode,
                                upstream_protocol,
                                upstream_http_status,
                                terminal_stage,
                            ) = diesel_async::RunQueryDsl::first::<(
                                i64,
                                DbDownstreamProtocol,
                                DbActualResponseMode,
                                DbNullableUpstreamProtocol,
                                Option<i32>,
                                DbExecutionStage,
                            )>(query, &mut **conn)
                            .await
                            .map_err(|error| match error {
                                diesel::result::Error::NotFound => PersistenceError::NotFound(
                                    Some(format!("RequestRecord {request_id} was not found")),
                                ),
                                other => PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to locate RequestRecord {request_id}: {other}"
                                ))),
                            })?;
                            let record_context = RequestDiagnosticRecordContext {
                                downstream_protocol: downstream_protocol.into(),
                                actual_response_mode: actual_response_mode.into(),
                                upstream_protocol: upstream_protocol.into(),
                                upstream_http_status,
                                terminal_stage: terminal_stage.into(),
                            };

                            let diagnostic = diesel_async::RunQueryDsl::first::<
                                RequestDiagnosticRowDb,
                            >(
                                request_diagnostic::table
                                    .filter(
                                        request_diagnostic::dsl::request_record_id
                                            .eq(request_record_id),
                                    )
                                    .select(RequestDiagnosticRowDb::as_select()),
                                &mut **conn,
                            )
                            .await
                            .map_err(|error| match error {
                                diesel::result::Error::NotFound => {
                                    PersistenceError::NotFound(Some(format!(
                                        "Request diagnostics for {request_id} were not recorded"
                                    )))
                                }
                                other => PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to read Diagnostic Timeline for {request_id}: {other}"
                                ))),
                            })?
                            .from_db();
                            Ok(LoadedRequestDiagnosticRows {
                                record_context,
                                diagnostic,
                            })
                        }
                    )
                })
            })
            .await
    }

    pub async fn get_diagnostics_by_request_id(
        database: &DatabaseRuntime,
        request_id: &str,
    ) -> DbResult<RequestDiagnosticTimeline> {
        let loaded = Self::load_diagnostic_rows(database, request_id).await?;
        RequestDiagnosticTimeline::try_from_row(
            request_id,
            loaded.record_context,
            &loaded.diagnostic,
        )
        .map_err(|error| {
            error!(
                "request Diagnostic Timeline decode failed: request_id={}, reason={}",
                request_id, error,
            );
            PersistenceError::InternalServerError(Some(
                "Request diagnostics are inconsistent".to_string(),
            ))
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn get_diagnostic_rows_for_test(
        database: &DatabaseRuntime,
        request_id: &str,
    ) -> DbResult<crate::test_support::TestRequestDiagnosticRows> {
        let loaded = Self::load_diagnostic_rows(database, request_id).await?;
        crate::test_support::TestRequestDiagnosticRows::try_from_terminal_store(
            loaded.diagnostic.into(),
        )
        .map_err(|error| {
            error!(
                "test Diagnostic Timeline projection failed: request_id={}, reason={}",
                request_id, error,
            );
            PersistenceError::InternalServerError(Some(
                "Request diagnostics are inconsistent".to_string(),
            ))
        })
    }
}
