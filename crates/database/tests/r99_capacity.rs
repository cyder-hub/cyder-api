//! R9.9 reproducible old/new schema comparison. Only isolated test databases.
//! The retained rejection package belongs to e6e5c84; never regenerate it with the V2 exporter.

use cyder_database::TestDatabase;
use cyder_database::{
    request_record::{
        PersistOutcome, RequestRecordListFilters, RequestRecordListQuery, RequestRecordRepository,
    },
    test_support::process_peak_resident_kib,
};
use diesel::{Connection, QueryableByName, RunQueryDsl, SqliteConnection, sql_types::Text};
use sha2::{Digest, Sha256};
use std::time::Instant;

#[path = "r99_capacity/workload.rs"]
mod workload;

const PACKAGE_HEX_SHA256: &str = "c3464b2477317ad6bdb551dac9b9d2d7f5df78792f8db1b87d4c4e2e31e829d2";
const WRITE_BATCH_ROWS: u64 = 100;

#[test]
fn r99_frozen_resource_v1_rejection_package_has_original_byte_identity() {
    let bytes = include_bytes!("fixtures/r99_schema/r9_4_v1_package.hex");
    assert_eq!(format!("{:x}", Sha256::digest(bytes)), PACKAGE_HEX_SHA256);
}

#[test]
fn r99_current_workload_retains_distribution_and_deterministic_financial_evidence() {
    use cyder_domain::{
        cost::rating::{RatingIssueCode, RatingStatus, encode_cost_fact_detail},
        enums::{RequestRecordStatus, RequestStreamMode},
        usage::{UsageFinality, UsageMeter},
    };
    let mut counts = [0_u64; 10];
    for ordinal in 1..=20 {
        let case = (ordinal * 7 + workload::SEED) % 10;
        counts[case as usize] += 1;
        let envelope = workload::envelope(ordinal);
        assert_eq!(envelope.schema_version(), 15);
        assert_eq!(
            envelope.canonical_bytes(),
            workload::envelope(ordinal).canonical_bytes()
        );
        let record = envelope.request_record();
        assert_eq!(
            record.timing().received_at,
            workload::BASE_TIME + ordinal as i64 * 10
        );
        if case == 0 {
            assert!(envelope.usage_fact().is_none());
            assert!(envelope.initial_cost_fact().is_none());
            assert!(envelope.credit_settlement().is_none());
            assert!(record.target().is_none());
            continue;
        }
        assert_eq!(
            record.outcome().status == RequestRecordStatus::Cancelled,
            case == 1
        );
        assert_eq!(
            record.stream_mode() == RequestStreamMode::Streaming,
            case == 1
        );
        assert_eq!(record.logical_model().is_some(), case == 2 || case == 3);
        assert_eq!(
            record.facts().resolved_patch_suffix.is_some(),
            case == 4 || case == 5
        );
        let selected = record.target().unwrap().channel_api.as_ref().unwrap();
        let rating = envelope.rating_context().unwrap();
        assert_eq!(rating.channel_api(), selected.identity());
        assert_eq!(
            rating.pricing_at(),
            record.timing().upstream_request_sent_at.unwrap()
        );
        if case == 4 || case == 5 {
            assert_eq!(selected.request_patch().unwrap().suffix(), Some("fast"));
            assert_eq!(
                selected
                    .request_patch()
                    .unwrap()
                    .model_suffix()
                    .unwrap()
                    .version_id(),
                802
            );
        }
        let usage = envelope.usage_fact().unwrap();
        assert_eq!(
            usage.finality(),
            if case == 1 {
                UsageFinality::NonFinal
            } else {
                UsageFinality::Final
            }
        );
        let input = 100 + (ordinal % 100) as i64;
        let output = if case >= 3 {
            20 + (ordinal % 20) as i64
        } else {
            0
        };
        assert_eq!(
            usage
                .meters()
                .get(UsageMeter::TokenUncachedInput)
                .quantity(),
            Some(input)
        );
        assert_eq!(
            usage.meters().get(UsageMeter::TokenOutput).quantity(),
            (case >= 3).then_some(output)
        );
        let cost = envelope.initial_cost_fact().unwrap();
        assert_eq!((cost.schema_version(), cost.engine_version()), (3, 3));
        // Retain the original two token prices. Dispatch also observes one
        // RequestCount, which has no price: known token amounts are partial,
        // not a fabricated complete valuation or an implicit zero request fee.
        assert_eq!(cost.status(), RatingStatus::PartiallyRated);
        assert!(
            cost.issues()
                .iter()
                .any(|issue| issue.code == RatingIssueCode::MissingPrice
                    && issue.meter == Some(UsageMeter::RequestCount))
        );
        let amount = (input + output) * 11;
        let money = cost.calculated().or_else(|| cost.known_subtotal()).unwrap();
        assert_eq!(money.amount_picos, amount);
        assert_eq!(money.currency.as_str(), "USD");
        assert_eq!(
            envelope.credit_settlement().unwrap().converted_amount_picos,
            Some(amount * 7)
        );
        let usd = envelope.usd_initial_capture().unwrap();
        assert_eq!(usd.source().amount_picos(), Some(amount));
        assert_eq!(
            usd.source().detail_sha256(),
            *encode_cost_fact_detail(cost).unwrap().digest().as_bytes()
        );
        assert_eq!(usd.source().rating_fingerprint(), cost.input_fingerprint());
        assert!(!envelope.diagnostic_events().is_empty());
    }
    assert_eq!(
        counts, [2; 10],
        "do not shrink the original ten-case capacity distribution"
    );
}

