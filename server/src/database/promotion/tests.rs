use super::*;
use crate::{
    database::{
        provider::{NewProvider, NewUpstreamSource},
        test_support::TestDatabase,
    },
    schema::enum_def::{ProviderApiKeyMode, UpstreamProfileType},
};

const POSTGRES_URL_ENV: &str = "CYDER_TEST_POSTGRES_URL";
const POSTGRES_DATABASE: &str = "cyder_r74_migration_test";
const POSTGRES_USER: &str = "postgres";

async fn database(name: &str) -> TestDatabase {
    let database =
        TestDatabase::new_sqlite(name, 4, crate::config::DatabaseIoConfig::default()).await;
    database
        .execute_sqlite_batch(
            "INSERT INTO provider (
                    id, provider_key, name, is_enabled, deleted_at,
                    created_at, updated_at, provider_api_key_mode
                 ) VALUES
                    (101, 'p101', 'Provider 101', 1, NULL, 1, 1, 'QUEUE'),
                    (102, 'p102', 'Provider 102', 1, NULL, 1, 1, 'QUEUE');
                 INSERT INTO model (
                    id, provider_id, model_name, real_model_name, model_kind,
                    source_selection_mode, is_enabled, deleted_at, created_at, updated_at
                 ) VALUES
                    (201, 101, 'm201', NULL, 'CHAT', 'EXPLICIT', 1, NULL, 1, 1),
                    (202, 101, 'm202', NULL, 'CHAT', 'EXPLICIT', 1, NULL, 1, 1);",
        )
        .await
        .unwrap();
    database
}

async fn seed_portable_provider(database: &TestDatabase, provider_id: i64) {
    crate::database::provider::ProviderRepository::create(
        &database.runtime(),
        &NewProvider {
            id: provider_id,
            provider_key: format!("promotion-{provider_id}"),
            name: format!("Promotion {provider_id}"),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            provider_api_key_mode: ProviderApiKeyMode::Queue,
        },
        &NewUpstreamSource {
            id: provider_id + 10_000,
            provider_id,
            profile_type: UpstreamProfileType::Openai,
            base_url: "https://api.example.com/v1".to_string(),
            use_proxy: false,
            is_enabled: true,
            is_default: true,
            created_at: 1,
            updated_at: 1,
            ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
        },
    )
    .await
    .unwrap();
}

fn metadata(name: &str) -> PromotionMetadata {
    PromotionMetadata::try_new(name, Some("operator note".to_string())).unwrap()
}

fn create_input(
    id: i64,
    target: PromotionTarget,
    starts_at: i64,
    ends_at: Option<i64>,
) -> CreatePromotionInput {
    CreatePromotionInput {
        promotion_id: id,
        metadata: metadata(&format!("Promotion {id}")),
        target,
        multiplier: PromotionMultiplier::from_ppm(800_000).unwrap(),
        starts_at: Some(starts_at),
        ends_at,
    }
}

