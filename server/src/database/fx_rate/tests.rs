use futures::future::join_all;

use super::*;
use crate::{
    database::{TestDatabase, runtime::DatabaseRuntime},
    utils::ID_GENERATOR,
};

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 8, day).unwrap()
}

fn currency(code: &str) -> CurrencyCode {
    CurrencyCode::parse(code).unwrap()
}

fn pair(base: &str, quote: &str) -> FxRatePair {
    FxRatePair::try_new(currency(base), currency(quote)).unwrap()
}

fn automatic_input(
    provider_date: NaiveDate,
    local_date: NaiveDate,
    published_at: i64,
    fetched_at: i64,
    effective_at: i64,
    source_fingerprint: char,
) -> FxAutomaticObservationInput {
    let facts = vec![
        FxFactCandidate::try_new(
            pair("EUR", "USD"),
            FxRatio::try_new(5, 4).unwrap(),
            FxRateDerivation::Direct,
            vec![],
        )
        .unwrap(),
        FxFactCandidate::try_new(
            pair("USD", "EUR"),
            FxRatio::try_new(4, 5).unwrap(),
            FxRateDerivation::Inverse,
            vec![0],
        )
        .unwrap(),
        FxFactCandidate::try_new(
            pair("EUR", "CNY"),
            FxRatio::try_new(35, 4).unwrap(),
            FxRateDerivation::Direct,
            vec![],
        )
        .unwrap(),
        FxFactCandidate::try_new(
            pair("CNY", "EUR"),
            FxRatio::try_new(4, 35).unwrap(),
            FxRateDerivation::Inverse,
            vec![2],
        )
        .unwrap(),
        FxFactCandidate::try_new(
            pair("USD", "CNY"),
            FxRatio::try_new(7, 1).unwrap(),
            FxRateDerivation::Triangulated,
            vec![0, 2],
        )
        .unwrap(),
        FxFactCandidate::try_new(
            pair("CNY", "USD"),
            FxRatio::try_new(1, 7).unwrap(),
            FxRateDerivation::Triangulated,
            vec![2, 0],
        )
        .unwrap(),
    ];
    let candidate = FxObservationCandidate::automatic(
        FxRateProvider::Ecb,
        provider_date,
        local_date,
        fetched_at,
        facts,
    )
    .unwrap();
    FxAutomaticObservationInput::try_new(
        candidate,
        published_at,
        effective_at,
        source_fingerprint.to_string().repeat(64),
        Some("b".repeat(64)),
    )
    .unwrap()
}

