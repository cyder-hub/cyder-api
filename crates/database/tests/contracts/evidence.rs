//! Native request graph, transaction ownership, source and safe diagnostics contracts.
use cyder_database::{
    TestDatabase,
    credit_account::WalletRepository as Wallets,
    terminal::*,
    test_support::{terminal as fixture, terminal_read::load_terminal},
};
use cyder_domain::{
    cost::accounting::AccountingMode,
    request_evidence::{TransformPhase, TransformReasonCode, TransformSemanticUnit, facts::*},
};
use diesel::{
    Connection, QueryableByName, RunQueryDsl,
    sql_types::{BigInt, Text},
};
use std::{num::NonZeroU64, time::Duration};

#[derive(QueryableByName)]
struct Number {
    #[diesel(sql_type=BigInt)]
    value: i64,
}
fn scalar(db: &TestDatabase, sql: &str) -> i64 {
    if db.database_url().starts_with("postgres") {
        diesel::sql_query(sql)
            .get_result::<Number>(&mut diesel::PgConnection::establish(db.database_url()).unwrap())
            .unwrap()
            .value
    } else {
        diesel::sql_query(sql)
            .get_result::<Number>(
                &mut diesel::SqliteConnection::establish(db.database_url()).unwrap(),
            )
            .unwrap()
            .value
    }
}
#[derive(Debug, QueryableByName, PartialEq, Eq)]
struct Bodies {
    #[diesel(sql_type=Text)]
    detail_json: String,
    #[diesel(sql_type=Text)]
    billing_json: String,
}
fn bodies(db: &TestDatabase) -> Bodies {
    let sql =
        "SELECT detail_json,billing_json FROM request_record_data WHERE request_record_id=9001";
    if db.database_url().starts_with("postgres") {
        diesel::sql_query(sql)
            .get_result(&mut diesel::PgConnection::establish(db.database_url()).unwrap())
            .unwrap()
    } else {
        diesel::sql_query(sql)
            .get_result(&mut diesel::SqliteConnection::establish(db.database_url()).unwrap())
            .unwrap()
    }
}
fn diagnostic() -> Diagnostic {
    Diagnostic {
        request: DiagnosticSide {
            events: vec![TransformEvent {
                phase: TransformPhase::RequestEncode,
                semantic_object: TransformSemanticUnit::RequestEnvelope,
                action: TransformEventAction::Supplement,
                reason_code: TransformReasonCode::SyntheticAnthropicMaxTokens,
                impact: TransformEventImpact::Equivalent,
                occurrence_count: NonZeroU64::new(3).unwrap(),
                parameters: TransformSafeParameters {
                    default_max_tokens: Some(1024),
                    ..Default::default()
                },
            }],
            unavailable_reason: None,
        },
        response: DiagnosticSide {
            events: vec![],
            unavailable_reason: Some(DiagnosticUnavailableReason::ObservationFailed),
        },
    }
}
fn with_observations(id: i64) -> TerminalRequestInput {
    fixture::extend_observations(
        fixture::input_with_tool(id),
        RequestSource::AdminDiagnostic,
        TransformStatus::Converted,
        TransformStatus::Lossy,
        Some(diagnostic()),
    )
}
fn assert_empty_graph(db: &TestDatabase) {
    for table in [
        "request_record",
        "request_record_data",
        "request_record_tool",
        "request_artifact",
        "request_sensitive_content_summary",
    ] {
        assert_eq!(
            scalar(db, &format!("SELECT COUNT(*) AS value FROM {table}")),
            0,
            "{table}"
        );
    }
    assert_eq!(
        scalar(
            db,
            "SELECT COUNT(*) AS value FROM credit_transaction WHERE kind='COST_DEBIT'"
        ),
        0
    );
}

