//! Current31 V24 request graphs, financial atomicity and migrated historical retries.
use cyder_database::{
    TestDatabase,
    credit_account::v2::WalletRepositoryV2 as Wallets,
    terminal_v24::*,
    test_support::{source29, v24_terminal as fixture, v24_terminal_read::load_terminal},
};
use cyder_domain::{
    cost::accounting::AccountingMode,
    request_evidence::{
        TransformPhase, TransformReasonCode, TransformSemanticUnit,
        v22::{FactIdV22, WalletSettlementStatusV22},
        v23::*,
        v24::*,
    },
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
fn diagnostic() -> DiagnosticV24 {
    DiagnosticV24 {
        request: DiagnosticSideV24 {
            events: vec![TransformEventV23 {
                phase: TransformPhase::RequestEncode,
                semantic_object: TransformSemanticUnit::RequestEnvelope,
                action: TransformEventActionV23::Supplement,
                reason_code: TransformReasonCode::SyntheticAnthropicMaxTokens,
                impact: TransformEventImpactV23::Equivalent,
                occurrence_count: NonZeroU64::new(3).unwrap(),
                parameters: TransformSafeParametersV23 {
                    default_max_tokens: Some(1024),
                    ..Default::default()
                },
            }],
            unavailable_reason: None,
        },
        response: DiagnosticSideV24 {
            events: vec![],
            unavailable_reason: Some(DiagnosticUnavailableReasonV24::ObservationFailed),
        },
    }
}
fn with_observations(id: i64) -> TerminalRequestInputV24 {
    fixture::extend_observations(
        fixture::input_with_tool(id),
        RequestSourceV23::AdminDiagnostic,
        TransformStatusV23::Converted,
        TransformStatusV23::Lossy,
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
        TerminalWriteFaultV24::AfterRoot,
        TerminalWriteFaultV24::AfterData,
        TerminalWriteFaultV24::AfterTool,
        TerminalWriteFaultV24::AfterArtifacts,
        TerminalWriteFaultV24::AfterAuxiliary,
        TerminalWriteFaultV24::AfterWallet,
        TerminalWriteFaultV24::AfterLedger,
    ] {
        assert!(
            matches!(
                TerminalStoreV24::persist_with_test_control(
                    &db,
                    input.clone(),
                    TerminalWriteControlV24::with_fault(fault)
                )
                .await,
                Err(TerminalStoreV24Error::InjectedFailure)
            ),
            "{fault:?}"
        );
        assert_empty_graph(&db);
        assert_eq!(Wallets::get(&db, 7).await.unwrap(), original);
    }
    let TerminalPersistOutcomeV24::Inserted(commit) =
        TerminalStoreV24::persist(&db, input.clone()).await.unwrap()
    else {
        panic!("first native V23 insert")
    };
    let loaded = load_terminal(&db, &commit.request_id).await.unwrap();
    assert_eq!(loaded, *input.terminal());
    assert_eq!(
        loaded.input().record.request_source,
        RequestSourceV23::AdminDiagnostic
    );
    assert_eq!(
        loaded.input().record.upstream_request_sent_after_ms,
        Some(0)
    );
    assert_eq!(loaded.input().data.record_format_version, 24);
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
    retry.record.request_source = RequestSourceV23::Standard;
    retry.data.diagnostic_json = None;
    let retry = TerminalRequestInputV24::new(
        TerminalRecordV24::try_new(retry).unwrap(),
        input.rated().clone(),
        None,
        None,
    );
    assert!(
        retry.verify_first_write().is_err(),
        "a replay must be found before current recalculation"
    );
    assert!(matches!(
        TerminalStoreV24::persist(&db, retry).await.unwrap(),
        TerminalPersistOutcomeV24::Existing(_)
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
        "CREATE FUNCTION phase3_debit_fail() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.kind='COST_DEBIT' THEN RAISE EXCEPTION 'synthetic ledger failure'; END IF; RETURN NEW; END $$; CREATE TRIGGER phase3_debit_fail BEFORE INSERT ON credit_transaction FOR EACH ROW EXECUTE FUNCTION phase3_debit_fail();"
    } else {
        "CREATE TRIGGER phase3_debit_fail BEFORE INSERT ON credit_transaction WHEN NEW.kind='COST_DEBIT' BEGIN SELECT RAISE(ABORT,'synthetic ledger failure'); END;"
    }).await.unwrap();
    let error = TerminalStoreV24::persist(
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
        "DROP TRIGGER phase3_debit_fail ON credit_transaction; DROP FUNCTION phase3_debit_fail();"
    } else {
        "DROP TRIGGER phase3_debit_fail;"
    })
    .await
    .unwrap();
    TerminalStoreV24::persist(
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
        TerminalStoreV24::persist_with_test_control(
            &db,
            input.clone(),
            TerminalWriteControlV24::with_fault(TerminalWriteFaultV24::LostReplyAfterCommit)
        )
        .await,
        Err(TerminalStoreV24Error::Persistence(
            cyder_database::error::PersistenceError::ResultChannelClosed
        ))
    ));
    let mut tasks = vec![];
    for _ in 0..8 {
        let db = db.runtime();
        let input = input.clone();
        tasks.push(tokio::spawn(async move {
            TerminalStoreV24::persist(&db, input).await.unwrap()
        }));
    }
    for task in tasks {
        assert!(matches!(
            task.await.unwrap(),
            TerminalPersistOutcomeV24::Existing(_)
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
            TerminalStoreV24::persist(&db, fixture::input(9002, AccountingMode::WalletOnly, None))
                .await
                .unwrap()
        }));
    }
    let mut inserted = 0;
    for task in first_submissions {
        if matches!(task.await.unwrap(), TerminalPersistOutcomeV24::Inserted(_)) {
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
            changed.record.record_id = FactIdV22::try_new(9002).unwrap();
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
            changed.record.api_key_credential_id = FactIdV22::try_new(999).unwrap();
        }
        let input = TerminalRequestInputV24::new(
            TerminalRecordV24::try_new(changed).unwrap(),
            input.rated().clone(),
            None,
            None,
        );
        let error = TerminalStoreV24::persist(&db, input).await.unwrap_err();
        if different_owner {
            assert!(matches!(error, TerminalStoreV24Error::OwnerMismatch));
        } else {
            assert!(matches!(error, TerminalStoreV24Error::IdempotencyConflict));
        }
    }
    assert_eq!(Wallets::get(&db, 7).await.unwrap(), wallet);
    db.runtime().close_and_drain().await;
}