async fn exercise_repository(database: &DatabaseRuntime) {
    let input = automatic_input(date(24), date(25), 90, 200, 100, 'a');
    let inserted = FxRateRepository::append_automatic(database, input.clone())
        .await
        .unwrap();
    assert!(inserted.created);
    assert_eq!(inserted.observation.facts.len(), 6);
    let replay = FxRateRepository::append_automatic(database, input)
        .await
        .unwrap();
    assert!(!replay.created);
    assert_eq!(replay.observation, inserted.observation);
    let conflicting_automatic = FxAutomaticObservationInput::try_new(
        FxObservationCandidate::automatic(
            FxRateProvider::Ecb,
            date(24),
            date(25),
            200,
            vec![
                FxFactCandidate::try_new(
                    pair("USD", "CNY"),
                    FxRatio::try_new(9, 1).unwrap(),
                    FxRateDerivation::Direct,
                    vec![],
                )
                .unwrap(),
            ],
        )
        .unwrap(),
        90,
        100,
        "a".repeat(64),
        Some("e".repeat(64)),
    )
    .unwrap();
    assert!(matches!(
        FxRateRepository::append_automatic(database, conflicting_automatic).await,
        Err(FxRateRepositoryError::ContentConflict)
    ));
    assert_eq!(
        FxRateRepository::load_observation(database, inserted.observation.id)
            .await
            .unwrap(),
        Some(inserted.observation.clone())
    );
    let selected_fact = inserted.observation.facts[4].clone();
    assert_eq!(
        FxRateRepository::load_fact(database, selected_fact.id)
            .await
            .unwrap(),
        Some(selected_fact)
    );

    assert!(matches!(
        FxRateRepository::resolve(database, currency("USD"), currency("CNY"), 99).await,
        Err(FxRateRepositoryError::GlobalRateMissing { .. })
    ));
    assert!(matches!(
        FxRateRepository::resolve(database, currency("USD"), currency("CNY"), 199).await,
        Err(FxRateRepositoryError::GlobalRateMissing { .. })
    ));
    let usd_cny = FxRateRepository::resolve(database, currency("USD"), currency("CNY"), 200)
        .await
        .unwrap();
    assert_eq!(usd_cny.ratio, FxRatio::try_new(7, 1).unwrap());
    assert_eq!(usd_cny.derivation, Some(FxRateDerivation::Triangulated));
    assert_eq!(usd_cny.convert_picos(11).unwrap(), 77);
    let same = FxRateRepository::resolve(database, currency("USD"), currency("USD"), 200)
        .await
        .unwrap();
    assert_eq!(same.ratio, FxRatio::same_currency());
    assert!(same.readiness_anchor_only);
    assert_eq!(same.convert_picos(11).unwrap(), 11);
    assert!(matches!(
        FxRateRepository::resolve(database, currency("GBP"), currency("CNY"), 200).await,
        Err(FxRateRepositoryError::PairMissing { .. })
    ));

    let next_day = FxRateRepository::append_automatic(
        database,
        automatic_input(date(24), date(26), 250, 300, 300, 'a'),
    )
    .await
    .unwrap();
    assert!(
        next_day.created,
        "the same rates on a new local day are a new observation"
    );

    let operation = Uuid::parse_str("018f4f52-b6a1-7b5d-b5a1-010203040506").unwrap();
    let manual = FxManualObservationInput::try_new(
        operation,
        pair("USD", "CNY"),
        FxRatio::try_new(8, 1).unwrap(),
        " operator correction ",
        400,
        date(26),
    )
    .unwrap();
    let manual_insert = FxRateRepository::append_manual(database, manual.clone())
        .await
        .unwrap();
    assert!(manual_insert.created);
    assert_eq!(
        manual_insert.observation.manual_reason.as_deref(),
        Some("operator correction")
    );
    assert_eq!(manual_insert.observation.facts.len(), 2);
    assert!(
        !FxRateRepository::append_manual(database, manual)
            .await
            .unwrap()
            .created
    );
    let delayed_replay = FxRateRepository::append_manual(
        database,
        FxManualObservationInput::try_new(
            operation,
            pair("USD", "CNY"),
            FxRatio::try_new(8, 1).unwrap(),
            "operator correction",
            999,
            date(27),
        )
        .unwrap(),
    )
    .await
    .unwrap();
    assert!(!delayed_replay.created);
    assert_eq!(delayed_replay.observation.id, manual_insert.observation.id);
    let direct = FxRateRepository::resolve(database, currency("USD"), currency("CNY"), i64::MAX)
        .await
        .unwrap();
    assert_eq!(direct.ratio, FxRatio::try_new(8, 1).unwrap());
    let inverse = FxRateRepository::resolve(database, currency("CNY"), currency("USD"), i64::MAX)
        .await
        .unwrap();
    assert_eq!(inverse.ratio, FxRatio::try_new(1, 8).unwrap());

    let conflict = FxManualObservationInput::try_new(
        operation,
        pair("USD", "CNY"),
        FxRatio::try_new(9, 1).unwrap(),
        "different",
        400,
        date(26),
    )
    .unwrap();
    assert!(matches!(
        FxRateRepository::append_manual(database, conflict).await,
        Err(FxRateRepositoryError::ContentConflict)
    ));

    let tie_break = FxRateRepository::append_manual(
        database,
        FxManualObservationInput::try_new(
            Uuid::parse_str("018f4f52-b6a1-7b5d-b5a1-010203040507").unwrap(),
            pair("USD", "CNY"),
            FxRatio::try_new(9, 1).unwrap(),
            "same millisecond correction",
            400,
            date(26),
        )
        .unwrap(),
    )
    .await
    .unwrap();
    let latest = FxRateRepository::resolve(database, currency("USD"), currency("CNY"), i64::MAX)
        .await
        .unwrap();
    assert_eq!(latest.observation_id, tie_break.observation.id);
    assert_eq!(latest.ratio, FxRatio::try_new(9, 1).unwrap());

    let first_page = FxRateRepository::list_facts(database, None, 3)
        .await
        .unwrap();
    assert_eq!(first_page.items.len(), 3);
    assert!(first_page.items.windows(2).all(|items| {
        (items[0].fact.created_at, items[0].fact.id) > (items[1].fact.created_at, items[1].fact.id)
    }));
    let cursor = first_page.next_cursor.expect("more FX facts should remain");
    assert_eq!(cursor.created_at, first_page.items[2].fact.created_at);
    assert_eq!(cursor.id, first_page.items[2].fact.id);
    let second_page = FxRateRepository::list_facts(database, Some(cursor), 3)
        .await
        .unwrap();
    assert_eq!(second_page.items.len(), 3);
    assert!(first_page.items.iter().all(|left| {
        second_page
            .items
            .iter()
            .all(|right| left.fact.id != right.fact.id)
    }));
    assert!(matches!(
        FxRateRepository::list_facts(
            database,
            Some(FxRateFactCursor {
                created_at: cursor.created_at,
                id: i64::MAX,
            }),
            3,
        )
        .await,
        Err(FxRateRepositoryError::CursorNotFound)
    ));
}