#[tokio::test]
async fn lifecycle_derives_all_phases_and_rejects_stale_or_illegal_actions() {
    let database = database("promotion-lifecycle.sqlite").await;
    let runtime = database.runtime();
    let target = PromotionTarget::provider(101).unwrap();

    let receipt =
        PromotionRepository::create_at(&runtime, create_input(1_001, target, 200, Some(300)), 100)
            .await
            .unwrap();
    assert_eq!(receipt.revision, 0);
    let future = PromotionRepository::get(&runtime, 1_001)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(future.phase_at(199).unwrap(), PromotionPhase::Future);
    assert_eq!(future.phase_at(200).unwrap(), PromotionPhase::Current);
    assert_eq!(future.phase_at(300).unwrap(), PromotionPhase::Historical);

    let updated = PromotionRepository::update_at(
        &runtime,
        UpdatePromotionInput {
            promotion_id: 1_001,
            expected_revision: 0,
            metadata: metadata("Updated"),
            multiplier: PromotionMultiplier::from_ppm(700_000).unwrap(),
            starts_at: 250,
            ends_at: Some(350),
        },
        150,
    )
    .await
    .unwrap();
    assert_eq!(updated.revision, 1);
    assert!(matches!(
        PromotionRepository::update_at(
            &runtime,
            UpdatePromotionInput {
                promotion_id: 1_001,
                expected_revision: 0,
                metadata: metadata("Stale"),
                multiplier: PromotionMultiplier::from_ppm(600_000).unwrap(),
                starts_at: 260,
                ends_at: Some(360),
            },
            160,
        )
        .await,
        Err(PromotionRepositoryError::RevisionConflict { .. })
    ));

    let cancelled = PromotionRepository::cancel_at(
        &runtime,
        PromotionLifecycleInput {
            promotion_id: 1_001,
            expected_revision: 1,
        },
        200,
    )
    .await
    .unwrap();
    assert_eq!(cancelled.revision, 2);
    let cancelled = PromotionRepository::get(&runtime, 1_001)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(cancelled.cancelled_at, Some(200));
    assert_eq!(cancelled.phase_at(300).unwrap(), PromotionPhase::Cancelled);
    assert!(matches!(
        PromotionRepository::terminate_at(
            &runtime,
            PromotionLifecycleInput {
                promotion_id: 1_001,
                expected_revision: 2,
            },
            300,
        )
        .await,
        Err(PromotionRepositoryError::StateConflict { .. })
    ));

    PromotionRepository::create_at(&runtime, create_input(1_002, target, 100, Some(400)), 100)
        .await
        .unwrap();
    let terminated = PromotionRepository::terminate_at(
        &runtime,
        PromotionLifecycleInput {
            promotion_id: 1_002,
            expected_revision: 0,
        },
        250,
    )
    .await
    .unwrap();
    assert_eq!(terminated.revision, 1);
    let terminated = PromotionRepository::get(&runtime, 1_002)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(terminated.ends_at, Some(250));
    assert_eq!(terminated.terminated_at, Some(250));
    assert_eq!(terminated.phase_at(249).unwrap(), PromotionPhase::Current);
    assert_eq!(
        terminated.phase_at(250).unwrap(),
        PromotionPhase::Historical
    );
    assert!(matches!(
        PromotionRepository::update_at(
            &runtime,
            UpdatePromotionInput {
                promotion_id: 1_002,
                expected_revision: 1,
                metadata: metadata("Historical"),
                multiplier: PromotionMultiplier::from_ppm(500_000).unwrap(),
                starts_at: 300,
                ends_at: Some(350),
            },
            300,
        )
        .await,
        Err(PromotionRepositoryError::StateConflict { .. })
    ));
}

#[tokio::test]
async fn overlap_is_half_open_and_target_scoped() {
    let database = database("promotion-overlap.sqlite").await;
    let runtime = database.runtime();
    let provider = PromotionTarget::provider(101).unwrap();
    let model = PromotionTarget::model(201).unwrap();
    PromotionRepository::create_at(&runtime, create_input(2_001, provider, 200, Some(300)), 100)
        .await
        .unwrap();
    PromotionRepository::create_at(&runtime, create_input(2_002, provider, 300, Some(400)), 100)
        .await
        .expect("adjacent half-open intervals must be accepted");
    PromotionRepository::create_at(&runtime, create_input(2_003, model, 250, Some(350)), 100)
        .await
        .expect("Provider and Model targets have independent timelines");
    assert!(matches!(
        PromotionRepository::create_at(
            &runtime,
            create_input(2_004, provider, 299, Some(301)),
            100,
        )
        .await,
        Err(PromotionRepositoryError::TimelineConflict { .. })
    ));
    assert!(matches!(
            PromotionRepository::create_at(
                &runtime,
                create_input(2_005, provider, 99, Some(150)),
                100,
            )
            .await,
            Err(PromotionRepositoryError::BackdatedStart)
        ));
}

