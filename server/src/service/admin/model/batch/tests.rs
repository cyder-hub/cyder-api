use super::*;
use crate::service::app_state::AppState;
use cyder_database::TestDatabase;
use serde_json::json;

fn state_request(ids: &[(i64, i64)], patch: serde_json::Value) -> BatchRequest {
    serde_json::from_value(json!({"kind":"MODEL_STATE","targets":ids.iter().map(|(id,revision)|json!({"model_id":id,"expected_revision":revision})).collect::<Vec<_>>(),"patch":patch})).unwrap()
}
fn accounting(
    id: i64,
    model_revision: i64,
    profile_revision: i64,
    scene: &str,
    patch: serde_json::Value,
) -> BatchRequest {
    serde_json::from_value(json!({"kind":"ACCOUNTING","targets":[{"model_id":id,"expected_revision":model_revision,"expected_profile_revision":profile_revision}],"scene":scene,"patch":patch})).unwrap()
}
async fn fixture(name: &str) -> (TestDatabase, Arc<AppState>, Vec<i64>) {
    let (db, state, provider) =
        crate::service::admin::model::import_models::tests::fixture(name).await;
    let response = state
        .admin()
        .model
        .import_models(
            provider,
            crate::service::admin::model::import_models::ImportModelsRequest {
                expected_provider_revision: 0,
                upstream_ids: vec!["First".into(), "Second".into()],
            },
        )
        .await
        .unwrap();
    (
        db,
        state,
        response
            .results
            .into_iter()
            .map(|result| result.model_id.unwrap())
            .collect(),
    )
}
async fn close(db: &TestDatabase, state: &AppState) {
    state.evidence_writer().close_and_drain().await;
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn preview_is_readonly_and_apply_preserves_unselected_graph_with_noop_and_partial_conflicts()
{
    let (db, state, ids) = fixture("batch-state.sqlite").await;
    let saved = CatalogV2Repository::get_model(state.database(), ids[0])
        .await
        .unwrap();
    let profiles = CatalogV2Repository::list_accounting_profiles(state.database(), Some(ids[0]))
        .await
        .unwrap();
    let request = state_request(
        &[(ids[0], 0), (ids[1], 99), (i64::MAX, 0)],
        json!({"is_enabled":false}),
    );
    let preview = state
        .admin()
        .model
        .preview_batch(request.clone())
        .await
        .unwrap();
    assert_eq!(preview.results[0].status, BatchStatus::Ready);
    assert_eq!(
        preview.results[1].reason,
        Some(BatchReason::ModelRevisionConflict)
    );
    assert_eq!(preview.results[2].reason, Some(BatchReason::ModelNotFound));
    assert_eq!(
        CatalogV2Repository::get_model(state.database(), ids[0])
            .await
            .unwrap(),
        saved
    );
    let applied = state.admin().model.apply_batch(request).await.unwrap();
    assert_eq!(applied.results[0].status, BatchStatus::Applied);
    let new = CatalogV2Repository::get_model(state.database(), ids[0])
        .await
        .unwrap();
    assert_eq!(new.root.revision, 1);
    assert!(!new.current.is_enabled);
    assert!(new.current.direct_access_enabled);
    assert_eq!(new.current.public_name, saved.current.public_name);
    assert_eq!(
        new.current.upstream_model_name,
        saved.current.upstream_model_name
    );
    assert_eq!(new.current.capabilities, saved.current.capabilities);
    assert_eq!(
        new.current.default_image_tool_model_id,
        saved.current.default_image_tool_model_id
    );
    assert_eq!(
        CatalogV2Repository::list_accounting_profiles(state.database(), Some(ids[0]))
            .await
            .unwrap(),
        profiles
    );
    let noop = state
        .admin()
        .model
        .apply_batch(state_request(&[(ids[0], 1)], json!({"is_enabled":false})))
        .await
        .unwrap();
    assert_eq!(noop.results[0].status, BatchStatus::Noop);
    assert_eq!(
        CatalogV2Repository::get_model(state.database(), ids[0])
            .await
            .unwrap(),
        new
    );
    let stale = state
        .admin()
        .model
        .apply_batch(state_request(&[(ids[0], 0)], json!({"is_enabled":true})))
        .await
        .unwrap();
    assert_eq!(
        stale.results[0].reason,
        Some(BatchReason::ModelRevisionConflict)
    );
    close(&db, &state).await;
}

#[tokio::test]
async fn four_accounting_modes_share_single_validation_preserve_binding_and_do_not_change_simulation()
 {
    let (db, catalog) =
        crate::service::price_simulation::tests::fixture("batch-accounting-modes.sqlite").await;
    let service = ModelAdminService::new(Arc::new(AdminMutationRunner::new(catalog.clone())));
    let before = crate::service::price_simulation::simulate_model(
        &catalog,
        &db.runtime(),
        10,
        crate::service::price_simulation::tests::model_request(10),
    )
    .await
    .unwrap();
    assert_eq!(
        before.subtotal_after_adjustment_picos.as_deref(),
        Some("10")
    );
    let mut seen_versions = std::collections::BTreeSet::from([31]);
    let mut revision = 0;
    for mode in AccountingMode::ALL {
        let request = accounting(
            10,
            0,
            revision,
            "CONVERSATION",
            json!({"wallet_debit_enabled":mode.requires_wallet(),"cost_included":mode.includes_cost()}),
        );
        let preview = service.preview_batch(request.clone()).await.unwrap();
        assert_eq!(
            preview.results[0]
                .after
                .as_ref()
                .unwrap()
                .profile
                .as_ref()
                .unwrap()
                .accounting_mode,
            mode
        );
        let applied = service.apply_batch(request).await.unwrap();
        assert_eq!(applied.results[0].status, BatchStatus::Applied);
        revision += 1;
        let profiles = CatalogV2Repository::list_accounting_profiles(&db.runtime(), Some(10))
            .await
            .unwrap();
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].root.revision, revision);
        assert_eq!(profiles[0].root.current_version_id, profiles[0].current.id);
        assert!(seen_versions.insert(profiles[0].current.id));
        assert_eq!(profiles[0].current.rate_card_id, Some(200));
        assert_eq!(profiles[0].current.accounting_mode, mode);
        let mut input = crate::service::price_simulation::tests::model_request(10);
        input.expected_profile_revision = revision;
        let after =
            crate::service::price_simulation::simulate_model(&catalog, &db.runtime(), 10, input)
                .await
                .unwrap();
        let mut before_json = serde_json::to_value(&before).unwrap();
        let mut after_json = serde_json::to_value(&after).unwrap();
        before_json.as_object_mut().unwrap().remove("context");
        after_json.as_object_mut().unwrap().remove("context");
        assert_eq!(after_json, before_json);
    }
    let partial = service
        .apply_batch(accounting(
            10,
            0,
            revision,
            "CONVERSATION",
            json!({"cost_included":false}),
        ))
        .await
        .unwrap();
    assert_eq!(
        partial.results[0]
            .after
            .as_ref()
            .unwrap()
            .profile
            .as_ref()
            .unwrap()
            .accounting_mode,
        AccountingMode::WalletOnly
    );
    revision += 1;
    let old = CatalogV2Repository::list_accounting_profiles(&db.runtime(), Some(10))
        .await
        .unwrap();
    let noop = service
        .apply_batch(accounting(
            10,
            0,
            revision,
            "CONVERSATION",
            json!({"cost_included":false}),
        ))
        .await
        .unwrap();
    assert_eq!(noop.results[0].status, BatchStatus::Noop);
    assert_eq!(
        CatalogV2Repository::list_accounting_profiles(&db.runtime(), Some(10))
            .await
            .unwrap(),
        old
    );
    let stale = service
        .apply_batch(accounting(
            10,
            0,
            0,
            "CONVERSATION",
            json!({"cost_included":true}),
        ))
        .await
        .unwrap();
    assert_eq!(
        stale.results[0].reason,
        Some(BatchReason::ProfileRevisionConflict)
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn missing_card_scene_or_profile_and_changed_model_are_explicit_failures() {
    let (db, state, ids) = fixture("batch-accounting-failures.sqlite").await;
    let service = &state.admin().model;
    let saved = CatalogV2Repository::list_accounting_profiles(state.database(), Some(ids[0]))
        .await
        .unwrap();
    assert!(
        service
            .update_billing_profile(
                ids[0],
                BillingScene::Conversation,
                UpdateBillingProfileInput {
                    expected_revision: 0,
                    draft: ModelAccountingProfileDraft {
                        accounting_mode: AccountingMode::WalletOnly,
                        rate_card_id: None
                    }
                }
            )
            .await
            .is_err()
    );
    let result = service
        .apply_batch(accounting(
            ids[0],
            0,
            0,
            "CONVERSATION",
            json!({"wallet_debit_enabled":true}),
        ))
        .await
        .unwrap();
    assert_eq!(
        result.results[0].reason,
        Some(BatchReason::WalletRequiresRateCard)
    );
    let result = service
        .preview_batch(accounting(
            ids[0],
            0,
            0,
            "IMAGE_GENERATION",
            json!({"cost_included":false}),
        ))
        .await
        .unwrap();
    assert_eq!(
        result.results[0].reason,
        Some(BatchReason::SceneUnsupported)
    );
    assert_eq!(
        CatalogV2Repository::list_accounting_profiles(state.database(), Some(ids[0]))
            .await
            .unwrap(),
        saved
    );
    // Current rejects wallet-without-card storage; valid non-wallet changes remain append-only.
    let now = chrono::Utc::now().timestamp_millis();
    let invalid_id = state.database().id_generator().generate_id();
    assert!(db.execute_batch(format!("INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at) VALUES({invalid_id},{},{},'WALLET_ONLY',NULL,{now})",saved[0].root.id,ids[0])).await.is_err());
    let plan = saved[0]
        .plan_update(
            0,
            state.database().id_generator().generate_id(),
            now,
            ModelAccountingProfileDraft {
                accounting_mode: AccountingMode::ValuationOnly,
                rate_card_id: None,
            },
        )
        .unwrap();
    CatalogV2Repository::commit_accounting_profile(state.database(), plan, now)
        .await
        .unwrap();
    assert!(
        CatalogV2Repository::list_accounting_profiles(state.database(), Some(ids[0]))
            .await
            .unwrap()[0]
            .validate()
            .is_ok()
    );
    let result = service
        .apply_batch(accounting(
            ids[0],
            0,
            1,
            "CONVERSATION",
            json!({"cost_included":true}),
        ))
        .await
        .unwrap();
    assert_eq!(result.results[0].status, BatchStatus::Applied);
    let provider_id = CatalogV2Repository::get_model(state.database(), ids[1])
        .await
        .unwrap()
        .root
        .provider_id;
    db.execute_batch(format!("BEGIN; INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(100,{provider_id},101,'Missing Profile',0,1,1); INSERT INTO model_version_capability(model_version_id,capability) VALUES(101,'CONVERSATION'); INSERT INTO model_version(id,model_id,provider_id,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) VALUES(101,100,{provider_id},'Missing Profile','missing',TRUE,TRUE,1); COMMIT;")).await.unwrap();
    let result = service
        .apply_batch(accounting(
            100,
            0,
            0,
            "CONVERSATION",
            json!({"cost_included":false}),
        ))
        .await
        .unwrap();
    assert_eq!(result.results[0].reason, Some(BatchReason::ProfileMissing));
    service.delete_model(ids[1], 0).await.unwrap();
    let result = service
        .apply_batch(state_request(&[(ids[1], 0)], json!({"is_enabled":false})))
        .await
        .unwrap();
    assert_eq!(result.results[0].reason, Some(BatchReason::ModelNotFound));
    close(&db, &state).await;
}

#[tokio::test]
async fn revalidation_occurs_after_writer_fence_and_manual_changes_invalidate_preview() {
    let (db, state, ids) = fixture("batch-revalidation.sqlite").await;
    let request = state_request(&[(ids[0], 0)], json!({"is_enabled":false}));
    assert_eq!(
        state
            .admin()
            .model
            .preview_batch(request.clone())
            .await
            .unwrap()
            .results[0]
            .status,
        BatchStatus::Ready
    );
    let gate = state
        .admin()
        .model
        .mutation_runner()
        .pause_after_models_fence_for_test();
    let captured = state.clone();
    let caller = tokio::spawn(async move { captured.admin().model.apply_batch(request).await });
    tokio::time::timeout(std::time::Duration::from_secs(2), gate.wait_until_reached())
        .await
        .unwrap();
    db.execute_batch(format!("UPDATE model SET revision=1 WHERE id={};", ids[0]))
        .await
        .unwrap();
    gate.resume();
    let result = caller.await.unwrap().unwrap();
    assert_eq!(
        result.results[0].reason,
        Some(BatchReason::ModelRevisionConflict)
    );
    assert!(
        CatalogV2Repository::get_model(state.database(), ids[0])
            .await
            .unwrap()
            .current
            .is_enabled
    );
    let first = accounting(ids[1], 0, 0, "CONVERSATION", json!({"cost_included":false}));
    let second = first.clone();
    let (a, b) = tokio::join!(
        state.admin().model.apply_batch(first),
        state.admin().model.apply_batch(second)
    );
    let statuses = [a.unwrap().results[0].status, b.unwrap().results[0].status];
    assert!(statuses.contains(&BatchStatus::Applied));
    assert!(statuses.contains(&BatchStatus::Failed));
    close(&db, &state).await;
}

#[tokio::test]
async fn item_transaction_failure_keeps_other_successes_and_cancellation_stops_later_items() {
    let (db, state, ids) = fixture("batch-failure-cancel.sqlite").await;
    db.execute_batch(format!("CREATE TRIGGER batch_fail BEFORE INSERT ON model_version WHEN NEW.model_id={} BEGIN SELECT RAISE(ABORT,'synthetic failure'); END;",ids[0])).await.unwrap();
    let result = state
        .admin()
        .model
        .apply_batch(state_request(
            &[(ids[0], 0), (ids[1], 0)],
            json!({"direct_access_enabled":false}),
        ))
        .await
        .unwrap();
    assert_eq!(result.results[0].reason, Some(BatchReason::Persistence));
    assert_eq!(result.results[1].status, BatchStatus::Applied);
    assert_eq!(
        CatalogV2Repository::get_model(state.database(), ids[0])
            .await
            .unwrap()
            .root
            .revision,
        0
    );
    db.execute_batch("DROP TRIGGER batch_fail;").await.unwrap();
    let gate = state
        .admin()
        .model
        .mutation_runner()
        .pause_after_models_fence_for_test();
    let captured = state.clone();
    let request = state_request(&[(ids[0], 0), (ids[1], 1)], json!({"is_enabled":false}));
    let caller = tokio::spawn(async move { captured.admin().model.apply_batch(request).await });
    tokio::time::timeout(std::time::Duration::from_secs(2), gate.wait_until_reached())
        .await
        .unwrap();
    caller.abort();
    assert!(caller.await.unwrap_err().is_cancelled());
    gate.resume();
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            let first = CatalogV2Repository::get_model(state.database(), ids[0])
                .await
                .unwrap();
            if !first.current.is_enabled
                && state
                    .catalog()
                    .trusted_models_catalog_snapshot()
                    .await
                    .is_ok()
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(
        CatalogV2Repository::get_model(state.database(), ids[1])
            .await
            .unwrap()
            .current
            .is_enabled
    );
    close(&db, &state).await;
}

#[tokio::test]
async fn committed_sync_failure_keeps_exact_profile_receipt_without_retrying_it() {
    use crate::service::{
        cache::{
            repository::{InjectedCacheOperation, SwitchableCacheRepository},
            types::CacheModelsCatalog,
        },
        catalog::CatalogService,
    };
    let (db, state, ids) = fixture("batch-sync.sqlite").await;
    let cache = Arc::new(SwitchableCacheRepository::<CacheModelsCatalog>::new());
    let mut catalog = CatalogService::new(db.runtime(), true).await;
    catalog.set_models_catalog_cache_for_test(cache.clone());
    let catalog = Arc::new(catalog);
    catalog.get_models_catalog().await.unwrap();
    let service = ModelAdminService::new(Arc::new(AdminMutationRunner::new(catalog.clone())));
    cache.fail(InjectedCacheOperation::Set);
    let result = service
        .apply_batch(accounting(
            ids[0],
            0,
            0,
            "CONVERSATION",
            json!({"cost_included":false}),
        ))
        .await
        .unwrap();
    let receipt = &result.results[0];
    assert_eq!(receipt.status, BatchStatus::CommittedSyncFailed);
    assert_eq!(
        receipt
            .after
            .as_ref()
            .unwrap()
            .profile
            .as_ref()
            .unwrap()
            .revision,
        1
    );
    assert_eq!(
        receipt
            .after
            .as_ref()
            .unwrap()
            .profile
            .as_ref()
            .unwrap()
            .accounting_mode,
        AccountingMode::ValuationOnly
    );
    let stored = CatalogV2Repository::list_accounting_profiles(state.database(), Some(ids[0]))
        .await
        .unwrap();
    assert_eq!(stored[0].root.revision, 1);
    cache.fail(InjectedCacheOperation::None);
    catalog.get_models_catalog().await.unwrap();
    let retry = service
        .apply_batch(accounting(
            ids[0],
            0,
            0,
            "CONVERSATION",
            json!({"cost_included":false}),
        ))
        .await
        .unwrap();
    assert_eq!(
        retry.results[0].reason,
        Some(BatchReason::ProfileRevisionConflict)
    );
    assert_eq!(
        CatalogV2Repository::list_accounting_profiles(state.database(), Some(ids[0]))
            .await
            .unwrap(),
        stored
    );
    close(&db, &state).await;
}

#[tokio::test]
async fn preview_survives_write_blocking_and_scene_patch_preserves_other_profile() {
    let (db, state, ids) = fixture("batch-scene-readonly.sqlite").await;
    let original = CatalogV2Repository::get_model(state.database(), ids[0])
        .await
        .unwrap();
    let updated = state
        .admin()
        .model
        .update_model(
            ids[0],
            UpdateModelInput {
                expected_revision: 0,
                draft: CapabilityModelDraft {
                    public_name: original.current.public_name,
                    upstream_model_name: original.current.upstream_model_name,
                    is_enabled: true,
                    direct_access_enabled: true,
                    capabilities: ModelCapabilitySet::from_array([
                        ModelCapability::Conversation,
                        ModelCapability::ImageGeneration,
                    ]),
                    default_image_tool_model_id: None,
                },
            },
        )
        .await
        .unwrap();
    assert_eq!(updated.revision, 1);
    let profiles = CatalogV2Repository::list_accounting_profiles(state.database(), Some(ids[0]))
        .await
        .unwrap();
    assert_eq!(profiles.len(), 2);
    for table in [
        "model",
        "model_version",
        "model_version_capability",
        "model_billing_profile",
        "model_billing_profile_version",
    ] {
        for operation in ["INSERT", "UPDATE", "DELETE"] {
            db.execute_batch(format!("CREATE TRIGGER batch_readonly_{table}_{operation} BEFORE {operation} ON {table} BEGIN SELECT RAISE(ABORT,'preview attempted write'); END;")).await.unwrap();
        }
    }
    let request = accounting(ids[0], 1, 0, "CONVERSATION", json!({"cost_included":false}));
    let preview = state
        .admin()
        .model
        .preview_batch(request.clone())
        .await
        .unwrap();
    assert_eq!(preview.results[0].status, BatchStatus::Ready);
    assert_eq!(
        CatalogV2Repository::list_accounting_profiles(state.database(), Some(ids[0]))
            .await
            .unwrap(),
        profiles
    );
    for table in [
        "model",
        "model_version",
        "model_version_capability",
        "model_billing_profile",
        "model_billing_profile_version",
    ] {
        for operation in ["INSERT", "UPDATE", "DELETE"] {
            db.execute_batch(format!("DROP TRIGGER batch_readonly_{table}_{operation};"))
                .await
                .unwrap();
        }
    }
    let result = state.admin().model.apply_batch(request).await.unwrap();
    assert_eq!(result.results[0].status, BatchStatus::Applied);
    let now = CatalogV2Repository::list_accounting_profiles(state.database(), Some(ids[0]))
        .await
        .unwrap();
    assert_eq!(
        now.iter()
            .find(|profile| profile.root.scene == BillingScene::ImageGeneration),
        profiles
            .iter()
            .find(|profile| profile.root.scene == BillingScene::ImageGeneration)
    );
    let missing = state
        .admin()
        .model
        .preview_batch(accounting(
            ids[1],
            0,
            0,
            "IMAGE_GENERATION",
            json!({"cost_included":false}),
        ))
        .await
        .unwrap();
    assert_eq!(
        missing.results[0].reason,
        Some(BatchReason::SceneUnsupported)
    );
    close(&db, &state).await;
}

#[tokio::test]
async fn selected_batch_records_all_four_results_exact_versions_and_no_child_rows() {
    use super::super::{audit_tests::actor, record_tests::records};
    let (db, state, ids) = fixture("selected-batch-results.sqlite").await;
    db.execute_batch("DROP TRIGGER model_log_fault;")
        .await
        .unwrap();
    let actor = actor(UserOperation::ModelManagement);
    let old = CatalogV2Repository::get_model(state.database(), ids[0])
        .await
        .unwrap();
    let request = state_request(
        &[(ids[0], 0), (ids[1], 99), (i64::MAX, 0)],
        json!({"is_enabled":false}),
    );
    state
        .admin()
        .model
        .preview_batch(request.clone())
        .await
        .unwrap();
    assert!(records(db.database_url()).is_empty());
    state
        .admin()
        .model
        .apply_batch_audited(&actor, request)
        .await
        .unwrap();
    let rows = records(db.database_url());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["kind"], "MODEL_BATCH_UPDATE");
    assert_eq!(rows[0]["result"], "PARTIAL");
    let items = rows[0]["detail"]["content"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(items[0]["outcome"]["outcome"], "APPLIED");
    assert_eq!(items[1]["outcome"]["reason"], "CONFLICT");
    assert_eq!(items[2]["outcome"]["reason"], "NOT_FOUND");
    let saved = CatalogV2Repository::get_model(state.database(), ids[0])
        .await
        .unwrap();
    assert_eq!(
        items[0]["outcome"]["changes"]["versions"][0]["before"],
        old.current.id.to_string()
    );
    assert_eq!(
        items[0]["outcome"]["changes"]["versions"][0]["after"],
        saved.current.id.to_string()
    );
    state
        .admin()
        .model
        .apply_batch_audited(
            &actor,
            state_request(&[(ids[0], 1)], json!({"is_enabled":false})),
        )
        .await
        .unwrap();
    let rows = records(db.database_url());
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1]["result"], "SUCCESS");
    let detail = RecordDetail::decode(rows[1]["detail"].to_string().as_bytes()).unwrap();
    let counts = detail.batch_counts().unwrap();
    assert_eq!((counts.modified, counts.noop), (0, 1));
    state
        .admin()
        .model
        .apply_batch_audited(
            &actor,
            state_request(&[(ids[0], 0)], json!({"is_enabled":true})),
        )
        .await
        .unwrap();
    assert_eq!(records(db.database_url())[2]["result"], "FAILED");
    db.execute_batch(format!("CREATE TRIGGER selected_batch_fault BEFORE INSERT ON model_version WHEN NEW.model_id={} BEGIN SELECT RAISE(ABORT,'synthetic persistence failure'); END;",ids[0])).await.unwrap();
    state
        .admin()
        .model
        .apply_batch_audited(
            &actor,
            state_request(
                &[(ids[0], 1), (ids[1], 0)],
                json!({"direct_access_enabled":false}),
            ),
        )
        .await
        .unwrap();
    let rows = records(db.database_url());
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[3]["result"], "UNKNOWN");
    assert_eq!(
        rows[3]["detail"]["content"]["items"][0]["outcome"]["outcome"],
        "UNKNOWN"
    );
    assert_eq!(
        rows[3]["detail"]["content"]["items"][1]["outcome"]["outcome"],
        "APPLIED"
    );
    assert!(
        CatalogV2Repository::get_model(state.database(), ids[0])
            .await
            .unwrap()
            .current
            .direct_access_enabled
    );
    assert!(
        !CatalogV2Repository::get_model(state.database(), ids[1])
            .await
            .unwrap()
            .current
            .direct_access_enabled
    );
    close(&db, &state).await;
}

