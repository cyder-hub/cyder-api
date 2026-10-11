#[path = "fixtures/operations_statistics/mod.rs"]
mod fixture;

use cyder_database::{
    TestDatabase,
    query_v2::QueryV2Repository,
    statistics::{OperationsProjectionSource, STATISTICS_SCHEMA_EPOCH, StatisticsRepository},
    terminal_v20::TerminalStoreV20,
};
use cyder_domain::{
    enums::{ActualResponseMode, RequestRecordStatus},
    statistics::{operations::*, quality::QualityHistogram},
};
use fixture::baseline::accounting::snapshot::rows;
use fixture::oracle::{empty_read, range_oracle};

const PG_DATABASE: &str = "cyder_pre1_operations_statistics_test";
const NOW: i64 = 1_800_000_000_000;

async fn prepared_graph_with_diagnostic(
    database: &TestDatabase,
    streaming: bool,
    diagnostic: bool,
) -> cyder_database::terminal_v19::TerminalRequestInputV19 {
    let (_, sources) = fixture::install_21(database).await;
    fixture::start(database).unwrap();
    database.refresh_statistics_schema_boundary();
    database.execute_batch("INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at) VALUES(8002,30,10,2,'WALLET_AND_COST',100,2),(8003,40,20,2,'WALLET_AND_COST',600,2);").await.unwrap();
    let mixed = sources.iter().find(|s| s.record_id == 1003).unwrap();
    let scheduled = sources.iter().find(|s| s.record_id == 1004).unwrap();
    let mut graph = fixture::transition::v19::mixed_input(database, mixed, scheduled, 4200).await;
    if streaming {
        graph.actual_response_mode = ActualResponseMode::Streaming.as_str().into();
        graph.total_duration_ms = 1000;
        graph.upstream_request_sent_after_ms = Some(100);
        graph.first_response_body_after_ms = Some(150);
        graph.first_token_after_ms = Some(200);
    }
    if diagnostic {
        graph.diagnostic_context = Some(fixture::diagnostic_context(&graph));
        graph.channel.as_mut().unwrap().selection_reason = "ADMIN_DIAGNOSTIC".into();
    }
    graph
}

async fn seeded_graph_with_diagnostic(
    database: &TestDatabase,
    streaming: bool,
    diagnostic: bool,
) -> cyder_database::terminal_v19::TerminalRequestInputV19 {
    let graph = prepared_graph_with_diagnostic(database, streaming, diagnostic).await;
    TerminalStoreV20::persist(database, fixture::native(graph.clone(), database))
        .await
        .unwrap();
    graph
}

async fn seeded_graph(
    database: &TestDatabase,
    streaming: bool,
) -> cyder_database::terminal_v19::TerminalRequestInputV19 {
    seeded_graph_with_diagnostic(database, streaming, false).await
}

async fn seeded(database: &TestDatabase, streaming: bool) -> i64 {
    seeded_graph(database, streaming).await.record_id
}

fn selection(view: OperationsView, grouping: OperationsGrouping) -> OperationsSelection {
    OperationsSelection {
        view,
        grouping,
        filters: OperationsFilters::default(),
        money_metric: OperationsMoneyMetric::Valuation,
    }
}

fn scalar(database: &TestDatabase, sql: &str) -> i64 {
    rows(
        database,
        &format!("SELECT CAST(value AS TEXT) AS value FROM ({sql}) operations_scalar"),
    )[0]
    .parse()
    .unwrap()
}

async fn prepare(database: &TestDatabase, id: i64) -> OperationsProjectionSource {
    let before = fixture::login::source_graph(database);
    let markers = rows(
        database,
        "SELECT request_record_id||':'||family||':'||amount_kind||':'||schema_epoch||':'||status AS value FROM statistics_ingest_state ORDER BY request_record_id,family,amount_kind,schema_epoch",
    );
    let value = StatisticsRepository::prepare_operations_projection(database, id)
        .await
        .unwrap();
    assert_eq!(
        fixture::login::source_graph(database),
        before,
        "builder is source/financial read-only"
    );
    assert_eq!(
        rows(
            database,
            "SELECT request_record_id||':'||family||':'||amount_kind||':'||schema_epoch||':'||status AS value FROM statistics_ingest_state ORDER BY request_record_id,family,amount_kind,schema_epoch"
        ),
        markers,
        "builder does not consume markers"
    );
    assert_eq!(STATISTICS_SCHEMA_EPOCH, 3);
    assert_eq!(fixture::baseline::markers(database).len(), 26);
    value
}

async fn families(database: &TestDatabase) {
    let id = seeded(database, false).await;
    let source = prepare(database, id).await;
    let request = source
        .contribution(selection(
            OperationsView::Request,
            OperationsGrouping::Physical,
        ))
        .unwrap();
    assert_eq!(request.total.request.counts.total().unwrap(), 1);
    assert_eq!(request.total.usage.component_count, 2);
    assert_eq!(request.groups.len(), 1);
    assert_eq!(request.total.usage.tokens.uncached_input.known_sum, 12);
    let debit = scalar(
        database,
        "SELECT CAST(-amount_picos AS TEXT) AS value FROM credit_transaction WHERE request_record_id=4200 AND kind='COST_DEBIT'",
    );
    let wallet = request.total.money.wallet.unwrap();
    assert_eq!(
        wallet
            .currencies
            .values()
            .map(|v| v.known_debit_picos)
            .sum::<i128>(),
        i128::from(debit)
    );
    let component = source
        .contribution(selection(
            OperationsView::Component,
            OperationsGrouping::Physical,
        ))
        .unwrap();
    assert_eq!(component.total.request.counts.total().unwrap(), 1);
    assert_eq!(component.groups.len(), 2);
    assert_eq!(
        component
            .groups
            .values()
            .map(|g| g.request.counts.total().unwrap())
            .sum::<u64>(),
        2,
        "group participation overlaps"
    );
    assert_eq!(component.total.usage.tokens, request.total.usage.tokens);
    assert!(component.total.money.wallet.is_none());
    assert_eq!(
        component.total.request.quality,
        Default::default(),
        "no tool latency evidence is invented"
    );
    for row in component.groups.values() {
        assert_eq!(row.usage.component_count, 1);
    }
    let prepared = source.prepared_rows().unwrap();
    let keys = prepared
        .iter()
        .map(|row| format!("{:?}", row.key))
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        keys.len(),
        prepared.len(),
        "every view/mask/group/granularity key is unique"
    );
    assert!(prepared.len() <= 2 * (3 + 24 * 8));
    assert_eq!(
        prepared
            .iter()
            .filter(|r| r.key.view == OperationsView::Request && r.key.group.is_none())
            .count(),
        2,
        "one total per minute/day, independent of grouping"
    );
    for row in &prepared {
        assert_eq!(row.key.bucket_start_ms % row.key.bucket_width_ms, 0);
        assert!(row.cell.request.counts.total().unwrap() <= 1);
    }
    // Separate family structs do not carry each other's participation columns.
    assert_eq!(
        source
            .contribution(selection(
                OperationsView::Request,
                OperationsGrouping::Logical
            ))
            .unwrap()
            .total
            .usage,
        request.total.usage
    );
}

async fn filters(database: &TestDatabase) {
    let id = seeded(database, false).await;
    let source = prepare(database, id).await;
    let mut query = selection(OperationsView::Request, OperationsGrouping::Physical);
    query.filters.physical_model_id = Some(20);
    assert_eq!(
        source
            .contribution(query)
            .unwrap()
            .total
            .request
            .counts
            .total()
            .unwrap(),
        0
    );
    query.view = OperationsView::Component;
    query.filters.primary_model_id = Some(10);
    query.filters.api_key_id = Some(50);
    query.filters.status = Some(RequestRecordStatus::Success);
    let matched = source.contribution(query).unwrap();
    assert_eq!(matched.total.request.counts.total().unwrap(), 1);
    assert_eq!(matched.total.usage.component_count, 1);
    assert_eq!(matched.total.usage.tokens.uncached_input.known_sum, 2);
    query.filters.primary_model_id = Some(20);
    assert_eq!(
        source
            .contribution(query)
            .unwrap()
            .total
            .request
            .counts
            .total()
            .unwrap(),
        0
    );
    query.money_metric = OperationsMoneyMetric::WalletDebit;
    assert!(source.contribution(query).is_err());
}

async fn quality(database: &TestDatabase) {
    let id = seeded(database, true).await;
    let source = prepare(database, id).await;
    assert!(!source.invalid_timing);
    let [duration, response, ttft] = source.histogram_snapshots();
    for snapshot in [duration.clone(), response.clone(), ttft.clone()] {
        assert_eq!(
            QualityHistogram::try_from_snapshot(snapshot)
                .unwrap()
                .snapshot()
                .count,
            1
        );
    }
    assert_eq!(duration.sum_ms, 1000);
    assert_eq!(response.sum_ms, 150);
    assert_eq!(ttft.sum_ms, 100, "first token minus upstream sent");
    assert_eq!(source.quality.output_rate.interval_ms, 800);
    assert_eq!(
        source.quality.output_rate.output_tokens,
        source.request.primary().unwrap().tokens().output.known_sum
    );
    let before = source.clone();
    assert_eq!(
        prepare(database, id).await,
        before,
        "replaying preparation is deterministic"
    );
}

async fn late_usd(database: &TestDatabase) {
    let id = seeded(database, false).await;
    let before = prepare(database, id).await;
    let earlier = before
        .contribution(selection(
            OperationsView::Request,
            OperationsGrouping::Physical,
        ))
        .unwrap();
    assert!(earlier.total.money.valuation.known_source_components > 0);
    assert_eq!(earlier.total.money.valuation.known_source_components, 2);
    assert_eq!(earlier.total.money.valuation.component_gaps.missing_fx, 1);
    QueryV2Repository::ensure_usd_projection(database, id, NOW)
        .await
        .unwrap();
    let after = prepare(database, id).await;
    let later = after
        .contribution(selection(
            OperationsView::Request,
            OperationsGrouping::Physical,
        ))
        .unwrap();
    let restored = StatisticsRepository::prepare_operations_projection_at_usd_mask(
        database,
        id,
        before.usd_mask,
    )
    .await
    .unwrap();
    assert_eq!(restored.money_fingerprint, before.money_fingerprint);
    assert_eq!(
        restored
            .contribution(selection(
                OperationsView::Request,
                OperationsGrouping::Physical
            ))
            .unwrap()
            .total
            .money,
        earlier.total.money,
        "immutable late appends can be hidden to reconstruct the exact prior family contribution"
    );
    assert!(
        StatisticsRepository::prepare_operations_projection_at_usd_mask(database, id, 255)
            .await
            .is_err()
    );
    assert_eq!(before.source_fingerprint, after.source_fingerprint);
    assert_ne!(before.money_fingerprint, after.money_fingerprint);
    assert_eq!(earlier.total.request, later.total.request);
    assert_eq!(earlier.total.usage, later.total.usage);
    assert_eq!(
        earlier.total.money.valuation.source_picos,
        later.total.money.valuation.source_picos
    );
    assert!(
        later.total.money.valuation.known_usd_components
            >= earlier.total.money.valuation.known_usd_components
    );
    assert_eq!(earlier.total.money.wallet, later.total.money.wallet);
    assert_eq!(later.total.money.valuation.known_usd_components, 2);
    assert_eq!(later.total.money.valuation.component_gaps.missing_fx, 0);
    assert_eq!(
        later
            .total
            .money
            .valuation
            .component_gaps
            .pending_projection,
        0
    );
}

async fn frozen(database: &TestDatabase) {
    let id = seeded(database, false).await;
    let before = prepare(database, id).await;
    database.execute_batch("UPDATE provider SET current_name='renamed-now-'||id; UPDATE model SET current_public_name='renamed-model-now-'||id; UPDATE api_key SET current_name='renamed-key-now-'||id;").await.unwrap();
    let after = prepare(database, id).await;
    assert_eq!(before, after);
    assert_ne!(
        after
            .request
            .dimensions()
            .api_key
            .as_ref()
            .unwrap()
            .name
            .as_deref(),
        Some("renamed-key-now")
    );
}

fn retained_request_sql(database: &TestDatabase, id: i64, owner: &str, token: &str) -> String {
    use cyder_database::runtime::DatabaseBackendKind;
    let hex = format!("{id:064x}");
    let digest = match database.backend() {
        DatabaseBackendKind::Sqlite => format!("X'{hex}'"),
        DatabaseBackendKind::Postgres => format!("decode('{hex}','hex')"),
    };
    format!(
        "INSERT INTO request_record(record_id,request_id,user_id,api_key_id,api_key_version_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,first_token_after_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256) SELECT {id},'00000000-0000-0000-0000-{id:012}',{owner},api_key_id,api_key_version_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,{token},17,evidence_content_sha256,{digest} FROM request_record WHERE record_id=4200"
    )
}

async fn ownership(database: &TestDatabase) {
    use cyder_database::runtime::DatabaseBackendKind;
    use diesel::{Connection, connection::SimpleConnection};
    seeded(database, false).await;
    let malformed = retained_request_sql(
        database,
        4301,
        "(SELECT user_id FROM api_key WHERE id=60)",
        "NULL",
    );
    assert!(
        database.execute_batch(malformed.clone()).await.is_err(),
        "normal source Schema rejects conflicting User attribution"
    );
    // Existing PRE1-02 corruption pattern: only this separate owned fixture
    // connection bypasses FK checks. Runtime verification keeps constraints.
    match database.backend() {
        DatabaseBackendKind::Sqlite => {
            let mut conn = diesel::SqliteConnection::establish(database.database_url()).unwrap();
            conn.batch_execute(&format!("PRAGMA foreign_keys=OFF; BEGIN IMMEDIATE; {malformed}; COMMIT; PRAGMA foreign_keys=ON;")).unwrap();
        }
        DatabaseBackendKind::Postgres => {
            let mut conn = diesel::PgConnection::establish(database.database_url()).unwrap();
            conn.batch_execute(&format!(
                "BEGIN; SET LOCAL session_replication_role=replica; {malformed}; COMMIT;"
            ))
            .unwrap();
        }
    }
    let facts = fixture::login::source_graph(database);
    let value = StatisticsRepository::prepare_operations_projection(database, 4301)
        .await
        .unwrap();
    assert!(
        value.request.dimensions().user.is_none(),
        "do not guess User from today's Key owner"
    );
    assert_eq!(
        value
            .contribution(selection(
                OperationsView::Request,
                OperationsGrouping::Physical
            ))
            .unwrap()
            .total
            .money
            .wallet
            .unwrap()
            .unknown_requests,
        1
    );
    assert_eq!(fixture::login::source_graph(database), facts);
}

async fn undispatched(database: &TestDatabase) {
    use cyder_domain::{
        enums::ProxyErrorCode,
        request_evidence::{
            RequestRecordId,
            v17::{
                EvidenceTerminalStageV17, EvidenceTerminalStatusV17, EvidenceTerminalV17,
                RequestRecordV17,
            },
            v19::{EvidenceEnvelopeV19, EvidenceEnvelopeV19Input},
        },
        statistics::quality::{QualityFailureCategory, QualityFailureScope},
        usage::v2::RequestUsageFact,
    };
    let mut graph = seeded_graph(database, false).await;
    let mut record = graph.envelope.request_record().clone();
    record.request_id = RequestRecordId::parse("00000000-0000-0000-0000-000000004201").unwrap();
    record.execution = None;
    record.terminal = EvidenceTerminalV17 {
        status: EvidenceTerminalStatusV17::Rejected,
        stage: EvidenceTerminalStageV17::Admission,
        downstream_formed: false,
    };
    let record = RequestRecordV17::try_new(record).unwrap();
    graph.envelope = EvidenceEnvelopeV19::try_new(EvidenceEnvelopeV19Input {
        request_record: record,
        usage_fact: RequestUsageFact::not_applicable(),
        rating_context: None,
        cost_fact: None,
        terminal_credit: None,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    })
    .unwrap();
    graph.record_id = 4201;
    graph.channel = None;
    graph.billing_profiles.clear();
    graph.diagnostic_context = None;
    graph.upstream_outcome = "NOT_DISPATCHED".into();
    graph.actual_response_mode = "NOT_FORMED".into();
    graph.error_code = Some(ProxyErrorCode::RateLimitError.as_str().into());
    graph.total_duration_ms = 12;
    graph.upstream_request_sent_after_ms = None;
    graph.first_response_body_after_ms = None;
    graph.first_token_after_ms = None;
    graph.upstream_request_sent_at = None;
    graph.upstream_response_headers_after_ms = None;
    graph.upstream_first_body_chunk_after_ms = None;
    graph.upstream_http_status = None;
    graph.downstream_http_status = None;
    graph.error_http_status = Some(429);
    TerminalStoreV20::persist(database, fixture::native(graph, database))
        .await
        .unwrap();
    let source = prepare(database, 4201).await;
    let failure = source.failure.unwrap();
    assert_eq!(failure.category, QualityFailureCategory::UserRateLimit);
    assert_eq!(failure.scope, QualityFailureScope::User);
    assert!(!failure.upstream_429_proven);
    assert!(!failure.upstream_availability_failure);
    assert_eq!(
        source.quality.total_duration.histogram.snapshot().sum_ms,
        12,
        "explicit error status retains legitimate whole-request duration"
    );
    assert_eq!(source.quality.ttft.not_applicable_samples, 1);
    let request = source
        .contribution(selection(
            OperationsView::Request,
            OperationsGrouping::Physical,
        ))
        .unwrap();
    assert_eq!(request.total.request.counts.error, 1);
    assert_eq!(request.total.usage.component_count, 0);
    assert!(request.groups.contains_key(&OperationsGroup::Unknown));
    let component = source
        .contribution(selection(
            OperationsView::Component,
            OperationsGrouping::Physical,
        ))
        .unwrap();
    assert_eq!(component.total.request.counts.total().unwrap(), 0);
}

