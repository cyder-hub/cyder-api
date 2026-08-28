use super::*;
use {
    crate::{TestDatabase, runtime::DatabaseBackendKind},
    cyder_domain::cost::{
        promotion::PromotionTarget,
        rate_card::{PriceBandCandidate, PriceItemCandidate},
    },
    cyder_domain::usage::UsageMeter,
};

fn context() -> RatingContextSnapshot {
    let config = RateCardConfigCandidate {
        effective_from: Some(1_000),
        base: Some(PriceBandCandidate {
            min_total_input_tokens: 0,
            items: vec![PriceItemCandidate {
                meter: UsageMeter::RequestCount,
                amount_picos: 5,
                pricing_quantity: 1,
                charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
            }],
        }),
        tiers: vec![],
        tou_windows: vec![],
    };
    RatingContextSnapshot::try_new(
        2_000,
        1,
        2,
        3,
        Some(RateCardBindingSnapshot::try_new(2, 4, 9).unwrap()),
        Some(
            RateCardVersionSnapshot::try_new(
                9,
                10,
                1,
                5,
                ModelKind::Chat,
                CurrencyCode::parse("USD").unwrap(),
                1_000,
                config,
            )
            .unwrap(),
        ),
        Some(
            PromotionSnapshot::try_new(
                11,
                6,
                PromotionTarget::provider(1).unwrap(),
                PromotionMultiplier::from_ppm(800_000).unwrap(),
                1_500,
                Some(2_500),
                None,
                None,
            )
            .unwrap(),
        ),
        RatingContextState::Resolved,
    )
    .unwrap()
}

fn line(ordinal: i16, meter: UsageMeter) -> CostFactLine {
    CostFactLine {
        ordinal,
        meter,
        usage_quantity: Some(1),
        usage_source: Some(UsageEvidenceSource::ProviderReported),
        band_min_total_input_tokens: if ordinal == 0 { 0 } else { i64::from(ordinal) },
        band_is_tier: ordinal != 0,
        quoted_amount_picos: 5,
        pricing_quantity: 1,
        charge_trigger: (meter == UsageMeter::RequestCount)
            .then_some(ChargeTrigger::UpstreamDispatched),
        trigger_matched: (meter == UsageMeter::RequestCount).then_some(true),
        tou_weekday: Some(1),
        tou_start_minute: Some(0),
        tou_end_minute: Some(60),
        tou_multiplier_ppm: 1_000_000,
        promotion_multiplier_ppm: 800_000,
        currency: CurrencyCode::parse("USD").unwrap(),
        amount_picos: 4,
    }
}

fn issue(ordinal: i16) -> CostFactIssue {
    CostFactIssue::try_new(
        ordinal,
        RatingIssueCode::MissingPrice,
        Some(UsageMeter::TokenOutput),
        Some(i64::from(ordinal) + 1),
        Some(format!("missing rule {ordinal}")),
    )
    .unwrap()
}

fn draft(byte: u8) -> CostFactDraft {
    CostFactDraft::try_new(
        RatingStatus::PartiallyRated,
        Some(context()),
        None,
        Some(MoneyPicos::try_new(CurrencyCode::parse("USD").unwrap(), 4).unwrap()),
        vec![line(0, UsageMeter::RequestCount)],
        vec![issue(0)],
        RatingFingerprint::from_bytes([byte; 32]),
    )
    .unwrap()
}

fn maximum_draft() -> CostFactDraft {
    let lines = (0_i16..=224)
        .map(|ordinal| {
            let meter = UsageMeter::ALL[usize::from(ordinal as u16) % UsageMeter::ALL.len()];
            line(ordinal, meter)
        })
        .collect();
    let issues = (0_i16..7).map(issue).collect();
    CostFactDraft::try_new(
        RatingStatus::PartiallyRated,
        Some(context()),
        None,
        Some(MoneyPicos::try_new(CurrencyCode::parse("USD").unwrap(), 900).unwrap()),
        lines,
        issues,
        RatingFingerprint::from_bytes([90; 32]),
    )
    .unwrap()
}

async fn install_issue_failpoint(database: &TestDatabase) {
    let sql = match database.runtime().backend() {
        DatabaseBackendKind::Sqlite => {
            "CREATE TRIGGER reject_cost_fact_issue
                 BEFORE INSERT ON cost_fact_issue BEGIN
                    SELECT RAISE(ABORT, 'injected issue failure');
                 END;"
        }
        DatabaseBackendKind::Postgres => {
            "CREATE FUNCTION reject_cost_fact_issue_fn() RETURNS trigger AS $$
                 BEGIN RAISE EXCEPTION 'injected issue failure'; END; $$ LANGUAGE plpgsql;
                 CREATE TRIGGER reject_cost_fact_issue BEFORE INSERT ON cost_fact_issue
                 FOR EACH ROW EXECUTE FUNCTION reject_cost_fact_issue_fn();"
        }
    };
    database.execute_batch(sql).await.unwrap();
}

async fn remove_issue_failpoint(database: &TestDatabase) {
    let sql = match database.runtime().backend() {
        DatabaseBackendKind::Sqlite => "DROP TRIGGER reject_cost_fact_issue;",
        DatabaseBackendKind::Postgres => {
            "DROP TRIGGER reject_cost_fact_issue ON cost_fact_issue;
                 DROP FUNCTION reject_cost_fact_issue_fn();"
        }
    };
    database.execute_batch(sql).await.unwrap();
}