#[tokio::test]
async fn target_lock_linearizes_double_create_and_update_vs_create() {
    let database = database("promotion-concurrency.sqlite").await;
    let runtime = database.runtime();
    let target = PromotionTarget::provider(101).unwrap();

    let (left, right) = tokio::join!(
        PromotionRepository::create_at(&runtime, create_input(3_001, target, 200, Some(400)), 100,),
        PromotionRepository::create_at(&runtime, create_input(3_002, target, 200, Some(400)), 100,),
    );
    assert_eq!(usize::from(left.is_ok()) + usize::from(right.is_ok()), 1);
    assert!(left.is_ok() || matches!(left, Err(PromotionRepositoryError::TimelineConflict { .. })));
    assert!(
        right.is_ok()
            || matches!(
                right,
                Err(PromotionRepositoryError::TimelineConflict { .. })
            )
    );

    let winner_id = if left.is_ok() { 3_001 } else { 3_002 };
    let other_id = if winner_id == 3_001 { 3_002 } else { 3_001 };
    let (update, create) = tokio::join!(
        PromotionRepository::update_at(
            &runtime,
            UpdatePromotionInput {
                promotion_id: winner_id,
                expected_revision: 0,
                metadata: metadata("Expanded"),
                multiplier: PromotionMultiplier::from_ppm(750_000).unwrap(),
                starts_at: 200,
                ends_at: Some(500),
            },
            100,
        ),
        PromotionRepository::create_at(
            &runtime,
            create_input(other_id, target, 400, Some(600)),
            100,
        ),
    );
    assert_eq!(usize::from(update.is_ok()) + usize::from(create.is_ok()), 1);
    assert!(
        update.is_ok()
            || matches!(
                &update,
                Err(PromotionRepositoryError::TimelineConflict { .. })
            ),
        "unexpected update result: {update:?}"
    );
    assert!(
        create.is_ok()
            || matches!(
                &create,
                Err(PromotionRepositoryError::TimelineConflict { .. })
            ),
        "unexpected create result: {create:?}"
    );
}

#[tokio::test]
async fn cancel_and_terminate_races_preserve_a_non_overlapping_timeline() {
    let database = database("promotion-terminal-races.sqlite").await;
    let runtime = database.runtime();
    let cancel_target = PromotionTarget::provider(101).unwrap();
    PromotionRepository::create_at(
        &runtime,
        create_input(4_001, cancel_target, 200, Some(400)),
        100,
    )
    .await
    .unwrap();
    let (cancel, create) = tokio::join!(
        PromotionRepository::cancel_at(
            &runtime,
            PromotionLifecycleInput {
                promotion_id: 4_001,
                expected_revision: 0,
            },
            150,
        ),
        PromotionRepository::create_at(
            &runtime,
            create_input(4_002, cancel_target, 200, Some(400)),
            150,
        ),
    );
    assert!(cancel.is_ok());
    assert!(
        create.is_ok()
            || matches!(
                create,
                Err(PromotionRepositoryError::TimelineConflict { .. })
            )
    );
    let timeline = PromotionRepository::load_timeline(&runtime, cancel_target)
        .await
        .unwrap();
    assert!(timeline.len() <= 1);

    let terminate_target = PromotionTarget::provider(102).unwrap();
    PromotionRepository::create_at(
        &runtime,
        create_input(4_101, terminate_target, 100, Some(400)),
        100,
    )
    .await
    .unwrap();
    let (terminate, create) = tokio::join!(
        PromotionRepository::terminate_at(
            &runtime,
            PromotionLifecycleInput {
                promotion_id: 4_101,
                expected_revision: 0,
            },
            250,
        ),
        PromotionRepository::create_at(
            &runtime,
            create_input(4_102, terminate_target, 250, Some(500)),
            250,
        ),
    );
    assert!(terminate.is_ok());
    assert!(
        create.is_ok()
            || matches!(
                create,
                Err(PromotionRepositoryError::TimelineConflict { .. })
            )
    );
    let timeline = PromotionRepository::load_timeline(&runtime, terminate_target)
        .await
        .unwrap();
    assert!(timeline.windows(2).all(|pair| {
        pair[0]
            .ends_at
            .is_some_and(|ends_at| ends_at <= pair[1].starts_at)
    }));
}