async fn wide(database: &TestDatabase) {
    let id = seeded(database, false).await;
    // Deliberately large retained numeric facts exercise the DB adapter's
    // integer width independently of the domain arithmetic unit tests.
    database.execute_batch("UPDATE request_usage_quantity SET quantity=9223372036854775807 WHERE request_record_id=4200 AND measure='TOKEN' AND direction='INPUT' AND accounting_role='CHARGEABLE';").await.unwrap();
    let source = prepare(database, id).await;
    let contribution = source
        .contribution(selection(
            OperationsView::Request,
            OperationsGrouping::Physical,
        ))
        .unwrap();
    assert_eq!(
        contribution.total.usage.tokens.uncached_input.known_sum,
        2 * i64::MAX as u128
    );
}

async fn historical_quality(database: &TestDatabase) {
    seeded(database, false).await;
    database
        .execute_batch(retained_request_sql(database, 4302, "user_id", "-1"))
        .await
        .unwrap();
    let source = prepare(database, 4302).await;
    assert!(source.invalid_timing);
    assert_eq!(source.quality.ttft.histogram.snapshot().count, 0);
    assert_eq!(source.quality.ttft.missing_samples, 1);
    assert_eq!(source.quality.total_duration.histogram.snapshot().count, 1);
    StatisticsRepository::ingest_request_participation(database, 4302, NOW)
        .await
        .unwrap();
    assert_eq!(
        scalar(
            database,
            "SELECT SUM(r.invalid_timing_count) AS value FROM statistics_operations_request r JOIN statistics_operations_key k USING(row_key) WHERE k.view='REQUEST' AND k.bucket_width_ms=60000"
        ),
        1
    );
    assert_eq!(
        scalar(
            database,
            "SELECT SUM(q.missing_count) AS value FROM statistics_operations_quality q JOIN statistics_operations_key k USING(row_key) WHERE k.view='REQUEST' AND k.bucket_width_ms=60000 AND q.metric='TTFT'"
        ),
        1
    );
    assert_eq!(
        source.request.dimensions().status,
        RequestRecordStatus::Success
    );
    let bad_duration = retained_request_sql(database, 4303, "user_id", "NULL").replace(
        "persisted_at,total_duration_ms,NULL,17",
        "persisted_at,-1,NULL,17",
    );
    database.execute_batch(bad_duration).await.unwrap();
    let facts = immutable_facts(database);
    StatisticsRepository::ingest_request_participation(database, 4303, NOW)
        .await
        .unwrap();
    assert_eq!(immutable_facts(database), facts);
    assert_eq!(
        scalar(
            database,
            "SELECT SUM(q.missing_count) AS value FROM statistics_operations_quality q JOIN statistics_operations_key k USING(row_key) WHERE k.view='REQUEST' AND k.bucket_width_ms=60000 AND q.metric='TOTAL_DURATION'"
        ),
        1
    );
    assert_eq!(
        scalar(
            database,
            "SELECT duration_count AS value FROM statistics_request_minute WHERE scope_type='GLOBAL'"
        ),
        1
    );
}

async fn retained_history(database: &TestDatabase) {
    seeded(database, false).await;
    let before = fixture::login::source_graph(database);
    let ids = rows(
        database,
        "SELECT CAST(record_id AS TEXT)||':'||api_key_id AS value FROM request_record ORDER BY record_id",
    );
    assert!(ids.len() >= 7);
    for identity in ids {
        let (id, key) = identity.split_once(':').unwrap();
        let source =
            StatisticsRepository::prepare_operations_projection(database, id.parse().unwrap())
                .await
                .unwrap();
        assert!(!source.prepared_rows().unwrap().is_empty());
        assert_eq!(
            source.request.dimensions().api_key.as_ref().unwrap().id,
            key.parse::<i64>().unwrap()
        );
    }
    assert_eq!(fixture::login::source_graph(database), before);
}

async fn formal_diagnostic(database: &TestDatabase) {
    seeded_graph_with_diagnostic(database, false, true).await;
    let source = prepare(database, 4200).await;
    assert_eq!(
        source.request.dimensions().source,
        OperationsTrafficSource::FormalDiagnostic
    );
    let mut query = selection(OperationsView::Request, OperationsGrouping::Physical);
    query.filters.source = Some(OperationsTrafficSource::Traffic);
    assert_eq!(
        source
            .contribution(query)
            .unwrap()
            .total
            .request
            .counts
            .total()
            .unwrap(),
        0
    );
    query.filters.source = Some(OperationsTrafficSource::FormalDiagnostic);
    assert_eq!(
        source
            .contribution(query)
            .unwrap()
            .total
            .request
            .counts
            .total()
            .unwrap(),
        1
    );
}

async fn cost_issue_boundary(database: &TestDatabase) {
    use cyder_domain::cost::rating::v4::MAX_COST_ISSUES_V4;
    let id = seeded(database, false).await;
    let before = prepare(database, id).await;
    let ordinal = before.request.primary().unwrap().identity().ordinal;
    let existing = scalar(
        database,
        "SELECT CAST(COUNT(*) AS TEXT) AS value FROM cost_issue WHERE request_record_id=4200",
    ) as usize;
    let first = scalar(
        database,
        &format!(
            "SELECT CAST(COALESCE(MAX(issue_ordinal),-1)+1 AS TEXT) AS value FROM cost_issue WHERE request_record_id=4200 AND component_ordinal={ordinal}"
        ),
    );
    for offset in 0..MAX_COST_ISSUES_V4 - existing {
        database.execute_batch(format!("INSERT INTO cost_issue(request_record_id,component_ordinal,issue_ordinal,code,detail) VALUES(4200,{ordinal},{},'PRICE_UNAVAILABLE','fixture-detail-must-not-be-projected')", first + offset as i64)).await.unwrap();
    }
    let at_limit = prepare(database, id).await;
    assert_ne!(
        before.money_fingerprint, at_limit.money_fingerprint,
        "all source money issue codes participate in the snapshot fingerprint"
    );
    assert!(!format!("{at_limit:?}").contains("fixture-detail-must-not-be-projected"));
    database.execute_batch(format!("INSERT INTO cost_issue(request_record_id,component_ordinal,issue_ordinal,code) VALUES(4200,{ordinal},{},'PRICE_UNAVAILABLE')", first + (MAX_COST_ISSUES_V4-existing) as i64)).await.unwrap();
    let facts = fixture::login::source_graph(database);
    assert!(
        StatisticsRepository::prepare_operations_projection(database, id)
            .await
            .is_err()
    );
    assert_eq!(
        fixture::login::source_graph(database),
        facts,
        "over-bound rejection does not repair or mutate facts"
    );
}

async fn maximum_request(database: &TestDatabase) {
    use cyder_database::statistics::ingest_budget::*;
    use cyder_domain::{cost::rating::v4::MAX_COST_ISSUES_V4, usage::v2::*};
    let id = seeded(database, true).await;
    let original = prepare(database, id).await;
    let template = original
        .request
        .components()
        .last()
        .unwrap()
        .identity()
        .ordinal;
    // The current schema permits one component of each of the two roles.
    // Domain projection separately permits eight and is exercised below.
    let current = prepare(database, id).await;
    let keys = fixture::maximum::quantity_keys();
    for component in current.request.components() {
        let input = component.identity();
        let present = input
            .quantities
            .iter()
            .map(|q| q.key)
            .collect::<std::collections::BTreeSet<_>>();
        let mut ordinal = input.quantities.len();
        for key in keys.iter().filter(|k| !present.contains(k)) {
            if ordinal == MAX_QUANTITIES_PER_COMPONENT {
                break;
            }
            let encoded = [
                serde_json::to_value(key.measure),
                serde_json::to_value(key.direction),
                serde_json::to_value(key.modality),
                serde_json::to_value(key.cache),
                serde_json::to_value(key.purpose),
                serde_json::to_value(key.scope),
            ]
            .map(|v| format!("'{}'", v.unwrap().as_str().unwrap()))
            .join(",");
            database.execute_batch(format!("INSERT INTO request_usage_quantity(request_record_id,component_ordinal,quantity_ordinal,measure,direction,modality,cache_kind,purpose,observation_scope,accounting_role,availability,quantity,source) VALUES({id},{},{ordinal},{encoded},'BILLABLE_LEAF','KNOWN',1,'GATEWAY_OBSERVED')", input.ordinal)).await.unwrap();
            ordinal += 1;
        }
        assert_eq!(ordinal, MAX_QUANTITIES_PER_COMPONENT);
    }
    let existing = scalar(
        database,
        &format!("SELECT COUNT(*) AS value FROM cost_issue WHERE request_record_id={id}"),
    ) as usize;
    let first = scalar(
        database,
        &format!(
            "SELECT COALESCE(MAX(issue_ordinal),-1)+1 AS value FROM cost_issue WHERE request_record_id={id} AND component_ordinal={template}"
        ),
    );
    for offset in 0..MAX_COST_ISSUES_V4 - existing {
        database.execute_batch(format!("INSERT INTO cost_issue(request_record_id,component_ordinal,issue_ordinal,code) VALUES({id},{template},{},'PRICE_UNAVAILABLE')", first + offset as i64)).await.unwrap();
    }
    let source = prepare(database, id).await;
    assert_eq!(source.request.components().len(), 2);
    assert!(
        source
            .request
            .components()
            .iter()
            .all(|c| c.identity().quantities.len() == MAX_QUANTITIES_PER_COMPONENT)
    );
    assert!(source.prepared_rows().unwrap().len() <= MAX_OPERATIONS_PREPARED_ROWS);
    assert!(source.storage_row_count().unwrap() <= MAX_OPERATIONS_STORAGE_ROWS);
    let facts = immutable_facts(database);
    ingest_all(database, id).await;
    assert_eq!(immutable_facts(database), facts);
    let key_rows = scalar(
        database,
        "SELECT COUNT(*) AS value FROM statistics_operations_key",
    ) as usize;
    assert!(key_rows <= MAX_OPERATIONS_STORAGE_ROWS);
    let metric_rows: usize = projection_snapshot(database)
        .values()
        .map(|(_, rows)| rows.len())
        .sum();
    assert!(metric_rows + key_rows <= MAX_OPERATIONS_METRIC_ROWS);
    let projection = projection_snapshot(database);
    ingest_all(database, id).await;
    assert_eq!(projection_snapshot(database), projection);
    assert_eq!(immutable_facts(database), facts);
    assert!(MAX_BATCH_EXPANDED_ROWS >= MAX_SINGLE_REQUEST_EXPANDED_ROWS);
    // Exercise the sparse identity shape without duplicating the domain oracle.
    let distinct = (0..MAX_USAGE_COMPONENTS)
        .map(|index| {
            let mut input = source.request.components()[index % 2].identity().clone();
            input.ordinal = index as u16;
            input.role = if index == 0 {
                UsageComponentRole::Primary
            } else {
                UsageComponentRole::HostedImageTool
            };
            for quantity in &mut input.quantities {
                quantity.component_ordinal = input.ordinal;
            }
            input.model.as_mut().unwrap().id = 100 + index as i64;
            input.provider.as_mut().unwrap().id = 200 + index as i64;
            OperationsComponent::try_new(input).unwrap()
        })
        .collect();
    let mut sparse = source;
    sparse.request = OperationsRequest::try_new(
        sparse.request.dimensions().clone(),
        distinct,
        cyder_domain::statistics::self_statistics::SelfStatisticsWalletObservation::Unknown,
    )
    .unwrap();
    assert!(sparse.prepared_rows().unwrap().len() <= MAX_OPERATIONS_PREPARED_ROWS);
    assert_eq!(sparse.request.components().len(), MAX_USAGE_COMPONENTS);
    assert!(sparse.storage_row_count().unwrap() <= MAX_OPERATIONS_STORAGE_ROWS);
    let components = sparse
        .contribution(selection(
            OperationsView::Component,
            OperationsGrouping::Physical,
        ))
        .unwrap();
    assert_eq!(components.groups.len(), MAX_USAGE_COMPONENTS);
    assert_eq!(components.total.request.counts.total().unwrap(), 1);
    let mut overfull = sparse.request.components()[0].identity().clone();
    overfull.quantities.push(overfull.quantities[0]);
    assert_eq!(
        OperationsComponent::try_new(overfull),
        Err(OperationsError::InvalidUsage)
    );
    let mut overfull = sparse.request.components().to_vec();
    let mut extra = overfull[1].identity().clone();
    extra.ordinal = MAX_USAGE_COMPONENTS as u16;
    for quantity in &mut extra.quantities {
        quantity.component_ordinal = extra.ordinal;
    }
    overfull.push(OperationsComponent::try_new(extra).unwrap());
    assert_eq!(
        OperationsRequest::try_new(
            sparse.request.dimensions().clone(),
            overfull,
            cyder_domain::statistics::self_statistics::SelfStatisticsWalletObservation::Unknown
        ),
        Err(OperationsError::InvalidComponents)
    );
}

fn immutable_facts(
    database: &TestDatabase,
) -> std::collections::BTreeMap<String, (Vec<String>, Vec<String>)> {
    fixture::login::source_graph(database)
        .into_iter()
        .filter(|(t, _)| !t.starts_with("statistics_"))
        .collect()
}

fn projection_snapshot(
    database: &TestDatabase,
) -> std::collections::BTreeMap<String, (Vec<String>, Vec<String>)> {
    let mut graph = fixture::login::source_graph(database);
    graph.retain(|t, _| {
        t.starts_with("statistics_operations_")
            && t != "statistics_operations_key"
            && t != "statistics_operations_money_state"
    });
    graph
}

async fn ingest_all(database: &TestDatabase, id: i64) {
    use cyder_database::statistics::StatisticsMoneyKind;
    StatisticsRepository::ingest_request_participation(database, id, NOW)
        .await
        .unwrap();
    StatisticsRepository::ingest_usage(database, id, NOW)
        .await
        .unwrap();
    StatisticsRepository::ingest_money_source(database, id, StatisticsMoneyKind::Valuation, NOW)
        .await
        .unwrap();
    StatisticsRepository::ingest_money_source(database, id, StatisticsMoneyKind::WalletDebit, NOW)
        .await
        .unwrap();
}

async fn activation(database: &TestDatabase) {
    let id = seeded(database, true).await;
    assert_eq!(
        scalar(
            database,
            "SELECT schema_epoch AS value FROM statistics_rebuild_state WHERE id=1"
        ),
        3
    );
    let facts = immutable_facts(database);
    ingest_all(database, id).await;
    assert_eq!(immutable_facts(database), facts);
    assert_eq!(
        scalar(
            database,
            "SELECT SUM(r.success_count) AS value FROM statistics_operations_request r JOIN statistics_operations_key k USING(row_key) WHERE k.view='REQUEST' AND k.bucket_width_ms=60000"
        ),
        1
    );
    assert_eq!(
        scalar(
            database,
            "SELECT SUM(u.component_count) AS value FROM statistics_operations_usage u JOIN statistics_operations_key k USING(row_key) WHERE k.view='REQUEST' AND k.bucket_width_ms=60000"
        ),
        2
    );
    assert_eq!(
        scalar(
            database,
            "SELECT q.min_ms AS value FROM statistics_operations_quality q JOIN statistics_operations_key k USING(row_key) WHERE k.view='REQUEST' AND k.bucket_width_ms=60000 AND q.metric='TTFT'"
        ),
        100
    );
    assert_eq!(
        scalar(
            database,
            "SELECT ttft_sum_ms AS value FROM statistics_request_minute WHERE scope_type='GLOBAL'"
        ),
        100
    );
    let snapshot = projection_snapshot(database);
    for _ in 0..2 {
        ingest_all(database, id).await;
    }
    assert_eq!(
        projection_snapshot(database),
        snapshot,
        "markers replay every family without extra participation"
    );
    fixture::start(database).unwrap();
    database.refresh_statistics_schema_boundary();
    ingest_all(database, id).await;
    assert_eq!(
        projection_snapshot(database),
        snapshot,
        "restart preserves ingest deduplication"
    );
    assert_eq!(immutable_facts(database), facts);
}