#[derive(QueryableByName)]
struct Name {
    #[diesel(sql_type = Text)]
    name: String,
}

#[tokio::test]
async fn r99_current_schema_inventory() {
    let database = TestDatabase::new_sqlite_default("r99-inventory.sqlite").await;
    let mut connection = SqliteConnection::establish(database.database_url()).unwrap();
    let tables = diesel::sql_query(
        "SELECT name FROM sqlite_master WHERE type = 'table' \
         AND name NOT LIKE 'sqlite_%' AND name <> '__diesel_schema_migrations' ORDER BY name",
    )
    .load::<Name>(&mut connection)
    .unwrap();
    assert_eq!(
        tables.len(),
        50,
        "current terminal table inventory must stay explicit"
    );
    for table in tables {
        let columns = diesel::sql_query(format!("PRAGMA table_info('{}')", table.name))
            .load::<Name>(&mut connection)
            .unwrap();
        println!(
            "R99_INVENTORY table={} columns={} fields={}",
            table.name,
            columns.len(),
            columns
                .into_iter()
                .map(|column| column.name)
                .collect::<Vec<_>>()
                .join(",")
        );
    }
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn r99_workload_cases_persist_and_retry_exactly() {
    let database = TestDatabase::new_sqlite_default("r99-cases.sqlite").await;
    workload::prepare(&database).await;
    let queries = database.query_counter().await;
    let before = queries.queries();
    for ordinal in 1..=20 {
        let envelope = workload::envelope(ordinal);
        assert!(matches!(
            RequestRecordRepository::persist_envelope(&database.runtime(), &envelope)
                .await
                .unwrap_or_else(|error| {
                    panic!("controlled workload ordinal {ordinal} failed: {error:?}")
                }),
            PersistOutcome::Inserted { .. }
        ));
        assert!(matches!(
            RequestRecordRepository::persist_envelope(&database.runtime(), &envelope)
                .await
                .unwrap(),
            PersistOutcome::AlreadyPersisted { .. }
        ));
    }
    assert!(
        queries.queries() > before + 40,
        "count actual statements, not repository calls"
    );
    assert_eq!(queries.covered_connections(), 5);
    assert!(database.runtime().close_and_drain().await.completed);
}

#[tokio::test]
async fn r99_sampled_transform_diagnostic_persists_and_filters() {
    let database = TestDatabase::new_sqlite_default("r99-transform-sample.sqlite").await;
    workload::prepare(&database).await;
    let envelope = workload::envelope(workload::FULL_DIAGNOSTIC_SAMPLE_INTERVAL);
    assert!(matches!(
        RequestRecordRepository::persist_envelope(&database.runtime(), &envelope)
            .await
            .expect("sampled Transform diagnostic should satisfy terminal integrity"),
        PersistOutcome::Inserted { .. }
    ));
    let filtered = RequestRecordRepository::list(
        &database.runtime(),
        RequestRecordListQuery {
            filters: RequestRecordListFilters {
                transform_segment: Some(
                    cyder_domain::request_evidence::TransformSegmentV3::Request,
                ),
                ..Default::default()
            },
            limit: Some(100),
            ..Default::default()
        },
    )
    .await
    .expect("sampled Transform diagnostic should be filterable");
    assert_eq!(filtered.items.len(), 1);
    assert!(database.runtime().close_and_drain().await.completed);
}

#[tokio::test]
#[ignore = "R9.9 controlled three-repeat sequential SQLite/PG17 capacity; requires dedicated CYDER_TEST_POSTGRES_URL"]
async fn r99_capacity() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must target the dedicated cyder_schema_test database");
    for repetition in 1..=3 {
        let database = TestDatabase::new_sqlite_default("r99-capacity.sqlite").await;
        evidence_capacity(&database, "sqlite", repetition).await;
        assert!(database.runtime().close_and_drain().await.completed);
        drop(database);
        TestDatabase::reset_dedicated_postgres17_schema(&url, "cyder_schema_test", "postgres");
        let database = TestDatabase::new_postgres(&url).await;
        evidence_capacity(&database, "postgres17", repetition).await;
        assert!(database.runtime().close_and_drain().await.completed);
    }
}

