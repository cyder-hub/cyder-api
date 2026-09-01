use super::*;
use {
    crate::service::{
        admin::mutation::AdminMutationRunner,
        cache::types::{CacheModel, CacheModelsCatalog, CacheProvider},
        catalog::CatalogService,
    },
    cyder_database::test_support::TestDatabase,
    cyder_domain::enums::{ModelKind, ProviderApiKeyMode},
};

fn promotion_detail(id: i64, target: PromotionTarget) -> PromotionDetail {
    PromotionDetail {
        id,
        name: format!("Promotion {id}"),
        description: None,
        target,
        multiplier: PromotionMultiplier::from_ppm(800_000).unwrap(),
        starts_at: 1,
        ends_at: None,
        revision: 0,
        cancelled_at: None,
        terminated_at: None,
        created_at: 1,
        updated_at: 1,
        phase_evaluated_at: 1,
        phase: PromotionPhase::Current,
        capabilities: PromotionCapabilities {
            can_update: false,
            can_cancel: false,
            can_terminate: true,
        },
    }
}

#[test]
fn promotion_list_projects_duplicate_and_expired_targets_from_one_catalog_snapshot() {
    let catalog = CacheModelsCatalog {
        providers: vec![CacheProvider {
            id: 10,
            provider_key: "provider-key".to_string(),
            name: "Provider Name".to_string(),
            provider_api_key_mode: ProviderApiKeyMode::Queue,
            is_enabled: true,
            upstream_sources: vec![],
        }],
        models: vec![CacheModel {
            id: 20,
            provider_id: 10,
            model_name: "model-name".to_string(),
            real_model_name: None,
            model_kind: ModelKind::Chat,
            billing_mode: cyder_domain::enums::BillingMode::Metered,
            source_selection_mode: "INHERIT_ALL".to_string(),
            source_bindings: vec![],
            rate_card_binding: None,
            is_enabled: true,
            is_direct_access_enabled: true,
        }],
        logical_models: vec![],
        logical_public_names: vec![],
        request_patch_variants: vec![],
    };
    let responses = project_list_views(
        vec![
            promotion_detail(1, PromotionTarget::model(20).unwrap()),
            promotion_detail(2, PromotionTarget::model(20).unwrap()),
            promotion_detail(3, PromotionTarget::provider(99).unwrap()),
            promotion_detail(4, PromotionTarget::model(98).unwrap()),
        ],
        &catalog,
    );

    for response in &responses[..2] {
        match &response.target_summary {
            PromotionTargetSummary::Model {
                target_exists,
                model_name,
                provider_key,
                ..
            } => {
                assert!(*target_exists);
                assert_eq!(model_name.as_deref(), Some("model-name"));
                assert_eq!(provider_key.as_deref(), Some("provider-key"));
            }
            _ => panic!("model Promotion must retain its Model summary"),
        }
    }
    match &responses[2].target_summary {
        PromotionTargetSummary::Provider { target_exists, .. } => assert!(!target_exists),
        _ => panic!("expired Provider target must retain Provider scope"),
    }
    match &responses[3].target_summary {
        PromotionTargetSummary::Model { target_exists, .. } => assert!(!target_exists),
        _ => panic!("expired Model target must retain Model scope"),
    }
}

#[tokio::test]
async fn admin_service_owns_lifecycle_mutation_event_and_timeline_invalidation() {
    let database = TestDatabase::new_sqlite_default("promotion-admin-service.sqlite").await;
    database
        .execute_sqlite_batch(
            "INSERT INTO provider (
                    id, provider_key, name, is_enabled, deleted_at,
                    created_at, updated_at, provider_api_key_mode
                 ) VALUES (91001, 'promotion-admin', 'Promotion Admin', 1, NULL,
                           1, 1, 'QUEUE');
                 INSERT INTO model (
                    id, provider_id, model_name, real_model_name, model_kind,
                    source_selection_mode, is_enabled, deleted_at, created_at, updated_at
                 ) VALUES (91101, 91001, 'promotion-admin-model', NULL, 'CHAT',
                           'EXPLICIT', 1, NULL, 1, 1);",
        )
        .await
        .unwrap();
    let catalog = Arc::new(CatalogService::new(database.runtime(), true).await);
    let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
    let service = PromotionAdminService::new(Arc::clone(&runner));
    let target = PromotionTarget::provider(91_001).unwrap();
    assert!(
        catalog
            .get_promotion_timeline(target)
            .await
            .unwrap()
            .is_none()
    );

    let now = current_time_ms();
    let created = service
        .create(CreatePromotionCommand {
            name: "  Operator promotion  ".to_string(),
            description: Some("planned window".to_string()),
            target,
            multiplier: PromotionMultiplier::from_ppm(850_000).unwrap(),
            starts_at: Some(now + 60_000),
            ends_at: Some(now + 180_000),
        })
        .await
        .unwrap();
    assert_eq!(created.name, "Operator promotion");
    assert_eq!(created.phase, PromotionPhase::Future);
    assert!(created.capabilities.can_update);
    assert!(
        catalog
            .get_promotion_timeline(target)
            .await
            .unwrap()
            .is_some()
    );

    let updated = service
        .update(UpdatePromotionCommand {
            promotion_id: created.id,
            expected_revision: created.revision,
            name: "Updated promotion".to_string(),
            description: None,
            multiplier: PromotionMultiplier::from_ppm(750_000).unwrap(),
            starts_at: now + 90_000,
            ends_at: Some(now + 210_000),
        })
        .await
        .unwrap();
    assert_eq!(updated.revision, 1);
    let page = service
        .list(ListPromotionsCommand {
            target: Some(target),
            phase: Some(PromotionPhase::Future),
            limit: 100,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].id, created.id);

    let effective = service
        .effective(91_001, 91_101, now + 100_000)
        .await
        .unwrap();
    assert_eq!(
        effective.winner_scope,
        Some(CatalogPromotionWinnerScope::Provider)
    );
    assert_eq!(effective.winner.unwrap().id(), created.id);

    let cancelled = service
        .cancel(PromotionLifecycleCommand {
            promotion_id: created.id,
            expected_revision: updated.revision,
        })
        .await
        .unwrap();
    assert_eq!(cancelled.phase, PromotionPhase::Cancelled);
    assert!(!cancelled.capabilities.can_update);
    assert!(
        catalog
            .get_promotion_timeline(target)
            .await
            .unwrap()
            .is_none()
    );

    let events = runner.drain_mutation_events();
    assert_eq!(
        events
            .iter()
            .map(AdminMutationEvent::event_name)
            .collect::<Vec<_>>(),
        vec![
            "manager.promotion_created",
            "manager.promotion_updated",
            "manager.promotion_cancelled",
        ]
    );
    assert!(events.iter().all(|event| {
        event
            .fields()
            .iter()
            .any(|field| field.key() == "provider_id" && field.value() == "91001")
            && event
                .fields()
                .iter()
                .all(|field| field.key() != "target_id")
    }));
}
