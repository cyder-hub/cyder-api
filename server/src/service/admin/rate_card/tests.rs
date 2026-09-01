use super::*;
use {
    crate::service::{cache::repository::FailingCacheRepository, catalog::CatalogService},
    cyder_database::{
        TestDatabase,
        provider::{NewProvider, NewUpstreamSource},
    },
    cyder_domain::cost::rate_card::{PriceBandCandidate, PriceItemCandidate},
    cyder_domain::enums::{ProviderApiKeyMode, UpstreamProfileType},
    cyder_domain::usage::UsageMeter,
};

const POSTGRES_URL_ENV: &str = "CYDER_TEST_POSTGRES_URL";
const POSTGRES_DATABASE: &str = "cyder_r73_migration_test";
const POSTGRES_USER: &str = "postgres";

fn config(effective_from: Option<i64>, amount_picos: i64) -> RateCardConfigCandidate {
    RateCardConfigCandidate {
        effective_from,
        base: Some(PriceBandCandidate {
            min_total_input_tokens: 0,
            items: vec![PriceItemCandidate {
                meter: UsageMeter::TokenUncachedInput,
                amount_picos,
                pricing_quantity: 1_000,
                charge_trigger: None,
            }],
        }),
        tiers: vec![],
        tou_windows: vec![],
    }
}

async fn service(
    database: &TestDatabase,
) -> (
    Arc<CatalogService>,
    Arc<AdminMutationRunner>,
    RateCardAdminService,
) {
    let catalog = Arc::new(CatalogService::new(database.runtime(), true).await);
    let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
    let service = RateCardAdminService::new(Arc::clone(&runner));
    (catalog, runner, service)
}