#[tokio::test]
async fn selected_batch_cancellation_waits_for_started_commit_and_marks_only_unstarted_items_cancelled()
 {
    use super::super::{audit_tests::actor, record_tests::records};
    let (db, state, ids) = fixture("selected-batch-cancel.sqlite").await;
    db.execute_batch("DROP TRIGGER model_log_fault;")
        .await
        .unwrap();
    let gate = state
        .admin()
        .model
        .mutation_runner()
        .pause_after_models_fence_for_test();
    let captured = state.clone();
    let request = state_request(&[(ids[0], 0), (ids[1], 0)], json!({"is_enabled":false}));
    let response = tokio::spawn(async move {
        captured
            .admin()
            .model
            .apply_batch_audited(&actor(UserOperation::ModelManagement), request)
            .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), gate.wait_until_reached())
        .await
        .unwrap();
    assert!(records(db.database_url()).is_empty());
    response.abort();
    assert!(response.await.unwrap_err().is_cancelled());
    gate.resume();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while records(db.database_url()).is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let rows = records(db.database_url());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["result"], "PARTIAL");
    let items = &rows[0]["detail"]["content"]["items"];
    assert_eq!(items[0]["outcome"]["outcome"], "APPLIED");
    assert_eq!(items[1]["outcome"]["reason"], "CANCELLED_BEFORE_EXECUTION");
    assert!(
        !CatalogV2Repository::get_model(state.database(), ids[0])
            .await
            .unwrap()
            .current
            .is_enabled
    );
    assert!(
        CatalogV2Repository::get_model(state.database(), ids[1])
            .await
            .unwrap()
            .current
            .is_enabled
    );
    close(&db, &state).await;
}