#[tokio::test]
async fn hundred_promotion_timeline_is_set_based_ordered_and_indexed() {
    let database = database("promotion-hundred-timeline.sqlite").await;
    let runtime = database.runtime();
    let target = PromotionTarget::provider(101).unwrap();
    for offset in 0..100_i64 {
        let starts_at = 1_000 + offset * 10;
        PromotionRepository::create_at(
            &runtime,
            create_input(6_000 + offset, target, starts_at, Some(starts_at + 10)),
            100,
        )
        .await
        .unwrap();
    }

    let timeline = PromotionRepository::load_timeline(&runtime, target)
        .await
        .unwrap();
    assert_eq!(timeline.len(), 100);
    assert_eq!(timeline.first().unwrap().id, 6_000);
    assert_eq!(timeline.last().unwrap().id, 6_099);
    assert_eq!(PROMOTION_TIMELINE_QUERY_COUNT, 1);

    let page = PromotionRepository::list(
        &runtime,
        PromotionListFilter {
            target: Some(target),
            limit: 100,
            ..PromotionListFilter::default()
        },
        100,
    )
    .await
    .unwrap();
    assert_eq!(page.total, 100);
    assert_eq!(page.items.len(), 100);
    assert_eq!(PROMOTION_LIST_QUERY_COUNT, 1);

    let timeline_plan = database.sqlite_query_plan(
        "SELECT id FROM promotion
             WHERE cancelled_at IS NULL AND scope = 'PROVIDER' AND provider_id = 101
             ORDER BY starts_at ASC, id ASC",
    );
    assert!(
        timeline_plan
            .iter()
            .any(|step| step.contains("idx_promotion_provider_timeline")),
        "Promotion timeline query missed its covering index: {timeline_plan:?}"
    );
    let list_plan = database
        .sqlite_query_plan("SELECT id FROM promotion ORDER BY updated_at DESC, id DESC LIMIT 100");
    assert!(
        list_plan
            .iter()
            .any(|step| step.contains("idx_promotion_list")),
        "Promotion list query missed its ordering index: {list_plan:?}"
    );
}