async fn seed_summary_binding(database: &TestDatabase, rate_card_id: i64) -> i64 {
    let runtime = database.runtime();
    let provider_id = crate::service::id_generator::generate_id();
    cyder_database::provider::ProviderRepository::create(
        &runtime,
        &NewProvider {
            id: provider_id,
            provider_key: format!("rate-card-summary-{provider_id}"),
            name: "Rate Card summary".to_string(),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            provider_api_key_mode: ProviderApiKeyMode::Queue,
        },
        &NewUpstreamSource {
            id: crate::service::id_generator::generate_id(),
            provider_id,
            profile_type: UpstreamProfileType::Openai,
            base_url: "https://rate-card-summary.example/v1".to_string(),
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
    let model = cyder_database::model::ModelRepository::create(
        &runtime,
        provider_id,
        "rate-card-summary",
        None,
        ModelKind::Chat,
        cyder_domain::enums::BillingMode::Metered,
        true,
    )
    .await
    .unwrap();
    let model_id = model.id;
    database
        .insert_model_rate_card_binding_fixture(model_id, rate_card_id)
        .await;
    model_id
}

async fn assert_admin_rate_card_core_contract(database: &TestDatabase) {
    let (catalog, runner, service) = service(database).await;
    assert!(matches!(
        service
            .create(CreateRateCardCommand {
                name: "   ".to_string(),
                description: None,
                model_kind: ModelKind::Chat,
                currency_code: "USD".to_string(),
            })
            .await,
        Err(RateCardAdminError::Validation(_))
    ));
    assert!(matches!(
        service
            .create(CreateRateCardCommand {
                name: "Invalid currency".to_string(),
                description: None,
                model_kind: ModelKind::Chat,
                currency_code: "ZZZ".to_string(),
            })
            .await,
        Err(RateCardAdminError::InvalidCurrency)
    ));
    assert!(matches!(
        service.detail(i64::MAX).await,
        Err(RateCardAdminError::NotFound { .. })
    ));
    assert!(matches!(
        service
            .archive(RateCardCardLifecycleCommand {
                rate_card_id: i64::MAX,
                expected_card_revision: 0,
            })
            .await,
        Err(RateCardAdminError::Lifecycle(
            RateCardLifecycleError::NotFound(_)
        ))
    ));

    let created = service
        .create(CreateRateCardCommand {
            name: "Admin Rate".to_string(),
            description: Some("operator description".to_string()),
            model_kind: ModelKind::Chat,
            currency_code: "usd".to_string(),
        })
        .await
        .unwrap();
    let card_id = created.summary.id;
    let version_1_id = created.summary.draft.as_ref().unwrap().id;
    assert_eq!(created.summary.currency_code, "USD");
    assert_eq!(created.summary.binding_count, 0);
    assert_eq!(
        created.summary.warnings,
        vec![
            RateCardWarning::NoCurrentVersion,
            RateCardWarning::DraftPresent,
            RateCardWarning::ReloadOnRevisionConflict,
        ]
    );
    assert_eq!(created.versions[0].summary.phase, VersionPhase::Draft);
    assert!(matches!(
        service
            .replace_draft(ReplaceRateCardDraftCommand {
                rate_card_id: card_id,
                expected_draft_revision: 0,
                config: config(None, -1),
            })
            .await,
        Err(RateCardAdminError::Lifecycle(
            RateCardLifecycleError::Validation(_)
        ))
    ));
    assert!(matches!(
        service
            .archive(RateCardCardLifecycleCommand {
                rate_card_id: card_id,
                expected_card_revision: 0,
            })
            .await,
        Err(RateCardAdminError::Lifecycle(
            RateCardLifecycleError::StateConflict { .. }
        ))
    ));

    assert!(matches!(
        service
            .create(CreateRateCardCommand {
                name: " admin rate ".to_string(),
                description: None,
                model_kind: ModelKind::Chat,
                currency_code: "USD".to_string(),
            })
            .await,
        Err(RateCardAdminError::Lifecycle(
            RateCardLifecycleError::NameConflict
        ))
    ));
    assert!(matches!(
        service
            .update_metadata(UpdateRateCardMetadataCommand {
                rate_card_id: card_id,
                expected_card_revision: 9,
                name: "stale".to_string(),
                description: None,
            })
            .await,
        Err(RateCardAdminError::Lifecycle(
            RateCardLifecycleError::RateCardRevisionConflict { .. }
        ))
    ));
    let updated = service
        .update_metadata(UpdateRateCardMetadataCommand {
            rate_card_id: card_id,
            expected_card_revision: 0,
            name: "Admin Rate Updated".to_string(),
            description: None,
        })
        .await
        .unwrap();
    assert_eq!(updated.summary.revision, 1);

    let replaced = service
        .replace_draft(ReplaceRateCardDraftCommand {
            rate_card_id: card_id,
            expected_draft_revision: 0,
            config: config(None, 10),
        })
        .await
        .unwrap();
    assert_eq!(replaced.summary.draft.as_ref().unwrap().revision, 1);
    assert!(matches!(
        service.load_preview_snapshot(version_1_id, None, 100).await,
        Err(RateCardAdminError::DraftRevisionRequired)
    ));
    assert!(matches!(
        service
            .load_preview_snapshot(version_1_id, Some(0), 100)
            .await,
        Err(RateCardAdminError::Lifecycle(
            RateCardLifecycleError::RateCardRevisionConflict { .. }
        ))
    ));
    let draft_preview = service
        .load_preview_snapshot(version_1_id, Some(1), 100)
        .await
        .unwrap();
    assert_eq!(draft_preview.version_state, VersionState::Draft);
    assert_eq!(draft_preview.snapshot.effective_from(), 100);

    let published = service
        .publish_draft(RateCardDraftLifecycleCommand {
            rate_card_id: card_id,
            expected_card_revision: 1,
            expected_draft_revision: 1,
        })
        .await
        .unwrap();
    assert_eq!(published.summary.revision, 2);
    assert_eq!(
        published.summary.current_version.as_ref().unwrap().id,
        version_1_id
    );
    assert!(published.summary.draft.is_none());
    assert!(matches!(
        service
            .load_preview_snapshot(version_1_id, Some(2), 100)
            .await,
        Err(RateCardAdminError::UnexpectedDraftRevision)
    ));
    assert_eq!(
        service
            .load_preview_snapshot(version_1_id, None, 100)
            .await
            .unwrap()
            .version_state,
        VersionState::Published
    );
    assert!(matches!(
        service
            .cancel_future_version(CancelRateCardVersionCommand {
                rate_card_id: card_id,
                version_id: version_1_id,
                expected_card_revision: 2,
            })
            .await,
        Err(RateCardAdminError::Lifecycle(
            RateCardLifecycleError::StateConflict { .. }
        ))
    ));

    let created_draft = service
        .create_draft(CreateRateCardDraftCommand {
            rate_card_id: card_id,
            source_version_id: version_1_id,
            expected_card_revision: 2,
        })
        .await
        .unwrap();
    let version_2_id = created_draft.summary.draft.as_ref().unwrap().id;
    let future_at = Utc::now().timestamp_millis() + 60_000;
    service
        .replace_draft(ReplaceRateCardDraftCommand {
            rate_card_id: card_id,
            expected_draft_revision: 0,
            config: config(Some(future_at), 20),
        })
        .await
        .unwrap();
    let future = service
        .publish_draft(RateCardDraftLifecycleCommand {
            rate_card_id: card_id,
            expected_card_revision: 3,
            expected_draft_revision: 1,
        })
        .await
        .unwrap();
    assert_eq!(future.summary.revision, 4);
    assert_eq!(
        future.summary.current_version.as_ref().unwrap().id,
        version_1_id
    );
    assert_eq!(
        future.summary.next_future_version.as_ref().unwrap().id,
        version_2_id
    );
    assert_eq!(
        catalog
            .get_rate_card_timeline(card_id)
            .await
            .unwrap()
            .unwrap()
            .versions
            .len(),
        2,
        "publish must invalidate and rebuild the cached timeline"
    );
    let bound_model_id = seed_summary_binding(database, card_id).await;
    let bound_detail = service.detail(card_id).await.unwrap();
    assert_eq!(bound_detail.summary.binding_count, 1);
    assert_eq!(bound_detail.bindings[0].model_id, bound_model_id);
    let page = service
        .list_at(
            RateCardListFilter {
                name: Some("admin rate updated".to_string()),
                limit: 20,
                ..RateCardListFilter::default()
            },
            Utc::now().timestamp_millis(),
        )
        .await
        .unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].binding_count, 1);
    assert_eq!(
        page.items[0].current_version.as_ref().unwrap().id,
        version_1_id
    );
    assert_eq!(
        page.items[0].next_future_version.as_ref().unwrap().id,
        version_2_id
    );

    let cancelled = service
        .cancel_future_version(CancelRateCardVersionCommand {
            rate_card_id: card_id,
            version_id: version_2_id,
            expected_card_revision: 4,
        })
        .await
        .unwrap();
    assert_eq!(cancelled.summary.revision, 5);
    assert!(cancelled.summary.next_future_version.is_none());
    assert_eq!(
        service
            .load_preview_snapshot(version_2_id, None, 100)
            .await
            .unwrap()
            .version_state,
        VersionState::Cancelled
    );
    assert_eq!(
        catalog
            .get_rate_card_timeline(card_id)
            .await
            .unwrap()
            .unwrap()
            .versions
            .len(),
        1,
        "cancel must invalidate both timeline and immutable snapshot entries"
    );

    let source_with_draft = service
        .create_draft(CreateRateCardDraftCommand {
            rate_card_id: card_id,
            source_version_id: version_2_id,
            expected_card_revision: 5,
        })
        .await
        .unwrap();
    let version_3_id = source_with_draft.summary.draft.as_ref().unwrap().id;
    let copied = service
        .copy_version(CopyRateCardVersionCommand {
            source_version_id: version_3_id,
            expected_source_draft_revision: Some(0),
            name: "Copied Rate".to_string(),
            description: Some("must not appear in event fields".to_string()),
        })
        .await
        .unwrap();
    let copied_card_id = copied.summary.id;
    assert_eq!(copied.summary.currency_code, "USD");
    assert_eq!(copied.summary.revision, 0);
    assert_eq!(copied.summary.draft.as_ref().unwrap().effective_from, None);
    assert_eq!(copied.versions.len(), 1);
    assert!(copied.bindings.is_empty());

    let discarded = service
        .discard_draft(RateCardDraftLifecycleCommand {
            rate_card_id: card_id,
            expected_card_revision: 6,
            expected_draft_revision: 0,
        })
        .await
        .unwrap();
    assert_eq!(discarded.summary.revision, 7);
    assert!(discarded.summary.draft.is_none());
    let archived = service
        .archive(RateCardCardLifecycleCommand {
            rate_card_id: card_id,
            expected_card_revision: 7,
        })
        .await
        .unwrap();
    assert_eq!(archived.summary.state, CardState::Archived);
    assert!(
        archived
            .summary
            .warnings
            .contains(&RateCardWarning::Archived)
    );
    assert_eq!(
        catalog
            .get_rate_card_timeline(card_id)
            .await
            .unwrap()
            .unwrap()
            .state,
        "ARCHIVED"
    );
    let restored = service
        .restore(RateCardCardLifecycleCommand {
            rate_card_id: card_id,
            expected_card_revision: 8,
        })
        .await
        .unwrap();
    assert_eq!(restored.summary.state, CardState::Active);
    assert_eq!(restored.summary.revision, 9);

    service
        .delete(RateCardCardLifecycleCommand {
            rate_card_id: copied_card_id,
            expected_card_revision: 0,
        })
        .await
        .unwrap();
    assert!(matches!(
        service.detail(copied_card_id).await,
        Err(RateCardAdminError::NotFound { .. })
    ));
    assert!(matches!(
        service
            .delete(RateCardCardLifecycleCommand {
                rate_card_id: card_id,
                expected_card_revision: 9,
            })
            .await,
        Err(RateCardAdminError::Lifecycle(
            RateCardLifecycleError::StateConflict { .. }
        ))
    ));

    let events = runner.drain_mutation_events();
    assert!(
        events
            .iter()
            .any(|event| event.event_name() == "manager.rate_card_version_published")
    );
    assert!(
        events
            .iter()
            .any(|event| event.event_name() == "manager.rate_card_version_cancelled")
    );
    for field in events.iter().flat_map(|event| event.fields()) {
        assert!(!matches!(
            field.key(),
            "description" | "config" | "items" | "amount_picos" | "pricing_quantity"
        ));
    }
}