async fn numeric_sql(database: &TestDatabase) {
    let id = seeded(database, false).await;
    StatisticsRepository::ingest_request_participation(database, id, NOW)
        .await
        .unwrap();
    let key=rows(database,"SELECT row_key AS value FROM statistics_operations_key WHERE view='REQUEST' AND bucket_width_ms=60000")[0].clone();
    let facts = immutable_facts(database);
    for _ in 0..2 {
        StatisticsRepository::operations_numeric_probe(
            database,
            key.clone(),
            0,
            i64::MAX as u128,
            false,
        )
        .await
        .unwrap();
    }
    // 2 * i64::MAX = 0xfffffffffffffffe, exercised through real SQL carries.
    assert_eq!(
        scalar(
            database,
            &format!(
                "SELECT output_rate_tokens_0 AS value FROM statistics_operations_request WHERE row_key='{key}'"
            )
        ),
        65534
    );
    assert_eq!(
        scalar(
            database,
            &format!(
                "SELECT output_rate_tokens_3 AS value FROM statistics_operations_request WHERE row_key='{key}'"
            )
        ),
        65535
    );
    for _ in 0..2 {
        StatisticsRepository::operations_numeric_probe(
            database,
            key.clone(),
            0,
            i64::MAX as u128,
            true,
        )
        .await
        .unwrap();
    }
    assert_eq!(
        scalar(
            database,
            &format!(
                "SELECT output_rate_tokens_0 AS value FROM statistics_operations_request WHERE row_key='{key}'"
            )
        ),
        0
    );
    let snapshot = projection_snapshot(database);
    assert!(
        StatisticsRepository::operations_numeric_probe(database, key.clone(), 0, 1, true)
            .await
            .is_err()
    );
    assert!(
        StatisticsRepository::operations_numeric_probe(database, "f".repeat(64), 0, 1, true)
            .await
            .is_err()
    );
    assert_eq!(
        projection_snapshot(database),
        snapshot,
        "underflow and absent prior rows are atomic errors"
    );
    let set = (0..8)
        .map(|i| format!("output_rate_tokens_{i}=65535"))
        .collect::<Vec<_>>()
        .join(",");
    database
        .execute_batch(format!(
            "UPDATE statistics_operations_request SET {set} WHERE row_key='{key}'"
        ))
        .await
        .unwrap();
    let snapshot = projection_snapshot(database);
    assert!(
        StatisticsRepository::operations_numeric_probe(database, key, 0, 1, false)
            .await
            .is_err()
    );
    assert_eq!(
        projection_snapshot(database),
        snapshot,
        "u128 overflow never wraps/truncates"
    );
    assert_eq!(immutable_facts(database), facts);
}

async fn refresh_and_rebuild(database: &TestDatabase) {
    use cyder_database::statistics::StatisticsMoneyKind;
    let id = seeded(database, true).await;
    // Populate all retained requests so realtime and full rebuild are comparable.
    let ids = rows(
        database,
        "SELECT CAST(record_id AS TEXT) AS value FROM request_record ORDER BY record_id",
    );
    for id in &ids {
        ingest_all(database, id.parse().unwrap()).await;
    }
    let requests = rows(
        database,
        "SELECT row_key||':'||success_count||':'||error_count||':'||cancelled_count AS value FROM statistics_operations_request ORDER BY row_key",
    );
    QueryV2Repository::ensure_usd_projection(database, id, NOW)
        .await
        .unwrap();
    let facts = immutable_facts(database);
    for kind in [
        StatisticsMoneyKind::Valuation,
        StatisticsMoneyKind::WalletDebit,
    ] {
        for _ in 0..2 {
            StatisticsRepository::ingest_money_usd(database, id, kind, NOW)
                .await
                .unwrap();
        }
    }
    assert_eq!(
        rows(
            database,
            "SELECT row_key||':'||success_count||':'||error_count||':'||cancelled_count AS value FROM statistics_operations_request ORDER BY row_key"
        ),
        requests
    );
    assert_eq!(
        scalar(
            database,
            &format!(
                "SELECT usd_mask AS value FROM statistics_operations_money_state WHERE request_record_id={id}"
            )
        ),
        3
    );
    let projection = projection_snapshot(database);
    StatisticsRepository::start_full_rebuild(database, NOW + 1)
        .await
        .unwrap();
    assert_eq!(
        scalar(
            database,
            "SELECT COUNT(*) AS value FROM statistics_operations_key"
        ),
        0
    );
    for _ in 0..100 {
        let progress = StatisticsRepository::scan_rebuild_batch(database, 2, NOW + 2)
            .await
            .unwrap();
        for item in StatisticsRepository::pending_items(database, 500)
            .await
            .unwrap()
        {
            StatisticsRepository::ingest_pending_item(database, &item, NOW + 3)
                .await
                .unwrap();
        }
        if progress.reached_upper_bound {
            break;
        }
    }
    assert!(
        StatisticsRepository::complete_rebuild_if_drained(database, NOW + 4)
            .await
            .unwrap()
    );
    assert_eq!(
        projection_snapshot(database),
        projection,
        "bounded rebuild restores exact numeric and histogram families"
    );
    assert_eq!(
        immutable_facts(database),
        facts,
        "rebuild preserves evidence canonical CostFacts ledger and USD facts"
    );
}

async fn concurrent_replay(database: &TestDatabase) {
    use cyder_database::{error::PersistenceError, statistics::StatisticsMoneyKind};
    let id = seeded(database, true).await;
    let facts = immutable_facts(database);
    let mut work = Vec::new();
    for _ in 0..8 {
        let db = database.clone();
        work.push(tokio::spawn(async move {
            vec![
                StatisticsRepository::ingest_request_participation(&db, id, NOW).await,
                StatisticsRepository::ingest_usage(&db, id, NOW).await,
                StatisticsRepository::ingest_money_source(
                    &db,
                    id,
                    StatisticsMoneyKind::Valuation,
                    NOW,
                )
                .await,
                StatisticsRepository::ingest_money_source(
                    &db,
                    id,
                    StatisticsMoneyKind::WalletDebit,
                    NOW,
                )
                .await,
            ]
        }));
    }
    for task in work {
        for result in task.await.unwrap() {
            if let Err(error) = result {
                assert!(
                    matches!(
                        error,
                        PersistenceError::AcquireTimeout { .. } | PersistenceError::SqliteBusy(_)
                    ),
                    "unexpected ingest failure: {error:?}"
                );
            }
        }
    }
    // Admission rejection must leave work retryable by the existing owner.
    ingest_all(database, id).await;
    assert_eq!(
        scalar(
            database,
            "SELECT COUNT(*) AS value FROM statistics_ingest_state WHERE request_record_id=4200 AND family IN ('REQUEST','USAGE') AND status='PENDING'"
        ),
        0
    );
    assert_eq!(
        scalar(
            database,
            "SELECT SUM(r.success_count) AS value FROM statistics_operations_request r JOIN statistics_operations_key k USING(row_key) WHERE k.view='REQUEST' AND k.bucket_width_ms=60000"
        ),
        1
    );
    assert_eq!(
        scalar(
            database,
            "SELECT COUNT(*) AS value FROM statistics_operations_money_state"
        ),
        1
    );
    assert_eq!(immutable_facts(database), facts);
}

async fn migration_rollback(database: &TestDatabase) {
    use cyder_database::runtime::DatabaseBackendKind;
    fixture::install_21(database).await;
    let assets = match database.backend() {
        DatabaseBackendKind::Sqlite => [
            (
                "20261001130000",
                include_str!("../migrations/sqlite_r102/2026-10-01-130000_self_statistics/up.sql"),
            ),
            (
                "20261002090000",
                include_str!("../migrations/sqlite_r102/2026-10-02-090000_operation_audit/up.sql"),
            ),
        ],
        DatabaseBackendKind::Postgres => [
            (
                "20261001130000",
                include_str!(
                    "../migrations/postgres_r102/2026-10-01-130000_self_statistics/up.sql"
                ),
            ),
            (
                "20261002090000",
                include_str!(
                    "../migrations/postgres_r102/2026-10-02-090000_operation_audit/up.sql"
                ),
            ),
        ],
    };
    for (version, sql) in assets {
        database.execute_batch(format!("BEGIN; {sql} INSERT INTO __diesel_schema_migrations(version) VALUES('{version}'); COMMIT;")).await.unwrap();
    }
    database.refresh_statistics_schema_boundary();
    assert_eq!(
        database.statistics_schema_epoch(),
        2,
        "pinned pre-operations fixture retains epoch 2"
    );
    let ids = rows(
        database,
        "SELECT CAST(record_id AS TEXT) AS value FROM request_record ORDER BY record_id",
    );
    for id in ids {
        ingest_all(database, id.parse().unwrap()).await;
    }
    let facts = immutable_facts(database);
    let before = fixture::login::source_graph(database);
    let markers = fixture::baseline::markers(database);
    assert_eq!(markers.len(), 23);
    database
        .execute_batch(
            "CREATE INDEX idx_operations_user_range ON statistics_request_minute(scope_id)",
        )
        .await
        .unwrap();
    assert_eq!(
        fixture::login::source_graph(database),
        before,
        "controlled index creation changes no table or row"
    );
    let error = fixture::start(database).unwrap_err();
    assert!(error.contains("idx_operations_user_range"), "{error}");
    assert_eq!(fixture::baseline::markers(database), markers);
    assert_eq!(
        fixture::login::source_graph(database),
        before,
        "migration DDL, all projection resets and epoch roll back together"
    );
    database
        .execute_batch("DROP INDEX idx_operations_user_range")
        .await
        .unwrap();
    fixture::start(database).unwrap();
    database.refresh_statistics_schema_boundary();
    assert_eq!(database.statistics_schema_epoch(), 3);
    assert_eq!(fixture::baseline::markers(database).len(), 26);
    let mut after = immutable_facts(database);
    // The successful retry also applies migration 25. Compare every original
    // non-statistics table, and check its exact new notification tables rather
    // than treating their creation as a rewrite of the frozen source graph.
    for (table, expected_rows) in [
        ("operations_event", 0),
        ("operations_event_stage", 0),
        ("operations_notification_admission", 0),
        ("operations_notification_attempt", 0),
        ("operations_notification_outbox", 0),
        ("operations_notification_gate", 1),
        ("operations_notification_settings", 1),
    ] {
        assert!(!facts.contains_key(table));
        let (columns, rows) = after.remove(table).expect("migration 25 table must exist");
        assert!(!columns.is_empty());
        assert_eq!(rows.len(), expected_rows, "{table}");
    }
    assert_eq!(after, facts);
    assert_eq!(
        scalar(
            database,
            "SELECT revision AS value FROM operations_notification_settings WHERE id=1"
        ),
        1
    );
    assert_eq!(
        scalar(
            database,
            "SELECT pending_count+dispatching_count AS value FROM operations_notification_gate WHERE id=1"
        ),
        0
    );
    assert_eq!(
        scalar(
            database,
            "SELECT COUNT(*) AS value FROM statistics_ingest_state"
        ),
        0
    );
    assert_eq!(
        scalar(
            database,
            "SELECT COUNT(*) AS value FROM statistics_self_minute"
        ),
        0
    );
    assert_eq!(
        scalar(
            database,
            "SELECT COUNT(*) AS value FROM statistics_request_minute"
        ),
        0
    );
    assert_eq!(
        scalar(
            database,
            "SELECT COUNT(*) AS value FROM statistics_operations_key"
        ),
        0
    );
    assert_eq!(
        StatisticsRepository::projection_status(database)
            .await
            .unwrap()
            .mode(),
        "BUILDING"
    );
}

macro_rules! sqlite_case {
    ($name:ident, $body:ident) => {
        #[tokio::test]
        async fn $name() {
            let database =
                TestDatabase::new_sqlite_default(concat!(stringify!($name), ".sqlite")).await;
            $body(&database).await;
        }
    };
}
sqlite_case!(
    sqlite_family_ownership_and_distinct_parent_participation,
    families
);
sqlite_case!(
    sqlite_component_filters_are_conjunctive_and_wallet_is_request_only,
    filters
);
sqlite_case!(
    sqlite_quality_uses_actual_milestones_and_primary_output,
    quality
);
sqlite_case!(sqlite_late_usd_changes_only_the_money_snapshot, late_usd);
sqlite_case!(sqlite_current_names_do_not_relabel_frozen_history, frozen);
sqlite_case!(sqlite_untrusted_retained_user_is_not_reassigned, ownership);
sqlite_case!(
    sqlite_undispatched_user_429_is_not_an_upstream_failure,
    undispatched
);
sqlite_case!(sqlite_usage_sums_remain_exact_above_i64, wide);
sqlite_case!(
    sqlite_retained_native_and_legacy_source_boundaries,
    retained_history
);
sqlite_case!(
    sqlite_invalid_retained_timing_is_missing_without_losing_requests,
    historical_quality
);

sqlite_case!(
    sqlite_formal_diagnostic_uses_its_persisted_source,
    formal_diagnostic
);

sqlite_case!(
    sqlite_cost_issue_domain_limit_and_safe_snapshot_fingerprint,
    cost_issue_boundary
);
sqlite_case!(
    sqlite_maximum_request_is_independently_ingestible,
    maximum_request
);

#[tokio::test]
#[ignore = "requires isolated loopback PostgreSQL 17 fixture"]
async fn postgres17_maximum_request_is_independently_ingestible() {
    let url = fixture::baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    maximum_request(&database).await;
    database.runtime().close_and_drain().await;
}

sqlite_case!(sqlite_atomic_epoch3_activation_and_restart, activation);
sqlite_case!(sqlite_actual_wide_sql_carry_borrow_and_errors, numeric_sql);
sqlite_case!(
    sqlite_late_usd_refresh_and_bounded_rebuild,
    refresh_and_rebuild
);
sqlite_case!(sqlite_concurrent_all_family_replay, concurrent_replay);
sqlite_case!(
    sqlite_epoch3_migration_rollback_preserves_all_families,
    migration_rollback
);

async fn read_scopes(database: &TestDatabase) {
    use cyder_domain::{channel::ChannelApiId, statistics::StatisticsRange};
    let id = seeded(database, false).await;
    ingest_all(database, id).await;
    let source = prepare(database, id).await;
    let d = source.request.dimensions();
    let start = d.received_at.div_euclid(60_000) * 60_000;
    let range = StatisticsRange {
        start_ms: start,
        end_ms: start + 60_000,
    };
    let primary = source.request.primary().unwrap().identity();
    let provider = primary.provider.as_ref().unwrap().id;
    let api = primary.channel_api.unwrap();
    let facts = fixture::login::source_graph(database);
    for view in [OperationsView::Request, OperationsView::Component] {
        for grouping in [OperationsGrouping::Physical, OperationsGrouping::Logical] {
            for physical in [None, Some(10), Some(20), Some(99)] {
                let filters = OperationsFilters {
                    user_id: d.user.as_ref().map(|u| u.id),
                    api_key_id: d.api_key.as_ref().map(|k| k.id),
                    primary_model_id: Some(10),
                    logical_model_id: d.logical_model.as_ref().map(|m| m.id),
                    provider_id: Some(provider),
                    channel_api: Some(api),
                    physical_model_id: physical,
                    protocol: Some(d.protocol),
                    operation: Some(d.operation),
                    status: Some(d.status),
                    response_mode: d.response_mode,
                    source: Some(d.source),
                    failure_category: d.failure_category,
                };
                let selected = OperationsSelection {
                    view,
                    grouping,
                    filters,
                    money_metric: OperationsMoneyMetric::Valuation,
                };
                let oracle = source.contribution(selected).unwrap();
                assert_eq!(
                    StatisticsRepository::operations_scope_probe(database, selected, range, false)
                        .await
                        .unwrap(),
                    i64::try_from(oracle.total.request.counts.total().unwrap()).unwrap()
                );
                let grouped = oracle
                    .groups
                    .values()
                    .map(|r| r.request.counts.total().unwrap())
                    .sum::<u64>();
                assert_eq!(
                    StatisticsRepository::operations_scope_probe(database, selected, range, true)
                        .await
                        .unwrap(),
                    i64::try_from(grouped).unwrap()
                );
            }
        }
    }
    let selected = OperationsSelection {
        filters: OperationsFilters {
            channel_api: Some(if api == ChannelApiId::Responses {
                ChannelApiId::OpenaiChat
            } else {
                ChannelApiId::Responses
            }),
            ..Default::default()
        },
        ..selection(OperationsView::Request, OperationsGrouping::Physical)
    };
    assert_eq!(
        StatisticsRepository::operations_scope_probe(database, selected, range, false)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        fixture::login::source_graph(database),
        facts,
        "scope probes are strictly read-only"
    );
}

