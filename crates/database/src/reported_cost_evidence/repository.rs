use super::*;

impl ReportedCostEvidenceRepository {
    pub async fn insert_once(
        database: &DatabaseRuntime,
        request_record_id: i64,
        evidence: &ReportedCostEvidence,
    ) -> Result<InsertReportedCostEvidenceResult, ReportedCostEvidenceRepositoryError> {
        if request_record_id <= 0 {
            return Err(ReportedCostEvidenceRepositoryError::RequestRecordNotFound(
                request_record_id,
            ));
        }
        let evidence = evidence.clone();
        let row = encode_row(request_record_id, &evidence)?;
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            lock_request_record!(conn, backend, request_record_id);
                            let existing =
                                diesel_async::RunQueryDsl::first::<ReportedCostEvidenceRowDb>(
                                    reported_cost_evidence::table
                                        .filter(
                                            reported_cost_evidence::dsl::request_record_id
                                                .eq(request_record_id),
                                        )
                                        .select(ReportedCostEvidenceRowDb::as_select()),
                                    &mut *conn,
                                )
                                .await
                                .optional()
                                .map_err(|source| {
                                    db_error("find existing reported cost evidence", source)
                                })?
                                .map(|row| row.from_db());
                            if let Some(existing) = existing {
                                let persisted = decode_row(existing)?;
                                if persisted.evidence == evidence {
                                    return Ok(InsertReportedCostEvidenceResult {
                                        evidence: persisted,
                                        created: false,
                                    });
                                }
                                return Err(ReportedCostEvidenceRepositoryError::Conflict(
                                    request_record_id,
                                ));
                            }
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(reported_cost_evidence::table)
                                    .values(ReportedCostEvidenceRowDb::to_db(&row)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("insert reported cost evidence", source))?;
                            if affected != 1 {
                                return Err(integrity(
                                    "reported cost evidence insert affected no row",
                                ));
                            }
                            Ok(InsertReportedCostEvidenceResult {
                                evidence: PersistedReportedCostEvidence {
                                    request_record_id,
                                    evidence,
                                },
                                created: true,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn load(
        database: &DatabaseRuntime,
        request_record_id: i64,
    ) -> Result<Option<PersistedReportedCostEvidence>, ReportedCostEvidenceRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::first::<ReportedCostEvidenceRowDb>(
                            reported_cost_evidence::table
                                .filter(
                                    reported_cost_evidence::dsl::request_record_id
                                        .eq(request_record_id),
                                )
                                .select(ReportedCostEvidenceRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|source| db_error("load reported cost evidence", source))?
                        .map(|row| decode_row(row.from_db()))
                        .transpose()
                    })
                })
            })
            .await
    }
}