#[tokio::test]
async fn admin_rate_card_lifecycle_and_query_contract_is_complete_on_sqlite() {
    let database = TestDatabase::new_sqlite_default("admin-rate-card.sqlite").await;
    assert_admin_rate_card_core_contract(&database).await;
}

#[tokio::test]
async fn admin_rate_card_summary_derives_future_only_and_historical_phases() {
    let database = TestDatabase::new_sqlite_default("admin-rate-card-phases.sqlite").await;
    let (_catalog, _runner, service) = service(&database).await;

    let future_card = service
        .create(CreateRateCardCommand {
            name: "Future only".to_string(),
            description: None,
            model_kind: ModelKind::Chat,
            currency_code: "USD".to_string(),
        })
        .await
        .unwrap();
    let future_card_id = future_card.summary.id;
    let future_version_id = future_card.summary.draft.as_ref().unwrap().id;
    service
        .replace_draft(ReplaceRateCardDraftCommand {
            rate_card_id: future_card_id,
            expected_draft_revision: 0,
            config: config(Some(Utc::now().timestamp_millis() + 60_000), 10),
        })
        .await
        .unwrap();
    let future = service
        .publish_draft(RateCardDraftLifecycleCommand {
            rate_card_id: future_card_id,
            expected_card_revision: 0,
            expected_draft_revision: 1,
        })
        .await
        .unwrap();
    assert!(future.summary.current_version.is_none());
    assert_eq!(
        future.summary.next_future_version.as_ref().unwrap().id,
        future_version_id
    );
    assert!(
        future
            .summary
            .warnings
            .contains(&RateCardWarning::NoCurrentVersion)
    );
    assert!(
        future
            .summary
            .warnings
            .contains(&RateCardWarning::FutureOnly)
    );

    let history_card = service
        .create(CreateRateCardCommand {
            name: "Historical phases".to_string(),
            description: None,
            model_kind: ModelKind::Chat,
            currency_code: "USD".to_string(),
        })
        .await
        .unwrap();
    let history_card_id = history_card.summary.id;
    let version_1_id = history_card.summary.draft.as_ref().unwrap().id;
    service
        .replace_draft(ReplaceRateCardDraftCommand {
            rate_card_id: history_card_id,
            expected_draft_revision: 0,
            config: config(None, 10),
        })
        .await
        .unwrap();
    service
        .publish_draft(RateCardDraftLifecycleCommand {
            rate_card_id: history_card_id,
            expected_card_revision: 0,
            expected_draft_revision: 1,
        })
        .await
        .unwrap();
    let draft_2 = service
        .create_draft(CreateRateCardDraftCommand {
            rate_card_id: history_card_id,
            source_version_id: version_1_id,
            expected_card_revision: 1,
        })
        .await
        .unwrap();
    let version_2_id = draft_2.summary.draft.as_ref().unwrap().id;
    service
        .replace_draft(ReplaceRateCardDraftCommand {
            rate_card_id: history_card_id,
            expected_draft_revision: 0,
            config: config(None, 20),
        })
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    let history = service
        .publish_draft(RateCardDraftLifecycleCommand {
            rate_card_id: history_card_id,
            expected_card_revision: 2,
            expected_draft_revision: 1,
        })
        .await
        .unwrap();
    assert_eq!(
        history.summary.current_version.as_ref().unwrap().id,
        version_2_id
    );
    assert_eq!(
        history
            .versions
            .iter()
            .find(|version| version.summary.id == version_1_id)
            .unwrap()
            .summary
            .phase,
        VersionPhase::Historical
    );
}