async fn evidence_capacity(database: &TestDatabase, backend: &str, repetition: u32) {
    let empty_bytes = storage_bytes(database, backend);
    workload::prepare(database).await;
    let runtime = database.runtime();
    println!(
        "R99_CAPACITY backend={backend} repetition={repetition} seed={} profile={} os_cache=uncontrolled empty_bytes={empty_bytes} prepared_bytes={}",
        workload::SEED,
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
        storage_bytes(database, backend)
    );
    let mut batch_samples = Vec::new();
    let mut batch_query_samples = Vec::new();
    let mut write_counter = None;
    let mut batch_started = Instant::now();
    let started = Instant::now();
    let mut max_envelope_bytes = 0;
    for ordinal in 1..=workload::SCALES[2] {
        if ordinal % WRITE_BATCH_ROWS == 1 {
            write_counter = Some(database.query_counter().await);
            batch_started = Instant::now();
        }
        let envelope = workload::envelope(ordinal);
        max_envelope_bytes = max_envelope_bytes.max(envelope.canonical_bytes().len());
        assert!(matches!(
            RequestRecordRepository::persist_envelope(&runtime, &envelope)
                .await
                .unwrap_or_else(|error| {
                    panic!("capacity workload ordinal {ordinal} failed: {error:?}")
                }),
            PersistOutcome::Inserted { .. }
        ));
        if ordinal % WRITE_BATCH_ROWS == 0 {
            batch_samples.push(batch_started.elapsed().as_micros());
            let counter = write_counter.take().unwrap();
            assert_eq!(counter.covered_connections(), 5);
            batch_query_samples.push(counter.queries());
            batch_started = Instant::now();
        }
        if workload::SCALES.contains(&ordinal) {
            let queries = database.query_counter().await;
            let mut sorted = batch_samples.clone();
            sorted.sort_unstable();
            let mut query_samples = batch_query_samples.clone();
            query_samples.sort_unstable();
            println!(
                "R99_WRITE_COUNTS backend={backend} repetition={repetition} rows={ordinal} batch_rows={WRITE_BATCH_ROWS} statement_p50={} statement_p99={}",
                query_samples[query_samples.len() / 2],
                query_samples[(query_samples.len() * 99 / 100).min(query_samples.len() - 1)]
            );
            let replay_started = Instant::now();
            for previous in ordinal - 99..=ordinal {
                assert!(matches!(
                    RequestRecordRepository::persist_envelope(
                        &runtime,
                        &workload::envelope(previous)
                    )
                    .await
                    .unwrap(),
                    PersistOutcome::AlreadyPersisted { .. }
                ));
            }
            let replay_us = replay_started.elapsed().as_micros();
            let list_started = Instant::now();
            let page = RequestRecordRepository::list(
                &runtime,
                RequestRecordListQuery {
                    limit: Some(100),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
            assert_eq!(page.items.len(), 100);
            let list_us = list_started.elapsed().as_micros();
            let transform_started = Instant::now();
            let filtered = RequestRecordRepository::list(
                &runtime,
                RequestRecordListQuery {
                    filters: RequestRecordListFilters {
                        transform_segment: Some(
                            cyder_domain::request_evidence::TransformSegmentV3::Request,
                        ),
                        ..Default::default()
                    },
                    limit: Some(100),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
            assert_eq!(filtered.items.len(), 100);
            let transform_us = transform_started.elapsed().as_micros();
            let detail_started = Instant::now();
            let detail = RequestRecordRepository::get_by_request_id(
                &runtime,
                envelope.request_id().as_str(),
            )
            .await
            .unwrap();
            assert_eq!(detail.request_id, envelope.request_id().as_str());
            let detail_us = detail_started.elapsed().as_micros();
            assert_eq!(queries.covered_connections(), 5);
            println!(
                "R99_READ_COUNTS backend={backend} repetition={repetition} rows={ordinal} replay_list_transform_detail_statements={} transform_us={transform_us}",
                queries.queries()
            );
            let sql = "SELECT r.record_id FROM request_record r LEFT JOIN usage_fact u ON u.request_record_id=r.record_id ORDER BY r.received_at DESC, r.record_id DESC LIMIT 101";
            let plan = if backend == "postgres17" {
                database.postgres_query_plan(sql)
            } else {
                database.sqlite_query_plan(sql)
            };
            println!(
                "R99_PLAN backend={backend} rows={ordinal} query=request_list plan={}",
                plan.join(" | ")
            );
            println!(
                "R99_CAPACITY backend={backend} repetition={repetition} rows={ordinal} elapsed_us={} batch_rows={WRITE_BATCH_ROWS} batch_p50_us={} batch_p99_us={} replay_rows=100 replay_us={replay_us} list_rows=100 list_us={list_us} transform_rows=100 detail_us={detail_us} storage_bytes={} peak_rss_kib={} max_envelope_bytes={max_envelope_bytes}",
                started.elapsed().as_micros(),
                sorted[sorted.len() / 2],
                sorted[(sorted.len() * 99 / 100).min(sorted.len() - 1)],
                storage_bytes(database, backend),
                process_peak_resident_kib().expect("Linux RSS measurement is required")
            );
            batch_started = Instant::now();
        }
    }
}

fn storage_bytes(database: &TestDatabase, backend: &str) -> u64 {
    if backend == "postgres17" {
        database.postgres_public_schema_size_bytes()
    } else {
        ["", "-wal", "-shm"]
            .into_iter()
            .map(|suffix| {
                std::fs::metadata(format!("{}{suffix}", database.database_url()))
                    .map_or(0, |metadata| metadata.len())
            })
            .sum()
    }
}