async fn atomic(db: TestDatabase) {
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    fixture::seed_tool(&db).await;
    let input = with_observations(9001);
    input.verify_first_write().unwrap();
    let original = Wallets::get(&db, 7).await.unwrap();
    for fault in [
        TerminalWriteFault::AfterRoot,
        TerminalWriteFault::AfterData,
        TerminalWriteFault::AfterTool,
        TerminalWriteFault::AfterArtifacts,
        TerminalWriteFault::AfterAuxiliary,
        TerminalWriteFault::AfterWallet,
        TerminalWriteFault::AfterLedger,
    ] {
        assert!(
            matches!(
                TerminalStore::persist_with_test_control(
                    &db,
                    input.clone(),
                    TerminalWriteControl::with_fault(fault)
                )
                .await,
                Err(TerminalStoreError::InjectedFailure)
            ),
            "{fault:?}"
        );
        assert_empty_graph(&db);
        assert_eq!(Wallets::get(&db, 7).await.unwrap(), original);
    }
    let TerminalPersistOutcome::Inserted(commit) =
        TerminalStore::persist(&db, input.clone()).await.unwrap()
    else {
        panic!("first native insert")
    };
    let loaded = load_terminal(&db, &commit.request_id).await.unwrap();
    assert_eq!(loaded, *input.terminal());
    assert_eq!(
        loaded.input().record.request_source,
        RequestSource::AdminDiagnostic
    );
    assert_eq!(
        loaded.input().record.upstream_request_sent_after_ms,
        Some(0)
    );
    assert_eq!(loaded.input().data.diagnostic_json, Some(diagnostic()));
    assert_eq!(commit.persisted_at, 110);
    let wallet = commit.wallet.unwrap();
    assert_eq!(wallet.amounts().consumed(), 11);
    assert_eq!(wallet.amounts().available(), -6);
    assert_eq!(wallet.revision(), 1);
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS value FROM credit_transaction WHERE request_record_id=9001 AND user_id=7 AND kind='COST_DEBIT' AND amount_picos=-11"
        ),
        1
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS value FROM request_sensitive_content_summary"
        ),
        1
    );
    assert_eq!(
        scalar(&db, "SELECT COUNT(*) AS value FROM operation_audit"),
        0
    );
    db.execute_batch("UPDATE request_artifact SET object_state='MISSING',object_state_updated_at=111 WHERE request_record_id=9001").await.unwrap();
    let mut retry = input.terminal().input().clone();
    retry.record.requested_model_name = Some("different retry body".into());
    retry.data.diagnostic_json = None;
    let retry = TerminalRequestInput::new(
        TerminalRecord::try_new(retry).unwrap(),
        input.rated().clone(),
        None,
        None,
    );
    assert!(
        retry.verify_first_write().is_err(),
        "a replay must be found before current recalculation"
    );
    assert!(matches!(
        TerminalStore::persist(&db, retry).await.unwrap(),
        TerminalPersistOutcome::Existing(_)
    ));
    assert_eq!(Wallets::get(&db, 7).await.unwrap(), wallet);
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS value FROM credit_transaction WHERE kind='COST_DEBIT'"
        ),
        1
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS value FROM request_record WHERE request_source='ADMIN_DIAGNOSTIC'"
        ),
        1
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT object_state_updated_at AS value FROM request_artifact WHERE request_record_id=9001 AND object_state='MISSING'"
        ),
        111
    );
    db.runtime().close_and_drain().await;
}