#[tokio::test]
async fn admin_rate_card_database_failure_rolls_back_and_is_typed() {
    let database = TestDatabase::new_sqlite_default("admin-rate-card-db-failure.sqlite").await;
    let (_catalog, _runner, service) = service(&database).await;
    let created = service
        .create(CreateRateCardCommand {
            name: "Database failure".to_string(),
            description: None,
            model_kind: ModelKind::Chat,
            currency_code: "USD".to_string(),
        })
        .await
        .unwrap();
    let card_id = created.summary.id;
    database
        .execute_sqlite_batch(format!(
            "CREATE TRIGGER fail_rate_card_admin_update
                 BEFORE UPDATE ON rate_card
                 WHEN OLD.id = {card_id}
                 BEGIN
                    SELECT RAISE(ABORT, 'injected Rate Card admin database failure');
                 END;"
        ))
        .await
        .unwrap();

    assert!(matches!(
        service
            .update_metadata(UpdateRateCardMetadataCommand {
                rate_card_id: card_id,
                expected_card_revision: 0,
                name: "must roll back".to_string(),
                description: None,
            })
            .await,
        Err(RateCardAdminError::Lifecycle(
            RateCardLifecycleError::Database { .. }
        ))
    ));
    let unchanged = service.detail(card_id).await.unwrap();
    assert_eq!(unchanged.summary.name, "Database failure");
    assert_eq!(unchanged.summary.revision, 0);
}