async fn owned_and_references(db: TestDatabase) {
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    let before = Wallets::get(&db, 7).await.unwrap();
    let missing = fixture::input(9001, AccountingMode::WalletAndCost, Some((999, 800_000)));
    missing.verify_first_write().unwrap();
    assert!(matches!(
        TerminalStoreV24::persist(&db, missing).await,
        Err(TerminalStoreV24Error::HistoricalReference("adjustment"))
    ));
    assert_empty_graph(&db);
    assert_eq!(Wallets::get(&db, 7).await.unwrap(), before);
    let gate = TerminalWriteBarrierV24::default();
    let control = TerminalWriteControlV24::with_barrier(gate.clone());
    let runtime = db.runtime();
    let task = tokio::spawn(async move {
        TerminalStoreV24::persist_with_test_control(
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
    let result = TerminalStoreV24::persist(&db, input.clone()).await.unwrap();
    let TerminalPersistOutcomeV24::Inserted(commit) = result else {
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
            WalletSettlementStatusV22::NotRequired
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

async fn legacy_replay(db: TestDatabase, statistics: bool) {
    use cyder_database::{
        terminal_v22 as old,
        test_support::{phase2_terminal, phase3_preparation as migration},
    };
    phase2_terminal::seed(&db, AccountingMode::WalletOnly, true).await;
    let original = phase2_terminal::input(9001, AccountingMode::WalletOnly, None);
    let mut graph = original.terminal().input().clone();
    graph.data.detail_json.selection_reason =
        Some(cyder_domain::request_evidence::ChannelApiSelectionReason::AdminDiagnostic);
    let original = old::TerminalRequestInputV22::new(
        cyder_domain::request_evidence::v22::TerminalRecordV22::try_new(graph).unwrap(),
        original.usage().clone(),
        original.pricing().cloned().map(Box::new),
        Some(phase2_terminal::diagnostic(9001)),
        Some(phase2_terminal::sensitive(9001)),
    );
    old::TerminalStoreV22::persist(&db, original.clone())
        .await
        .unwrap();
    let before = bodies(&db);
    let wallet = Wallets::get(&db, 7).await.unwrap();
    if db.database_url().starts_with("postgres") {
        source29::postgres::validate_url(db.database_url()).unwrap();
        migration::migrate_postgres(
            &mut diesel::PgConnection::establish(db.database_url()).unwrap(),
            1_800_000_000_000,
            migration::FailurePoint::None,
        )
        .unwrap();
    } else {
        migration::migrate_sqlite(
            &mut diesel::SqliteConnection::establish(db.database_url()).unwrap(),
            1_800_000_000_000,
            migration::FailurePoint::None,
        )
        .unwrap();
    }
    if db.database_url().starts_with("postgres") {
        cyder_database::test_support::v24_migration::migrate_postgres(
            &mut diesel::PgConnection::establish(db.database_url()).unwrap(),
            1_800_000_000_001,
            cyder_database::test_support::v24_migration::FailurePoint::None,
        )
        .unwrap();
    } else {
        cyder_database::test_support::v24_migration::migrate_sqlite(
            &mut diesel::SqliteConnection::establish(db.database_url()).unwrap(),
            1_800_000_000_001,
            cyder_database::test_support::v24_migration::FailurePoint::None,
        )
        .unwrap();
    }
    let input = fixture::input(9001, AccountingMode::WalletOnly, None);
    let retry =
        TerminalRequestInputV24::new(input.terminal().clone(), input.rated().clone(), None, None);
    assert!(retry.verify_first_write().is_err());
    assert!(matches!(
        TerminalStoreV24::persist(&db, retry).await.unwrap(),
        TerminalPersistOutcomeV24::Existing(_)
    ));
    assert_eq!(Wallets::get(&db, 7).await.unwrap(), wallet);
    let migrated = bodies(&db);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&migrated.detail_json).unwrap(),
        serde_json::from_str::<serde_json::Value>(&before.detail_json).unwrap()
    );
    use cyder_database::query_v2::v24::RequestQueryRepositoryV24 as Query;
    let saved = Query::get_request(
        &db,
        input
            .terminal()
            .input()
            .record
            .request_id
            .as_str()
            .to_owned(),
    )
    .await
    .unwrap();
    assert_eq!(saved.data.record_format_version, 24);
    assert_eq!(saved.record.request_source, "STANDARD");
    assert_eq!(saved.data.request_transform_status, "UNKNOWN");
    assert_eq!(saved.data.response_transform_status, "UNKNOWN");
    let historical = Query::get_diagnostics(&db, saved.record.request_id.clone())
        .await
        .unwrap();
    assert_eq!(historical.record_format_version, 24);
    assert_eq!(historical.request_source, RequestSourceV23::Standard);
    assert_eq!(
        historical.request_transform_status,
        TransformStatusV23::Unknown
    );
    assert_eq!(
        historical.response_transform_status,
        TransformStatusV23::Unknown
    );
    assert_eq!(
        historical.transform.request.availability,
        cyder_database::query_v2::v24::DiagnosticAvailability::HistoricalNotCollected
    );
    assert_eq!(
        historical.transform.response.availability,
        cyder_database::query_v2::v24::DiagnosticAvailability::HistoricalNotCollected
    );
    assert_eq!(
        serde_json::to_value(&historical.detail).unwrap(),
        serde_json::from_str::<serde_json::Value>(&before.detail_json).unwrap()
    );
    assert!(
        serde_json::to_value(&historical)
            .unwrap()
            .get("billing")
            .is_none()
    );

    use cyder_database::query_v2::v24::RequestFiltersV24;
    for (source, total) in [("STANDARD", 1), ("ADMIN_DIAGNOSTIC", 0)] {
        let page = Query::list_numbered(
            &db,
            RequestFiltersV24 {
                request_source: Some(source.into()),
                request_transform_status: Some("UNKNOWN".into()),
                response_transform_status: Some("UNKNOWN".into()),
                ..Default::default()
            },
            i64::MAX,
            1,
            1,
        )
        .await
        .unwrap();
        assert_eq!(
            page.total, total,
            "historical selection_reason cannot override migrated root source"
        );
    }

    let artifact_context =
        cyder_database::request_artifact::v24::RequestArtifactRepositoryV24::get_record_context(
            &db,
            &saved.record.request_id,
        )
        .await
        .unwrap();
    assert_eq!(artifact_context.record_format_version, 24);
    let detail = Query::get_detail(&db, saved.record.request_id)
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(&detail.detail).unwrap(),
        serde_json::from_str::<serde_json::Value>(&before.detail_json).unwrap()
    );
    assert_eq!(
        serde_json::to_value(&detail.billing).unwrap(),
        serde_json::from_str::<serde_json::Value>(&migrated.billing_json).unwrap()
    );
    assert_eq!(
        detail.detail.selection_reason,
        Some(cyder_domain::request_evidence::ChannelApiSelectionReason::AdminDiagnostic)
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT record_format_version AS value FROM request_record_data WHERE request_record_id=9001"
        ),
        24
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS value FROM request_record WHERE request_source='STANDARD'"
        ),
        1
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS value FROM credit_transaction WHERE kind='COST_DEBIT'"
        ),
        1
    );
    if statistics {
        // Task 6 also validates migrated V24 through the statistics reader.
        {
            use cyder_database::statistics::{
                StatisticsOperationsOrder, StatisticsOperationsPage, StatisticsOperationsQuery,
                StatisticsRepository,
            };
            use cyder_domain::statistics::{
                StatisticsRange, StatisticsTimezone, comparison::OperationsComparisonPlan,
                operations::*,
            };
            let snapshot = StatisticsRepository::operations_facts_snapshot(
                &db,
                StatisticsOperationsQuery {
                    plan: OperationsComparisonPlan::for_custom(
                        StatisticsRange {
                            start_ms: 0,
                            end_ms: 1000,
                        },
                        StatisticsTimezone::parse("UTC").unwrap(),
                        1000,
                        OperationsSelection {
                            view: OperationsView::Request,
                            grouping: OperationsGrouping::Physical,
                            money_metric: OperationsMoneyMetric::WalletDebit,
                            filters: OperationsFilters::default(),
                        },
                    )
                    .unwrap(),
                    page: StatisticsOperationsPage {
                        limit: 5,
                        offset: 0,
                    },
                    order: StatisticsOperationsOrder::Requests,
                    include_usage_details: true,
                },
            )
            .await
            .unwrap();
            assert_eq!(snapshot.current.totals.totals.requests.total().unwrap(), 1);
            assert_eq!(
                snapshot.current.totals.totals.wallet_usd.known_usd_picos,
                10
            );
            assert_eq!(snapshot.lifetime.request_count, 1);
        }
    }
    db.runtime().close_and_drain().await;
}