async fn real_ledger_failure(db: TestDatabase) {
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    let before = Wallets::get(&db, 7).await.unwrap();
    let postgres = db.database_url().starts_with("postgres");
    db.execute_batch(if postgres {
        "CREATE FUNCTION synthetic_debit_fail() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.kind='COST_DEBIT' THEN RAISE EXCEPTION 'synthetic ledger failure'; END IF; RETURN NEW; END $$; CREATE TRIGGER synthetic_debit_fail BEFORE INSERT ON credit_transaction FOR EACH ROW EXECUTE FUNCTION synthetic_debit_fail();"
    } else {
        "CREATE TRIGGER synthetic_debit_fail BEFORE INSERT ON credit_transaction WHEN NEW.kind='COST_DEBIT' BEGIN SELECT RAISE(ABORT,'synthetic ledger failure'); END;"
    }).await.unwrap();
    let error = TerminalStore::persist(
        &db,
        fixture::input(9001, AccountingMode::WalletAndCost, None),
    )
    .await
    .unwrap_err();
    assert!(
        format!("{error:?}").contains("synthetic ledger failure"),
        "{error:?}"
    );
    assert_empty_graph(&db);
    assert_eq!(Wallets::get(&db, 7).await.unwrap(), before);
    db.execute_batch(if postgres {
        "DROP TRIGGER synthetic_debit_fail ON credit_transaction; DROP FUNCTION synthetic_debit_fail();"
    } else {
        "DROP TRIGGER synthetic_debit_fail;"
    })
    .await
    .unwrap();
    TerminalStore::persist(
        &db,
        fixture::input(9001, AccountingMode::WalletAndCost, None),
    )
    .await
    .unwrap();
    assert_eq!(Wallets::get(&db, 7).await.unwrap().amounts().consumed(), 10);
    db.runtime().close_and_drain().await;
}

async fn replay_and_identity(db: TestDatabase) {
    fixture::seed(&db, AccountingMode::WalletOnly, true).await;
    let input = fixture::input(9001, AccountingMode::WalletOnly, None);
    assert!(matches!(
        TerminalStore::persist_with_test_control(
            &db,
            input.clone(),
            TerminalWriteControl::with_fault(TerminalWriteFault::LostReplyAfterCommit)
        )
        .await,
        Err(TerminalStoreError::Persistence(
            cyder_database::error::PersistenceError::ResultChannelClosed
        ))
    ));
    let mut tasks = vec![];
    for _ in 0..8 {
        let db = db.runtime();
        let input = input.clone();
        tasks.push(tokio::spawn(async move {
            TerminalStore::persist(&db, input).await.unwrap()
        }));
    }
    for task in tasks {
        assert!(matches!(
            task.await.unwrap(),
            TerminalPersistOutcome::Existing(_)
        ));
    }
    let wallet = Wallets::get(&db, 7).await.unwrap();
    assert_eq!(wallet.amounts().consumed(), 10);
    assert_eq!(wallet.revision(), 1);
    assert_eq!(
        scalar(&db, "SELECT COUNT(*) AS value FROM request_record"),
        1
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS value FROM credit_transaction WHERE kind='COST_DEBIT'"
        ),
        1
    );
    let mut first_submissions = vec![];
    for _ in 0..8 {
        let db = db.runtime();
        first_submissions.push(tokio::spawn(async move {
            TerminalStore::persist(&db, fixture::input(9002, AccountingMode::WalletOnly, None))
                .await
                .unwrap()
        }));
    }
    let mut inserted = 0;
    for task in first_submissions {
        if matches!(task.await.unwrap(), TerminalPersistOutcome::Inserted(_)) {
            inserted += 1;
        }
    }
    assert_eq!(inserted, 1);
    let wallet = Wallets::get(&db, 7).await.unwrap();
    assert_eq!(wallet.amounts().consumed(), 20);
    assert_eq!(wallet.revision(), 2);
    assert_eq!(
        scalar(&db, "SELECT COUNT(*) AS value FROM request_record"),
        2
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS value FROM credit_transaction WHERE kind='COST_DEBIT'"
        ),
        2
    );
    for (different_record, different_uuid, different_owner) in [
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        let mut changed = input.terminal().input().clone();
        if different_record {
            changed.record.record_id = FactId::try_new(9002).unwrap();
            changed.data.request_record_id = changed.record.record_id;
            changed.artifacts[0].request_record_id = changed.record.record_id;
        }
        if different_uuid {
            changed.record.request_id = cyder_domain::request_evidence::RequestRecordId::parse(
                &uuid::Uuid::from_u128(9002).to_string(),
            )
            .unwrap();
        }
        if different_owner {
            changed.record.api_key_credential_id = Some(FactId::try_new(999).unwrap());
        }
        let input = TerminalRequestInput::new(
            TerminalRecord::try_new(changed).unwrap(),
            input.rated().clone(),
            None,
            None,
        );
        let error = TerminalStore::persist(&db, input).await.unwrap_err();
        if different_owner {
            assert!(matches!(error, TerminalStoreError::OwnerMismatch));
        } else {
            assert!(matches!(error, TerminalStoreError::IdempotencyConflict));
        }
    }
    assert_eq!(Wallets::get(&db, 7).await.unwrap(), wallet);
    db.runtime().close_and_drain().await;
}

