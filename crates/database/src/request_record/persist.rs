use super::{credit::*, error::*, *};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DiagnosticDetailTable {
    Source,
    Acl,
    Governance,
    Usage,
    Billing,
    ProviderKey,
    PatchEvaluation,
    PatchLayer,
    PatchRule,
    PatchConflict,
    TransformSegment,
    TransformIssue,
    Truncation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PersistEnvelopeFailpoint {
    None,
    BeforeTransactionTransient,
    BeforeRequestRecordInsert,
    BeforeRequestRecordUrlSnapshotInsert,
    AfterRequestRecordInsert,
    AfterUsageFactInsert,
    AfterInitialCostFactInsert,
    AfterInitialCostFactLineInsert,
    AfterInitialCostFactIssueInsert,
    AfterCreditTransactionInsert,
    AfterCreditSettlementInsert,
    AfterCreditProjectionUpdate,
    AfterReportedCostEvidenceInsert,
    AfterApiKeyRollupInsert,
    AfterDiagnosticEventInsert,
    AfterDiagnosticDetailInsert(DiagnosticDetailTable),
    AfterArtifactInsert,
    AfterReceiptInsert,
    AfterCommitAmbiguous,
}

fn fail_if(
    actual: PersistEnvelopeFailpoint,
    expected: PersistEnvelopeFailpoint,
) -> Result<(), EvidenceTransactionError> {
    if actual == expected {
        Err(EvidenceTransactionError::Injected)
    } else {
        Ok(())
    }
}

impl RequestRecordRepository {
    pub async fn persist_envelope<E>(
        database: &DatabaseRuntime,
        envelope: &E,
    ) -> Result<PersistOutcome, EvidencePersistenceError>
    where
        E: EvidenceEnvelopePayload + ?Sized,
    {
        Self::persist_envelope_inner(database, envelope, PersistEnvelopeFailpoint::None).await
    }

    #[cfg(test)]
    pub(super) async fn persist_envelope_with_failpoint<E>(
        database: &DatabaseRuntime,
        envelope: &E,
        failpoint: PersistEnvelopeFailpoint,
    ) -> Result<PersistOutcome, EvidencePersistenceError>
    where
        E: EvidenceEnvelopePayload + ?Sized,
    {
        Self::persist_envelope_inner(database, envelope, failpoint).await
    }

    async fn persist_envelope_inner<E>(
        database: &DatabaseRuntime,
        envelope: &E,
        failpoint: PersistEnvelopeFailpoint,
    ) -> Result<PersistOutcome, EvidencePersistenceError>
    where
        E: EvidenceEnvelopePayload + ?Sized,
    {
        if failpoint == PersistEnvelopeFailpoint::BeforeTransactionTransient {
            return Err(EvidencePersistenceError::Transient {
                category: EvidenceErrorCategory::Execution,
            });
        }
        let new_record =
            NewRequestRecordAggregate::try_from(envelope.request_record()).map_err(|_| {
                EvidencePersistenceError::Permanent {
                    category: EvidenceErrorCategory::Validation,
                }
            })?;
        let mapped_diagnostic_events = envelope
            .diagnostic_events()
            .iter()
            .map(|event| MappedRequestDiagnosticEvent::try_from_domain(event, 1))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| EvidencePersistenceError::Permanent {
                category: EvidenceErrorCategory::Validation,
            })?;
        let diagnostic_event_count =
            i32::try_from(mapped_diagnostic_events.len()).map_err(|_| {
                EvidencePersistenceError::Permanent {
                    category: EvidenceErrorCategory::Invariant,
                }
            })?;
        let artifact_initial_manifests = envelope.artifact_initial_manifests().to_vec();
        let artifact_count = i32::try_from(artifact_initial_manifests.len()).map_err(|_| {
            EvidencePersistenceError::Permanent {
                category: EvidenceErrorCategory::Invariant,
            }
        })?;
        let usage_fact = envelope.usage_fact().cloned();
        let usage_totals = usage_fact
            .as_ref()
            .map(|fact| fact.derived_totals())
            .transpose()
            .map_err(|_| EvidencePersistenceError::Permanent {
                category: EvidenceErrorCategory::Validation,
            })?;
        let usage_fact_present = usage_fact.is_some();
        let initial_cost_fact = envelope.initial_cost_fact().cloned();
        let cost_fact_present = initial_cost_fact.is_some();
        let billing_context = envelope.billing_context().cloned();
        let credit_settlement = envelope.credit_settlement().cloned();
        let credit_transaction = envelope.credit_transaction().copied();
        let credit_balance_projection = envelope.credit_balance_projection().copied();
        let credit_settlement_present = credit_settlement.is_some();
        let credit_transaction_count = i32::from(credit_transaction.is_some());
        let reported_cost_evidence = envelope.reported_cost_evidence().cloned();
        let initial_cost_fact_id = initial_cost_fact
            .as_ref()
            .map(|_| database.id_generator().generate_id());
        let request_id = envelope.request_id().as_str().to_string();
        let schema_version = i32::try_from(envelope.schema_version()).map_err(|_| {
            EvidencePersistenceError::Permanent {
                category: EvidenceErrorCategory::Invariant,
            }
        })?;
        let content_sha256 = envelope.content_sha256().to_string();
        let backend = database.backend();
        let id_generator = std::sync::Arc::clone(database.id_generator());

        let attempt_request_id = request_id.clone();
        let attempt_content_sha256 = content_sha256.clone();
        let attempt_diagnostic_events = mapped_diagnostic_events;
        let attempt_artifact_initial_manifests = artifact_initial_manifests;
        let attempt_usage_fact = usage_fact;
        let attempt_initial_cost_fact = initial_cost_fact;
        let attempt_billing_context = billing_context;
        let attempt_credit_settlement = credit_settlement;
        let attempt_credit_transaction = credit_transaction;
        let attempt_credit_balance_projection = credit_balance_projection;
        let attempt_reported_cost_evidence = reported_cost_evidence;
        let attempt_known_token_lower_bound =
            usage_totals.map_or(0, |totals| totals.known_token_lower_bound);
        let attempt_token_usage_gap_count =
            i64::from(usage_totals.is_some_and(|totals| totals.token_usage_gap));
        let result = database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(envelope_postgres_model, envelope_sqlite_model),
                        insert_rows(insert_diagnostic_rows),
                        {
                        use diesel::OptionalExtension;
                        use diesel_async::AsyncConnection;

                        let lookup_request_id = attempt_request_id.clone();
                        let lookup_content_sha256 = attempt_content_sha256.clone();
                        let transaction_result: Result<
                            PersistOutcome,
                            EvidenceTransactionError,
                        > = conn
                            .transaction(async move |conn| {
                                let query = request_evidence_envelope_receipt::table
                                    .filter(
                                        request_evidence_envelope_receipt::dsl::request_id
                                            .eq(&attempt_request_id),
                                    )
                                    .select(RequestEvidenceEnvelopeReceiptRowDb::as_select());
                                let existing_receipt =
                                    diesel_async::RunQueryDsl::first::<
                                        RequestEvidenceEnvelopeReceiptRowDb,
                                    >(query, &mut *conn)
                                    .await
                                    .optional()?
                                    .map(|row| row.from_db());
                                if let Some(receipt) = existing_receipt {
                                    return Ok(outcome_for_receipt(
                                        &receipt,
                                        schema_version,
                                        &attempt_content_sha256,
                                        diagnostic_event_count,
                                        artifact_count,
                                        usage_fact_present,
                                        cost_fact_present,
                                        credit_settlement_present,
                                        credit_transaction_count,
                                    ));
                                }

                                let query = request_record::table
                                    .filter(
                                        request_record::dsl::request_id
                                            .eq(&attempt_request_id),
                                    )
                                    .select(request_record::dsl::record_id);
                                let existing_record_id =
                                    diesel_async::RunQueryDsl::first::<i64>(query, &mut *conn)
                                        .await
                                        .optional()?;
                                if let Some(existing_request_record_id) = existing_record_id {
                                    // Under PostgreSQL READ COMMITTED, a receipt can become visible
                                    // between the first receipt query and this Record query. Check
                                    // once more before classifying an actual concurrent winner as
                                    // a Record-without-receipt conflict.
                                    let query = request_evidence_envelope_receipt::table
                                        .filter(
                                            request_evidence_envelope_receipt::dsl::request_id
                                                .eq(&attempt_request_id),
                                        )
                                        .select(RequestEvidenceEnvelopeReceiptRowDb::as_select());
                                    let committed_receipt =
                                        diesel_async::RunQueryDsl::first::<
                                            RequestEvidenceEnvelopeReceiptRowDb,
                                        >(query, &mut *conn)
                                        .await
                                        .optional()?
                                        .map(|row| row.from_db());
                                    if let Some(receipt) = committed_receipt {
                                        return Ok(outcome_for_receipt(
                                            &receipt,
                                            schema_version,
                                            &attempt_content_sha256,
                                            diagnostic_event_count,
                                            artifact_count,
                                            usage_fact_present,
                                            cost_fact_present,
                                            credit_settlement_present,
                                            credit_transaction_count,
                                        ));
                                    }
                                    return Ok(PersistOutcome::Conflict {
                                        existing_request_record_id,
                                        conflict_kind:
                                            EvidenceConflictKind::RecordWithoutReceipt,
                                    });
                                }

                                let mut locked_credit = if let Some(settlement) =
                                    attempt_credit_settlement.as_ref()
                                {
                                    let context = attempt_billing_context
                                        .as_ref()
                                        .ok_or(EvidenceTransactionError::Injected)?;
                                    let projection_draft = attempt_credit_balance_projection
                                        .as_ref()
                                        .ok_or(EvidenceTransactionError::Injected)?;
                                    match backend {
                                        DatabaseBackendKind::Postgres => {
                                            let lock_key = CREDIT_ACCOUNT_LOCK_NAMESPACE
                                                ^ settlement.credit_account_id.rotate_left(17);
                                            diesel_async::RunQueryDsl::execute(
                                                diesel::sql_query(format!(
                                                    "SELECT pg_advisory_xact_lock({lock_key})"
                                                )),
                                                &mut *conn,
                                            )
                                            .await?;
                                            let locked = diesel_async::RunQueryDsl::get_result::<
                                                CreditAccountLockRow,
                                            >(
                                                diesel::sql_query(format!(
                                                    "SELECT id FROM credit_account WHERE id = {} FOR UPDATE",
                                                    settlement.credit_account_id
                                                )),
                                                &mut *conn,
                                            )
                                            .await
                                            .optional()?;
                                            if locked.as_ref().map(|row| row.id)
                                                != Some(settlement.credit_account_id)
                                            {
                                                return Err(EvidenceTransactionError::Injected);
                                            }
                                        }
                                        DatabaseBackendKind::Sqlite => {
                                            diesel_async::RunQueryDsl::execute(
                                                diesel::update(
                                                    credit_account::table.filter(
                                                        credit_account::dsl::id.eq(i64::MIN),
                                                    ),
                                                )
                                                .set(
                                                    credit_account::dsl::updated_at
                                                        .eq(credit_account::dsl::updated_at),
                                                ),
                                                &mut *conn,
                                            )
                                            .await?;
                                        }
                                    }
                                    let account = diesel_async::RunQueryDsl::first::<
                                        CreditAccountRowDb,
                                    >(
                                        credit_account::table
                                            .filter(
                                                credit_account::dsl::id
                                                    .eq(settlement.credit_account_id),
                                            )
                                            .select(CreditAccountRowDb::as_select()),
                                        &mut *conn,
                                    )
                                    .await
                                    .optional()?
                                    .map(|row| row.from_db())
                                    .ok_or(EvidenceTransactionError::Injected)?;
                                    let projection = diesel_async::RunQueryDsl::first::<
                                        CreditBalanceProjectionRowDb,
                                    >(
                                        credit_balance_projection::table
                                            .filter(
                                                credit_balance_projection::dsl::credit_account_id
                                                    .eq(settlement.credit_account_id),
                                            )
                                            .select(CreditBalanceProjectionRowDb::as_select()),
                                        &mut *conn,
                                    )
                                    .await
                                    .optional()?
                                    .map(|row| row.from_db())
                                    .ok_or(EvidenceTransactionError::Injected)?;
                                    let fx_fact = diesel_async::RunQueryDsl::first::<FxRateFactRowDb>(
                                        fx_rate_fact::table
                                            .filter(
                                                fx_rate_fact::dsl::id.eq(settlement.fx_rate_fact_id),
                                            )
                                            .select(FxRateFactRowDb::as_select()),
                                        &mut *conn,
                                    )
                                    .await
                                    .optional()?
                                    .map(|row| row.from_db())
                                    .ok_or(EvidenceTransactionError::Injected)?;
                                    let fx_observation = diesel_async::RunQueryDsl::first::<
                                        FxRateObservationRowDb,
                                    >(
                                        fx_rate_observation::table
                                            .filter(
                                                fx_rate_observation::dsl::id
                                                    .eq(fx_fact.observation_id),
                                            )
                                            .select(FxRateObservationRowDb::as_select()),
                                        &mut *conn,
                                    )
                                    .await
                                    .optional()?
                                    .map(|row| row.from_db())
                                    .ok_or(EvidenceTransactionError::Injected)?;
                                    validate_credit_persistence_basis(
                                        new_record.parent.api_key_id,
                                        context,
                                        settlement,
                                        attempt_credit_transaction.as_ref(),
                                        projection_draft,
                                        &account,
                                        &projection,
                                        &fx_fact,
                                        &fx_observation,
                                    )?;
                                    Some((account, projection))
                                } else {
                                    if attempt_credit_transaction.is_some()
                                        || attempt_credit_balance_projection.is_some()
                                    {
                                        return Err(EvidenceTransactionError::Injected);
                                    }
                                    None
                                };

                                fail_if(
                                    failpoint,
                                    PersistEnvelopeFailpoint::BeforeRequestRecordInsert,
                                )?;
                                let query = diesel::insert_into(request_record::table)
                                    .values(NewRequestRecordRowDb::to_db(&new_record.parent))
                                    .returning(RequestRecordParentRowDb::as_returning());
                                let inserted = diesel_async::RunQueryDsl::get_result::<
                                    RequestRecordParentRowDb,
                                >(query, &mut *conn)
                                .await?
                                .from_db();
                                fail_if(
                                    failpoint,
                                    PersistEnvelopeFailpoint::BeforeRequestRecordUrlSnapshotInsert,
                                )?;
                                let urls = new_record.url_row(inserted.record_id);
                                let query = diesel::insert_into(request_record_url_snapshot::table)
                                    .values(NewRequestRecordUrlSnapshotRowDb::to_db(&urls));
                                let affected = diesel_async::RunQueryDsl::execute(
                                    query,
                                    &mut *conn,
                                )
                                .await?;
                                if affected != 1 {
                                    return Err(EvidenceTransactionError::Injected);
                                }
                                fail_if(
                                    failpoint,
                                    PersistEnvelopeFailpoint::AfterRequestRecordInsert,
                                )?;

                                if let Some(fact) = attempt_usage_fact.as_ref() {
                                    let usage_fact_row =
                                        encode_usage_fact_row(inserted.record_id, fact)
                                            .map_err(|_| EvidenceTransactionError::Injected)?;
                                    let query = diesel::insert_into(usage_fact::table)
                                        .values(UsageFactRowDb::to_db(&usage_fact_row));
                                    diesel_async::RunQueryDsl::execute(query, &mut *conn).await?;
                                    fail_if(
                                        failpoint,
                                        PersistEnvelopeFailpoint::AfterUsageFactInsert,
                                    )?;
                                }

                                if let Some(fact) = attempt_initial_cost_fact.as_ref() {
                                    let cost_fact_id = initial_cost_fact_id
                                        .ok_or(EvidenceTransactionError::Injected)?;
                                    let (parent, lines, issues) = encode_cost_fact_aggregate(
                                        cost_fact_id,
                                        inserted.record_id,
                                        inserted.persisted_at,
                                        fact,
                                    )
                                    .map_err(|_| EvidenceTransactionError::Injected)?;
                                    let query = diesel::insert_into(cost_fact::table)
                                        .values(CostFactRowDb::to_db(&parent));
                                    let affected = diesel_async::RunQueryDsl::execute(
                                        query,
                                        &mut *conn,
                                    )
                                    .await?;
                                    if affected != 1 {
                                        return Err(EvidenceTransactionError::Injected);
                                    }
                                    fail_if(
                                        failpoint,
                                        PersistEnvelopeFailpoint::AfterInitialCostFactInsert,
                                    )?;

                                    for line in &lines {
                                        let query = diesel::insert_into(cost_fact_line::table)
                                            .values(CostFactLineRowDb::to_db(line));
                                        diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                            .await?;
                                        fail_if(
                                            failpoint,
                                            PersistEnvelopeFailpoint::AfterInitialCostFactLineInsert,
                                        )?;
                                    }
                                    for issue in &issues {
                                        let query = diesel::insert_into(cost_fact_issue::table)
                                            .values(CostFactIssueRowDb::to_db(issue));
                                        diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                            .await?;
                                        fail_if(
                                            failpoint,
                                            PersistEnvelopeFailpoint::AfterInitialCostFactIssueInsert,
                                        )?;
                                    }
                                }

                                let mut committed_credit_account = None;
                                if let Some(settlement) = attempt_credit_settlement.as_ref() {
                                    let (account, mut projection) = locked_credit
                                        .take()
                                        .ok_or(EvidenceTransactionError::Injected)?;
                                    let transaction = attempt_credit_transaction.map(|draft| {
                                        CreditTransactionRow {
                                            id: id_generator.generate_id(),
                                            credit_account_id: settlement.credit_account_id,
                                            kind: draft.kind,
                                            amount_picos: draft.amount_picos,
                                            operation_id: None,
                                            reason: None,
                                            request_record_id: Some(inserted.record_id),
                                            replenishment_cycle_id: None,
                                            created_at: inserted.persisted_at,
                                        }
                                    });
                                    if let Some(transaction) = transaction.as_ref() {
                                        let affected = diesel_async::RunQueryDsl::execute(
                                            diesel::insert_into(credit_transaction::table).values(
                                                CreditTransactionRowDb::to_db(transaction),
                                            ),
                                            &mut *conn,
                                        )
                                        .await?;
                                        if affected != 1 {
                                            return Err(EvidenceTransactionError::Injected);
                                        }
                                        fail_if(
                                            failpoint,
                                            PersistEnvelopeFailpoint::AfterCreditTransactionInsert,
                                        )?;
                                    }

                                    let settlement_row = CreditSettlementRow {
                                        id: id_generator.generate_id(),
                                        request_record_id: inserted.record_id,
                                        cost_fact_id: initial_cost_fact_id
                                            .ok_or(EvidenceTransactionError::Injected)?,
                                        credit_account_id: settlement.credit_account_id,
                                        fx_rate_fact_id: settlement.fx_rate_fact_id,
                                        status: settlement.status,
                                        source_currency: settlement
                                            .source_currency
                                            .as_ref()
                                            .map(|currency| currency.as_str().to_string()),
                                        source_amount_picos: settlement.source_amount_picos,
                                        account_currency: settlement.account_currency,
                                        converted_amount_picos: settlement.converted_amount_picos,
                                        credit_transaction_id: transaction
                                            .as_ref()
                                            .map(|transaction| transaction.id),
                                        unknown_exposure_delta: i64::try_from(
                                            settlement.unknown_exposure_delta,
                                        )
                                        .map_err(|_| EvidenceTransactionError::Injected)?,
                                        failure_reason: settlement
                                            .failure_reason
                                            .map(|reason| reason.as_str().to_string()),
                                        created_at: inserted.persisted_at,
                                    };
                                    let affected = diesel_async::RunQueryDsl::execute(
                                        diesel::insert_into(credit_settlement::table)
                                            .values(CreditSettlementRowDb::to_db(&settlement_row)),
                                        &mut *conn,
                                    )
                                    .await?;
                                    if affected != 1 {
                                        return Err(EvidenceTransactionError::Injected);
                                    }
                                    fail_if(
                                        failpoint,
                                        PersistEnvelopeFailpoint::AfterCreditSettlementInsert,
                                    )?;

                                    let mutation = attempt_credit_balance_projection
                                        .as_ref()
                                        .ok_or(EvidenceTransactionError::Injected)?;
                                    apply_credit_projection_mutation(
                                        &mut projection,
                                        mutation,
                                        transaction.as_ref().map(|transaction| transaction.id),
                                        inserted.persisted_at,
                                    )?;
                                    let affected = diesel_async::RunQueryDsl::execute(
                                        diesel::update(credit_balance_projection::table.filter(
                                            credit_balance_projection::dsl::credit_account_id
                                                .eq(projection.credit_account_id),
                                        ))
                                        .set((
                                            credit_balance_projection::dsl::revision
                                                .eq(projection.revision),
                                            credit_balance_projection::dsl::available_amount_picos
                                                .eq(projection.available_amount_picos),
                                            credit_balance_projection::dsl::consumed_amount_picos
                                                .eq(projection.consumed_amount_picos),
                                            credit_balance_projection::dsl::unknown_exposure_count
                                                .eq(projection.unknown_exposure_count),
                                            credit_balance_projection::dsl::last_transaction_id
                                                .eq(projection.last_transaction_id),
                                            credit_balance_projection::dsl::updated_at
                                                .eq(projection.updated_at),
                                        )),
                                        &mut *conn,
                                    )
                                    .await?;
                                    if affected != 1 {
                                        return Err(EvidenceTransactionError::Injected);
                                    }
                                    fail_if(
                                        failpoint,
                                        PersistEnvelopeFailpoint::AfterCreditProjectionUpdate,
                                    )?;
                                    committed_credit_account = Some(credit_account_snapshot(
                                        account,
                                        projection,
                                    )?);
                                }

                                if let Some(evidence) = attempt_reported_cost_evidence.as_ref() {
                                    let row = encode_reported_cost_evidence_row(
                                        inserted.record_id,
                                        evidence,
                                    );
                                    let query = diesel::insert_into(reported_cost_evidence::table)
                                        .values(ReportedCostEvidenceRowDb::to_db(&row));
                                    let affected = diesel_async::RunQueryDsl::execute(
                                        query,
                                        &mut *conn,
                                    )
                                    .await?;
                                    if affected != 1 {
                                        return Err(EvidenceTransactionError::Injected);
                                    }
                                    fail_if(
                                        failpoint,
                                        PersistEnvelopeFailpoint::AfterReportedCostEvidenceInsert,
                                    )?;
                                }

                                let api_key_exists =
                                    diesel_async::RunQueryDsl::first::<i64>(
                                        api_key::table
                                            .filter(api_key::dsl::id.eq(inserted.api_key_id))
                                            .select(api_key::dsl::id),
                                        &mut *conn,
                                    )
                                    .await
                                    .optional()?
                                    .is_some();
                                if api_key_exists {
                                    let settled_at = inserted.persisted_at;
                                    let daily_rollup = NewApiKeyRollupDaily {
                                        api_key_id: inserted.api_key_id,
                                        day_bucket: day_bucket_start(inserted.completed_at),
                                        request_count: 1,
                                        known_token_lower_bound: attempt_known_token_lower_bound,
                                        token_usage_gap_count: attempt_token_usage_gap_count,
                                        last_request_at: Some(inserted.completed_at),
                                        created_at: settled_at,
                                        updated_at: settled_at,
                                    };
                                    let query = diesel::insert_into(api_key_rollup_daily::table)
                                        .values(NewApiKeyRollupDailyDb::to_db(&daily_rollup))
                                        .on_conflict((
                                            api_key_rollup_daily::dsl::api_key_id,
                                            api_key_rollup_daily::dsl::day_bucket,
                                        ))
                                        .do_update()
                                        .set((
                                            api_key_rollup_daily::dsl::request_count.eq(
                                                api_key_rollup_daily::dsl::request_count
                                                    + excluded(
                                                        api_key_rollup_daily::dsl::request_count,
                                                    ),
                                            ),
                                            api_key_rollup_daily::dsl::known_token_lower_bound.eq(
                                                api_key_rollup_daily::dsl::known_token_lower_bound
                                                    + excluded(
                                                        api_key_rollup_daily::dsl::known_token_lower_bound,
                                                    ),
                                            ),
                                            api_key_rollup_daily::dsl::token_usage_gap_count.eq(
                                                api_key_rollup_daily::dsl::token_usage_gap_count
                                                    + excluded(
                                                        api_key_rollup_daily::dsl::token_usage_gap_count,
                                                    ),
                                            ),
                                            api_key_rollup_daily::dsl::last_request_at.eq(excluded(
                                                api_key_rollup_daily::dsl::last_request_at,
                                            )),
                                            api_key_rollup_daily::dsl::updated_at.eq(excluded(
                                                api_key_rollup_daily::dsl::updated_at,
                                            )),
                                        ));
                                    diesel_async::RunQueryDsl::execute(query, &mut *conn).await?;

                                    let monthly_rollup = NewApiKeyRollupMonthly {
                                        api_key_id: inserted.api_key_id,
                                        month_bucket: month_bucket_start(inserted.completed_at),
                                        request_count: 1,
                                        known_token_lower_bound: attempt_known_token_lower_bound,
                                        token_usage_gap_count: attempt_token_usage_gap_count,
                                        last_request_at: Some(inserted.completed_at),
                                        created_at: settled_at,
                                        updated_at: settled_at,
                                    };
                                    let query = diesel::insert_into(api_key_rollup_monthly::table)
                                        .values(NewApiKeyRollupMonthlyDb::to_db(&monthly_rollup))
                                        .on_conflict((
                                            api_key_rollup_monthly::dsl::api_key_id,
                                            api_key_rollup_monthly::dsl::month_bucket,
                                        ))
                                        .do_update()
                                        .set((
                                            api_key_rollup_monthly::dsl::request_count.eq(
                                                api_key_rollup_monthly::dsl::request_count
                                                    + excluded(
                                                        api_key_rollup_monthly::dsl::request_count,
                                                    ),
                                            ),
                                            api_key_rollup_monthly::dsl::known_token_lower_bound.eq(
                                                api_key_rollup_monthly::dsl::known_token_lower_bound
                                                    + excluded(
                                                        api_key_rollup_monthly::dsl::known_token_lower_bound,
                                                    ),
                                            ),
                                            api_key_rollup_monthly::dsl::token_usage_gap_count.eq(
                                                api_key_rollup_monthly::dsl::token_usage_gap_count
                                                    + excluded(
                                                        api_key_rollup_monthly::dsl::token_usage_gap_count,
                                                    ),
                                            ),
                                            api_key_rollup_monthly::dsl::last_request_at.eq(
                                                excluded(
                                                    api_key_rollup_monthly::dsl::last_request_at,
                                                ),
                                            ),
                                            api_key_rollup_monthly::dsl::updated_at.eq(excluded(
                                                api_key_rollup_monthly::dsl::updated_at,
                                            )),
                                        ));
                                    diesel_async::RunQueryDsl::execute(query, &mut *conn).await?;
                                }
                                fail_if(
                                    failpoint,
                                    PersistEnvelopeFailpoint::AfterApiKeyRollupInsert,
                                )?;

                                let mut mapped_diagnostic_events = attempt_diagnostic_events;
                                for mapped in &mut mapped_diagnostic_events {
                                    mapped.set_request_record_id(inserted.record_id);
                                }
                                let new_event_rows = mapped_diagnostic_events
                                    .iter()
                                    .map(|mapped| {
                                        NewRequestDiagnosticEventRowDb::to_db(&mapped.event)
                                    })
                                    .collect::<Vec<_>>();
                                if !new_event_rows.is_empty() {
                                    let expected_count = new_event_rows.len();
                                    let inserted_count = insert_diagnostic_rows!(
                                        &mut *conn,
                                        request_diagnostic_event::table,
                                        new_event_rows
                                    );
                                    if inserted_count != expected_count {
                                        return Err(EvidenceTransactionError::Injected);
                                    }
                                }
                                let query = request_diagnostic_event::table
                                    .filter(
                                        request_diagnostic_event::dsl::request_record_id
                                            .eq(inserted.record_id),
                                    )
                                    .order(request_diagnostic_event::dsl::sequence.asc())
                                    .select(RequestDiagnosticEventRowDb::as_select());
                                let inserted_event_rows =
                                    diesel_async::RunQueryDsl::load::<
                                        RequestDiagnosticEventRowDb,
                                    >(query, &mut *conn)
                                    .await?
                                    .into_iter()
                                    .map(RequestDiagnosticEventRowDb::from_db)
                                    .collect::<Vec<_>>();
                                if inserted_event_rows.len() != mapped_diagnostic_events.len() {
                                    return Err(EvidenceTransactionError::Injected);
                                }
                                fail_if(
                                    failpoint,
                                    PersistEnvelopeFailpoint::AfterDiagnosticEventInsert,
                                )?;

                                let mut source_rows: Vec<
                                    request_diagnostic::NewRequestDiagnosticSourceRow,
                                > = Vec::new();
                                let mut acl_rows: Vec<
                                    request_diagnostic::NewRequestDiagnosticAclRow,
                                > = Vec::new();
                                let mut governance_rows: Vec<
                                    request_diagnostic::NewRequestDiagnosticGovernanceRow,
                                > = Vec::new();
                                let mut usage_rows: Vec<
                                    request_diagnostic::NewRequestDiagnosticUsageRow,
                                > = Vec::new();
                                let mut billing_rows: Vec<
                                    request_diagnostic::NewRequestDiagnosticBillingRow,
                                > = Vec::new();
                                let mut provider_key_rows: Vec<
                                    request_diagnostic::NewRequestDiagnosticProviderKeyRow,
                                > = Vec::new();
                                let mut patch_evaluation_rows: Vec<
                                    request_diagnostic::NewRequestDiagnosticPatchEvaluationRow,
                                > = Vec::new();
                                let mut patch_layer_rows: Vec<
                                    request_diagnostic::NewRequestDiagnosticPatchLayerRow,
                                > = Vec::new();
                                let mut patch_rule_rows: Vec<
                                    request_diagnostic::NewRequestDiagnosticPatchRuleRow,
                                > = Vec::new();
                                let mut patch_conflict_rows: Vec<
                                    request_diagnostic::NewRequestDiagnosticPatchConflictRow,
                                > = Vec::new();
                                let mut transform_segment_rows: Vec<
                                    request_diagnostic::NewRequestDiagnosticTransformSegmentRow,
                                > = Vec::new();
                                let mut transform_issue_rows: Vec<
                                    request_diagnostic::NewRequestDiagnosticTransformIssueRow,
                                > = Vec::new();
                                let mut truncation_rows: Vec<
                                    request_diagnostic::NewRequestDiagnosticTruncationRow,
                                > = Vec::new();

                                for (mut mapped, inserted_event) in mapped_diagnostic_events
                                    .into_iter()
                                    .zip(inserted_event_rows)
                                {
                                    if i32::from(mapped.event.sequence)
                                        != inserted_event.sequence
                                        || mapped.event.request_id != inserted_event.request_id
                                        || mapped.event.request_record_id
                                            != inserted_event.request_record_id
                                    {
                                        return Err(EvidenceTransactionError::Injected);
                                    }
                                    mapped.detail.set_event_id(inserted_event.event_id);
                                    match mapped.detail {
                                        MappedRequestDiagnosticDetail::Source(row) => {
                                            source_rows.push(row)
                                        }
                                        MappedRequestDiagnosticDetail::Acl(row) => acl_rows.push(row),
                                        MappedRequestDiagnosticDetail::Governance(row) => {
                                            governance_rows.push(row)
                                        }
                                        MappedRequestDiagnosticDetail::Usage(row) => {
                                            usage_rows.push(row)
                                        }
                                        MappedRequestDiagnosticDetail::Billing(row) => {
                                            billing_rows.push(row)
                                        }
                                        MappedRequestDiagnosticDetail::ProviderKey(row) => {
                                            provider_key_rows.push(row)
                                        }
                                        MappedRequestDiagnosticDetail::PatchEvaluation(row) => {
                                            patch_evaluation_rows.push(row)
                                        }
                                        MappedRequestDiagnosticDetail::PatchLayer(row) => {
                                            patch_layer_rows.push(row)
                                        }
                                        MappedRequestDiagnosticDetail::PatchRule(row) => {
                                            patch_rule_rows.push(row)
                                        }
                                        MappedRequestDiagnosticDetail::PatchConflict(row) => {
                                            patch_conflict_rows.push(row)
                                        }
                                        MappedRequestDiagnosticDetail::TransformSegment(row) => {
                                            transform_segment_rows.push(row)
                                        }
                                        MappedRequestDiagnosticDetail::TransformIssue(row) => {
                                            transform_issue_rows.push(row)
                                        }
                                        MappedRequestDiagnosticDetail::Truncation(row) => {
                                            truncation_rows.push(row)
                                        }
                                    }
                                }

                                macro_rules! insert_detail_rows {
                                    ($counter:ident, $rows:ident, $table:ident, $db_row:ident, $kind:ident) => {
                                        if !$rows.is_empty() {
                                            let db_rows = $rows
                                                .iter()
                                                .map($db_row::to_db)
                                                .collect::<Vec<_>>();
                                            $counter = $counter
                                                .checked_add(
                                                    insert_diagnostic_rows!(
                                                        &mut *conn,
                                                        $table::table,
                                                        db_rows
                                                    ),
                                                )
                                                .ok_or(EvidenceTransactionError::Injected)?;
                                            fail_if(
                                                failpoint,
                                                PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(
                                                    DiagnosticDetailTable::$kind,
                                                ),
                                            )?;
                                        }
                                    };
                                }

                                let mut detail_rows_inserted = 0_usize;
                                insert_detail_rows!(
                                    detail_rows_inserted,
                                    source_rows,
                                    request_diagnostic_source,
                                    NewRequestDiagnosticSourceRowDb,
                                    Source
                                );
                                insert_detail_rows!(
                                    detail_rows_inserted,
                                    acl_rows,
                                    request_diagnostic_acl,
                                    NewRequestDiagnosticAclRowDb,
                                    Acl
                                );
                                insert_detail_rows!(
                                    detail_rows_inserted,
                                    governance_rows,
                                    request_diagnostic_governance,
                                    NewRequestDiagnosticGovernanceRowDb,
                                    Governance
                                );
                                insert_detail_rows!(
                                    detail_rows_inserted,
                                    usage_rows,
                                    request_diagnostic_usage,
                                    NewRequestDiagnosticUsageRowDb,
                                    Usage
                                );
                                insert_detail_rows!(
                                    detail_rows_inserted,
                                    billing_rows,
                                    request_diagnostic_billing,
                                    NewRequestDiagnosticBillingRowDb,
                                    Billing
                                );
                                insert_detail_rows!(
                                    detail_rows_inserted,
                                    provider_key_rows,
                                    request_diagnostic_provider_key,
                                    NewRequestDiagnosticProviderKeyRowDb,
                                    ProviderKey
                                );
                                insert_detail_rows!(
                                    detail_rows_inserted,
                                    patch_evaluation_rows,
                                    request_diagnostic_patch_evaluation,
                                    NewRequestDiagnosticPatchEvaluationRowDb,
                                    PatchEvaluation
                                );
                                insert_detail_rows!(
                                    detail_rows_inserted,
                                    patch_layer_rows,
                                    request_diagnostic_patch_layer,
                                    NewRequestDiagnosticPatchLayerRowDb,
                                    PatchLayer
                                );
                                insert_detail_rows!(
                                    detail_rows_inserted,
                                    patch_rule_rows,
                                    request_diagnostic_patch_rule,
                                    NewRequestDiagnosticPatchRuleRowDb,
                                    PatchRule
                                );
                                insert_detail_rows!(
                                    detail_rows_inserted,
                                    patch_conflict_rows,
                                    request_diagnostic_patch_conflict,
                                    NewRequestDiagnosticPatchConflictRowDb,
                                    PatchConflict
                                );
                                insert_detail_rows!(
                                    detail_rows_inserted,
                                    transform_segment_rows,
                                    request_diagnostic_transform_segment,
                                    NewRequestDiagnosticTransformSegmentRowDb,
                                    TransformSegment
                                );
                                insert_detail_rows!(
                                    detail_rows_inserted,
                                    transform_issue_rows,
                                    request_diagnostic_transform_issue,
                                    NewRequestDiagnosticTransformIssueRowDb,
                                    TransformIssue
                                );
                                insert_detail_rows!(
                                    detail_rows_inserted,
                                    truncation_rows,
                                    request_diagnostic_truncation,
                                    NewRequestDiagnosticTruncationRowDb,
                                    Truncation
                                );
                                if detail_rows_inserted
                                    != usize::try_from(diagnostic_event_count)
                                        .map_err(|_| EvidenceTransactionError::Injected)?
                                {
                                    return Err(EvidenceTransactionError::Injected);
                                }

                                let artifact_rows = attempt_artifact_initial_manifests
                                    .iter()
                                    .map(|manifest| {
                                        NewRequestArtifactRow::try_from_manifest(
                                            inserted.record_id,
                                            manifest,
                                        )
                                        .map_err(|_| EvidenceTransactionError::Injected)
                                    })
                                    .collect::<Result<Vec<_>, _>>()?;
                                if !artifact_rows.is_empty() {
                                    let db_rows = artifact_rows
                                        .iter()
                                        .map(NewRequestArtifactRowDb::to_db)
                                        .collect::<Vec<_>>();
                                    let inserted_count = insert_diagnostic_rows!(
                                        &mut *conn,
                                        request_artifact::table,
                                        &db_rows
                                    );
                                    if inserted_count != artifact_rows.len() {
                                        return Err(EvidenceTransactionError::Injected);
                                    }
                                }
                                fail_if(failpoint, PersistEnvelopeFailpoint::AfterArtifactInsert)?;

                                let receipt = NewRequestEvidenceEnvelopeReceiptRow {
                                    request_id: attempt_request_id,
                                    request_record_id: inserted.record_id,
                                    schema_version,
                                    content_sha256: attempt_content_sha256,
                                    diagnostic_event_count,
                                    artifact_count,
                                    usage_fact_present,
                                    cost_fact_present,
                                    credit_settlement_present,
                                    credit_transaction_count,
                                    persisted_at: inserted.persisted_at,
                                };
                                let query =
                                    diesel::insert_into(request_evidence_envelope_receipt::table)
                                        .values(NewRequestEvidenceEnvelopeReceiptRowDb::to_db(
                                            &receipt,
                                        ));
                                diesel_async::RunQueryDsl::execute(query, &mut *conn).await?;
                                fail_if(
                                    failpoint,
                                    PersistEnvelopeFailpoint::AfterReceiptInsert,
                                )?;

                                Ok(PersistOutcome::Inserted {
                                    request_record_id: inserted.record_id,
                                    credit_account: committed_credit_account,
                                })
                            })
                            .await;

                        let outcome = match transaction_result {
                            Ok(outcome) => outcome,
                            Err(error) if is_unique_violation(&error) => {
                                let query = request_evidence_envelope_receipt::table
                                    .filter(
                                        request_evidence_envelope_receipt::dsl::request_id
                                            .eq(&lookup_request_id),
                                    )
                                    .select(RequestEvidenceEnvelopeReceiptRowDb::as_select());
                                let receipt = diesel_async::RunQueryDsl::first::<
                                    RequestEvidenceEnvelopeReceiptRowDb,
                                >(query, &mut **conn)
                                .await
                                .optional()
                                .map_err(|error| classify_diesel_error(error, backend))?
                                .map(|row| row.from_db());
                                if let Some(receipt) = receipt {
                                    outcome_for_receipt(
                                        &receipt,
                                        schema_version,
                                        &lookup_content_sha256,
                                        diagnostic_event_count,
                                        artifact_count,
                                        usage_fact_present,
                                        cost_fact_present,
                                        credit_settlement_present,
                                        credit_transaction_count,
                                    )
                                } else {
                                    let query = request_record::table
                                        .filter(
                                            request_record::dsl::request_id
                                                .eq(&lookup_request_id),
                                        )
                                        .select(request_record::dsl::record_id);
                                    match diesel_async::RunQueryDsl::first::<i64>(
                                        query,
                                        &mut **conn,
                                    )
                                    .await
                                    .optional()
                                    .map_err(|error| classify_diesel_error(error, backend))?
                                    {
                                        Some(existing_request_record_id) => {
                                            let query = request_evidence_envelope_receipt::table
                                                .filter(
                                                    request_evidence_envelope_receipt::dsl::request_id
                                                        .eq(&lookup_request_id),
                                                )
                                                .select(RequestEvidenceEnvelopeReceiptRowDb::as_select());
                                            let committed_receipt = diesel_async::RunQueryDsl::first::<
                                                RequestEvidenceEnvelopeReceiptRowDb,
                                            >(query, &mut **conn)
                                            .await
                                            .optional()
                                            .map_err(|error| classify_diesel_error(error, backend))?
                                            .map(|row| row.from_db());
                                            if let Some(receipt) = committed_receipt {
                                                outcome_for_receipt(
                                                    &receipt,
                                                    schema_version,
                                                    &lookup_content_sha256,
                                                    diagnostic_event_count,
                                                    artifact_count,
                                                    usage_fact_present,
                                                    cost_fact_present,
                                                    credit_settlement_present,
                                                    credit_transaction_count,
                                                )
                                            } else {
                                                PersistOutcome::Conflict {
                                                    existing_request_record_id,
                                                    conflict_kind: EvidenceConflictKind::RecordWithoutReceipt,
                                                }
                                            }
                                        }
                                        None => {
                                            return Err(EvidencePersistenceError::Permanent {
                                                category: EvidenceErrorCategory::Constraint,
                                            });
                                        }
                                    }
                                }
                            }
                            Err(error) => return Err(classify_transaction_error(error, backend)),
                        };

                        if failpoint == PersistEnvelopeFailpoint::AfterCommitAmbiguous {
                            return Err(EvidencePersistenceError::Transient {
                                category: EvidenceErrorCategory::OperationDeadline,
                            });
                        }
                        Ok(outcome)
                        }
                    )
                })
            })
            .await;

        match result {
            Ok(outcome) => Ok(outcome),
            Err(error) if error.may_have_committed() => {
                match Self::resolve_existing_envelope(
                    database,
                    &request_id,
                    schema_version,
                    &content_sha256,
                    diagnostic_event_count,
                    artifact_count,
                    usage_fact_present,
                    cost_fact_present,
                    credit_settlement_present,
                    credit_transaction_count,
                )
                .await
                {
                    Ok(Some(outcome)) => Ok(outcome),
                    Ok(None) | Err(_) => Err(error),
                }
            }
            Err(error) => Err(error),
        }
    }

    async fn resolve_existing_envelope(
        database: &DatabaseRuntime,
        request_id: &str,
        schema_version: i32,
        content_sha256: &str,
        diagnostic_event_count: i32,
        artifact_count: i32,
        usage_fact_present: bool,
        cost_fact_present: bool,
        credit_settlement_present: bool,
        credit_transaction_count: i32,
    ) -> Result<Option<PersistOutcome>, EvidencePersistenceError> {
        let request_id = request_id.to_string();
        let content_sha256 = content_sha256.to_string();
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel::OptionalExtension;

                        let query = request_evidence_envelope_receipt::table
                            .filter(
                                request_evidence_envelope_receipt::dsl::request_id.eq(&request_id),
                            )
                            .select(RequestEvidenceEnvelopeReceiptRowDb::as_select());
                        let receipt = diesel_async::RunQueryDsl::first::<
                            RequestEvidenceEnvelopeReceiptRowDb,
                        >(query, &mut **conn)
                        .await
                        .optional()
                        .map_err(|error| classify_diesel_error(error, backend))?
                        .map(|row| row.from_db());
                        if let Some(receipt) = receipt {
                            return Ok(Some(outcome_for_receipt(
                                &receipt,
                                schema_version,
                                &content_sha256,
                                diagnostic_event_count,
                                artifact_count,
                                usage_fact_present,
                                cost_fact_present,
                                credit_settlement_present,
                                credit_transaction_count,
                            )));
                        }

                        let query = request_record::table
                            .filter(request_record::dsl::request_id.eq(&request_id))
                            .select(request_record::dsl::record_id);
                        let existing_record_id =
                            diesel_async::RunQueryDsl::first::<i64>(query, &mut **conn)
                                .await
                                .optional()
                                .map_err(|error| classify_diesel_error(error, backend))?;
                        let Some(existing_request_record_id) = existing_record_id else {
                            return Ok(None);
                        };

                        let query = request_evidence_envelope_receipt::table
                            .filter(
                                request_evidence_envelope_receipt::dsl::request_id.eq(&request_id),
                            )
                            .select(RequestEvidenceEnvelopeReceiptRowDb::as_select());
                        let committed_receipt = diesel_async::RunQueryDsl::first::<
                            RequestEvidenceEnvelopeReceiptRowDb,
                        >(query, &mut **conn)
                        .await
                        .optional()
                        .map_err(|error| classify_diesel_error(error, backend))?
                        .map(|row| row.from_db());
                        Ok(Some(match committed_receipt {
                            Some(receipt) => outcome_for_receipt(
                                &receipt,
                                schema_version,
                                &content_sha256,
                                diagnostic_event_count,
                                artifact_count,
                                usage_fact_present,
                                cost_fact_present,
                                credit_settlement_present,
                                credit_transaction_count,
                            ),
                            None => PersistOutcome::Conflict {
                                existing_request_record_id,
                                conflict_kind: EvidenceConflictKind::RecordWithoutReceipt,
                            },
                        }))
                    })
                })
            })
            .await
    }
}