sqlite_case!(
    sqlite_read_scopes_match_frozen_domain_conjunctions,
    read_scopes
);

#[tokio::test]
#[ignore = "requires isolated loopback PostgreSQL 17 fixture"]
async fn postgres17_read_scopes_match_frozen_domain_conjunctions() {
    let url = fixture::baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    read_scopes(&database).await;
    database.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires isolated loopback PostgreSQL 17 fixture"]
async fn postgres17_builder_contracts_and_source_preservation() {
    let url = fixture::baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    for case in 0..17 {
        TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
        let database = TestDatabase::new_postgres(&url).await;
        match case {
            0 => families(&database).await,
            1 => filters(&database).await,
            2 => quality(&database).await,
            3 => late_usd(&database).await,
            4 => frozen(&database).await,
            5 => ownership(&database).await,
            6 => undispatched(&database).await,
            7 => wide(&database).await,
            8 => historical_quality(&database).await,
            9 => retained_history(&database).await,
            10 => formal_diagnostic(&database).await,
            11 => cost_issue_boundary(&database).await,
            12 => activation(&database).await,
            13 => numeric_sql(&database).await,
            14 => refresh_and_rebuild(&database).await,
            15 => concurrent_replay(&database).await,
            16 => migration_rollback(&database).await,
            _ => unreachable!(),
        }
        database.runtime().close_and_drain().await;
    }
}

async fn complete_bucket_reads(database: &TestDatabase) {
    use cyder_database::statistics::{
        StatisticsOperationsOrder, StatisticsOperationsPage, StatisticsOperationsQuery,
    };
    use cyder_domain::statistics::{
        StatisticsRange, StatisticsTimezone, comparison::OperationsComparisonPlan,
    };
    let id = seeded(database, true).await;
    ingest_all(database, id).await;
    let source = prepare(database, id).await;
    let received = source.request.dimensions().received_at;
    let facts = fixture::login::source_graph(database);
    for width in [60_000, 86_400_000] {
        let start = received.div_euclid(width) * width;
        let range = StatisticsRange {
            start_ms: start,
            end_ms: start + width,
        };
        for view in [OperationsView::Request, OperationsView::Component] {
            for model in [None, Some(10), Some(20), Some(99)] {
                let mut selected = selection(view, OperationsGrouping::Physical);
                selected.filters.physical_model_id = model;
                let oracle = source.contribution(selected).unwrap().total;
                let query = StatisticsOperationsQuery {
                    plan: OperationsComparisonPlan::for_custom(
                        range,
                        StatisticsTimezone::parse("UTC").unwrap(),
                        range.end_ms,
                        selected,
                    )
                    .unwrap(),
                    page: StatisticsOperationsPage::default(),
                    order: StatisticsOperationsOrder::Requests,
                };
                let cells =
                    StatisticsRepository::operations_complete_buckets_probe(database, query)
                        .await
                        .unwrap();
                let actual = cells.iter().find(|(c, _)| *c == (0, -1)).map(|(_, v)| v);
                if oracle.request.counts.total().unwrap() == 0 {
                    assert!(actual.is_none(), "no fabricated unmatched row");
                    continue;
                }
                let actual = actual.unwrap();
                assert_eq!(actual.totals.requests, oracle.request.counts);
                assert_eq!(actual.totals.component_count, oracle.usage.component_count);
                assert_eq!(actual.totals.tokens, oracle.usage.tokens);
                assert_eq!(actual.totals.usage, oracle.usage.usage);
                assert_eq!(actual.totals.valuation, oracle.money.valuation);
                assert_eq!(actual.totals.cost, oracle.money.cost);
                assert_eq!(actual.totals.wallet, oracle.money.wallet);
                assert_eq!(actual.wallet_usd, oracle.money.wallet_usd);
                assert_eq!(actual.quality, oracle.request.quality);
                // Each request belongs to exactly one trend bucket; sums and
                // sparse distributions agree with the independently read head.
                let nonempty = cells
                    .iter()
                    .filter(|((p, b), _)| *p == 0 && *b >= 0)
                    .collect::<Vec<_>>();
                assert_eq!(nonempty.len(), 1);
                assert_eq!(&nonempty[0].1, actual);
            }
        }
    }
    assert_eq!(
        fixture::login::source_graph(database),
        facts,
        "all families read without mutations"
    );
    // The pre-existing personal projection rejects a per-request i64 overflow.
    // Exercise the operations reader's u128 decoding through its independently
    // verified SQL carry adapter, without changing that legacy write contract.
    let key=rows(database,"SELECT row_key AS value FROM statistics_operations_key WHERE view='REQUEST' AND bucket_width_ms=60000")[0].clone();
    for _ in 0..2 {
        StatisticsRepository::operations_numeric_probe(
            database,
            key.clone(),
            0,
            i64::MAX as u128,
            false,
        )
        .await
        .unwrap();
    }
    let start = received.div_euclid(60_000) * 60_000;
    let range = StatisticsRange {
        start_ms: start,
        end_ms: start + 60_000,
    };
    let query = StatisticsOperationsQuery {
        plan: OperationsComparisonPlan::for_custom(
            range,
            StatisticsTimezone::parse("UTC").unwrap(),
            range.end_ms,
            selection(OperationsView::Request, OperationsGrouping::Physical),
        )
        .unwrap(),
        page: StatisticsOperationsPage::default(),
        order: StatisticsOperationsOrder::Requests,
    };
    let wide = StatisticsRepository::operations_complete_buckets_probe(database, query.clone())
        .await
        .unwrap();
    let head = &wide.iter().find(|(c, _)| *c == (0, -1)).unwrap().1;
    assert_eq!(
        head.quality.output_rate.output_tokens,
        source.quality.output_rate.output_tokens + 2 * i64::MAX as u128
    );
    assert_eq!(
        head.quality.output_rate.interval_ms,
        source.quality.output_rate.interval_ms
    );
    assert_eq!(
        immutable_facts(database),
        facts
            .into_iter()
            .filter(|(t, _)| !t.starts_with("statistics_"))
            .collect()
    );
    // Packed COUNT sums can exceed signed BIGINT while remaining valid u64.
    // Duplicate derived rows only, leaving immutable sources/finance untouched.
    // Both numeric and money readers must restore their savepoint, retry exact
    // limb sums, and continue reading the same transaction snapshot.
    let columns = "bucket_width_ms,bucket_start_ms,group_id,user_id,api_key_id,primary_model_id,primary_provider_id,logical_model_id,single_model_id,single_provider_id,model_filter,provider_filter,view,storage_mode,group_kind,primary_api,single_api,api_filter,protocol,operation,status,response_mode,traffic_source,failure_category,user_name,key_name,primary_name,provider_name,logical_name,single_name,label_received_at,label_record_id,updated_at";
    let duplicate = "a".repeat(64);
    database.execute_batch(format!(
        "INSERT INTO statistics_operations_key(row_key,{columns}) SELECT '{duplicate}',{columns} FROM statistics_operations_key WHERE row_key='{key}';
         UPDATE statistics_operations_request SET success_count=9223372036854775807 WHERE row_key='{key}';
         INSERT INTO statistics_operations_request(row_key,success_count) VALUES('{duplicate}',9223372036854775807);
         UPDATE statistics_operations_money SET known_source_count=9223372036854775807 WHERE row_key='{key}' AND metric='VALUATION' AND currency_code='';
         INSERT INTO statistics_operations_money(row_key,metric,currency_code,known_source_count) VALUES('{duplicate}','VALUATION','',9223372036854775807);"
    )).await.unwrap();
    let duration = source.quality.total_duration.histogram.snapshot();
    assert_eq!(duration.count, 1);
    let per_row_sum = duration.sum_ms * i64::MAX as u128;
    let sum_assignments = (0..8)
        .map(|i| format!("sum_ms_{i}={}", (per_row_sum >> (16 * i)) & 65535))
        .collect::<Vec<_>>()
        .join(",");
    let sum_columns = (0..8)
        .map(|i| format!("sum_ms_{i}"))
        .collect::<Vec<_>>()
        .join(",");
    let quality_columns = format!(
        "metric,sample_count,missing_count,na_count,min_ms,max_ms,definition_version,histogram_version,{sum_columns}"
    );
    // A valid histogram and its moments cross signed BIGINT together. The
    // request snapshot must recover both aggregates in its original snapshot,
    // including the global level when the requested model page is empty.
    database.execute_batch(format!(
        "UPDATE statistics_operations_quality SET sample_count=9223372036854775807,{sum_assignments} WHERE row_key='{key}' AND metric='TOTAL_DURATION';
         INSERT INTO statistics_operations_quality(row_key,{quality_columns}) SELECT '{duplicate}',{quality_columns} FROM statistics_operations_quality WHERE row_key='{key}' AND metric='TOTAL_DURATION';
         UPDATE statistics_operations_histogram SET sample_count=9223372036854775807 WHERE row_key='{key}' AND metric='TOTAL_DURATION';
         INSERT INTO statistics_operations_histogram(row_key,metric,bucket_id,sample_count) SELECT '{duplicate}',metric,bucket_id,sample_count FROM statistics_operations_histogram WHERE row_key='{key}' AND metric='TOTAL_DURATION';"
    )).await.unwrap();
    let source_before = fixture::login::source_graph(database);
    let snapshot = StatisticsRepository::operations_snapshot(database, query.clone())
        .await
        .unwrap();
    let expected = 2 * (i64::MAX as u64);
    assert_eq!(snapshot.current.totals.totals.requests.success, expected);
    assert_eq!(
        snapshot
            .current
            .totals
            .totals
            .valuation
            .known_source_components,
        expected
    );
    assert_eq!(
        snapshot.current.totals.quality.output_rate.output_tokens,
        source.quality.output_rate.output_tokens + 2 * i64::MAX as u128
    );
    assert_eq!(
        snapshot.models.items[0].current.totals.requests.success,
        expected
    );
    for grouping in [OperationsGrouping::Physical, OperationsGrouping::Logical] {
        for offset in [0, 1] {
            let mut quality_query = query.clone();
            quality_query.plan.selection.grouping = grouping;
            quality_query.page.offset = offset;
            let quality_snapshot =
                StatisticsRepository::operations_snapshot(database, quality_query)
                    .await
                    .unwrap();
            let moments = quality_snapshot
                .current
                .totals
                .quality
                .total_duration
                .histogram
                .snapshot();
            assert_eq!(moments.count, expected);
            assert_eq!(moments.sum_ms, duration.sum_ms * u128::from(expected));
            assert_eq!(moments.min_ms, duration.min_ms);
            assert_eq!(moments.max_ms, duration.max_ms);
            assert_eq!(quality_snapshot.models.total, 1);
            if offset == 0 {
                assert_eq!(quality_snapshot.models.items.len(), 1);
                assert_eq!(
                    quality_snapshot.models.items[0]
                        .current
                        .quality
                        .total_duration
                        .histogram
                        .snapshot(),
                    moments
                );
            } else {
                assert!(quality_snapshot.models.items.is_empty());
            }
        }
    }
    assert_eq!(
        fixture::login::source_graph(database),
        source_before,
        "overflow retries are read-only and retain their snapshot"
    );
}

sqlite_case!(
    sqlite_complete_bucket_reads_match_all_source_families,
    complete_bucket_reads
);

#[tokio::test]
#[ignore = "requires isolated loopback PostgreSQL 17 fixture"]
async fn postgres17_complete_bucket_reads_match_all_source_families() {
    let url = fixture::baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    complete_bucket_reads(&database).await;
    database.runtime().close_and_drain().await;
}

fn assert_read_cell(
    actual: &cyder_database::statistics::StatisticsOperationsTotals,
    oracle: &cyder_database::statistics::OperationsProjectionCell,
) {
    assert_eq!(actual.totals.requests, oracle.request.counts);
    assert_eq!(actual.totals.component_count, oracle.usage.component_count);
    assert_eq!(actual.totals.tokens, oracle.usage.tokens);
    assert_eq!(actual.totals.usage, oracle.usage.usage);
    assert_eq!(actual.totals.valuation, oracle.money.valuation);
    assert_eq!(actual.totals.cost, oracle.money.cost);
    assert_eq!(actual.totals.wallet, oracle.money.wallet);
    assert_eq!(actual.wallet_usd, oracle.money.wallet_usd);
    assert_eq!(actual.quality, oracle.request.quality);
}

async fn complete_page_reads(database: &TestDatabase) {
    use cyder_database::statistics::{
        StatisticsOperationsOrder as Order, StatisticsOperationsPage, StatisticsOperationsQuery,
    };
    use cyder_domain::statistics::{
        StatisticsRange, StatisticsTimezone, comparison::OperationsComparisonPlan,
    };
    let id = seeded(database, true).await;
    ingest_all(database, id).await;
    let source = prepare(database, id).await;
    let start = source.request.dimensions().received_at.div_euclid(60_000) * 60_000;
    let range = StatisticsRange {
        start_ms: start,
        end_ms: start + 60_000,
    };
    // Current resource edits cannot rewrite historical names or page identity.
    database.execute_batch("UPDATE model SET current_public_name='today-model-'||id; UPDATE provider SET current_name='today-provider-'||id; UPDATE api_key SET current_name='today-key-'||id; UPDATE users SET username='today-user-name' WHERE id=2").await.unwrap();
    let facts = fixture::login::source_graph(database);
    for view in [OperationsView::Request, OperationsView::Component] {
        for grouping in [OperationsGrouping::Physical, OperationsGrouping::Logical] {
            let selected = selection(view, grouping);
            let oracle = source.contribution(selected).unwrap();
            for order in [Order::Requests, Order::OutputTokens, Order::Money] {
                let mut expected = oracle.groups.iter().collect::<Vec<_>>();
                let metric =
                    |cell: &cyder_database::statistics::OperationsProjectionCell| match order {
                        Order::Requests => cell.request.counts.total().unwrap() as u128,
                        Order::OutputTokens => cell.usage.tokens.output.known_sum,
                        Order::Money => cell.money.valuation.known_usd_picos as u128,
                    };
                let identity = |group: OperationsGroup| match group {
                    OperationsGroup::Physical(id) => ("PHYSICAL", id),
                    OperationsGroup::Logical(id) => ("LOGICAL", id),
                    OperationsGroup::PhysicalDirect => ("PHYSICAL_DIRECT", 0),
                    OperationsGroup::Unknown => ("UNKNOWN", 0),
                };
                expected.sort_by(|(a, x), (b, y)| {
                    metric(y)
                        .cmp(&metric(x))
                        .then_with(|| identity(**a).cmp(&identity(**b)))
                });
                let base = StatisticsOperationsQuery {
                    plan: OperationsComparisonPlan::for_custom(
                        range,
                        StatisticsTimezone::parse("UTC").unwrap(),
                        range.end_ms,
                        selected,
                    )
                    .unwrap(),
                    page: StatisticsOperationsPage {
                        limit: 1,
                        offset: 0,
                    },
                    order,
                };
                for offset in [0, 1, 99] {
                    let mut query = base.clone();
                    query.page.offset = offset;
                    let actual =
                        StatisticsRepository::operations_complete_page_probe(database, query)
                            .await
                            .unwrap();
                    assert_eq!(
                        actual.total,
                        expected.len() as i64,
                        "count survives an empty offset"
                    );
                    if let Some((group, cell)) = expected.get(offset as usize) {
                        assert_eq!(actual.items.len(), 1);
                        let row = &actual.items[0];
                        assert_eq!(row.group, **group);
                        assert_eq!(row.name, cell.label.as_ref().map(|l| l.name.clone()));
                        assert_read_cell(&row.current, cell);
                        assert_eq!(
                            row.previous
                                .as_ref()
                                .unwrap()
                                .totals
                                .requests
                                .total()
                                .unwrap(),
                            0
                        );
                    } else {
                        assert!(actual.items.is_empty());
                    }
                }
            }
            let later = StatisticsRange {
                start_ms: range.end_ms,
                end_ms: range.end_ms + 60_000,
            };
            let query = StatisticsOperationsQuery {
                plan: OperationsComparisonPlan::for_custom(
                    later,
                    StatisticsTimezone::parse("UTC").unwrap(),
                    later.end_ms,
                    selected,
                )
                .unwrap(),
                page: StatisticsOperationsPage::default(),
                order: Order::Requests,
            };
            let prior = StatisticsRepository::operations_complete_page_probe(database, query)
                .await
                .unwrap();
            assert_eq!(
                prior.total,
                oracle.groups.len() as i64,
                "previous-only models remain in the paired page"
            );
            for row in prior.items {
                assert_eq!(row.current.totals.requests.total().unwrap(), 0);
                assert_read_cell(row.previous.as_ref().unwrap(), &oracle.groups[&row.group]);
            }
        }
    }
    assert_eq!(fixture::login::source_graph(database), facts);
    let immutable = immutable_facts(database);
    // A compact derived fixture isolates ranking arithmetic from the older
    // personal writer's i64 limit. Two independent User rows in physical 20
    // must outrank a single row in 10 after low-limb carry and above i64.
    let original=rows(database,"SELECT row_key AS value FROM statistics_operations_key WHERE view='COMPONENT' AND storage_mode='FILTERED' AND group_kind='PHYSICAL' AND group_id=20 AND bucket_width_ms=60000 AND model_filter=0 AND provider_filter=0 AND api_filter=''")[0].clone();
    let clone = "a".repeat(64);
    for table in [
        "statistics_operations_key",
        "statistics_operations_usage",
        "statistics_operations_request",
    ] {
        let columns = &facts[table].0;
        let select = columns
            .iter()
            .map(|c| {
                if c == "row_key" {
                    format!("'{clone}'")
                } else if table == "statistics_operations_key" && c == "user_id" {
                    "999".into()
                } else {
                    c.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(",");
        database
            .execute_batch(format!(
                "INSERT INTO {table}({}) SELECT {select} FROM {table} WHERE row_key='{original}'",
                columns.join(",")
            ))
            .await
            .unwrap();
    }
    let selected = selection(OperationsView::Component, OperationsGrouping::Physical);
    let query = StatisticsOperationsQuery {
        plan: OperationsComparisonPlan::for_custom(
            range,
            StatisticsTimezone::parse("UTC").unwrap(),
            range.end_ms,
            selected,
        )
        .unwrap(),
        page: StatisticsOperationsPage {
            limit: 1,
            offset: 0,
        },
        order: Order::OutputTokens,
    };
    for (small, large, expected) in [
        (65_536_u128, 65_535_u128, 131_070_u128),
        (i64::MAX as u128 - 1, i64::MAX as u128, 2 * i64::MAX as u128),
    ] {
        for (group, value) in [(10, small), (20, large)] {
            let set = (0..8)
                .map(|limb| format!("output_sum_{limb}={}", (value >> (16 * limb)) & 65535))
                .collect::<Vec<_>>()
                .join(",");
            database.execute_batch(format!("UPDATE statistics_operations_usage SET {set} WHERE row_key IN (SELECT row_key FROM statistics_operations_key WHERE view='COMPONENT' AND group_kind='PHYSICAL' AND group_id={group} AND bucket_width_ms=60000)")).await.unwrap();
        }
        let page = StatisticsRepository::operations_complete_page_probe(database, query.clone())
            .await
            .unwrap();
        assert_eq!(page.items[0].group, OperationsGroup::Physical(20));
        assert_eq!(
            page.items[0].current.totals.tokens.output.known_sum,
            expected
        );
    }
    // Numeric ordering of the frozen label tuple must precede the name's
    // content. Same time/request uses row_key DESC as its deterministic tie.
    // Keep empty/Unicode/delimiter values and SQLite's embedded NUL bytes.
    let sqlite = matches!(
        database.backend(),
        cyder_database::runtime::DatabaseBackendKind::Sqlite
    );
    for label in ["", "历史|a:b🧪", "line\nquote'\\tail"] {
        let escaped = label.replace("'", "''");
        database.execute_batch(format!("UPDATE statistics_operations_key SET single_name='older',label_received_at=9,label_record_id=999 WHERE row_key='{original}'; UPDATE statistics_operations_key SET single_name='{escaped}',label_received_at=10,label_record_id=1 WHERE row_key='{clone}';")).await.unwrap();
        let page = StatisticsRepository::operations_complete_page_probe(database, query.clone())
            .await
            .unwrap();
        assert_eq!(page.items[0].name.as_deref(), Some(label));
    }
    if sqlite {
        database.execute_batch(format!("UPDATE statistics_operations_key SET single_name='before'||char(0)||'after' WHERE row_key='{clone}';")).await.unwrap();
        let page = StatisticsRepository::operations_complete_page_probe(database, query.clone())
            .await
            .unwrap();
        assert_eq!(page.items[0].name.as_deref(), Some("before\0after"));
    }
    database.execute_batch(format!("UPDATE statistics_operations_key SET single_name='lower-key',label_received_at=10,label_record_id=1 WHERE row_key='{clone}'; UPDATE statistics_operations_key SET single_name='higher-key',label_received_at=10,label_record_id=1 WHERE row_key='{original}';")).await.unwrap();
    let page = StatisticsRepository::operations_complete_page_probe(database, query)
        .await
        .unwrap();
    assert_eq!(
        page.items[0].name.as_deref(),
        Some(if original > clone {
            "higher-key"
        } else {
            "lower-key"
        })
    );
    assert_eq!(immutable_facts(database), immutable);
}

sqlite_case!(
    sqlite_complete_model_pages_use_database_ranking_and_frozen_names,
    complete_page_reads
);

#[tokio::test]
#[ignore = "requires isolated loopback PostgreSQL 17 fixture"]
async fn postgres17_complete_model_pages_use_database_ranking_and_frozen_names() {
    let url = fixture::baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    complete_page_reads(&database).await;
    database.runtime().close_and_drain().await;
}

async fn bulk_edge_source(database: &TestDatabase) {
    seeded(database, true).await;
    QueryV2Repository::ensure_usd_projection(database, 4200, NOW)
        .await
        .unwrap();
    let ids=rows(database,"SELECT CAST(record_id AS TEXT) AS value FROM request_record ORDER BY received_at,record_id").into_iter().map(|v|v.parse::<i64>().unwrap()).collect::<Vec<_>>();
    let facts = fixture::login::source_graph(database);
    let mut expected = Vec::new();
    for id in &ids {
        expected.push(
            StatisticsRepository::prepare_operations_projection(database, *id)
                .await
                .unwrap(),
        );
    }
    assert_eq!(
        StatisticsRepository::prepare_operations_projection_batch(database, ids.clone())
            .await
            .unwrap(),
        expected,
        "bulk source uses the same money/timing/identity assembler"
    );
    let mut reversed = ids.clone();
    reversed.reverse();
    expected.reverse();
    assert_eq!(
        StatisticsRepository::prepare_operations_projection_batch(database, reversed)
            .await
            .unwrap(),
        expected,
        "caller's bounded order is preserved"
    );
    for invalid in [
        vec![4200, 4200],
        vec![-1],
        vec![i64::MAX],
        (1..=501).collect(),
    ] {
        assert!(
            StatisticsRepository::prepare_operations_projection_batch(database, invalid)
                .await
                .is_err()
        );
    }
    assert!(
        StatisticsRepository::prepare_operations_projection_batch(database, vec![])
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        fixture::login::source_graph(database),
        facts,
        "batch reads and rejected batches are read-only"
    );
}

sqlite_case!(
    sqlite_bulk_edge_source_matches_single_source_without_mutations,
    bulk_edge_source
);

#[tokio::test]
#[ignore = "requires isolated loopback PostgreSQL 17 fixture"]
async fn postgres17_bulk_edge_source_matches_single_source_without_mutations() {
    let url = fixture::baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    bulk_edge_source(&database).await;
    database.runtime().close_and_drain().await;
}

async fn exact_edge_reads(database: &TestDatabase) {
    use cyder_database::statistics::{
        StatisticsOperationsOrder, StatisticsOperationsPage, StatisticsOperationsQuery,
    };
    use cyder_domain::statistics::{
        StatisticsRange, StatisticsTimezone, comparison::OperationsComparisonPlan,
    };
    let id = seeded(database, true).await;
    let ids=rows(database,"SELECT CAST(record_id AS TEXT) AS value FROM request_record ORDER BY received_at,record_id").into_iter().map(|v|v.parse::<i64>().unwrap()).collect::<Vec<_>>();
    for id in &ids {
        ingest_all(database, *id).await;
    }
    let sources = StatisticsRepository::prepare_operations_projection_batch(database, ids)
        .await
        .unwrap();
    let received = sources
        .iter()
        .find(|s| s.request.dimensions().request_record_id == id)
        .unwrap()
        .request
        .dimensions()
        .received_at;
    let native = sources
        .iter()
        .find(|s| s.request.dimensions().request_record_id == id)
        .unwrap();
    let minute = received.div_euclid(60_000) * 60_000;
    let facts = fixture::login::source_graph(database);
    for range in [
        StatisticsRange {
            start_ms: received - 1,
            end_ms: received + 1,
        },
        StatisticsRange {
            start_ms: minute - 1000,
            end_ms: minute + 61_000,
        },
        StatisticsRange {
            start_ms: received + 1,
            end_ms: received + 2,
        },
    ] {
        for view in [OperationsView::Request, OperationsView::Component] {
            for physical in [None, Some(20), Some(99)] {
                for conjunction in [false, true] {
                    let mut selected = selection(view, OperationsGrouping::Physical);
                    selected.filters.physical_model_id = physical;
                    if conjunction {
                        let d = native.request.dimensions();
                        let p = native.request.primary().unwrap().identity();
                        selected.filters.user_id = d.user.as_ref().map(|u| u.id);
                        selected.filters.api_key_id = d.api_key.as_ref().map(|k| k.id);
                        selected.filters.primary_model_id = p.model.as_ref().map(|m| m.id);
                        selected.filters.logical_model_id = d.logical_model.as_ref().map(|m| m.id);
                        selected.filters.provider_id = p.provider.as_ref().map(|p| p.id);
                        selected.filters.channel_api = p.channel_api;
                        selected.filters.protocol = Some(d.protocol);
                        selected.filters.operation = Some(d.operation);
                        selected.filters.status = Some(d.status);
                        selected.filters.response_mode = d.response_mode;
                        selected.filters.source = Some(d.source);
                        selected.filters.failure_category = d.failure_category;
                    }
                    let query = StatisticsOperationsQuery {
                        plan: OperationsComparisonPlan::for_custom(
                            range,
                            StatisticsTimezone::parse("UTC").unwrap(),
                            range.end_ms,
                            selected,
                        )
                        .unwrap(),
                        page: StatisticsOperationsPage::default(),
                        order: StatisticsOperationsOrder::Requests,
                    };
                    let expected = range_oracle(&sources, selected, range);
                    let result = StatisticsRepository::operations_exact_totals_probe(
                        database,
                        query.clone(),
                    )
                    .await
                    .unwrap();
                    assert_eq!(
                        result
                            .iter()
                            .find(|(c, _)| *c == (0, -1))
                            .map(|(_, v)| v.clone())
                            .unwrap_or_else(|| empty_read(view)),
                        expected,
                        "exact head {view:?}/{physical:?}/{range:?}"
                    );
                    let previous = query.plan.previous.unwrap();
                    assert_eq!(
                        result
                            .iter()
                            .find(|(c, _)| *c == (1, -1))
                            .map(|(_, v)| v.clone())
                            .unwrap_or_else(|| empty_read(view)),
                        range_oracle(&sources, selected, previous)
                    );
                    for (index, b) in query.plan.current_buckets.iter().enumerate() {
                        assert_eq!(
                            result
                                .iter()
                                .find(|(c, _)| *c == (0, index as i64))
                                .map(|(_, v)| v.clone())
                                .unwrap_or_else(|| empty_read(view)),
                            range_oracle(
                                &sources,
                                selected,
                                StatisticsRange {
                                    start_ms: b.start_ms,
                                    end_ms: b.end_ms
                                }
                            )
                        );
                    }
                }
            }
        }
    }
    assert_eq!(
        fixture::login::source_graph(database),
        facts,
        "partial facts and complete buckets use one read-only transaction"
    );
}

sqlite_case!(
    sqlite_exact_edges_and_complete_buckets_match_source_oracle,
    exact_edge_reads
);

#[tokio::test]
#[ignore = "requires isolated loopback PostgreSQL 17 fixture"]
async fn postgres17_exact_edges_and_complete_buckets_match_source_oracle() {
    let url = fixture::baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    exact_edge_reads(&database).await;
    database.runtime().close_and_drain().await;
}

fn group_range_oracle(
    sources: &[OperationsProjectionSource],
    selected: OperationsSelection,
    range: cyder_domain::statistics::StatisticsRange,
    group: OperationsGroup,
) -> (
    cyder_database::statistics::StatisticsOperationsTotals,
    Option<String>,
) {
    use cyder_domain::statistics::self_statistics::SelfStatisticsLabel;
    let mut result = empty_read(selected.view);
    let mut label: Option<SelfStatisticsLabel> = None;
    for source in sources.iter().filter(|s| {
        range.start_ms <= s.request.dimensions().received_at
            && s.request.dimensions().received_at < range.end_ms
    }) {
        let projection = source.contribution(selected).unwrap();
        let Some(cell) = projection.groups.get(&group) else {
            continue;
        };
        result
            .totals
            .merge(&OperationsTotals {
                requests: cell.request.counts,
                component_count: cell.usage.component_count,
                tokens: cell.usage.tokens,
                usage: cell.usage.usage.clone(),
                valuation: cell.money.valuation.clone(),
                cost: cell.money.cost.clone(),
                wallet: cell.money.wallet.clone(),
            })
            .unwrap();
        let mut quality = cell.request.quality.clone();
        if selected.filters.status.is_none()
            && source.request.dimensions().status != RequestRecordStatus::Success
        {
            quality = cyder_domain::statistics::quality::OperationsQualityTotals {
                requests: quality.requests,
                ..Default::default()
            };
        }
        result.quality.merge(&quality).unwrap();
        if let (Some(target), Some(value)) = (&mut result.wallet_usd, &cell.money.wallet_usd) {
            target.merge(value).unwrap();
        }
        result.invalid_timing_count +=
            u64::from(selected.view == OperationsView::Request && source.invalid_timing);
        result.upstream_429_count +=
            u64::from(cell.request.failure.is_some_and(|f| f.upstream_429_proven));
        result.upstream_availability_failure_count += u64::from(
            cell.request
                .failure
                .is_some_and(|f| f.upstream_availability_failure),
        );
        if let Some(value) = &cell.label {
            if let Some(old) = &mut label {
                old.merge_latest(value);
            } else {
                label = Some(value.clone());
            }
        }
    }
    (result, label.map(|l| l.name))
}

async fn unified_snapshot(database: &TestDatabase) {
    use cyder_database::statistics::{
        StatisticsOperationsOrder as Order, StatisticsOperationsPage, StatisticsOperationsQuery,
    };
    use cyder_domain::statistics::{
        StatisticsRange, StatisticsTimezone, comparison::OperationsComparisonPlan,
    };
    seeded(database, true).await;
    let ids=rows(database,"SELECT CAST(record_id AS TEXT) AS value FROM request_record ORDER BY received_at,record_id").into_iter().map(|v|v.parse::<i64>().unwrap()).collect::<Vec<_>>();
    for id in &ids {
        ingest_all(database, *id).await;
    }
    let sources = StatisticsRepository::prepare_operations_projection_batch(database, ids)
        .await
        .unwrap();
    let received = sources
        .iter()
        .find(|s| s.request.dimensions().request_record_id == 4200)
        .unwrap()
        .request
        .dimensions()
        .received_at;
    let minute = received.div_euclid(60_000) * 60_000;
    let facts = fixture::login::source_graph(database);
    for range in [
        StatisticsRange {
            start_ms: received - 1,
            end_ms: received + 1,
        },
        StatisticsRange {
            start_ms: minute - 1000,
            end_ms: minute + 61_000,
        },
        StatisticsRange {
            start_ms: minute,
            end_ms: minute + 60_000,
        },
    ] {
        for view in [OperationsView::Request, OperationsView::Component] {
            for grouping in [OperationsGrouping::Physical, OperationsGrouping::Logical] {
                let selected = selection(view, grouping);
                let query = StatisticsOperationsQuery {
                    plan: OperationsComparisonPlan::for_custom(
                        range,
                        StatisticsTimezone::parse("UTC").unwrap(),
                        range.end_ms,
                        selected,
                    )
                    .unwrap(),
                    page: StatisticsOperationsPage {
                        limit: 1,
                        offset: 0,
                    },
                    order: Order::OutputTokens,
                };
                let actual = StatisticsRepository::operations_snapshot(database, query.clone())
                    .await
                    .unwrap();
                assert_eq!(actual.plan, query.plan);
                assert_eq!(
                    actual.current.totals,
                    range_oracle(&sources, selected, range)
                );
                assert_eq!(actual.current.projection.schema_epoch, 3);
                assert_eq!(
                    actual.current.projection,
                    actual.previous.as_ref().unwrap().projection
                );
                assert!(
                    !actual.current.coverage_complete,
                    "initial rebuild is BUILDING"
                );
                assert!(!actual.comparison.comparable);
                for (index, b) in query.plan.current_buckets.iter().enumerate() {
                    assert_eq!(
                        actual.current.trend[index],
                        range_oracle(
                            &sources,
                            selected,
                            StatisticsRange {
                                start_ms: b.start_ms,
                                end_ms: b.end_ms
                            }
                        )
                    );
                }
                let previous = query.plan.previous.unwrap();
                assert_eq!(
                    actual.previous.as_ref().unwrap().totals,
                    range_oracle(&sources, selected, previous)
                );
                let mut group_set = std::collections::BTreeSet::new();
                for s in &sources {
                    let t = s.request.dimensions().received_at;
                    if (range.start_ms <= t && t < range.end_ms)
                        || (previous.start_ms <= t && t < previous.end_ms)
                    {
                        group_set.extend(s.contribution(selected).unwrap().groups.keys().copied());
                    }
                }
                assert_eq!(actual.models.total, group_set.len() as i64);
                for row in &actual.models.items {
                    let (current, name) = group_range_oracle(&sources, selected, range, row.group);
                    let (prior, old_name) =
                        group_range_oracle(&sources, selected, previous, row.group);
                    assert_eq!(row.current, current);
                    assert_eq!(row.previous.as_ref().unwrap(), &prior);
                    assert_eq!(row.name, name.or(old_name));
                }
                let mut empty_page = query;
                empty_page.page.offset = 100;
                let empty = StatisticsRepository::operations_snapshot(database, empty_page)
                    .await
                    .unwrap();
                assert!(empty.models.items.is_empty());
                assert_eq!(empty.models.total, actual.models.total);
                assert_eq!(
                    empty.current, actual.current,
                    "page offset cannot change the full head/trend/coverage"
                );
                assert_eq!(empty.previous, actual.previous);
                assert_eq!(empty.snapshot_revision, actual.snapshot_revision);
            }
        }
    }
    assert_eq!(
        fixture::login::source_graph(database),
        facts,
        "production snapshot is read-only"
    );
}

sqlite_case!(
    sqlite_unified_operations_snapshot_includes_ranked_edges_and_full_heads,
    unified_snapshot
);

#[tokio::test]
#[ignore = "requires isolated loopback PostgreSQL 17 fixture"]
async fn postgres17_unified_operations_snapshot_includes_ranked_edges_and_full_heads() {
    let url = fixture::baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    unified_snapshot(&database).await;
    database.runtime().close_and_drain().await;
}

async fn failure_sql_matches_domain(database: &TestDatabase) {
    use cyder_domain::{
        enums::{ProxyErrorCode, UpstreamOutcome},
        statistics::quality::*,
    };
    seeded(database, false).await;
    let facts = fixture::login::source_graph(database);
    let mut cases = Vec::new();
    for status in [
        RequestRecordStatus::Success,
        RequestRecordStatus::Error,
        RequestRecordStatus::Cancelled,
    ] {
        for code in ProxyErrorCode::ALL.into_iter().map(Some).chain([None]) {
            for dispatched in [Some(true), Some(false), None] {
                for outcome in [
                    None,
                    Some(UpstreamOutcome::Failed),
                    Some(UpstreamOutcome::Indeterminate),
                    Some(UpstreamOutcome::Succeeded),
                    Some(UpstreamOutcome::NotDispatched),
                ] {
                    for http in [
                        None,
                        Some(99),
                        Some(100),
                        Some(399),
                        Some(400),
                        Some(401),
                        Some(403),
                        Some(408),
                        Some(429),
                        Some(499),
                        Some(500),
                        Some(504),
                        Some(599),
                        Some(600),
                    ] {
                        cases.push(QualityFailureEvidence {
                            status,
                            code,
                            dispatched,
                            upstream_outcome: outcome,
                            upstream_http_status: http.filter(|v| (100..=599).contains(v)),
                            user_known: false,
                            primary_model_known: false,
                        });
                    }
                }
            }
        }
    }
    // Keep statements bounded while validating all closed codes, status/proof
    // combinations and HTTP boundaries on the actual database backend.
    for batch in cases.chunks(500) {
        let actual =
            StatisticsRepository::operations_failure_categories_probe(database, batch.to_vec())
                .await
                .unwrap();
        let expected = batch
            .iter()
            .map(|c| {
                classify_quality_failure(*c).map(|v| {
                    serde_json::to_value(v.category)
                        .unwrap()
                        .as_str()
                        .unwrap()
                        .to_owned()
                })
            })
            .collect::<Vec<_>>();
        assert_eq!(actual, expected);
    }
    assert!(cases.len() > 20_000);
    assert_eq!(fixture::login::source_graph(database), facts);
}

sqlite_case!(
    sqlite_closed_failure_sql_matches_every_domain_branch,
    failure_sql_matches_domain
);

#[tokio::test]
#[ignore = "requires isolated loopback PostgreSQL 17 fixture"]
async fn postgres17_closed_failure_sql_matches_every_domain_branch() {
    let url = fixture::baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    failure_sql_matches_domain(&database).await;
    database.runtime().close_and_drain().await;
}

async fn frozen_history_options(database: &TestDatabase) {
    use cyder_database::statistics::{
        StatisticsOperationsOption, StatisticsOperationsOptionKind as Kind,
        StatisticsOperationsOptionsQuery, StatisticsOperationsPage,
    };
    use cyder_domain::statistics::{StatisticsRange, self_statistics::SelfStatisticsLabel};
    seeded(database, true).await;
    let ids=rows(database,"SELECT CAST(record_id AS TEXT) AS value FROM request_record ORDER BY received_at,record_id").into_iter().map(|v|v.parse::<i64>().unwrap()).collect::<Vec<_>>();
    let sources = StatisticsRepository::prepare_operations_projection_batch(database, ids)
        .await
        .unwrap();
    let native = sources
        .iter()
        .find(|s| s.request.dimensions().request_record_id == 4200)
        .unwrap();
    let received = native.request.dimensions().received_at;
    database.execute_batch("UPDATE api_key SET current_name='today-key-'||id,deleted_at=1800000000000; UPDATE provider SET current_name='today-provider-'||id,deleted_at=1800000000000; UPDATE model SET current_public_name='today-model-'||id,deleted_at=1800000000000; UPDATE users SET nickname='today-nickname' WHERE id=2").await.unwrap();
    let facts = fixture::login::source_graph(database);
    for range in [
        StatisticsRange {
            start_ms: received - 1,
            end_ms: received + 1,
        },
        StatisticsRange {
            start_ms: received.div_euclid(86_400_000) * 86_400_000,
            end_ms: (received.div_euclid(86_400_000) + 1) * 86_400_000,
        },
    ] {
        for view in [OperationsView::Request, OperationsView::Component] {
            for kind in [
                Kind::User,
                Kind::Key,
                Kind::Physical,
                Kind::Primary,
                Kind::Logical,
                Kind::Provider,
            ] {
                let mut selected = selection(view, OperationsGrouping::Physical);
                selected.filters.physical_model_id = Some(20);
                if kind == Kind::Primary {
                    selected.filters.primary_model_id = Some(i64::MAX);
                }
                selected.filters.api_key_id =
                    native.request.dimensions().api_key.as_ref().map(|k| k.id);
                let query = StatisticsOperationsOptionsQuery {
                    range,
                    selection: selected,
                    kind,
                    page: StatisticsOperationsPage::default(),
                    search: String::new(),
                };
                let mut oracle_selection = selected;
                match kind {
                    Kind::User => oracle_selection.filters.user_id = None,
                    Kind::Key => oracle_selection.filters.api_key_id = None,
                    Kind::Physical => oracle_selection.filters.physical_model_id = None,
                    Kind::Primary => oracle_selection.filters.primary_model_id = None,
                    Kind::Logical => oracle_selection.filters.logical_model_id = None,
                    Kind::Provider => oracle_selection.filters.provider_id = None,
                }
                let mut expected =
                    std::collections::BTreeMap::<i64, Option<SelfStatisticsLabel>>::new();
                for source in sources.iter().filter(|s| {
                    range.start_ms <= s.request.dimensions().received_at
                        && s.request.dimensions().received_at < range.end_ms
                }) {
                    if source
                        .contribution(oracle_selection)
                        .unwrap()
                        .total
                        .request
                        .counts
                        .total()
                        .unwrap()
                        == 0
                    {
                        continue;
                    }
                    let d = source.request.dimensions();
                    let identities = match kind {
                        Kind::User => d.user.iter().collect::<Vec<_>>(),
                        Kind::Key => d.api_key.iter().collect(),
                        Kind::Logical => d.logical_model.iter().collect(),
                        Kind::Primary => source
                            .request
                            .primary()
                            .and_then(|c| c.identity().model.as_ref())
                            .into_iter()
                            .collect(),
                        Kind::Physical | Kind::Provider => source
                            .request
                            .components()
                            .iter()
                            .filter(|c| {
                                (view == OperationsView::Component
                                    || c.identity().role
                                        == cyder_domain::usage::v2::UsageComponentRole::Primary)
                                    && oracle_selection.filters.matches_component(Some(c))
                            })
                            .filter_map(|c| {
                                if kind == Kind::Physical {
                                    c.identity().model.as_ref()
                                } else {
                                    c.identity().provider.as_ref()
                                }
                            })
                            .collect(),
                    };
                    for identity in identities {
                        let entry = expected.entry(identity.id).or_default();
                        if let Some(name) = &identity.name {
                            let label = SelfStatisticsLabel {
                                name: name.clone(),
                                received_at: d.received_at,
                                request_record_id: d.request_record_id,
                            };
                            if let Some(old) = entry {
                                old.merge_latest(&label);
                            } else {
                                *entry = Some(label);
                            }
                        }
                    }
                }
                let expected = expected
                    .into_iter()
                    .map(|(id, label)| StatisticsOperationsOption {
                        id,
                        name: label.map(|l| l.name),
                    })
                    .collect::<Vec<_>>();
                let actual =
                    StatisticsRepository::operations_history_options(database, query.clone())
                        .await
                        .unwrap();
                assert_eq!(actual.items, expected, "history {view:?}/{kind:?}");
                assert_eq!(actual.total, expected.len() as i64);
                let mut page = query.clone();
                page.page.offset = 100;
                let empty = StatisticsRepository::operations_history_options(database, page)
                    .await
                    .unwrap();
                assert!(empty.items.is_empty());
                assert_eq!(empty.total, actual.total);
                assert_eq!(empty.snapshot_revision, actual.snapshot_revision);
                let mut search = query;
                search.search = "%_!".into();
                assert!(
                    StatisticsRepository::operations_history_options(database, search)
                        .await
                        .unwrap()
                        .items
                        .is_empty(),
                    "wildcards are literal search characters"
                );
            }
        }
    }
    assert_eq!(
        fixture::login::source_graph(database),
        facts,
        "options neither mutate facts nor restore deleted resources"
    );
}

sqlite_case!(
    sqlite_history_options_use_matching_frozen_identities_only,
    frozen_history_options
);

#[tokio::test]
#[ignore = "requires isolated loopback PostgreSQL 17 fixture"]
async fn postgres17_history_options_use_matching_frozen_identities_only() {
    let url = fixture::baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    frozen_history_options(&database).await;
    database.runtime().close_and_drain().await;
}

fn another_rejected_request(
    mut graph: cyder_database::terminal_v19::TerminalRequestInputV19,
    id: i64,
) -> cyder_database::terminal_v19::TerminalRequestInputV19 {
    use cyder_domain::{
        enums::ProxyErrorCode,
        request_evidence::{
            RequestRecordId,
            v17::{
                EvidenceTerminalStageV17, EvidenceTerminalStatusV17, EvidenceTerminalV17,
                RequestRecordV17,
            },
            v19::{EvidenceEnvelopeV19, EvidenceEnvelopeV19Input},
        },
        usage::v2::RequestUsageFact,
    };
    let mut record = graph.envelope.request_record().clone();
    record.request_id =
        RequestRecordId::parse(&format!("00000000-0000-0000-0000-{id:012}")).unwrap();
    record.execution = None;
    record.terminal = EvidenceTerminalV17 {
        status: EvidenceTerminalStatusV17::Rejected,
        stage: EvidenceTerminalStageV17::Admission,
        downstream_formed: false,
    };
    graph.envelope = EvidenceEnvelopeV19::try_new(EvidenceEnvelopeV19Input {
        request_record: RequestRecordV17::try_new(record).unwrap(),
        usage_fact: RequestUsageFact::not_applicable(),
        rating_context: None,
        cost_fact: None,
        terminal_credit: None,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    })
    .unwrap();
    graph.record_id = id;
    graph.channel = None;
    graph.billing_profiles.clear();
    graph.diagnostic_context = None;
    graph.upstream_outcome = "NOT_DISPATCHED".into();
    graph.actual_response_mode = "NOT_FORMED".into();
    graph.error_code = Some(ProxyErrorCode::RateLimitError.as_str().into());
    graph.total_duration_ms = 12;
    graph.upstream_request_sent_after_ms = None;
    graph.first_response_body_after_ms = None;
    graph.first_token_after_ms = None;
    graph.upstream_request_sent_at = None;
    graph.upstream_response_headers_after_ms = None;
    graph.upstream_first_body_chunk_after_ms = None;
    graph.upstream_http_status = None;
    graph.downstream_http_status = None;
    graph.error_http_status = Some(429);
    graph
}

async fn real_writer_snapshot_barriers(database: &TestDatabase) {
    use cyder_database::statistics::{
        StatisticsMoneyKind, StatisticsOperationsOptionKind, StatisticsOperationsOptionsQuery,
        StatisticsOperationsOrder, StatisticsOperationsPage, StatisticsOperationsQuery,
        StatisticsOperationsReadBarrier,
    };
    use cyder_domain::statistics::{
        StatisticsRange, StatisticsTimezone, comparison::OperationsComparisonPlan,
    };
    let graph = seeded_graph(database, true).await;
    ingest_all(database, 4200).await;
    let range = StatisticsRange {
        start_ms: graph.received_at.div_euclid(60_000) * 60_000,
        end_ms: (graph.received_at.div_euclid(60_000) + 1) * 60_000,
    };
    let query = StatisticsOperationsQuery {
        plan: OperationsComparisonPlan::for_custom(
            range,
            StatisticsTimezone::parse("UTC").unwrap(),
            range.end_ms,
            selection(OperationsView::Request, OperationsGrouping::Physical),
        )
        .unwrap(),
        page: StatisticsOperationsPage::default(),
        order: StatisticsOperationsOrder::Money,
    };
    let old = StatisticsRepository::operations_snapshot(database, query.clone())
        .await
        .unwrap();
    let barrier = StatisticsOperationsReadBarrier::default();
    let task_barrier = barrier.clone();
    let runtime = database.runtime().clone();
    let task_query = query.clone();
    let reader = tokio::spawn(async move {
        StatisticsRepository::operations_snapshot_with_test_barrier(
            &runtime,
            task_query,
            task_barrier,
        )
        .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), barrier.entered())
        .await
        .unwrap();
    QueryV2Repository::ensure_usd_projection(database, 4200, NOW + 1)
        .await
        .unwrap();
    for metric in [
        StatisticsMoneyKind::Valuation,
        StatisticsMoneyKind::WalletDebit,
    ] {
        StatisticsRepository::ingest_money_usd(database, 4200, metric, NOW + 2)
            .await
            .unwrap();
    }
    barrier.release();
    assert_eq!(
        reader.await.unwrap().unwrap(),
        old,
        "every aggregate/page/label/coverage read sees the first transaction snapshot"
    );
    let fresh = StatisticsRepository::operations_snapshot(database, query)
        .await
        .unwrap();
    assert_eq!(
        fresh.current.totals.totals.requests,
        old.current.totals.totals.requests
    );
    assert_eq!(
        fresh.current.totals.totals.tokens,
        old.current.totals.totals.tokens
    );
    assert_eq!(fresh.current.totals.quality, old.current.totals.quality);
    assert_eq!(
        fresh
            .current
            .totals
            .totals
            .valuation
            .component_gaps
            .missing_fx,
        0
    );
    assert_ne!(
        fresh.current.totals.totals.valuation,
        old.current.totals.totals.valuation
    );
    assert_ne!(fresh.snapshot_revision, old.snapshot_revision);

    let mut selected = selection(OperationsView::Request, OperationsGrouping::Physical);
    selected.filters.status = Some(RequestRecordStatus::Error);
    selected.filters.failure_category =
        Some(cyder_domain::statistics::quality::QualityFailureCategory::UserRateLimit);
    let options = StatisticsOperationsOptionsQuery {
        range,
        selection: selected,
        kind: StatisticsOperationsOptionKind::User,
        page: StatisticsOperationsPage::default(),
        search: String::new(),
    };
    let before = StatisticsRepository::operations_history_options(database, options.clone())
        .await
        .unwrap();
    let barrier = StatisticsOperationsReadBarrier::default();
    let task_barrier = barrier.clone();
    let runtime = database.runtime().clone();
    let task_query = options.clone();
    let reader = tokio::spawn(async move {
        StatisticsRepository::operations_history_options_with_test_barrier(
            &runtime,
            task_query,
            task_barrier,
        )
        .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), barrier.entered())
        .await
        .unwrap();
    TerminalStoreV20::persist(
        database,
        fixture::native(another_rejected_request(graph, 4201), database),
    )
    .await
    .unwrap();
    ingest_all(database, 4201).await;
    barrier.release();
    assert_eq!(
        reader.await.unwrap().unwrap(),
        before,
        "history names/count/status use the same original snapshot"
    );
    let after = StatisticsRepository::operations_history_options(database, options)
        .await
        .unwrap();
    assert_eq!(before.total, 0);
    assert_eq!(after.total, 1);
    assert!(after.items[0].name.is_some());
    assert_ne!(after.items, before.items);
    assert_ne!(after.snapshot_revision, before.snapshot_revision);
}

// These correctness cases deliberately keep a read transaction paused while
// replaying many projection writes. Keep their fixture operation deadline
// independent of CPU contention from the normally parallel migration suite;
// production deadlines and the separate three-second capacity tests stay fixed.
async fn snapshot_correctness_database(file: &str) -> TestDatabase {
    TestDatabase::new_sqlite(
        file,
        5,
        cyder_database::DatabaseIoConfig {
            operation_deadline_seconds: 120,
            ..Default::default()
        },
    )
    .await
}

#[tokio::test]
async fn sqlite_operations_snapshots_survive_real_concurrent_writers() {
    let database = snapshot_correctness_database("operations-writer-snapshot.sqlite").await;
    real_writer_snapshot_barriers(&database).await;
}

#[tokio::test]
#[ignore = "requires isolated loopback PostgreSQL 17 fixture"]
async fn postgres17_operations_snapshots_survive_real_concurrent_writers() {
    let url = fixture::baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    real_writer_snapshot_barriers(&database).await;
    database.runtime().close_and_drain().await;
}

async fn projection_coverage_states(database: &TestDatabase) {
    use cyder_database::statistics::{
        StatisticsMoneyKind, StatisticsOperationsOrder, StatisticsOperationsPage,
        StatisticsOperationsQuery,
    };
    use cyder_domain::statistics::{
        StatisticsRange, StatisticsTimezone,
        comparison::{ComparisonProjectionState, OperationsComparisonPlan},
    };
    let graph = seeded_graph(database, true).await;
    let range = StatisticsRange {
        start_ms: graph.received_at - 1,
        end_ms: graph.received_at + 1,
    };
    let query = StatisticsOperationsQuery {
        plan: OperationsComparisonPlan::for_custom(
            range,
            StatisticsTimezone::parse("UTC").unwrap(),
            range.end_ms,
            selection(OperationsView::Request, OperationsGrouping::Physical),
        )
        .unwrap(),
        page: StatisticsOperationsPage::default(),
        order: StatisticsOperationsOrder::Requests,
    };
    let building = StatisticsRepository::operations_snapshot(database, query.clone())
        .await
        .unwrap();
    assert_eq!(building.current.projection.mode(), "BUILDING");
    assert_eq!(
        building.current.coverage.state,
        ComparisonProjectionState::Building
    );
    assert!(!building.comparison.comparable);
    StatisticsRepository::start_full_rebuild(database, NOW + 1)
        .await
        .unwrap();
    for _ in 0..100 {
        let progress = StatisticsRepository::scan_rebuild_batch(database, 2, NOW + 2)
            .await
            .unwrap();
        for item in StatisticsRepository::pending_items(database, 500)
            .await
            .unwrap()
        {
            StatisticsRepository::ingest_pending_item(database, &item, NOW + 3)
                .await
                .unwrap();
        }
        if progress.reached_upper_bound {
            break;
        }
    }
    assert!(
        StatisticsRepository::complete_rebuild_if_drained(database, NOW + 4)
            .await
            .unwrap()
    );
    let lagging = StatisticsRepository::operations_snapshot(database, query.clone())
        .await
        .unwrap();
    assert_eq!(lagging.current.projection.mode(), "LAGGING");
    assert_eq!(
        lagging.current.coverage.state,
        ComparisonProjectionState::Lagging
    );
    assert!(!lagging.comparison.comparable);
    let ids=rows(database,"SELECT CAST(record_id AS TEXT) AS value FROM request_record ORDER BY received_at,record_id").into_iter().map(|v|v.parse::<i64>().unwrap()).collect::<Vec<_>>();
    for id in ids {
        if scalar(
            database,
            &format!("SELECT COUNT(*) AS value FROM cost_component WHERE request_record_id={id}"),
        ) > 0
        {
            QueryV2Repository::ensure_usd_projection(database, id, NOW + 5)
                .await
                .unwrap();
        }
        for metric in [
            StatisticsMoneyKind::Valuation,
            StatisticsMoneyKind::WalletDebit,
        ] {
            StatisticsRepository::ingest_money_usd(database, id, metric, NOW + 6)
                .await
                .unwrap();
        }
    }
    let ready = StatisticsRepository::operations_snapshot(database, query.clone())
        .await
        .unwrap();
    assert_eq!(ready.current.projection.mode(), "READY");
    assert!(ready.current.coverage_complete);
    assert!(ready.previous.as_ref().unwrap().coverage_complete);
    assert!(ready.comparison.comparable);
    assert_eq!(
        ready.current.totals.totals.requests,
        lagging.current.totals.totals.requests
    );
    assert_eq!(
        ready.current.totals.totals.tokens,
        lagging.current.totals.totals.tokens
    );
    assert_eq!(ready.current.totals.quality, lagging.current.totals.quality);
    let earliest = scalar(
        database,
        "SELECT MIN(received_at) AS value FROM request_record",
    );
    let outside = StatisticsRange {
        start_ms: earliest - 1,
        end_ms: earliest + 1,
    };
    let query = StatisticsOperationsQuery {
        plan: OperationsComparisonPlan::for_custom(
            outside,
            StatisticsTimezone::parse("UTC").unwrap(),
            outside.end_ms,
            query.plan.selection,
        )
        .unwrap(),
        page: StatisticsOperationsPage::default(),
        order: StatisticsOperationsOrder::Requests,
    };
    let incomplete = StatisticsRepository::operations_snapshot(database, query)
        .await
        .unwrap();
    assert_eq!(incomplete.current.projection.mode(), "READY");
    assert!(!incomplete.current.coverage_complete);
    assert!(!incomplete.comparison.comparable);
    assert!(incomplete.comparison.reasons.contains(
        &cyder_domain::statistics::comparison::ComparisonCoverageReason::RetainedHistoryMissing
    ));
}

#[tokio::test]
async fn sqlite_projection_coverage_tracks_real_building_lagging_and_ready() {
    let database = snapshot_correctness_database("operations-projection-coverage.sqlite").await;
    projection_coverage_states(&database).await;
}

#[tokio::test]
#[ignore = "requires isolated loopback PostgreSQL 17 fixture"]
async fn postgres17_projection_coverage_tracks_real_building_lagging_and_ready() {
    let url = fixture::baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    projection_coverage_states(&database).await;
    database.runtime().close_and_drain().await;
}

fn valuation_request(
    mut graph: cyder_database::terminal_v19::TerminalRequestInputV19,
    id: i64,
    key: i64,
    version: i64,
    credential: i64,
    received: i64,
) -> cyder_database::terminal_v19::TerminalRequestInputV19 {
    use cyder_domain::{
        cost::{
            accounting::AccountingMode,
            rating::v6::{RatingContextV5, rate_cost_fact_v6},
        },
        request_evidence::{
            RequestRecordId,
            v17::RequestRecordV17,
            v19::{EvidenceEnvelopeV19, EvidenceEnvelopeV19Input},
        },
    };
    let old = &graph.envelope;
    let mut record = old.request_record().clone();
    record.request_id =
        RequestRecordId::parse(&format!("00000000-0000-0000-0000-{id:012}")).unwrap();
    record.api_key_id = key;
    let execution = record.execution.as_mut().unwrap();
    execution.credit = None;
    execution.dispatched_at = received + 100;
    let record = RequestRecordV17::try_new(record).unwrap();
    let mut components = old.rating_context().unwrap().components().to_vec();
    for c in &mut components {
        c.profile.accounting_mode = AccountingMode::ValuationOnly;
        c.profile.profile_version_id = if c.profile.model_id == 10 {
            16002
        } else {
            16003
        };
        c.wallet_fx = None;
    }
    let rating =
        RatingContextV5::try_new(record.request_id.as_str(), received + 100, None, components)
            .unwrap();
    let usage = old.usage_fact().clone();
    let cost = rate_cost_fact_v6(&usage, &rating).unwrap();
    graph.envelope = EvidenceEnvelopeV19::try_new(EvidenceEnvelopeV19Input {
        request_record: record,
        usage_fact: usage,
        rating_context: Some(rating),
        cost_fact: Some(cost),
        terminal_credit: None,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    })
    .unwrap();
    graph.record_id = id;
    graph.api_key_version_id = version;
    graph.api_key_credential_id = credential;
    graph.received_at = received;
    graph.persisted_at = received + 1000;
    graph.upstream_request_sent_at = Some(received + 100);
    for p in &mut graph.billing_profiles {
        p.profile_version_id = if p.profile_id == 30 { 16002 } else { 16003 };
    }
    graph
}

async fn ninety_day_multi_user_reads_and_plans(database: &TestDatabase) {
    use cyder_database::statistics::{
        StatisticsOperationsOptionKind, StatisticsOperationsOptionsQuery,
        StatisticsOperationsOrder, StatisticsOperationsPage, StatisticsOperationsQuery,
    };
    use cyder_domain::statistics::{
        StatisticsPreset, StatisticsRange, StatisticsTimezone, comparison::OperationsComparisonPlan,
    };
    let graph = seeded_graph(database, true).await;
    database.execute_batch("INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at) VALUES(16002,30,10,3,'VALUATION_ONLY',100,3),(16003,40,20,3,'VALUATION_ONLY',600,3)").await.unwrap();
    let start = graph.received_at.div_euclid(86_400_000) * 86_400_000 + 86_400_000;
    let keys = [50, 60].map(|key| {
        let version = scalar(
            database,
            &format!("SELECT current_version_id AS value FROM api_key WHERE id={key}"),
        );
        let credential = scalar(
            database,
            &format!("SELECT MIN(id) AS value FROM api_key_credential WHERE api_key_id={key}"),
        );
        (key, version, credential)
    });
    for day in 0..90 {
        for (index, (key, version, credential)) in keys.iter().enumerate() {
            let id = 20_000 + day * 2 + index as i64;
            let received = start + day * 86_400_000 + 10_000 + index as i64 * 1000;
            TerminalStoreV20::persist(
                database,
                fixture::native(
                    valuation_request(graph.clone(), id, *key, *version, *credential, received),
                    database,
                ),
            )
            .await
            .unwrap();
            ingest_all(database, id).await;
        }
    }
    let ids=rows(database,"SELECT CAST(record_id AS TEXT) AS value FROM request_record WHERE record_id>=20000 ORDER BY received_at,record_id").into_iter().map(|v|v.parse::<i64>().unwrap()).collect::<Vec<_>>();
    assert_eq!(ids.len(), 180);
    let sources = StatisticsRepository::prepare_operations_projection_batch(database, ids)
        .await
        .unwrap();
    assert_eq!(
        sources
            .iter()
            .filter_map(|s| s.request.dimensions().user.as_ref().map(|u| u.id))
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        2
    );
    let facts = fixture::login::source_graph(database);
    for view in [OperationsView::Request, OperationsView::Component] {
        for grouping in [OperationsGrouping::Physical, OperationsGrouping::Logical] {
            let selected = selection(view, grouping);
            let range = StatisticsRange {
                start_ms: start + 60 * 86_400_000,
                end_ms: start + 90 * 86_400_000,
            };
            let query = StatisticsOperationsQuery {
                plan: OperationsComparisonPlan::for_custom(
                    range,
                    StatisticsTimezone::parse("UTC").unwrap(),
                    range.end_ms,
                    selected,
                )
                .unwrap(),
                page: StatisticsOperationsPage::default(),
                order: StatisticsOperationsOrder::Requests,
            };
            let snapshot = StatisticsRepository::operations_snapshot(database, query.clone())
                .await
                .unwrap();
            assert_eq!(
                snapshot.current.totals,
                range_oracle(&sources, selected, range)
            );
            assert_eq!(
                snapshot.previous.as_ref().unwrap().totals,
                range_oracle(&sources, selected, query.plan.previous.unwrap())
            );
            assert_eq!(snapshot.current.totals.totals.requests.total().unwrap(), 60);
            assert_eq!(
                snapshot
                    .previous
                    .as_ref()
                    .unwrap()
                    .totals
                    .totals
                    .requests
                    .total()
                    .unwrap(),
                60
            );
            for (index, b) in query.plan.current_buckets.iter().enumerate() {
                assert_eq!(
                    snapshot.current.trend[index],
                    range_oracle(
                        &sources,
                        selected,
                        StatisticsRange {
                            start_ms: b.start_ms,
                            end_ms: b.end_ms
                        }
                    )
                );
            }
            let plans = StatisticsRepository::operations_native_plans(database, query)
                .await
                .unwrap();
            assert!(plans.iter().all(|p| !p.lines.is_empty()));
            for plan in plans {
                println!(
                    "NATIVE_PLAN {view:?}/{grouping:?}/{}\n{}",
                    plan.statement,
                    plan.lines.join("\n")
                );
            }
            let options = StatisticsRepository::operations_history_options(
                database,
                StatisticsOperationsOptionsQuery {
                    range,
                    selection: selected,
                    kind: StatisticsOperationsOptionKind::Key,
                    page: StatisticsOperationsPage::default(),
                    search: String::new(),
                },
            )
            .await
            .unwrap();
            assert_eq!(
                options.items.iter().map(|o| o.id).collect::<Vec<_>>(),
                [50, 60]
            );
            // The first two requests fall at +10s and +11s. An interior
            // partition boundary at +10.5s forces both pieces of the same
            // minute through exact edges. Whole-period totals must merge the
            // disjoint final trend cells, including both pieces exactly once.
            let split_range = StatisticsRange {
                start_ms: start + 88 * 86_400_000,
                end_ms: start + 90 * 86_400_000,
            };
            let mut split_plan = OperationsComparisonPlan::for_custom(
                split_range,
                StatisticsTimezone::parse("UTC").unwrap(),
                split_range.end_ms,
                selected,
            )
            .unwrap();
            let mut first = split_plan.current_buckets[0].clone();
            first.start_ms = split_range.start_ms;
            first.end_ms = split_range.start_ms + 10_500;
            let mut second = first.clone();
            second.start_ms = first.end_ms;
            second.end_ms = split_range.end_ms;
            split_plan.current_buckets = vec![first, second];
            let split = StatisticsRepository::operations_snapshot(
                database,
                StatisticsOperationsQuery {
                    plan: split_plan.clone(),
                    page: StatisticsOperationsPage::default(),
                    order: StatisticsOperationsOrder::Requests,
                },
            )
            .await
            .unwrap();
            assert_eq!(
                split.current.totals,
                range_oracle(&sources, selected, split_range)
            );
            assert_eq!(split.current.totals.totals.requests.total().unwrap(), 4);
            assert_eq!(split.current.trend[0].totals.requests.total().unwrap(), 1);
            assert_eq!(split.current.trend[1].totals.requests.total().unwrap(), 3);
            for (index, bucket) in split_plan.current_buckets.iter().enumerate() {
                assert_eq!(
                    split.current.trend[index],
                    range_oracle(
                        &sources,
                        selected,
                        StatisticsRange {
                            start_ms: bucket.start_ms,
                            end_ms: bucket.end_ms
                        }
                    )
                );
            }
            // A full day's five-minute trend has hundreds of same-width
            // segments. Each must seek only its own time interval instead of
            // matching every retained key against all those segments.
            let trend_query = StatisticsOperationsQuery {
                plan: OperationsComparisonPlan::for_preset(
                    StatisticsPreset::Today,
                    StatisticsTimezone::parse("UTC").unwrap(),
                    range.end_ms - 1,
                    selected,
                )
                .unwrap(),
                page: StatisticsOperationsPage::default(),
                order: StatisticsOperationsOrder::Requests,
            };
            let trend_snapshot =
                StatisticsRepository::operations_snapshot(database, trend_query.clone())
                    .await
                    .unwrap();
            assert_eq!(
                trend_snapshot.current.totals,
                range_oracle(&sources, selected, trend_query.plan.current)
            );
            for (index, bucket) in trend_query.plan.current_buckets.iter().enumerate() {
                assert_eq!(
                    trend_snapshot.current.trend[index],
                    range_oracle(
                        &sources,
                        selected,
                        StatisticsRange {
                            start_ms: bucket.start_ms,
                            end_ms: bucket.end_ms,
                        }
                    )
                );
            }
            if matches!(
                database.backend(),
                cyder_database::runtime::DatabaseBackendKind::Sqlite
            ) {
                let plans = StatisticsRepository::operations_native_plans(database, trend_query)
                    .await
                    .unwrap();
                for plan in plans.into_iter().filter(|plan| {
                    matches!(
                        plan.statement.as_str(),
                        "numeric" | "money" | "quantity" | "quality" | "histogram"
                    )
                }) {
                    assert!(
                        plan.lines.iter().any(|line| {
                            line.contains("SEARCH k") && line.contains("bucket_width_ms=?")
                        }),
                        "{} must seek the segment's exact width and interval: {:?}",
                        plan.statement,
                        plan.lines
                    );
                    assert!(
                        !plan
                            .lines
                            .iter()
                            .any(|line| { line.contains("SEARCH s USING AUTOMATIC") }),
                        "{} must not match each key to all same-width trend segments: {:?}",
                        plan.statement,
                        plan.lines
                    );
                }
            }
        }
    }
    assert_eq!(
        fixture::login::source_graph(database),
        facts,
        "90-day global reads/plans/options preserve source and financial facts"
    );
}

sqlite_case!(
    sqlite_ninety_day_multi_user_global_trends_and_native_plans,
    ninety_day_multi_user_reads_and_plans
);

#[tokio::test]
#[ignore = "requires isolated loopback PostgreSQL 17 fixture"]
async fn postgres17_ninety_day_multi_user_global_trends_and_native_plans() {
    let url = fixture::baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    ninety_day_multi_user_reads_and_plans(&database).await;
    database.runtime().close_and_drain().await;
}

async fn record_drilldown_matches_the_source_projection(database: &TestDatabase) {
    use cyder_database::{
        query_v2::RequestListFiltersV2, statistics::StatisticsOperationsRecordSelection,
    };
    use cyder_domain::statistics::quality::QualityFailureCategory;
    use std::collections::BTreeSet;
    let id = seeded_graph_with_diagnostic(database, true, true)
        .await
        .record_id;
    let ids = rows(
        database,
        "SELECT CAST(record_id AS TEXT) AS value FROM request_record ORDER BY record_id",
    )
    .into_iter()
    .map(|v| v.parse::<i64>().unwrap())
    .collect::<Vec<_>>();
    let sources = StatisticsRepository::prepare_operations_projection_batch(database, ids)
        .await
        .unwrap();
    let native = sources
        .iter()
        .find(|s| s.request.dimensions().request_record_id == id)
        .unwrap();
    let d = native.request.dimensions();
    assert!(native.request.components().len() >= 2);
    let mut filters = vec![OperationsFilters::default()];
    for component in native.request.components() {
        let c = component.identity();
        filters.push(OperationsFilters {
            physical_model_id: c.model.as_ref().map(|m| m.id),
            ..Default::default()
        });
        filters.push(OperationsFilters {
            physical_model_id: c.model.as_ref().map(|m| m.id),
            provider_id: c.provider.as_ref().map(|p| p.id),
            ..Default::default()
        });
        filters.push(OperationsFilters {
            physical_model_id: c.model.as_ref().map(|m| m.id),
            provider_id: Some(i64::MAX),
            ..Default::default()
        });
        filters.push(OperationsFilters {
            physical_model_id: c.model.as_ref().map(|m| m.id),
            primary_model_id: native
                .request
                .primary()
                .and_then(|p| p.identity().model.as_ref().map(|m| m.id)),
            api_key_id: d.api_key.as_ref().map(|k| k.id),
            user_id: d.user.as_ref().map(|u| u.id),
            status: Some(d.status),
            protocol: Some(d.protocol),
            operation: Some(d.operation),
            response_mode: d.response_mode,
            source: Some(d.source),
            channel_api: c.channel_api,
            ..Default::default()
        });
    }
    for source in [
        OperationsTrafficSource::Traffic,
        OperationsTrafficSource::FormalDiagnostic,
        OperationsTrafficSource::Unknown,
    ] {
        filters.push(OperationsFilters {
            source: Some(source),
            ..Default::default()
        });
    }
    for category in [
        QualityFailureCategory::Authorization,
        QualityFailureCategory::Network,
        QualityFailureCategory::Cancelled,
        QualityFailureCategory::Unknown,
    ] {
        filters.push(OperationsFilters {
            failure_category: Some(category),
            ..Default::default()
        });
    }
    filters.push(OperationsFilters {
        api_key_id: Some(i64::MAX),
        ..Default::default()
    });
    let before = fixture::login::source_graph(database);
    let mut cases = 0;
    for view in [OperationsView::Request, OperationsView::Component] {
        for grouping in [OperationsGrouping::Physical, OperationsGrouping::Logical] {
            let groups = if grouping == OperationsGrouping::Physical {
                vec![
                    None,
                    Some(OperationsGroup::Physical(10)),
                    Some(OperationsGroup::Physical(20)),
                    Some(OperationsGroup::Unknown),
                ]
            } else {
                vec![
                    None,
                    Some(OperationsGroup::Logical(900)),
                    Some(OperationsGroup::PhysicalDirect),
                    Some(OperationsGroup::Unknown),
                ]
            };
            for filter in &filters {
                for group in &groups {
                    let selected = OperationsSelection {
                        filters: *filter,
                        ..selection(view, grouping)
                    };
                    let expected = sources
                        .iter()
                        .filter_map(|source| {
                            let value = source.contribution(selected).unwrap();
                            let count = match group {
                                Some(g) => value
                                    .groups
                                    .get(g)
                                    .map_or(0, |v| v.request.counts.total().unwrap()),
                                None => value.total.request.counts.total().unwrap(),
                            };
                            (count > 0).then_some(source.request.dimensions().request_record_id)
                        })
                        .collect::<BTreeSet<_>>();
                    let page = QueryV2Repository::list_requests_numbered(
                        database,
                        RequestListFiltersV2 {
                            operations: Some(StatisticsOperationsRecordSelection {
                                selection: selected,
                                group: *group,
                            }),
                            received_at_from: Some(0),
                            received_at_to: Some(NOW),
                            ..Default::default()
                        },
                        NOW,
                        1,
                        100,
                    )
                    .await
                    .unwrap();
                    assert_eq!(page.total, expected.len() as i64, "{selected:?}/{group:?}");
                    assert_eq!(
                        page.items
                            .iter()
                            .map(|r| r.record_id)
                            .collect::<BTreeSet<_>>(),
                        expected,
                        "{selected:?}/{group:?}"
                    );
                    cases += 1;
                }
            }
        }
    }
    for (grouping, group) in [
        (OperationsGrouping::Physical, OperationsGroup::Logical(1)),
        (OperationsGrouping::Logical, OperationsGroup::Physical(1)),
        (OperationsGrouping::Physical, OperationsGroup::Physical(0)),
    ] {
        assert!(
            QueryV2Repository::list_requests_numbered(
                database,
                RequestListFiltersV2 {
                    operations: Some(StatisticsOperationsRecordSelection {
                        selection: selection(OperationsView::Request, grouping),
                        group: Some(group)
                    }),
                    ..Default::default()
                },
                NOW,
                1,
                50
            )
            .await
            .is_err()
        );
    }
    assert_eq!(
        fixture::login::source_graph(database),
        before,
        "drilldown preserves all source and financial facts"
    );
    println!(
        "RECORD_DRILLDOWN_ORACLE cases={cases} sources={} native_components={}",
        sources.len(),
        native.request.components().len()
    );
    database.runtime().close_and_drain().await;
}

sqlite_case!(
    sqlite_record_drilldown_matches_source_projection,
    record_drilldown_matches_the_source_projection
);

#[tokio::test]
#[ignore = "requires isolated loopback PostgreSQL 17 fixture"]
async fn postgres17_record_drilldown_matches_source_projection() {
    let url = fixture::baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    record_drilldown_matches_the_source_projection(&database).await;
}

async fn append_historical_provider_label(
    database: &TestDatabase,
    original_id: i64,
    name: &str,
) -> i64 {
    let id = database.runtime().id_generator().generate_id();
    let schema = fixture::login::source_graph(database);
    let columns = &schema["provider_version"].0;
    let values = columns
        .iter()
        .map(|column| match column.as_str() {
            "id" => id.to_string(),
            "name" => format!("'{}'", name.replace('\'', "''")),
            "version_no" => "(SELECT MAX(owned.version_no)+1 FROM provider_version owned WHERE owned.provider_id=v.provider_id)".into(),
            _ => format!("v.{column}"),
        })
        .collect::<Vec<_>>()
        .join(",");
    database
        .execute_batch(format!(
            "INSERT INTO provider_version({}) SELECT {values} FROM provider_version v WHERE v.id={original_id}",
            columns.join(",")
        ))
        .await
        .unwrap();
    id
}

async fn unicode_identity_names(database: &TestDatabase) {
    use cyder_database::statistics::{
        StatisticsOperationsOptionKind as Kind, StatisticsOperationsOptionsQuery,
        StatisticsOperationsOrder, StatisticsOperationsPage, StatisticsOperationsQuery,
    };
    use cyder_database::user::{UpdateUserKeyInput, UserKeyRepository};
    use cyder_domain::statistics::{
        StatisticsRange, StatisticsTimezone, comparison::OperationsComparisonPlan,
    };
    let mut graph = prepared_graph_with_diagnostic(database, true, false).await;
    let id = graph.record_id;
    let provider_name = "名".repeat(120);
    let key_name = "🦀".repeat(120);
    assert!(provider_name.len() > 256 && key_name.len() > 256);
    let provider_id = graph
        .envelope
        .request_record()
        .execution
        .as_ref()
        .unwrap()
        .components[0]
        .provider_id;
    // The retained fixture contains historical channel configurations. Append
    // a label version without interpreting those opaque configuration fields.
    let version_id = append_historical_provider_label(
        database,
        graph.channel.as_ref().unwrap().provider_version_id,
        &provider_name,
    )
    .await;
    graph.channel.as_mut().unwrap().provider_version_id = version_id;
    let current_key =
        UserKeyRepository::get_by_id(database, graph.envelope.request_record().api_key_id)
            .await
            .unwrap();
    let metadata = UpdateUserKeyInput {
        expected_revision: current_key.revision,
        name: key_name.clone(),
        description: current_key.description.clone(),
        is_enabled: current_key.is_enabled,
        expires_at: current_key.expires_at,
        updated_at: NOW,
    };
    let named_key = UserKeyRepository::update_metadata_for_user(
        database,
        current_key.user_id,
        current_key.id,
        metadata.clone(),
    )
    .await
    .unwrap();
    graph.api_key_version_id = named_key.current_version_id;
    TerminalStoreV20::persist(database, fixture::native(graph, database))
        .await
        .unwrap();
    // Append new current names while the request keeps its original Unicode
    // versions. Never update immutable versions or remove their guards.
    let current_version =
        append_historical_provider_label(database, version_id, "current-provider-name").await;
    database
        .execute_batch(format!(
            "UPDATE provider SET current_version_id={current_version},current_name='current-provider-name',revision=revision+1 WHERE id={provider_id}"
        ))
        .await
        .unwrap();
    UserKeyRepository::update_metadata_for_user(
        database,
        current_key.user_id,
        current_key.id,
        UpdateUserKeyInput {
            expected_revision: named_key.revision,
            name: "current-key-name".into(),
            updated_at: NOW + 1,
            ..metadata
        },
    )
    .await
    .unwrap();
    let source = prepare(database, id).await;
    let key = source.request.dimensions().api_key.as_ref().unwrap();
    assert_eq!(key.name.as_deref(), Some(key_name.as_str()));
    assert_eq!(
        source
            .request
            .primary()
            .unwrap()
            .identity()
            .provider
            .as_ref()
            .unwrap()
            .name
            .as_deref(),
        Some(provider_name.as_str())
    );
    let batch = StatisticsRepository::prepare_operations_projection_batch(database, vec![id])
        .await
        .unwrap();
    assert_eq!(batch.len(), 1);
    assert_eq!(batch[0].request, source.request);
    let facts = immutable_facts(database);
    ingest_all(database, id).await;
    assert_eq!(
        scalar(
            database,
            &format!(
                "SELECT COUNT(*) AS value FROM statistics_ingest_state WHERE request_record_id={id} AND schema_epoch=3 AND status='PENDING'"
            )
        ),
        0
    );
    assert_eq!(
        scalar(
            database,
            &format!(
                "SELECT COUNT(DISTINCT family) AS value FROM statistics_ingest_state WHERE request_record_id={id} AND schema_epoch=3"
            )
        ),
        3
    );
    // The historical fixture shares this Key and timestamp. Include its
    // requests in both materialized buckets and the raw-edge read oracle.
    let ids = rows(
        database,
        "SELECT CAST(record_id AS TEXT) AS value FROM request_record ORDER BY received_at,record_id",
    )
    .into_iter()
    .map(|value| value.parse::<i64>().unwrap())
    .collect::<Vec<_>>();
    for other in ids.iter().copied().filter(|other| *other != id) {
        ingest_all(database, other).await;
    }
    let sources = StatisticsRepository::prepare_operations_projection_batch(database, ids)
        .await
        .unwrap();
    let projection = projection_snapshot(database);
    ingest_all(database, id).await;
    assert_eq!(
        projection_snapshot(database),
        projection,
        "retry cannot double-count valid Unicode identities"
    );
    let received = source.request.dimensions().received_at;
    let minute = received.div_euclid(60_000) * 60_000;
    for range in [
        StatisticsRange {
            start_ms: received - 1,
            end_ms: received + 1,
        },
        StatisticsRange {
            start_ms: minute,
            end_ms: minute + 60_000,
        },
    ] {
        for view in [OperationsView::Request, OperationsView::Component] {
            let mut selected = selection(view, OperationsGrouping::Physical);
            selected.filters.api_key_id = Some(key.id);
            let query = StatisticsOperationsQuery {
                plan: OperationsComparisonPlan::for_custom(
                    range,
                    StatisticsTimezone::parse("UTC").unwrap(),
                    range.end_ms,
                    selected,
                )
                .unwrap(),
                page: StatisticsOperationsPage::default(),
                order: StatisticsOperationsOrder::Requests,
            };
            let snapshot = StatisticsRepository::operations_snapshot(database, query)
                .await
                .unwrap();
            assert_eq!(
                snapshot.current.totals,
                range_oracle(&sources, selected, range)
            );
            for (kind, name) in [(Kind::Provider, &provider_name), (Kind::Key, &key_name)] {
                let options = StatisticsRepository::operations_history_options(
                    database,
                    StatisticsOperationsOptionsQuery {
                        range,
                        selection: selected,
                        kind,
                        page: StatisticsOperationsPage::default(),
                        search: String::new(),
                    },
                )
                .await
                .unwrap();
                assert!(!options.items.is_empty());
                let expected_id = if kind == Kind::Provider {
                    provider_id
                } else {
                    key.id
                };
                let option = options
                    .items
                    .iter()
                    .find(|item| item.id == expected_id)
                    .unwrap();
                assert_eq!(
                    option.name.as_deref(),
                    Some(name.as_str()),
                    "historical labels must remain complete Unicode names"
                );
            }
        }
    }
    assert_eq!(
        immutable_facts(database),
        facts,
        "ingestion and reads do not change source or financial facts"
    );
}

sqlite_case!(
    sqlite_unicode_identity_names_ingest_and_read_all_families,
    unicode_identity_names
);

#[tokio::test]
#[ignore = "requires isolated loopback PostgreSQL 17 fixture"]
async fn postgres17_unicode_identity_names_ingest_and_read_all_families() {
    let url = fixture::baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    unicode_identity_names(&database).await;
    database.runtime().close_and_drain().await;
}