async fn owned_and_references(db: TestDatabase) {
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    let before = Wallets::get(&db, 7).await.unwrap();
    let missing = fixture::input(9001, AccountingMode::WalletAndCost, Some((999, 800)));
    missing.verify_first_write().unwrap();
    assert!(matches!(
        TerminalStore::persist(&db, missing).await,
        Err(TerminalStoreError::HistoricalReference("adjustment"))
    ));
    assert_empty_graph(&db);
    assert_eq!(Wallets::get(&db, 7).await.unwrap(), before);
    let gate = TerminalWriteBarrier::default();
    let control = TerminalWriteControl::with_barrier(gate.clone());
    let runtime = db.runtime();
    let task = tokio::spawn(async move {
        TerminalStore::persist_with_test_control(
            &runtime,
            fixture::input(9001, AccountingMode::WalletAndCost, None),
            control,
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(5), gate.wait_until_locked())
        .await
        .unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    gate.release();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if scalar(
                &db,
                "SELECT COUNT(*) AS value FROM request_record WHERE record_id=9001",
            ) == 1
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(Wallets::get(&db, 7).await.unwrap().amounts().consumed(), 10);
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS value FROM credit_transaction WHERE kind='COST_DEBIT'"
        ),
        1
    );
    db.runtime().close_and_drain().await;
}

async fn mode(db: TestDatabase, mode: AccountingMode) {
    fixture::seed(&db, mode, mode.requires_wallet()).await;
    let input = fixture::input(9001, mode, None);
    let result = TerminalStore::persist(&db, input.clone()).await.unwrap();
    let TerminalPersistOutcome::Inserted(commit) = result else {
        panic!("initial graph")
    };
    assert_eq!(
        load_terminal(&db, &commit.request_id).await.unwrap(),
        *input.terminal()
    );
    if mode.requires_wallet() {
        assert!(commit.wallet.is_some());
    } else {
        assert!(commit.wallet.is_none());
        assert_eq!(
            input
                .terminal()
                .input()
                .data
                .primary_wallet_settlement_status,
            WalletSettlementStatus::NotRequired
        );
        assert_eq!(
            scalar(&db, "SELECT COUNT(*) AS value FROM credit_account"),
            0
        );
        assert_eq!(
            scalar(
                &db,
                "SELECT COUNT(*) AS value FROM credit_transaction WHERE kind='COST_DEBIT'"
            ),
            0
        );
    }
    db.runtime().close_and_drain().await;
}
async fn wallet_only(db: TestDatabase) {
    mode(db, AccountingMode::WalletOnly).await;
}
async fn cost_only(db: TestDatabase) {
    mode(db, AccountingMode::CostOnly).await;
}
async fn valuation_only(db: TestDatabase) {
    mode(db, AccountingMode::ValuationOnly).await;
}