#[tokio::test]
async fn deleted_targets_retain_history_but_reject_new_writes() {
    let database = database("promotion-deleted-target.sqlite").await;
    let runtime = database.runtime();
    let target = PromotionTarget::model(201).unwrap();
    PromotionRepository::create_at(&runtime, create_input(5_001, target, 200, Some(300)), 100)
        .await
        .unwrap();
    database
        .execute_sqlite_batch("UPDATE model SET deleted_at = 150 WHERE id = 201;")
        .await
        .unwrap();
    assert!(
        PromotionRepository::get(&runtime, 5_001)
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(
        PromotionRepository::load_timeline(&runtime, target)
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(matches!(
        PromotionRepository::create_at(&runtime, create_input(5_002, target, 300, Some(400)), 150,)
            .await,
        Err(PromotionRepositoryError::NotFound(
            PromotionMissingTarget::Model(201)
        ))
    ));
    database
        .execute_sqlite_batch("UPDATE provider SET deleted_at = 160 WHERE id = 101;")
        .await
        .unwrap();
    assert!(matches!(
        PromotionRepository::create_at(
            &runtime,
            create_input(5_003, PromotionTarget::model(202).unwrap(), 300, Some(400),),
            160,
        )
        .await,
        Err(PromotionRepositoryError::NotFound(
            PromotionMissingTarget::Model(202)
        ))
    ));
}

#[tokio::test]
#[ignore = "requires the destructive dedicated R7.4 PostgreSQL 17 database"]
async fn r7_4_promotion_postgres_external() {
    let database_url = std::env::var(POSTGRES_URL_ENV).unwrap_or_else(|_| {
        panic!("{POSTGRES_URL_ENV} must point to the dedicated R7.4 PostgreSQL 17 database")
    });
    let version = TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        POSTGRES_DATABASE,
        POSTGRES_USER,
    );
    assert!(version.starts_with("170"));
    let database = TestDatabase::new_postgres(&database_url).await;
    seed_portable_provider(&database, 96_001).await;
    let runtime = database.runtime();
    let target = PromotionTarget::provider(96_001).unwrap();

    let (left, right) = tokio::join!(
        PromotionRepository::create_at(&runtime, create_input(96_101, target, 200, Some(400)), 100,),
        PromotionRepository::create_at(&runtime, create_input(96_102, target, 200, Some(400)), 100,),
    );
    let left_ok = left.is_ok();
    let right_ok = right.is_ok();
    assert_eq!(usize::from(left_ok) + usize::from(right_ok), 1);
    assert!(left_ok || matches!(left, Err(PromotionRepositoryError::TimelineConflict { .. })));
    assert!(
        right_ok
            || matches!(
                right,
                Err(PromotionRepositoryError::TimelineConflict { .. })
            )
    );
    let winner_id = if left_ok { 96_101 } else { 96_102 };
    let other_id = if winner_id == 96_101 { 96_102 } else { 96_101 };

    let (update, create) = tokio::join!(
        PromotionRepository::update_at(
            &runtime,
            UpdatePromotionInput {
                promotion_id: winner_id,
                expected_revision: 0,
                metadata: metadata("PostgreSQL expanded"),
                multiplier: PromotionMultiplier::from_ppm(700_000).unwrap(),
                starts_at: 200,
                ends_at: Some(500),
            },
            100,
        ),
        PromotionRepository::create_at(
            &runtime,
            create_input(other_id, target, 400, Some(600)),
            100,
        ),
    );
    let update_ok = update.is_ok();
    let create_ok = create.is_ok();
    assert_eq!(usize::from(update_ok) + usize::from(create_ok), 1);
    assert!(
        update_ok
            || matches!(
                update,
                Err(PromotionRepositoryError::TimelineConflict { .. })
            )
    );
    assert!(
        create_ok
            || matches!(
                create,
                Err(PromotionRepositoryError::TimelineConflict { .. })
            )
    );

    seed_portable_provider(&database, 96_002).await;
    let terminal_target = PromotionTarget::provider(96_002).unwrap();
    PromotionRepository::create_at(
        &runtime,
        create_input(96_103, terminal_target, 200, Some(400)),
        100,
    )
    .await
    .unwrap();
    PromotionRepository::cancel_at(
        &runtime,
        PromotionLifecycleInput {
            promotion_id: 96_103,
            expected_revision: 0,
        },
        150,
    )
    .await
    .unwrap();
    PromotionRepository::create_at(
        &runtime,
        create_input(96_104, terminal_target, 150, Some(300)),
        150,
    )
    .await
    .unwrap();
    let (terminate, create) = tokio::join!(
        PromotionRepository::terminate_at(
            &runtime,
            PromotionLifecycleInput {
                promotion_id: 96_104,
                expected_revision: 0,
            },
            250,
        ),
        PromotionRepository::create_at(
            &runtime,
            create_input(96_105, terminal_target, 250, Some(350)),
            250,
        ),
    );
    assert!(terminate.is_ok());
    assert!(
        create.is_ok()
            || matches!(
                create,
                Err(PromotionRepositoryError::TimelineConflict { .. })
            )
    );
    let timeline = PromotionRepository::load_timeline(&runtime, terminal_target)
        .await
        .unwrap();
    assert!(timeline.windows(2).all(|pair| {
        pair[0]
            .ends_at
            .is_some_and(|ends_at| ends_at <= pair[1].starts_at)
    }));
}