async fn exercise_repository(database: &TestDatabase) {
    database.insert_request_record_fixture(41).await;
    let fact = draft(1);
    let inserted = CostFactRepository::insert_once_at(database, 41, &fact, 3_000)
        .await
        .unwrap();
    assert!(inserted.created);
    assert_eq!(inserted.aggregate.fact, fact);

    let reused = CostFactRepository::insert_once_at(database, 41, &fact, 9_999)
        .await
        .unwrap();
    assert!(!reused.created);
    assert_eq!(reused.aggregate, inserted.aggregate);
    assert!(matches!(
        CostFactRepository::insert_once_at(database, 41, &draft(8), 3_001).await,
        Err(CostFactRepositoryError::ContentConflict(41))
    ));

    database.insert_request_record_fixture(42).await;
    let runtime_a = database.runtime();
    let runtime_b = database.runtime();
    let concurrent = draft(2);
    let concurrent_a = concurrent.clone();
    let concurrent_b = concurrent.clone();
    let (left, right) = tokio::join!(
        CostFactRepository::insert_once_at(&runtime_a, 42, &concurrent_a, 3_002),
        CostFactRepository::insert_once_at(&runtime_b, 42, &concurrent_b, 3_002),
    );
    let left = left.unwrap();
    let right = right.unwrap();
    assert_ne!(left.created, right.created);
    assert_eq!(left.aggregate, right.aggregate);

    let loaded = CostFactRepository::load(database, 41)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(loaded, inserted.aggregate);
    let by_fingerprint =
        CostFactRepository::load_by_fingerprint(database, 41, fact.input_fingerprint())
            .await
            .unwrap()
            .unwrap();
    assert_eq!(by_fingerprint, inserted.aggregate);

    database.insert_request_record_fixture(43).await;
    install_issue_failpoint(database).await;
    assert!(
        CostFactRepository::insert_once_at(database, 43, &draft(3), 3_003)
            .await
            .is_err()
    );
    remove_issue_failpoint(database).await;
    assert!(
        CostFactRepository::load(database, 43)
            .await
            .unwrap()
            .is_none()
    );

    for statement in [
        format!(
            "UPDATE cost_fact SET created_at = created_at WHERE id = {}",
            inserted.aggregate.id
        ),
        format!(
            "DELETE FROM cost_fact_line WHERE cost_fact_id = {} AND ordinal = 0",
            inserted.aggregate.id
        ),
        format!(
            "DELETE FROM cost_fact_issue WHERE cost_fact_id = {} AND ordinal = 0",
            inserted.aggregate.id
        ),
    ] {
        assert!(database.execute_batch(statement).await.is_err());
    }

    let negative_line = format!(
        "INSERT INTO cost_fact_line (
                cost_fact_id, ordinal, meter, band_min_total_input_tokens,
                band_is_tier, quoted_amount_picos, pricing_quantity,
                charge_trigger, trigger_matched, tou_multiplier_ppm,
                promotion_multiplier_ppm, currency_code, amount_picos
             ) VALUES (
                {}, 88, 'request.count', 0, FALSE, 0, 1,
                'UPSTREAM_DISPATCHED', TRUE, 1000000, 1000000, 'USD', -1
             )",
        inserted.aggregate.id
    );
    assert!(database.execute_batch(negative_line).await.is_err());

    database.insert_request_record_fixture(44).await;
    let maximum = maximum_draft();
    let maximum = CostFactRepository::insert_once_at(database, 44, &maximum, 3_004)
        .await
        .unwrap();
    assert_eq!(maximum.aggregate.fact.lines().len(), 225);
    assert_eq!(maximum.aggregate.fact.issues().len(), 7);

    assert!(matches!(
        CostFactRepository::insert_once_at(database, 404, &draft(4), 1).await,
        Err(CostFactRepositoryError::RequestRecordNotFound(404))
    ));
}

#[tokio::test]
async fn sqlite_cost_fact_repository_is_atomic_idempotent_single_and_bounded() {
    let database = TestDatabase::new_sqlite_default("r76-cost-fact-repository.sqlite").await;
    exercise_repository(&database).await;
    assert_eq!(COST_FACT_AGGREGATE_QUERY_COUNT, 3);
    let plan = database.sqlite_query_plan(
        "SELECT * FROM cost_fact INDEXED BY idx_cost_fact_request
             WHERE request_record_id = 41 LIMIT 1",
    );
    assert!(
        plan.iter()
            .any(|line| line.contains("idx_cost_fact_request"))
    );
}

#[tokio::test]
#[ignore = "requires the dedicated R7.6 PostgreSQL 17 database"]
async fn postgres17_cost_fact_repository_matches_sqlite_contract() {
    const URL_ENV: &str = "CYDER_R76_POSTGRES_MIGRATION_TEST_URL";
    const DATABASE_NAME: &str = "cyder_r76_migration_test";
    let url = std::env::var(URL_ENV).expect("PostgreSQL test URL must be configured");
    TestDatabase::reset_dedicated_postgres17_schema(&url, DATABASE_NAME, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    exercise_repository(&database).await;
}