async fn base_reads(db: TestDatabase) {
    use cyder_database::query::{RequestFilters, RequestQueryRepository as Query};
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    fixture::seed_tool(&db).await;
    let diagnostic = with_observations(9001);
    let request_id = diagnostic
        .terminal()
        .input()
        .record
        .request_id
        .as_str()
        .to_owned();
    TerminalStore::persist(&db, diagnostic.clone())
        .await
        .unwrap();
    TerminalStore::persist(
        &db,
        fixture::input(9002, AccountingMode::WalletAndCost, None),
    )
    .await
    .unwrap();
    let summary = Query::get_request(&db, request_id.clone()).await.unwrap();
    assert_eq!(summary.record.request_source, "ADMIN_DIAGNOSTIC");
    assert_eq!(summary.record.upstream_request_sent_after_ms, Some(0));
    assert_eq!(summary.data.request_transform_status, "CONVERTED");
    assert_eq!(summary.data.response_transform_status, "LOSSY");
    let json = serde_json::to_value(&summary).unwrap();
    assert!(json.get("diagnostic_json").is_none());
    assert!(json.get("diagnostic_case_id").is_none());
    assert!(json.get("diagnostic_entry_kind").is_none());

    assert!(json.get("diagnostic_step_ordinal").is_none());
    let artifact_context =
        cyder_database::request_artifact::RequestArtifactRepository::get_record_context(
            &db,
            &request_id,
        )
        .await
        .unwrap();
    assert_eq!(
        artifact_context.artifacts.len(),
        diagnostic.terminal().input().artifacts.len()
    );
    let detail = Query::get_detail(&db, request_id.clone()).await.unwrap();
    assert_eq!(
        detail.detail,
        diagnostic.terminal().input().data.detail_json
    );
    assert_eq!(
        detail.billing,
        diagnostic.terminal().input().data.billing_json
    );
    assert!(detail.history.primary.is_some() && detail.history.tools[0].owner.is_some());
    assert!(
        Query::get_user_request(&db, 7, request_id.clone())
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        Query::get_user_detail(&db, 7, request_id.clone())
            .await
            .unwrap()
            .is_none()
    );
    let standard_id = uuid::Uuid::from_u128(9002).hyphenated().to_string();
    assert!(
        Query::get_user_detail(&db, 7, standard_id)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        Query::get_user_request(&db, 999, request_id.clone())
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        Query::get_user_detail(&db, 999, request_id.clone())
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        Query::get_user_request(&db, 0, request_id.clone())
            .await
            .is_err()
    );
    assert!(Query::get_user_detail(&db, 0, request_id).await.is_err());
    for (source, expected_id) in [("STANDARD", 9002), ("ADMIN_DIAGNOSTIC", 9001)] {
        let page = Query::list_numbered(
            &db,
            RequestFilters {
                request_source: Some(source.into()),
                user_id: Some(7),
                ..Default::default()
            },
            1000,
            1,
            50,
        )
        .await
        .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].record.record_id, expected_id);
        assert_eq!(
            page.items[0].record.api_key_id,
            Some(50),
            "same Key does not infer diagnostic source"
        );
    }
    assert!(
        Query::list_numbered(
            &db,
            RequestFilters {
                request_source: Some("ARBITRARY".into()),
                ..Default::default()
            },
            1000,
            1,
            50
        )
        .await
        .is_err()
    );
    db.runtime().close_and_drain().await;
}

