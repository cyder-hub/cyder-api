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
                            let requests = diesel_async::RunQueryDsl::load::<(
                                TerminalRequestRecordRowDb,
                                TerminalRequestRecordDetailRowDb,
                            )>(
                                request_record::table
                                    .inner_join(request_record_detail::table)
                                    .filter(request_record::dsl::record_id.eq_any(&query_ids))
                                    .order(request_record::dsl::record_id.asc())
                                    .select((
                                        TerminalRequestRecordRowDb::as_select(),
                                        TerminalRequestRecordDetailRowDb::as_select(),
                                    )),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| db_error("load projection RequestRecords", source))?
                            .into_iter()
                            .map(|(parent, detail)| {
                                (
                                    TerminalRequestRecordRowDb::from_db(parent),
                                    TerminalRequestRecordDetailRowDb::from_db(detail),
                                )
                            })
                            .collect::<Vec<_>>();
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
                            let usd_cost_facts =
                                diesel_async::RunQueryDsl::load::<CostUsdFactRowDb>(
                                    cost_usd_fact::table
                                        .filter(
                                            cost_usd_fact::dsl::request_record_id
                                                .eq_any(&query_ids),
                                        )
                                        .order(cost_usd_fact::dsl::request_record_id.asc())
                                        .select(CostUsdFactRowDb::as_select()),
                                    &mut **conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("load projection USD CostFacts", source)
                                })?
                                .into_iter()
                                .map(CostUsdFactRowDb::from_db)
                                .collect::<Vec<_>>();
                            let channel_apis = diesel_async::RunQueryDsl::load::<
                                RequestChannelApiSnapshotRowDb,
                            >(
                                request_channel_api_snapshot::table
                                    .filter(
                                        request_channel_api_snapshot::dsl::request_record_id
                                            .eq_any(&query_ids),
                                    )
                                    .order(
                                        request_channel_api_snapshot::dsl::request_record_id.asc(),
                                    )
                                    .select(RequestChannelApiSnapshotRowDb::as_select()),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("load frozen channel API projection sources", source)
                            })?
                            .into_iter()
                            .map(RequestChannelApiSnapshotRowDb::from_db)
                            .collect::<Vec<_>>();
                            let model_ids = requests
                                .iter()
                                .filter_map(|(row, _)| row.model_id)
                                .collect::<BTreeSet<_>>()
                                .into_iter()
                                .collect::<Vec<_>>();
                            let logical_model_ids = requests
                                .iter()
                                .filter_map(|(row, _)| row.logical_model_id)
                                .collect::<BTreeSet<_>>()
                                .into_iter()
                                .collect::<Vec<_>>();
                            let model_kinds = diesel_async::RunQueryDsl::load::<(i64, String)>(
                                model::table
                                    .filter(model::dsl::id.eq_any(&model_ids))
                                    .select((model::dsl::id, model::dsl::model_kind)),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| db_error("load projection Model kinds", source))?
                            .into_iter()
                            .map(|(id, kind)| Ok((id, decode_model_kind(&kind)?)))
                            .collect::<Result<BTreeMap<_, _>, CostAnalysisRepositoryError>>()?;
                            let logical_model_kinds = diesel_async::RunQueryDsl::load::<(
                                i64,
                                String,
                            )>(
                                logical_model::table
                                    .filter(logical_model::dsl::id.eq_any(&logical_model_ids))
                                    .select((
                                        logical_model::dsl::id,
                                        logical_model::dsl::model_kind,
                                    )),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("load projection Logical Model kinds", source)
                            })?
                            .into_iter()
                            .map(|(id, kind)| Ok((id, decode_model_kind(&kind)?)))
                            .collect::<Result<BTreeMap<_, _>, CostAnalysisRepositoryError>>()?;
                            Ok::<RawSourceBatch, CostAnalysisRepositoryError>(RawSourceBatch {
                                requests,
                                usages,
                                cost_facts,
                                usd_cost_facts,
                                channel_apis,
                                model_kinds,
                                logical_model_kinds,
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
        let mut channel_apis = BTreeMap::new();
        for snapshot in raw.channel_apis {
            if channel_apis
                .insert(snapshot.request_record_id, snapshot)
                .is_some()
            {
                return Err(integrity("duplicate channel API projection source"));
            }
        }
        let mut usages = BTreeMap::<i64, UsageFact>::new();
        for (row, operation, protocol) in raw.usages {
            let request_record_id = row.request_record_id;
            let snapshot = channel_apis.get(&request_record_id);
            let profile = profile_for_snapshot(
                operation,
                protocol,
                snapshot.map(|api| api.channel_type.as_str()),
                snapshot.map(|api| api.api_id.as_str()),
                snapshot.map(|api| api.rules_version),
            )
            .map_err(integrity)?;
            let fact = decode_usage_fact(row, profile).map_err(integrity)?;
            if usages.insert(request_record_id, fact).is_some() {
                return Err(integrity("duplicate UsageFact in projection source batch"));
            }
        }

        let mut cost_facts = BTreeMap::new();
        for row in raw.cost_facts {
            let request_record_id = row.request_record_id;
            let latest = match decode_cost_fact(row) {
                Ok(cost_fact) => LatestCostFactSource::Valid(cost_fact),
                Err(_) => LatestCostFactSource::Corrupt,
            };
            if cost_facts.insert(request_record_id, latest).is_some() {
                return Err(integrity("multiple CostFacts in projection source batch"));
            }
        }

        let mut usd_cost_facts = BTreeMap::new();
        for row in raw.usd_cost_facts {
            let request_record_id = row.request_record_id;
            let latest = match decode_cost_usd_fact(row) {
                Ok(cost_fact) => LatestUsdCostFactSource::Valid(cost_fact),
                Err(_) => LatestUsdCostFactSource::Corrupt,
            };
            if usd_cost_facts.insert(request_record_id, latest).is_some() {
                return Err(integrity(
                    "multiple USD CostFacts in projection source batch",
                ));
            }
        }

        let mut snapshots = Vec::with_capacity(raw.requests.len());
        for (request, detail) in raw.requests {
            let request_record_id = request.record_id;
            let model_kind = match (request.model_id, request.logical_model_id) {
                (Some(model_id), _) => raw.model_kinds.get(&model_id).copied(),
                (None, Some(logical_model_id)) => {
                    raw.logical_model_kinds.get(&logical_model_id).copied()
                }
                (None, None) => None,
            };
            if request.model_id.is_some() && model_kind.is_none() {
                return Err(integrity("RequestRecord references a missing Model root"));
            }
            snapshots.push(CostAnalysisSourceSnapshot {
                request: RequestProjectionSource::try_from_rows(
                    &request,
                    &detail,
                    model_kind,
                    channel_apis.remove(&request_record_id),
                )?,
                usage: usages.remove(&request_record_id),
                latest_cost_fact: cost_facts
                    .remove(&request_record_id)
                    .unwrap_or(LatestCostFactSource::Missing),
                latest_usd_cost_fact: usd_cost_facts
                    .remove(&request_record_id)
                    .unwrap_or(LatestUsdCostFactSource::Missing),
            });
        }
        if !usages.is_empty()
            || !cost_facts.is_empty()
            || !usd_cost_facts.is_empty()
            || !channel_apis.is_empty()
        {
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

fn decode_model_kind(value: &str) -> Result<ModelKind, CostAnalysisRepositoryError> {
    match value {
        "CHAT" => Ok(ModelKind::Chat),
        "EMBEDDING" => Ok(ModelKind::Embedding),
        "RERANK" => Ok(ModelKind::Rerank),
        _ => Err(integrity("invalid Model kind in projection source")),
    }
}
