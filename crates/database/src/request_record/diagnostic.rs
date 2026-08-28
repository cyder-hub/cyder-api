use super::*;

struct LoadedRequestDiagnosticRows {
    record_context: RequestDiagnosticRecordContext,
    events: Vec<request_diagnostic::RequestDiagnosticEventRow>,
    sources: Vec<request_diagnostic::RequestDiagnosticSourceRow>,
    acls: Vec<request_diagnostic::RequestDiagnosticAclRow>,
    governance: Vec<request_diagnostic::RequestDiagnosticGovernanceRow>,
    usage: Vec<request_diagnostic::RequestDiagnosticUsageRow>,
    billing: Vec<request_diagnostic::RequestDiagnosticBillingRow>,
    provider_keys: Vec<request_diagnostic::RequestDiagnosticProviderKeyRow>,
    patch_evaluations: Vec<request_diagnostic::RequestDiagnosticPatchEvaluationRow>,
    patch_layers: Vec<request_diagnostic::RequestDiagnosticPatchLayerRow>,
    patch_rules: Vec<request_diagnostic::RequestDiagnosticPatchRuleRow>,
    patch_conflicts: Vec<request_diagnostic::RequestDiagnosticPatchConflictRow>,
    transform_segments: Vec<request_diagnostic::RequestDiagnosticTransformSegmentRow>,
    transform_issues: Vec<request_diagnostic::RequestDiagnosticTransformIssueRow>,
    truncations: Vec<request_diagnostic::RequestDiagnosticTruncationRow>,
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
                                .filter(request_record::dsl::request_id.eq(&request_id))
                                .select((
                                    request_record::dsl::downstream_protocol,
                                    request_record::dsl::actual_response_mode,
                                    request_record::dsl::upstream_protocol,
                                    request_record::dsl::upstream_http_status,
                                    request_record::dsl::terminal_stage,
                                ));
                            let record_context = diesel_async::RunQueryDsl::first::<(
                                DbDownstreamProtocol,
                                DbActualResponseMode,
                                DbNullableUpstreamProtocol,
                                Option<i32>,
                                DbExecutionStage,
                            )>(query, &mut **conn)
                            .await
                            .map(
                                |(
                                    downstream_protocol,
                                    actual_response_mode,
                                    upstream_protocol,
                                    upstream_http_status,
                                    terminal_stage,
                                )| RequestDiagnosticRecordContext {
                                    downstream_protocol: downstream_protocol.into(),
                                    actual_response_mode: actual_response_mode.into(),
                                    upstream_protocol: upstream_protocol.into(),
                                    upstream_http_status,
                                    terminal_stage: terminal_stage.into(),
                                },
                            )
                            .map_err(|error| match error {
                                diesel::result::Error::NotFound => PersistenceError::NotFound(Some(
                                    format!("RequestRecord {request_id} was not found"),
                                )),
                                other => PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to locate RequestRecord {request_id}: {other}"
                                ))),
                            })?;

                            let query = request_diagnostic_event::table
                                .filter(request_diagnostic_event::dsl::request_id.eq(&request_id))
                                .order(request_diagnostic_event::dsl::sequence.asc())
                                .select(RequestDiagnosticEventRowDb::as_select());
                            let events = diesel_async::RunQueryDsl::load::<
                                RequestDiagnosticEventRowDb,
                            >(query, &mut **conn)
                            .await
                            .map(|rows| {
                                rows.into_iter()
                                    .map(RequestDiagnosticEventRowDb::from_db)
                                    .collect::<Vec<_>>()
                            })
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to read diagnostic events for {request_id}: {error}"
                                )))
                            })?;
                            let event_ids = events
                                .iter()
                                .map(|event| event.event_id)
                                .collect::<Vec<_>>();
                            macro_rules! load_test_detail_rows {
                                ($table:ident, $row:ident, $label:literal) => {{
                                    if event_ids.is_empty() {
                                        Vec::new()
                                    } else {
                                        let query = $table::table
                                            .filter($table::dsl::event_id.eq_any(&event_ids))
                                            .select($row::as_select());
                                        diesel_async::RunQueryDsl::load::<$row>(query, &mut **conn)
                                            .await
                                            .map(|rows| {
                                                rows.into_iter()
                                                    .map($row::from_db)
                                                    .collect::<Vec<_>>()
                                            })
                                            .map_err(|error| {
                                                PersistenceError::DatabaseFatal(Some(format!(
                                                    "Failed to read diagnostic {} rows for {request_id}: {error}",
                                                    $label
                                                )))
                                            })?
                                    }
                                }};
                            }
                            let sources = if event_ids.is_empty() {
                                Vec::new()
                            } else {
                                let query = request_diagnostic_source::table
                                    .filter(
                                        request_diagnostic_source::dsl::event_id
                                            .eq_any(&event_ids),
                                    )
                                    .select(RequestDiagnosticSourceRowDb::as_select());
                                diesel_async::RunQueryDsl::load::<
                                    RequestDiagnosticSourceRowDb,
                                >(query, &mut **conn)
                                .await
                                .map(|rows| {
                                    rows.into_iter()
                                        .map(RequestDiagnosticSourceRowDb::from_db)
                                        .collect::<Vec<_>>()
                                })
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to read diagnostic source rows for {request_id}: {error}"
                                    )))
                                })?
                            };
                            let acls = if event_ids.is_empty() {
                                Vec::new()
                            } else {
                                let query = request_diagnostic_acl::table
                                    .filter(
                                        request_diagnostic_acl::dsl::event_id.eq_any(&event_ids),
                                    )
                                    .select(RequestDiagnosticAclRowDb::as_select());
                                diesel_async::RunQueryDsl::load::<RequestDiagnosticAclRowDb>(
                                    query,
                                    &mut **conn,
                                )
                                .await
                                .map(|rows| {
                                    rows.into_iter()
                                        .map(RequestDiagnosticAclRowDb::from_db)
                                        .collect::<Vec<_>>()
                                })
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to read diagnostic ACL rows for {request_id}: {error}"
                                    )))
                                })?
                            };
                            let governance = if event_ids.is_empty() {
                                Vec::new()
                            } else {
                                let query = request_diagnostic_governance::table
                                    .filter(
                                        request_diagnostic_governance::dsl::event_id
                                            .eq_any(&event_ids),
                                    )
                                    .select(RequestDiagnosticGovernanceRowDb::as_select());
                                diesel_async::RunQueryDsl::load::<
                                    RequestDiagnosticGovernanceRowDb,
                                >(query, &mut **conn)
                                .await
                                .map(|rows| {
                                    rows.into_iter()
                                        .map(RequestDiagnosticGovernanceRowDb::from_db)
                                        .collect::<Vec<_>>()
                                })
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to read diagnostic Governance rows for {request_id}: {error}"
                                    )))
                                })?
                            };
                            let usage = load_test_detail_rows!(
                                request_diagnostic_usage,
                                RequestDiagnosticUsageRowDb,
                                "Usage"
                            );
                            let billing = load_test_detail_rows!(
                                request_diagnostic_billing,
                                RequestDiagnosticBillingRowDb,
                                "Billing"
                            );
                            let provider_keys = if event_ids.is_empty() {
                                Vec::new()
                            } else {
                                let query = request_diagnostic_provider_key::table
                                    .filter(
                                        request_diagnostic_provider_key::dsl::event_id
                                            .eq_any(&event_ids),
                                    )
                                    .select(RequestDiagnosticProviderKeyRowDb::as_select());
                                diesel_async::RunQueryDsl::load::<
                                    RequestDiagnosticProviderKeyRowDb,
                                >(query, &mut **conn)
                                .await
                                .map(|rows| {
                                    rows.into_iter()
                                        .map(RequestDiagnosticProviderKeyRowDb::from_db)
                                        .collect::<Vec<_>>()
                                })
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to read diagnostic Provider Key rows for {request_id}: {error}"
                                    )))
                                })?
                            };
                            let patch_evaluations = load_test_detail_rows!(
                                request_diagnostic_patch_evaluation,
                                RequestDiagnosticPatchEvaluationRowDb,
                                "Patch evaluation"
                            );
                            let patch_layers = load_test_detail_rows!(
                                request_diagnostic_patch_layer,
                                RequestDiagnosticPatchLayerRowDb,
                                "Patch layer"
                            );
                            let patch_rules = load_test_detail_rows!(
                                request_diagnostic_patch_rule,
                                RequestDiagnosticPatchRuleRowDb,
                                "Patch rule"
                            );
                            let patch_conflicts = load_test_detail_rows!(
                                request_diagnostic_patch_conflict,
                                RequestDiagnosticPatchConflictRowDb,
                                "Patch conflict"
                            );
                            let transform_segments = load_test_detail_rows!(
                                request_diagnostic_transform_segment,
                                RequestDiagnosticTransformSegmentRowDb,
                                "Transform segment"
                            );
                            let transform_issues = load_test_detail_rows!(
                                request_diagnostic_transform_issue,
                                RequestDiagnosticTransformIssueRowDb,
                                "Transform Issue"
                            );
                            let truncations = load_test_detail_rows!(
                                request_diagnostic_truncation,
                                RequestDiagnosticTruncationRowDb,
                                "truncation"
                            );
                            Ok(LoadedRequestDiagnosticRows {
                                record_context,
                                events,
                                sources,
                                acls,
                                governance,
                                usage,
                                billing,
                                provider_keys,
                                patch_evaluations,
                                patch_layers,
                                patch_rules,
                                patch_conflicts,
                                transform_segments,
                                transform_issues,
                                truncations,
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
        reconstruct_request_diagnostics(
            request_id.to_string(),
            loaded.record_context,
            loaded.events,
            RequestDiagnosticDetailRows {
                sources: loaded.sources,
                acls: loaded.acls,
                governance: loaded.governance,
                usage: loaded.usage,
                billing: loaded.billing,
                provider_keys: loaded.provider_keys,
                patch_evaluations: loaded.patch_evaluations,
                patch_layers: loaded.patch_layers,
                patch_rules: loaded.patch_rules,
                patch_conflicts: loaded.patch_conflicts,
                transform_segments: loaded.transform_segments,
                transform_issues: loaded.transform_issues,
                truncations: loaded.truncations,
            },
        )
        .map_err(|reconstruction| {
            error!(
                "request diagnostic reconstruction failed: request_id={}, reason={}",
                request_id,
                reconstruction.reason(),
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
        Ok(crate::test_support::TestRequestDiagnosticRows {
            events: loaded.events.into_iter().map(Into::into).collect(),
            sources: loaded.sources.into_iter().map(Into::into).collect(),
            acls: loaded.acls.into_iter().map(Into::into).collect(),
            governance: loaded.governance.into_iter().map(Into::into).collect(),
            usage: loaded.usage.into_iter().map(Into::into).collect(),
            billing: loaded.billing.into_iter().map(Into::into).collect(),
            provider_keys: loaded.provider_keys.into_iter().map(Into::into).collect(),
            patch_evaluations: loaded
                .patch_evaluations
                .into_iter()
                .map(Into::into)
                .collect(),
            patch_layers: loaded.patch_layers.into_iter().map(Into::into).collect(),
            patch_rules: loaded.patch_rules.into_iter().map(Into::into).collect(),
            patch_conflicts: loaded.patch_conflicts.into_iter().map(Into::into).collect(),
            transform_segments: loaded
                .transform_segments
                .into_iter()
                .map(Into::into)
                .collect(),
            transform_issues: loaded
                .transform_issues
                .into_iter()
                .map(Into::into)
                .collect(),
            truncations: loaded.truncations.into_iter().map(Into::into).collect(),
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn delete_diagnostic_source_for_test(
        database: &DatabaseRuntime,
        event_id: i64,
    ) -> DbResult<usize> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = diesel::delete(
                            request_diagnostic_source::table
                                .filter(request_diagnostic_source::dsl::event_id.eq(event_id)),
                        );
                        diesel_async::RunQueryDsl::execute(query, &mut **conn)
                            .await
                            .map_err(PersistenceError::from)
                    })
                })
            })
            .await
    }
}