async fn side_filters(db: TestDatabase) {
    use TransformStatus as S;
    use cyder_database::query::{RequestFilters, RequestQueryRepository as Query};
    use cyder_domain::enums::{
        ActualResponseMode, RequestRecordStatus, ResponseVisibility, UpstreamOutcome,
    };
    fixture::seed(&db, AccountingMode::CostOnly, false).await;
    let cases = [
        (S::NotExecuted, S::NotExecuted),
        (S::Passthrough, S::Passthrough),
        (S::Converted, S::Converted),
        (S::Lossy, S::Converted),
        (S::Converted, S::Lossy),
        (S::Rejected, S::NotExecuted),
        (S::Error, S::NotExecuted),
        (S::Converted, S::Rejected),
        (S::Converted, S::Error),
        (S::Unknown, S::Unknown),
    ];
    let mut expected = Vec::new();
    for (case, (request, response)) in cases.into_iter().enumerate() {
        for copy in 0..3 {
            let id = 36000 + i64::try_from(case * 3 + copy).unwrap();
            let input = fixture::input(id, AccountingMode::CostOnly, None);
            let mut graph = input.terminal().input().clone();
            let source = if copy == 1 {
                RequestSource::AdminDiagnostic
            } else {
                RequestSource::Standard
            };
            graph.record.request_source = source;
            graph.data.request_transform_status = request;
            graph.data.response_transform_status = response;
            graph.data.diagnostic_json = None;
            let input = if matches!(request, S::NotExecuted | S::Rejected | S::Error) {
                graph.artifacts.clear();
                graph.record.status = RequestRecordStatus::Error;
                graph.record.upstream_outcome = UpstreamOutcome::NotDispatched;
                graph.record.actual_response_mode = ActualResponseMode::NotFormed;
                graph.record.visibility = ResponseVisibility::NotVisible;
                graph.record.upstream_http_status = None;
                graph.record.upstream_request_sent_after_ms = None;
                graph.data.first_response_body_after_ms = None;
                graph.data.first_token_after_ms = None;
                graph.data.detail_json =
                    serde_json::from_value(serde_json::json!({"terminal_stage":"PRE_DISPATCH"}))
                        .unwrap();
                fixture::rated_input(graph, Default::default(), None)
            } else {
                if matches!(response, S::Rejected | S::Error) {
                    graph.artifacts.clear();
                    graph.record.status = RequestRecordStatus::Error;
                    graph.record.visibility = ResponseVisibility::NotVisible;
                    graph.data.detail_json.terminal_stage = TerminalStage::Transform;
                }
                TerminalRequestInput::new(
                    TerminalRecord::try_new(graph).unwrap(),
                    input.rated().clone(),
                    input.pricing().cloned().map(Box::new),
                    None,
                )
            };
            TerminalStore::persist(&db, input).await.unwrap();
            expected.push((id, source, request, response));
        }
    }
    expected.reverse();
    let statuses = [None]
        .into_iter()
        .chain(S::ALL.into_iter().map(Some))
        .collect::<Vec<_>>();
    for &request in &statuses {
        for &response in &statuses {
            for source in [
                None,
                Some(RequestSource::Standard),
                Some(RequestSource::AdminDiagnostic),
            ] {
                let ids = expected
                    .iter()
                    .filter(|(_, s, q, r)| {
                        source.is_none_or(|v| v == *s)
                            && request.is_none_or(|v| v == *q)
                            && response.is_none_or(|v| v == *r)
                    })
                    .map(|(id, ..)| *id)
                    .collect::<Vec<_>>();
                let filters = RequestFilters {
                    user_id: Some(7),
                    request_source: source.map(|v| v.as_str().into()),
                    request_transform_status: request.map(|v| v.as_str().into()),
                    response_transform_status: response.map(|v| v.as_str().into()),
                    ..Default::default()
                };
                let mut after = None;
                let mut cursor_ids = Vec::new();
                loop {
                    let page = Query::list_cursor(&db, filters.clone(), 1000, after, None, 2)
                        .await
                        .unwrap();
                    assert_eq!(
                        page.total,
                        ids.len() as i64,
                        "{source:?}/{request:?}/{response:?}"
                    );
                    cursor_ids.extend(page.items.iter().map(|v| v.record.record_id));
                    after = page.next;
                    if after.is_none() {
                        break;
                    }
                }
                assert_eq!(
                    cursor_ids, ids,
                    "cursor predicates must precede root counting/paging"
                );
                for page in 1..=(ids.len() / 2 + 2) {
                    let result = Query::list_numbered(&db, filters.clone(), 1000, page as i64, 2)
                        .await
                        .unwrap();
                    assert_eq!(result.total, ids.len() as i64);
                    let offset = ((page - 1) * 2).min(ids.len());
                    assert_eq!(
                        result
                            .items
                            .iter()
                            .map(|v| v.record.record_id)
                            .collect::<Vec<_>>(),
                        ids[offset..(offset + 2).min(ids.len())]
                    );
                }
            }
        }
    }
    for invalid in ["", "ARBITRARY", "LOSSY' OR 1=1 --"] {
        for request in [true, false] {
            let filters = RequestFilters {
                request_transform_status: request.then(|| invalid.to_owned()),
                response_transform_status: (!request).then(|| invalid.to_owned()),
                ..Default::default()
            };
            assert!(
                Query::list_numbered(&db, filters, 1000, 1, 2)
                    .await
                    .is_err()
            );
        }
    }
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS value FROM credit_transaction WHERE kind='COST_DEBIT'"
        ),
        0
    );
    db.runtime().close_and_drain().await;
}