async fn base_reads(db: TestDatabase) {
    use cyder_database::query_v2::v24::{RequestFiltersV24, RequestQueryRepositoryV24 as Query};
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
    TerminalStoreV24::persist(&db, diagnostic.clone())
        .await
        .unwrap();
    TerminalStoreV24::persist(
        &db,
        fixture::input(9002, AccountingMode::WalletAndCost, None),
    )
    .await
    .unwrap();
    let summary = Query::get_request(&db, request_id.clone()).await.unwrap();
    assert_eq!(summary.record.request_source, "ADMIN_DIAGNOSTIC");
    assert_eq!(summary.record.upstream_request_sent_after_ms, Some(0));
    assert_eq!(summary.data.record_format_version, 24);
    assert_eq!(summary.data.request_transform_status, "CONVERTED");
    assert_eq!(summary.data.response_transform_status, "LOSSY");
    let json = serde_json::to_value(&summary).unwrap();
    assert!(json.get("diagnostic_json").is_none());
    assert!(json.get("diagnostic_case_id").is_none());
    assert!(json.get("diagnostic_entry_kind").is_none());
    assert!(json.get("diagnostic_template_version").is_none());
    assert!(json.get("diagnostic_step_ordinal").is_none());
    let artifact_context =
        cyder_database::request_artifact::v24::RequestArtifactRepositoryV24::get_record_context(
            &db,
            &request_id,
        )
        .await
        .unwrap();
    assert_eq!(artifact_context.record_format_version, 24);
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
            .is_some()
    );
    assert!(
        Query::get_user_detail(&db, 7, request_id.clone())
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
            RequestFiltersV24 {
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
            page.items[0].record.api_key_id, 50,
            "same Key does not infer diagnostic source"
        );
    }
    assert!(
        Query::list_numbered(
            &db,
            RequestFiltersV24 {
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

macro_rules! paired {
    ($sqlite:ident,$postgres:ident,$run:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            $run(TestDatabase::new_sqlite_default(concat!(stringify!($sqlite), ".sqlite")).await)
                .await;
        }
        #[tokio::test]
        #[ignore = "requires dedicated loopback PostgreSQL17 phase3 database"]
        async fn $postgres() {
            let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("owned phase3 PG17 URL");
            source29::postgres::validate_url(&url).unwrap();
            TestDatabase::reset_dedicated_postgres17_schema(
                &url,
                source29::postgres::DATABASE,
                "postgres",
            );
            $run(TestDatabase::new_postgres(&url).await).await;
        }
    };
}
paired!(
    sqlite_v23_graph_extensions_wallet_and_every_failure_stage_are_atomic,
    postgres_v23_graph_extensions_wallet_and_every_failure_stage_are_atomic,
    atomic
);
paired!(
    sqlite_real_ledger_failure_rolls_back_graph_and_wallet,
    postgres_real_ledger_failure_rolls_back_graph_and_wallet,
    real_ledger_failure
);
paired!(
    sqlite_lost_reply_parallel_replay_and_identity_conflicts_never_double_debit,
    postgres_lost_reply_parallel_replay_and_identity_conflicts_never_double_debit,
    replay_and_identity
);
paired!(
    sqlite_historical_reference_failure_and_cancelled_caller_preserve_owned_transaction,
    postgres_historical_reference_failure_and_cancelled_caller_preserve_owned_transaction,
    owned_and_references
);
paired!(
    sqlite_wallet_only_native_v23,
    postgres_wallet_only_native_v23,
    wallet_only
);
paired!(
    sqlite_cost_only_native_v23_without_wallet,
    postgres_cost_only_native_v23_without_wallet,
    cost_only
);
paired!(
    sqlite_valuation_only_native_v23_without_wallet,
    postgres_valuation_only_native_v23_without_wallet,
    valuation_only
);
#[tokio::test]
async fn sqlite_saved_v22_replay_after_real_30_upgrade_preserves_bytes_and_debit() {
    legacy_replay(
        source29::empty_sqlite("phase3-replay22.sqlite").await,
        false,
    )
    .await;
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 phase3 database"]
async fn postgres_saved_v22_replay_after_real_30_upgrade_preserves_bytes_and_debit() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("owned phase3 PG17 URL");
    legacy_replay(source29::postgres::empty(&url).await, false).await;
}

paired!(
    sqlite_native_v23_base_reads_use_root_source_saved_bodies_and_user_ownership,
    postgres_native_v23_base_reads_use_root_source_saved_bodies_and_user_ownership,
    base_reads
);

async fn side_filters(db: TestDatabase) {
    use TransformStatusV23 as S;
    use cyder_database::query_v2::v24::{RequestFiltersV24, RequestQueryRepositoryV24 as Query};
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
                RequestSourceV23::AdminDiagnostic
            } else {
                RequestSourceV23::Standard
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
                    graph.data.detail_json.terminal_stage =
                        cyder_domain::request_evidence::v22::TerminalStageV22::Transform;
                }
                TerminalRequestInputV24::new(
                    TerminalRecordV24::try_new(graph).unwrap(),
                    input.rated().clone(),
                    input.pricing().cloned().map(Box::new),
                    None,
                )
            };
            TerminalStoreV24::persist(&db, input).await.unwrap();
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
                Some(RequestSourceV23::Standard),
                Some(RequestSourceV23::AdminDiagnostic),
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
                let filters = RequestFiltersV24 {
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
                    assert!(
                        result
                            .items
                            .iter()
                            .all(|v| v.data.record_format_version == 24)
                    );
                }
            }
        }
    }
    for invalid in ["", "ARBITRARY", "LOSSY' OR 1=1 --"] {
        for request in [true, false] {
            let filters = RequestFiltersV24 {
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
paired!(
    sqlite_two_side_and_source_filters_count_and_page_from_native_columns,
    postgres_two_side_and_source_filters_count_and_page_from_native_columns,
    side_filters
);

// Corrupt only the owned fixture cell; retain all SQL validity/financial checks
// and restore the immutable trigger in the same transaction, as phase2_requests.
async fn corrupt_diagnostic_fixture_cell(db: &TestDatabase, field: &str, payload: &str) {
    assert!(matches!(field, "billing_json" | "diagnostic_json"));
    let (drop, restore) = if db.database_url().starts_with("postgres") {
        (
            "DROP TRIGGER trg_v24_request_record_data_immutable ON request_record_data",
            "CREATE TRIGGER trg_v24_request_record_data_immutable BEFORE UPDATE OR DELETE ON request_record_data FOR EACH ROW EXECUTE FUNCTION phase2_reject_fact_mutation()",
        )
    } else {
        (
            "DROP TRIGGER trg_v24_request_record_data_immutable_update",
            "CREATE TRIGGER trg_v24_request_record_data_immutable_update BEFORE UPDATE ON request_record_data BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END",
        )
    };
    db.execute_transactional_fixture_batch(format!("{drop}; UPDATE request_record_data SET {field}='{}' WHERE request_record_id=9001; {restore};",payload.replace('\'', "''"))).await.unwrap();
}

async fn diagnostic_projection_reads(db: TestDatabase) {
    use cyder_database::query_v2::v24::{
        DiagnosticAvailability as Availability, DiagnosticReadReason as Reason,
        RequestQueryRepositoryV24 as Query,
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
    TerminalStoreV24::persist(&db, original.clone())
        .await
        .unwrap();
    let wallet = Wallets::get(&db, 7).await.unwrap();
    let before = bodies(&db);
    let view = Query::get_diagnostics(&db, id.clone()).await.unwrap();
    assert_eq!(view.record_format_version, 24);
    assert_eq!(view.request_source, RequestSourceV23::AdminDiagnostic);
    assert_eq!(view.request_transform_status, TransformStatusV23::Converted);
    assert_eq!(view.response_transform_status, TransformStatusV23::Lossy);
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
paired!(
    sqlite_diagnostics_read_only_required_facts_and_preserve_safe_partial_events,
    postgres_diagnostics_read_only_required_facts_and_preserve_safe_partial_events,
    diagnostic_projection_reads
);

#[tokio::test]
async fn sqlite_migrated_v24_statistics_preserve_saved_wallet() {
    legacy_replay(
        source29::empty_sqlite("v24-migrated-statistics.sqlite").await,
        true,
    )
    .await;
}
#[tokio::test]
#[ignore = "dedicated PostgreSQL17 phase3 statistics consumer; task 6"]
async fn postgres_migrated_v24_statistics_preserve_saved_wallet() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    legacy_replay(source29::postgres::empty(&url).await, true).await;
}