#[tokio::test]
async fn admin_rate_card_invalidation_failure_is_post_commit_and_emitted_event() {
    let database = TestDatabase::new_sqlite_default("admin-rate-card-cache-failure.sqlite").await;
    let mut catalog = CatalogService::new(database.runtime(), true).await;
    catalog.set_rate_card_timeline_cache_for_test(Arc::new(FailingCacheRepository));
    let catalog = Arc::new(catalog);
    let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
    let service = RateCardAdminService::new(Arc::clone(&runner));

    let created = service
        .create(CreateRateCardCommand {
            name: "Cache failure".to_string(),
            description: None,
            model_kind: ModelKind::Chat,
            currency_code: "USD".to_string(),
        })
        .await
        .expect("post-commit invalidation failure must not roll back the card");
    assert!(
        RateCardRepository::load(&database.runtime(), created.summary.id)
            .await
            .unwrap()
            .is_some()
    );
    let events = runner.drain_mutation_events();
    let event = events
        .iter()
        .find(|event| event.event_name() == "manager.rate_card_created")
        .expect("committed Rate Card should emit a mutation event");
    assert!(event.fields().iter().any(|field| {
        field.key() == "rate_card_id" && field.value() == created.summary.id.to_string()
    }));
    for forbidden in ["name", "description", "error", "message"] {
        assert!(event.fields().iter().all(|field| field.key() != forbidden));
    }
}

#[tokio::test]
#[ignore = "requires the destructive dedicated R7.3 PostgreSQL 17 database"]
async fn admin_rate_card_postgres_matches_sqlite_service_contract() {
    let database_url = std::env::var(POSTGRES_URL_ENV).unwrap_or_else(|_| {
        panic!("{POSTGRES_URL_ENV} must point to the dedicated R7.3 PostgreSQL 17 database")
    });
    let version = TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        POSTGRES_DATABASE,
        POSTGRES_USER,
    );
    assert!(version.starts_with("170"));
    let database = TestDatabase::new_postgres(&database_url).await;
    assert_admin_rate_card_core_contract(&database).await;
}