// Corrupt only the owned fixture cell; retain all SQL validity/financial checks
// and restore the immutable trigger in the same transaction, within this owned fixture.
async fn corrupt_diagnostic_fixture_cell(db: &TestDatabase, field: &str, payload: &str) {
    assert!(matches!(field, "billing_json" | "diagnostic_json"));
    let (drop, restore) = if db.database_url().starts_with("postgres") {
        (
            "DROP TRIGGER trg_request_record_data_immutable ON request_record_data",
            "CREATE TRIGGER trg_request_record_data_immutable BEFORE UPDATE OR DELETE ON request_record_data FOR EACH ROW EXECUTE FUNCTION reject_fact_mutation()",
        )
    } else {
        (
            "DROP TRIGGER trg_request_record_data_immutable_update",
            "CREATE TRIGGER trg_request_record_data_immutable_update BEFORE UPDATE ON request_record_data BEGIN SELECT RAISE(ABORT,'fact is immutable'); END",
        )
    };
    db.execute_transactional_fixture_batch(format!("{drop}; UPDATE request_record_data SET {field}='{}' WHERE request_record_id=9001; {restore};",payload.replace('\'', "''"))).await.unwrap();
}

async fn diagnostic_projection_reads(db: TestDatabase) {
    use cyder_database::query::{
        DiagnosticAvailability as Availability, DiagnosticReadReason as Reason,
        RequestQueryRepository as Query,
    };
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    fixture::seed_tool(&db).await;
    let original = with_observations(9001);
    let id = original
        .terminal()
        .input()
        .record
        .request_id
        .as_str()
        .to_owned();
    TerminalStore::persist(&db, original.clone()).await.unwrap();
    let wallet = Wallets::get(&db, 7).await.unwrap();
    let before = bodies(&db);
    let view = Query::get_diagnostics(&db, id.clone()).await.unwrap();
    assert_eq!(view.request_source, RequestSource::AdminDiagnostic);
    assert_eq!(view.request_transform_status, TransformStatus::Converted);
    assert_eq!(view.response_transform_status, TransformStatus::Lossy);
    assert_eq!(view.detail, original.terminal().input().data.detail_json);
    assert_eq!(view.transform.request.availability, Availability::Complete);
    assert_eq!(view.transform.request.events[0].occurrence_count, "3");
    assert_eq!(
        view.transform.response.availability,
        Availability::Unavailable
    );
    assert_eq!(
        view.transform.response.unavailable_reason,
        Some(Reason::ObservationFailed)
    );
    assert!(
        serde_json::to_value(&view)
            .unwrap()
            .get("billing")
            .is_none()
    );
    corrupt_diagnostic_fixture_cell(
        &db,
        "billing_json",
        r#"{"UNRELATED":"SECRET_BILLING_MARKER"}"#,
    )
    .await;
    assert!(
        Query::get_detail(&db, id.clone()).await.is_err(),
        "full detail still validates billing"
    );
    assert_eq!(
        Query::get_diagnostics(&db, id.clone()).await.unwrap(),
        view,
        "diagnostics cannot depend on unrelated billing decoding"
    );
    let mut changed = serde_json::to_value(diagnostic()).unwrap();
    changed["request"]["events"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"parameters":{"prompt":"SECRET_ARBITRARY_CONTENT"}}));
    corrupt_diagnostic_fixture_cell(&db, "diagnostic_json", &changed.to_string()).await;
    let partial = Query::get_diagnostics(&db, id.clone()).await.unwrap();
    assert_eq!(
        partial.request_transform_status,
        view.request_transform_status
    );
    assert_eq!(
        partial.response_transform_status,
        view.response_transform_status
    );
    assert_eq!(
        partial.transform.request.availability,
        Availability::Partial
    );
    assert_eq!(
        partial.transform.request.events,
        view.transform.request.events
    );
    assert_eq!(partial.transform.response, view.transform.response);
    assert!(!serde_json::to_string(&partial).unwrap().contains("SECRET"));
    corrupt_diagnostic_fixture_cell(&db, "billing_json", &before.billing_json).await;
    corrupt_diagnostic_fixture_cell(
        &db,
        "diagnostic_json",
        &serde_json::to_string(&diagnostic()).unwrap(),
    )
    .await;
    assert_eq!(bodies(&db), before);
    assert_eq!(Wallets::get(&db, 7).await.unwrap(), wallet);
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS value FROM credit_transaction WHERE kind='COST_DEBIT'"
        ),
        1
    );
    assert!(
        db.execute_batch(
            "UPDATE request_record_data SET diagnostic_json=NULL WHERE request_record_id=9001"
        )
        .await
        .is_err(),
        "immutable protection is restored"
    );
    assert!(Query::get_diagnostics(&db, "invalid".into()).await.is_err());
    assert!(matches!(
        Query::get_diagnostics(&db, "00000000-0000-4000-8000-000000009999".into()).await,
        Err(cyder_database::error::PersistenceError::NotFound(_))
    ));
    db.runtime().close_and_drain().await;
}