#[tokio::test]
async fn selected_batch_profile_version_and_committed_cache_failure_are_preserved_as_success() {
    use super::super::{audit_tests::actor, record_tests::records};
    use crate::service::{
        cache::{
            repository::{InjectedCacheOperation, SwitchableCacheRepository},
            types::CacheModelsCatalog,
        },
        catalog::CatalogService,
    };
    let (db, state, ids) = fixture("selected-batch-committed-sync.sqlite").await;
    db.execute_batch("DROP TRIGGER model_log_fault;")
        .await
        .unwrap();
    let cache = Arc::new(SwitchableCacheRepository::<CacheModelsCatalog>::new());
    let mut catalog = CatalogService::new(db.runtime(), true).await;
    catalog.set_models_catalog_cache_for_test(cache.clone());
    let catalog = Arc::new(catalog);
    catalog.get_models_catalog().await.unwrap();
    let service = ModelAdminService::new(Arc::new(AdminMutationRunner::new(catalog.clone())));
    let before = CatalogV2Repository::list_accounting_profiles(state.database(), Some(ids[0]))
        .await
        .unwrap()
        .remove(0);
    cache.fail(InjectedCacheOperation::Set);
    let result = service
        .apply_batch_audited(
            &actor(UserOperation::ModelManagement),
            accounting(ids[0], 0, 0, "CONVERSATION", json!({"cost_included":false})),
        )
        .await
        .unwrap();
    assert_eq!(result.results[0].status, BatchStatus::CommittedSyncFailed);
    let rows = records(db.database_url());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["result"], "SUCCESS");
    let item = &rows[0]["detail"]["content"]["items"][0];
    assert_eq!(item["outcome"]["outcome"], "APPLIED");
    assert_eq!(
        item["outcome"]["post_commit_failure"],
        "CACHE_SYNCHRONIZATION_FAILED"
    );
    assert_eq!(
        item["outcome"]["changes"]["versions"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let saved = CatalogV2Repository::list_accounting_profiles(state.database(), Some(ids[0]))
        .await
        .unwrap()
        .remove(0);
    assert_eq!(
        item["outcome"]["changes"]["versions"][0]["before"],
        before.current.id.to_string()
    );
    assert_eq!(
        item["outcome"]["changes"]["versions"][0]["after"],
        saved.current.id.to_string()
    );
    assert_eq!(
        CatalogV2Repository::get_model(state.database(), ids[0])
            .await
            .unwrap()
            .root
            .revision,
        0
    );
    cache.fail(InjectedCacheOperation::None);
    catalog.get_models_catalog().await.unwrap();
    service
        .apply_batch_audited(
            &actor(UserOperation::ModelManagement),
            accounting(ids[0], 0, 1, "CONVERSATION", json!({"cost_included":false})),
        )
        .await
        .unwrap();
    assert_eq!(records(db.database_url()).len(), 2);
    assert_eq!(
        records(db.database_url())[1]["detail"]["content"]["items"][0]["outcome"]["outcome"],
        "NOOP"
    );
    close(&db, &state).await;
}

#[tokio::test]
async fn selected_batch_record_construction_failure_does_not_change_the_committed_item_result() {
    use super::super::{audit_tests::actor, record_tests::records};
    let (db, state, ids) = fixture("selected-batch-record-construction.sqlite").await;
    db.execute_batch("DROP TRIGGER model_log_fault;")
        .await
        .unwrap();
    let id = ids[0];
    let request = state_request(&[(id, 0)], json!({"is_enabled":false}));
    let result = state
        .admin()
        .model
        .recorded_batch(
            &actor(UserOperation::ModelManagement),
            OperationKind::ModelBatchUpdate,
            None,
            vec![(Some(id), None)],
            move |service| async move {
                let result = service.apply_batch_owned(request).await;
                service
                    .batch_record
                    .as_ref()
                    .unwrap()
                    .applied(0, id, || Err(RecordError::InvalidDetail));
                result
            },
        )
        .await
        .unwrap();
    assert_eq!(result.results[0].status, BatchStatus::Applied);
    assert!(records(db.database_url()).is_empty());
    assert!(
        !CatalogV2Repository::get_model(state.database(), id)
            .await
            .unwrap()
            .current
            .is_enabled
    );
    close(&db, &state).await;
}

#[tokio::test]
async fn selected_batch_lost_completion_keeps_known_noop_and_does_not_invent_success_for_other_items()
 {
    use super::super::{audit_tests::actor, record_tests::records};
    let (db, state, ids) = fixture("selected-batch-completion-lost.sqlite").await;
    db.execute_batch("DROP TRIGGER model_log_fault;")
        .await
        .unwrap();
    let first = ids[0];
    let request = state_request(&[(first, 0)], json!({"is_enabled":true}));
    let result = state
        .admin()
        .model
        .recorded_batch::<BatchResponse, _, _>(
            &actor(UserOperation::ModelManagement),
            OperationKind::ModelBatchUpdate,
            None,
            ids.iter().map(|id| (Some(*id), None)).collect(),
            move |service| async move {
                service.apply_batch_owned(request).await?;
                panic!("controlled command completion loss");
            },
        )
        .await;
    assert!(matches!(result, Err(ModelCommandError::CompletionLost)));
    let rows = records(db.database_url());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["result"], "UNKNOWN");
    let items = &rows[0]["detail"]["content"]["items"];
    assert_eq!(items[0]["outcome"]["outcome"], "NOOP");
    assert_eq!(items[1]["outcome"]["reason"], "COMPLETION_LOST");
    close(&db, &state).await;
}
