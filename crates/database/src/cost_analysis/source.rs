use super::*;

impl CostAnalysisRepository {
    pub async fn load_source_batch(
        database: &DatabaseRuntime,
        request_record_ids: &[i64],
        workload: DatabaseWorkload,
    ) -> Result<CostAnalysisSourceBatch, CostAnalysisRepositoryError> {
        if request_record_ids.len() > COST_ANALYSIS_SOURCE_BATCH_MAX {
            return Err(CostAnalysisRepositoryError::SourceBatchTooLarge);
        }
        if request_record_ids.iter().any(|request_id| *request_id <= 0) {
            return Err(CostAnalysisRepositoryError::InvalidRequestRecordId);
        }
        let request_record_ids = request_record_ids
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        if request_record_ids.is_empty() {
            return Ok(CostAnalysisSourceBatch {
                snapshots: Vec::new(),
                #[cfg(test)]
                query_count: 0,
            });
        }
        let query_ids = request_record_ids.clone();
        let raw = database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(source_postgres_models, source_sqlite_models),
                        {
                            let requests = diesel_async::RunQueryDsl::load::<
                                RequestRecordParentRowDb,
                            >(
                                request_record::table
                                    .filter(request_record::dsl::record_id.eq_any(&query_ids))
                                    .order(request_record::dsl::record_id.asc())
                                    .select(RequestRecordParentRowDb::as_select()),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| db_error("load projection RequestRecords", source))?
                            .into_iter()
                            .map(RequestRecordParentRowDb::from_db)
                            .collect();
                            let usages = diesel_async::RunQueryDsl::load::<(
                                UsageFactRowDb,
                                DbRequestOperation,
                                DbNullableUpstreamProtocol,
                            )>(
                                usage_fact::table
                                    .inner_join(request_record::table)
                                    .filter(usage_fact::dsl::request_record_id.eq_any(&query_ids))
                                    .order(usage_fact::dsl::request_record_id.asc())
                                    .select((
                                        UsageFactRowDb::as_select(),
                                        request_record::dsl::operation,
                                        request_record::dsl::upstream_protocol,
                                    )),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| db_error("load projection UsageFacts", source))?
                            .into_iter()
                            .map(|(row, operation, protocol)| {
                                (row.from_db(), operation.into(), protocol.into())
                            })
                            .collect::<Vec<_>>();
                            let cost_facts = diesel_async::RunQueryDsl::load::<CostFactRowDb>(
                                cost_fact::table
                                    .filter(cost_fact::dsl::request_record_id.eq_any(&query_ids))
                                    .order(cost_fact::dsl::request_record_id.asc())
                                    .select(CostFactRowDb::as_select()),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| db_error("load projection CostFacts", source))?
                            .into_iter()
                            .map(CostFactRowDb::from_db)
                            .collect::<Vec<_>>();
                            let cost_fact_ids =
                                cost_facts.iter().map(|row| row.id).collect::<Vec<_>>();
                            let cost_fact_lines = diesel_async::RunQueryDsl::load::<
                                CostFactLineRowDb,
                            >(
                                cost_fact_line::table
                                    .filter(
                                        cost_fact_line::dsl::cost_fact_id.eq_any(&cost_fact_ids),
                                    )
                                    .order((
                                        cost_fact_line::dsl::cost_fact_id.asc(),
                                        cost_fact_line::dsl::ordinal.asc(),
                                    ))
                                    .select(CostFactLineRowDb::as_select()),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("load latest projection CostFact lines", source)
                            })?
                            .into_iter()
                            .map(CostFactLineRowDb::from_db)
                            .collect::<Vec<_>>();
                            let cost_fact_issues = diesel_async::RunQueryDsl::load::<
                                CostFactIssueRowDb,
                            >(
                                cost_fact_issue::table
                                    .filter(
                                        cost_fact_issue::dsl::cost_fact_id.eq_any(&cost_fact_ids),
                                    )
                                    .order((
                                        cost_fact_issue::dsl::cost_fact_id.asc(),
                                        cost_fact_issue::dsl::ordinal.asc(),
                                    ))
                                    .select(CostFactIssueRowDb::as_select()),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("load latest projection CostFact issues", source)
                            })?
                            .into_iter()
                            .map(CostFactIssueRowDb::from_db)
                            .collect::<Vec<_>>();
                            let reported =
                                diesel_async::RunQueryDsl::load::<ReportedCostEvidenceRowDb>(
                                    reported_cost_evidence::table
                                        .filter(
                                            reported_cost_evidence::dsl::request_record_id
                                                .eq_any(&query_ids),
                                        )
                                        .order(reported_cost_evidence::dsl::request_record_id.asc())
                                        .select(ReportedCostEvidenceRowDb::as_select()),
                                    &mut **conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("load projection reported cost evidence", source)
                                })?
                                .into_iter()
                                .map(ReportedCostEvidenceRowDb::from_db)
                                .collect();
                            Ok::<RawSourceBatch, CostAnalysisRepositoryError>(RawSourceBatch {
                                requests,
                                usages,
                                cost_facts,
                                cost_fact_lines,
                                cost_fact_issues,
                                reported,
                            })
                        }
                    )
                })
            })
            .await?;
        Self::decode_source_batch(raw)
    }

    fn decode_source_batch(
        raw: RawSourceBatch,
    ) -> Result<CostAnalysisSourceBatch, CostAnalysisRepositoryError> {
        let mut usages = BTreeMap::<i64, UsageFact>::new();
        for (row, operation, protocol) in raw.usages {
            let request_record_id = row.request_record_id;
            let fact = decode_usage_fact(row, operation, protocol).map_err(integrity)?;
            if usages.insert(request_record_id, fact).is_some() {
                return Err(integrity("duplicate UsageFact in projection source batch"));
            }
        }
        let mut reported = BTreeMap::new();
        for row in raw.reported {
            let request_record_id = row.request_record_id;
            let evidence =
                decode_reported_cost_evidence(row).map_err(|error| integrity(error.to_string()))?;
            if reported.insert(request_record_id, evidence).is_some() {
                return Err(integrity(
                    "duplicate reported cost evidence in projection source batch",
                ));
            }
        }
        let mut lines = BTreeMap::<i64, Vec<_>>::new();
        for line in raw.cost_fact_lines {
            lines.entry(line.cost_fact_id).or_default().push(line);
        }
        let mut issues = BTreeMap::<i64, Vec<_>>::new();
        for issue in raw.cost_fact_issues {
            issues.entry(issue.cost_fact_id).or_default().push(issue);
        }
        let mut cost_facts = BTreeMap::new();
        for parent in raw.cost_facts {
            let request_record_id = parent.request_record_id;
            let cost_fact_id = parent.id;
            let latest = match decode_cost_fact(
                parent,
                lines.remove(&cost_fact_id).unwrap_or_default(),
                issues.remove(&cost_fact_id).unwrap_or_default(),
            ) {
                Ok(cost_fact) => LatestCostFactSource::Valid(cost_fact),
                Err(_) => LatestCostFactSource::Corrupt,
            };
            if cost_facts.insert(request_record_id, latest).is_some() {
                return Err(integrity("multiple CostFacts in projection source batch"));
            }
        }
        if !lines.is_empty() || !issues.is_empty() {
            return Err(integrity(
                "orphan CostFact child in projection source batch",
            ));
        }
        let mut snapshots = Vec::with_capacity(raw.requests.len());
        for request in raw.requests {
            let request_record_id = request.record_id();
            snapshots.push(CostAnalysisSourceSnapshot {
                request: RequestProjectionSource::from(&request),
                usage: usages.remove(&request_record_id),
                latest_cost_fact: cost_facts
                    .remove(&request_record_id)
                    .unwrap_or(LatestCostFactSource::Missing),
                reported: reported.remove(&request_record_id),
            });
        }
        if !usages.is_empty() || !cost_facts.is_empty() || !reported.is_empty() {
            return Err(integrity(
                "projection facts reference a missing RequestRecord",
            ));
        }
        Ok(CostAnalysisSourceBatch {
            snapshots,
            #[cfg(test)]
            query_count: COST_ANALYSIS_SOURCE_BATCH_QUERY_COUNT,
        })
    }
}