macro_rules! both {
    ($sqlite:ident, $postgres:ident, $body:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            let mut fixture = crate::bootstrap::Fixture::new(false);
            $body(fixture.repository().await).await;
        }
        #[tokio::test]
        #[ignore = "requires owned isolated PostgreSQL test resource; run serially"]
        async fn $postgres() {
            let mut fixture = crate::bootstrap::Fixture::new(true);
            $body(fixture.repository().await).await;
        }
    };
}
both!(
    sqlite_graph_extensions_and_all_failure_stages,
    postgres_graph_extensions_and_all_failure_stages,
    atomic
);
both!(
    sqlite_real_ledger_failure_rolls_back_graph_and_wallet,
    postgres_real_ledger_failure_rolls_back_graph_and_wallet,
    real_ledger_failure
);
both!(
    sqlite_lost_reply_parallel_first_write_and_identity_conflicts,
    postgres_lost_reply_parallel_first_write_and_identity_conflicts,
    replay_and_identity
);
both!(
    sqlite_historical_reference_and_cancelled_caller_owned_transaction,
    postgres_historical_reference_and_cancelled_caller_owned_transaction,
    owned_and_references
);
both!(sqlite_wallet_only, postgres_wallet_only, wallet_only);
both!(
    sqlite_cost_only_without_wallet,
    postgres_cost_only_without_wallet,
    cost_only
);
both!(
    sqlite_valuation_only_without_wallet,
    postgres_valuation_only_without_wallet,
    valuation_only
);
both!(
    sqlite_root_source_saved_bodies_and_user_ownership,
    postgres_root_source_saved_bodies_and_user_ownership,
    base_reads
);
both!(
    sqlite_two_side_status_source_filters_and_paging,
    postgres_two_side_status_source_filters_and_paging,
    side_filters
);
both!(
    sqlite_safe_partial_diagnostics_are_independent_of_billing,
    postgres_safe_partial_diagnostics_are_independent_of_billing,
    diagnostic_projection_reads
);

#[path = "evidence/artifact.rs"]
mod artifact;