#[tokio::test]
async fn sqlite_fx_repository_is_idempotent_bounded_and_time_deterministic() {
    let database = TestDatabase::new_sqlite_default("r76-fx-rate-repository.sqlite").await;
    exercise_repository(&database).await;
    assert_eq!(FX_OBSERVATION_QUERY_COUNT, 2);
    assert_eq!(FX_SAME_CURRENCY_RESOLVE_QUERY_COUNT, 2);
    assert_eq!(FX_PAIR_RESOLVE_QUERY_COUNT, 3);
    let plan = database.sqlite_query_plan(
        "SELECT * FROM fx_rate_fact INDEXED BY idx_fx_fact_pair_latest
             WHERE base_currency = 'USD' AND quote_currency = 'CNY'
               AND effective_at <= 400 ORDER BY effective_at DESC, id DESC LIMIT 1",
    );
    assert!(
        plan.iter()
            .any(|line| line.contains("idx_fx_fact_pair_latest"))
    );
}

#[tokio::test]
async fn sqlite_fx_resolver_selects_latest_from_one_thousand_facts_with_fixed_query_count() {
    const FACT_COUNT: usize = 1_000;
    let started = std::time::Instant::now();
    let database = TestDatabase::new_sqlite_default("r76-fx-rate-1000-resolver.sqlite").await;
    let observations = (1..=FACT_COUNT)
        .map(|ordinal| {
            let id = 10_000 + ordinal;
            format!(
                "({id}, 'AUTOMATIC', 'ECB', '2026-08-24', {ordinal}, {ordinal}, \
                     {ordinal}, '2026-08-24', '{:064x}', NULL, NULL, {ordinal})",
                100_000 + ordinal,
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let facts = (1..=FACT_COUNT)
        .map(|ordinal| {
            let observation_id = 10_000 + ordinal;
            let fact_id = 20_000 + ordinal;
            let observation_fingerprint = format!("{:064x}", 100_000 + ordinal);
            let candidate = FxFactCandidate::try_new(
                pair("USD", "CNY"),
                FxRatio::try_new(ordinal as i64, 1).unwrap(),
                FxRateDerivation::Direct,
                Vec::new(),
            )
            .unwrap();
            let fingerprint = fact_fingerprint(&observation_fingerprint, 0, &candidate);
            format!(
                "({fact_id}, {observation_id}, 'USD', 'CNY', {ordinal}, 1, 'DIRECT', \
                     NULL, NULL, '2026-08-24', {ordinal}, {ordinal}, '{fingerprint}', {ordinal})",
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    database
        .execute_unbounded_fixture_batch(format!(
            "INSERT INTO fx_rate_observation (
                    id, kind, provider, provider_date, published_at, fetched_at,
                    effective_at, server_local_date, fingerprint, raw_sha256,
                    manual_reason, created_at
                 ) VALUES {observations};
                 INSERT INTO fx_rate_fact (
                    id, observation_id, base_currency, quote_currency,
                    rate_numerator, rate_denominator, derivation,
                    parent_fact_id_a, parent_fact_id_b, provider_date,
                    published_at, effective_at, fingerprint, created_at
                 ) VALUES {facts};"
        ))
        .await;

    let resolved = FxRateRepository::resolve(
        database.runtime().as_ref(),
        currency("USD"),
        currency("CNY"),
        FACT_COUNT as i64,
    )
    .await
    .expect("latest fact should resolve from the 1,000-fact fixture");
    assert_eq!(resolved.fact_id, 20_000 + FACT_COUNT as i64);
    assert_eq!(resolved.observation_id, 10_000 + FACT_COUNT as i64);
    assert_eq!(
        resolved.ratio,
        FxRatio::try_new(FACT_COUNT as i64, 1).unwrap()
    );
    assert_eq!(FX_PAIR_RESOLVE_QUERY_COUNT, 3);
    let plan = database.sqlite_query_plan(
        "SELECT * FROM fx_rate_fact INDEXED BY idx_fx_fact_pair_latest
             WHERE base_currency = 'USD' AND quote_currency = 'CNY'
               AND effective_at <= 1000 ORDER BY effective_at DESC, id DESC LIMIT 1",
    );
    assert!(
        plan.iter()
            .any(|line| line.contains("idx_fx_fact_pair_latest"))
    );
    eprintln!(
        "R7.6 performance: fixture=1000 FX facts resolver; elapsed_ms={}; query_count={}; peak_rss_kib={}",
        started.elapsed().as_millis(),
        FX_PAIR_RESOLVE_QUERY_COUNT,
        crate::database::test_support::process_peak_resident_kib().unwrap_or(0),
    );
}

#[tokio::test]
async fn sqlite_fx_repository_serializes_duplicate_automatic_writers() {
    let database = TestDatabase::new_sqlite_default("r76-fx-rate-concurrent.sqlite").await;
    let input = automatic_input(date(24), date(25), 90, 200, 100, 'c');
    let writes = (0..8).map(|_| {
        let database = database.runtime();
        let input = input.clone();
        tokio::spawn(async move { FxRateRepository::append_automatic(&database, input).await })
    });
    let results = join_all(writes).await;
    let mut created = 0;
    let mut ids = Vec::new();
    for result in results {
        let result = result.unwrap().unwrap();
        created += usize::from(result.created);
        ids.push(result.observation.id);
    }
    assert_eq!(created, 1);
    assert!(ids.windows(2).all(|pair| pair[0] == pair[1]));
}

#[tokio::test]
async fn sqlite_fx_append_only_and_integrity_corruption_fail_closed() {
    let database = TestDatabase::new_sqlite_default("r76-fx-rate-integrity.sqlite").await;
    let observation = FxRateRepository::append_automatic(
        &database,
        automatic_input(date(24), date(25), 90, 200, 100, 'd'),
    )
    .await
    .unwrap()
    .observation;
    assert!(
        database
            .execute_batch(format!(
                "UPDATE fx_rate_observation SET fetched_at = 201 WHERE id = {}",
                observation.id
            ))
            .await
            .is_err()
    );
    assert!(
        database
            .execute_batch(format!(
                "DELETE FROM fx_rate_fact WHERE observation_id = {}",
                observation.id
            ))
            .await
            .is_err()
    );
    let corrupt_id = ID_GENERATOR.generate_id();
    database
        .execute_batch(format!(
            "INSERT INTO fx_rate_fact (
                    id, observation_id, base_currency, quote_currency,
                    rate_numerator, rate_denominator, derivation,
                    parent_fact_id_a, parent_fact_id_b, provider_date,
                    published_at, effective_at, fingerprint, created_at
                 ) VALUES (
                    {corrupt_id}, {}, 'GBP', 'USD', 2, 1, 'DIRECT',
                    NULL, NULL, '2026-08-24', 90, 100, '{}', 200
                 )",
            observation.id,
            "f".repeat(64),
        ))
        .await
        .unwrap();
    assert!(matches!(
        FxRateRepository::resolve(&database, currency("GBP"), currency("USD"), 200).await,
        Err(FxRateRepositoryError::Integrity(_))
    ));
}

#[tokio::test]
async fn fx_input_and_conversion_bounds_fail_closed() {
    let candidate = FxObservationCandidate::automatic(
        FxRateProvider::Ecb,
        date(24),
        date(25),
        100,
        vec![
            FxFactCandidate::try_new(
                pair("USD", "CNY"),
                FxRatio::try_new(7, 1).unwrap(),
                FxRateDerivation::Direct,
                vec![],
            )
            .unwrap(),
        ],
    )
    .unwrap();
    assert!(
        FxAutomaticObservationInput::try_new(candidate, 101, 100, "A".repeat(64), None,).is_err()
    );
    assert!(
        FxManualObservationInput::try_new(
            Uuid::nil(),
            pair("USD", "CNY"),
            FxRatio::try_new(7, 1).unwrap(),
            " ",
            1,
            date(25),
        )
        .is_err()
    );

    let database = TestDatabase::new_sqlite_default("r76-fx-rate-overflow.sqlite").await;
    FxRateRepository::append_manual(
        &database,
        FxManualObservationInput::try_new(
            Uuid::parse_str("018f4f52-b6a1-7b5d-b5a1-010203040508").unwrap(),
            pair("USD", "CNY"),
            FxRatio::try_new(i64::MAX, 1).unwrap(),
            "extreme",
            1,
            date(25),
        )
        .unwrap(),
    )
    .await
    .unwrap();
    let snapshot = FxRateRepository::resolve(&database, currency("USD"), currency("CNY"), 1)
        .await
        .unwrap();
    assert!(matches!(
        snapshot.convert_picos(i64::MAX),
        Err(FxRateRepositoryError::Conversion(
            FxRatioError::ArithmeticOverflow
        ))
    ));
}

#[tokio::test]
#[ignore = "requires the dedicated R7.6 PostgreSQL 17 database"]
async fn postgres17_fx_repository_matches_sqlite_contract() {
    const URL_ENV: &str = "CYDER_R76_POSTGRES_MIGRATION_TEST_URL";
    const DATABASE_NAME: &str = "cyder_r76_migration_test";
    let url = std::env::var(URL_ENV).expect("PostgreSQL test URL must be configured");
    TestDatabase::reset_dedicated_postgres17_schema(&url, DATABASE_NAME, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    exercise_repository(&database).await;
}
