#[path = "fixtures/database_refactor_phase1/mod.rs"]
mod fixture;
use cyder_database::{
    TestDatabase,
    catalog_v2::{CatalogV2PersistenceError, CatalogV2Repository as Catalog},
    provider::{NewProvider, ProviderRepository},
    runtime::DatabaseBackendKind,
};
use cyder_domain::{
    channel::{CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelConfig, ChannelType, KnownApiRootConfig},
    enums::ProviderApiKeyMode,
    logical_model::capability::*,
    model::*,
};
const NOW: i64 = 1_700_000_000_000;
async fn provider(db: &TestDatabase, id: i64) {
    ProviderRepository::create(
        &db.runtime(),
        &NewProvider {
            id,
            provider_key: format!("model-provider-{id}"),
            name: format!("Provider {id}"),
            is_enabled: true,
            created_at: NOW,
            updated_at: NOW,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig::default()),
        },
    )
    .await
    .unwrap();
}
fn model(id: i64, provider_id: i64, caps: &[ModelCapability]) -> VersionedCapabilityModel {
    VersionedCapabilityModel {
        root: CapabilityModelRoot {
            id,
            provider_id,
            current_version_id: id + 1000,
            current_public_name: format!("Model {id}"),
            revision: 0,
            deleted_at: None,
            created_at: NOW,
            updated_at: NOW,
        },
        current: CapabilityModelVersion {
            id: id + 1000,
            model_id: id,
            provider_id,
            public_name: format!("Model {id}"),
            upstream_model_name: format!("upstream-{id}"),
            is_enabled: true,
            direct_access_enabled: true,
            capabilities: ModelCapabilitySet::try_from_vec(caps.to_vec()).unwrap(),
            default_image_tool_model_id: None,
            created_at: NOW,
        },
    }
}
fn draft(model: &VersionedCapabilityModel) -> CapabilityModelDraft {
    CapabilityModelDraft {
        public_name: model.current.public_name.clone(),
        upstream_model_name: model.current.upstream_model_name.clone(),
        is_enabled: model.current.is_enabled,
        direct_access_enabled: model.current.direct_access_enabled,
        capabilities: model.current.capabilities.clone(),
        default_image_tool_model_id: model.current.default_image_tool_model_id,
    }
}
fn logical(
    id: i64,
    target: i64,
    policy: LogicalCapabilityPolicy,
) -> VersionedCapabilityLogicalModel {
    VersionedCapabilityLogicalModel {
        root: CapabilityLogicalModelRoot {
            id,
            current_version_id: id + 1000,
            current_public_name: format!("logical-{id}"),
            description: Some("root note".into()),
            revision: 0,
            deleted_at: None,
            created_at: NOW,
            updated_at: NOW,
        },
        current: CapabilityLogicalModelVersion {
            id: id + 1000,
            logical_model_id: id,
            public_name: format!("logical-{id}"),
            target_model_id: target,
            is_enabled: true,
            capability_policy: policy,
            created_at: NOW,
        },
    }
}
async fn published_capabilities_are_sealed(db: TestDatabase) {
    provider(&db, 1).await;
    let runtime = db.runtime();
    let target = model(10, 1, &[ModelCapability::Conversation]);
    Catalog::insert_model(&runtime, target.clone())
        .await
        .unwrap();
    for sql in [
        "INSERT INTO model_version_capability(model_version_id,capability) VALUES(1010,'EMBEDDING')",
        "UPDATE model_version_capability SET capability='EMBEDDING' WHERE model_version_id=1010",
        "DELETE FROM model_version_capability WHERE model_version_id=1010",
        "UPDATE model_version SET upstream_model_name='forged' WHERE id=1010",
        "DELETE FROM model_version WHERE id=1010",
    ] {
        assert!(
            db.execute_batch(sql).await.is_err(),
            "published physical capability/version mutation succeeded: {sql}"
        );
    }
    let allow = logical(
        20,
        10,
        LogicalCapabilityPolicy::AllowOnly(
            ModelCapabilitySet::try_from_vec(vec![ModelCapability::Conversation]).unwrap(),
        ),
    );
    Catalog::insert_logical_model(&runtime, allow, &target)
        .await
        .unwrap();
    for sql in [
        "INSERT INTO logical_model_version_capability(logical_model_version_id,capability) VALUES(1020,'EMBEDDING')",
        "UPDATE logical_model_version_capability SET capability='EMBEDDING' WHERE logical_model_version_id=1020",
        "DELETE FROM logical_model_version_capability WHERE logical_model_version_id=1020",
        "UPDATE logical_model_version SET public_name='forged' WHERE id=1020",
        "DELETE FROM logical_model_version WHERE id=1020",
    ] {
        assert!(
            db.execute_batch(sql).await.is_err(),
            "published logical mutation succeeded: {sql}"
        );
    }
    assert!(db.execute_batch("INSERT INTO model_version_capability(model_version_id,capability) VALUES(99999,'CONVERSATION')").await.is_err());
    assert!(db.execute_batch("INSERT INTO logical_model_version_capability(logical_model_version_id,capability) VALUES(99999,'CONVERSATION')").await.is_err());
    assert_eq!(Catalog::get_model(&runtime, 10).await.unwrap(), target);
    runtime.close_and_drain().await;
}
macro_rules! paired {
    ($sqlite:ident,$postgres:ident,$case:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            $case(
                TestDatabase::new_sqlite_phase1_for_test(
                    concat!(stringify!($sqlite), ".sqlite"),
                    NOW,
                )
                .await,
            )
            .await;
        }
        #[tokio::test]
        #[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase1_test"]
        async fn $postgres() {
            let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
            let db = TestDatabase::new_postgres_phase1_for_test(&url, NOW).await;
            assert_eq!(db.backend(), DatabaseBackendKind::Postgres);
            $case(db).await;
        }
    };
}
paired!(
    sqlite_phase1_model_versions_sealed,
    postgres17_phase1_model_versions_sealed,
    published_capabilities_are_sealed
);

async fn rename_history_and_concurrent_cas(db: TestDatabase) {
    provider(&db, 1).await;
    let runtime = db.runtime();
    let initial = model(10, 1, &[ModelCapability::Conversation]);
    Catalog::insert_model(&runtime, initial.clone())
        .await
        .unwrap();
    let mut a = draft(&initial);
    a.public_name = "Renamed A".into();
    a.upstream_model_name = "renamed-upstream-A".into();
    let mut b = draft(&initial);
    b.public_name = "Renamed B".into();
    b.upstream_model_name = "renamed-upstream-B".into();
    let a = initial.plan_update(0, 2200, NOW + 1, a).unwrap();
    let b = initial.plan_update(0, 2100, NOW + 1, b).unwrap();
    let (left, right) = tokio::join!(
        Catalog::commit_model(&runtime, a, NOW + 1),
        Catalog::commit_model(&runtime, b, NOW + 1)
    );
    assert_eq!(usize::from(left.is_ok()) + usize::from(right.is_ok()), 1);
    let loser = if left.is_ok() {
        right.unwrap_err()
    } else {
        left.unwrap_err()
    };
    assert!(matches!(loser, CatalogV2PersistenceError::RevisionConflict));
    let current = Catalog::get_model(&runtime, 10).await.unwrap();
    assert_eq!(current.root.revision, 1);
    assert_ne!(current.current.public_name, initial.current.public_name);
    assert_eq!(
        current.root.current_public_name,
        current.current.public_name
    );
    let history = Catalog::list_model_versions(&runtime, 10).await.unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0], initial.current);
    assert_eq!(history[1], current.current);
    assert!(
        serde_json::to_value(&history[0])
            .unwrap()
            .get("version_no")
            .is_none()
    );
    assert!(
        Catalog::list_model_versions(&runtime, 11)
            .await
            .unwrap()
            .is_empty()
    );
    let names = Catalog::current_model_directory_names(&runtime, 1)
        .await
        .unwrap();
    assert_eq!(
        names[0].upstream_model_name,
        current.current.upstream_model_name
    );
    let mut tied = draft(&current);
    tied.public_name = "Renamed-tie".into();
    let tied_plan = current.plan_update(1, 2000, NOW + 1, tied).unwrap();
    Catalog::commit_model(&runtime, tied_plan, NOW + 1)
        .await
        .unwrap();
    let sorted = Catalog::list_model_versions(&runtime, 10).await.unwrap();
    assert_eq!(
        sorted.iter().map(|version| version.id).collect::<Vec<_>>(),
        vec![1010, 2000, current.current.id]
    );
    let current = Catalog::get_model(&runtime, 10).await.unwrap();
    assert_eq!(current.current.id, 2000);
    assert_eq!(current.root.current_public_name, "Renamed-tie");

    let allow = logical(20, 10, LogicalCapabilityPolicy::FollowTarget);
    Catalog::insert_logical_model(&runtime, allow.clone(), &current)
        .await
        .unwrap();
    let note = CapabilityLogicalModelDraft {
        public_name: allow.current.public_name.clone(),
        target_model_id: 10,
        is_enabled: true,
        capability_policy: LogicalCapabilityPolicy::FollowTarget,
        description: Some("updated root note".into()),
    };
    let plan = allow
        .plan_update(0, 3000, NOW + 2, note, &current, &current)
        .unwrap();
    assert!(matches!(
        plan,
        CapabilityLogicalModelMutationPlan::UpdateRootNote { .. }
    ));
    assert_eq!(
        Catalog::commit_logical_model(&runtime, 20, plan, NOW + 2)
            .await
            .unwrap(),
        None
    );
    let updated = Catalog::get_logical_model(&runtime, 20).await.unwrap();
    assert_eq!(updated.current, allow.current);
    assert_eq!(updated.root.revision, 1);
    assert_eq!(
        updated.root.description.as_deref(),
        Some("updated root note")
    );
    let renamed = CapabilityLogicalModelDraft {
        public_name: "renamed-logical".into(),
        target_model_id: 10,
        is_enabled: true,
        capability_policy: LogicalCapabilityPolicy::FollowTarget,
        description: updated.root.description.clone(),
    };
    let plan = updated
        .plan_update(1, 2900, NOW + 3, renamed, &current, &current)
        .unwrap();
    Catalog::commit_logical_model(&runtime, 20, plan, NOW + 3)
        .await
        .unwrap();
    let history = Catalog::list_logical_model_versions(&runtime, 20)
        .await
        .unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0], allow.current);
    assert_eq!(history[1].id, 2900);
    assert_eq!(history[1].public_name, "renamed-logical");
    assert!(
        serde_json::to_value(&history[1])
            .unwrap()
            .get("version_no")
            .is_none()
    );
    let retained_models = Catalog::list_model_versions(&runtime, 10).await.unwrap();
    let retained_logical = Catalog::list_logical_model_versions(&runtime, 20)
        .await
        .unwrap();
    assert!(matches!(
        Catalog::delete_model(&runtime, 10, current.root.revision, NOW + 4).await,
        Err(CatalogV2PersistenceError::InvalidBinding)
    ));
    let current_logical = Catalog::get_logical_model(&runtime, 20).await.unwrap();
    assert!(
        Catalog::delete_logical_model(&runtime, 20, current_logical.root.revision, NOW + 4)
            .await
            .unwrap()
    );
    assert!(
        Catalog::delete_model(&runtime, 10, current.root.revision, NOW + 4)
            .await
            .unwrap()
    );
    assert_eq!(
        Catalog::list_model_versions(&runtime, 10).await.unwrap(),
        retained_models
    );
    assert_eq!(
        Catalog::list_logical_model_versions(&runtime, 20)
            .await
            .unwrap(),
        retained_logical
    );
    runtime.close_and_drain().await;
}

async fn logical_capability_policy_and_target_changes(db: TestDatabase) {
    provider(&db, 1).await;
    let runtime = db.runtime();
    let target = model(
        10,
        1,
        &[ModelCapability::Conversation, ModelCapability::Embedding],
    );
    Catalog::insert_model(&runtime, target.clone())
        .await
        .unwrap();
    let follow = logical(20, 10, LogicalCapabilityPolicy::FollowTarget);
    let empty = logical(
        30,
        10,
        LogicalCapabilityPolicy::AllowOnly(ModelCapabilitySet::try_from_vec(vec![]).unwrap()),
    );
    let allow = logical(
        40,
        10,
        LogicalCapabilityPolicy::AllowOnly(
            ModelCapabilitySet::try_from_vec(vec![
                ModelCapability::Conversation,
                ModelCapability::Rerank,
            ])
            .unwrap(),
        ),
    );
    for value in [&follow, &empty, &allow] {
        Catalog::insert_logical_model(&runtime, value.clone(), &target)
            .await
            .unwrap();
    }
    assert!(fixture::rows(&db,"SELECT capability AS value FROM logical_model_version_capability WHERE logical_model_version_id IN (1020,1030)").is_empty());
    assert!(
        Catalog::get_logical_model(&runtime, 30)
            .await
            .unwrap()
            .evaluate_capabilities(&target)
            .unwrap()
            .effective_capabilities
            .is_empty()
    );
    let current_allow = Catalog::get_logical_model(&runtime, 40).await.unwrap();
    assert_eq!(
        current_allow
            .evaluate_capabilities(&target)
            .unwrap()
            .effective_capabilities
            .iter()
            .collect::<Vec<_>>(),
        vec![ModelCapability::Conversation]
    );
    let mut next = draft(&target);
    next.capabilities =
        ModelCapabilitySet::try_from_vec(vec![ModelCapability::Embedding, ModelCapability::Rerank])
            .unwrap();
    let plan = target.plan_update(0, 2400, NOW + 1, next).unwrap();
    Catalog::commit_model(&runtime, plan, NOW + 1)
        .await
        .unwrap();
    let next = Catalog::get_model(&runtime, 10).await.unwrap();
    assert_eq!(
        Catalog::get_logical_model(&runtime, 20)
            .await
            .unwrap()
            .evaluate_capabilities(&next)
            .unwrap()
            .effective_capabilities,
        next.current.capabilities
    );
    assert!(
        Catalog::get_logical_model(&runtime, 30)
            .await
            .unwrap()
            .evaluate_capabilities(&next)
            .unwrap()
            .effective_capabilities
            .is_empty()
    );
    assert_eq!(
        current_allow
            .evaluate_capabilities(&next)
            .unwrap()
            .effective_capabilities
            .iter()
            .collect::<Vec<_>>(),
        vec![ModelCapability::Rerank]
    );
    assert_eq!(
        Catalog::list_logical_model_versions(&runtime, 40)
            .await
            .unwrap()[0],
        allow.current
    );
    let sql = "INSERT INTO logical_model(id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(99,199,'Invalid follow',0,1700000000000,1700000000000); INSERT INTO logical_model_version_capability(logical_model_version_id,capability) VALUES(199,'CONVERSATION'); INSERT INTO logical_model_version(id,logical_model_id,public_name,target_model_id,is_enabled,capability_policy,created_at) VALUES(199,99,'Invalid follow',10,TRUE,'FOLLOW_TARGET',1700000000000);";
    // Use the actual writer transaction so rejection rolls back every prepared row.
    let result = db.execute_transactional_fixture_batch(sql).await;
    assert!(result.is_err());
    assert!(
        Catalog::list_logical_model_versions(&runtime, 99)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        fixture::rows(
            &db,
            "SELECT CAST(id AS TEXT) AS value FROM logical_model WHERE id=99"
        )
        .is_empty()
    );
    assert!(fixture::rows(&db,"SELECT capability AS value FROM logical_model_version_capability WHERE logical_model_version_id=199").is_empty());
    runtime.close_and_drain().await;
}
paired!(
    sqlite_phase1_model_versions_history,
    postgres17_phase1_model_versions_history,
    rename_history_and_concurrent_cas
);
paired!(
    sqlite_phase1_model_versions_policy,
    postgres17_phase1_model_versions_policy,
    logical_capability_policy_and_target_changes
);

async fn model_write_atomicity_and_composite_ownership(db: TestDatabase) {
    provider(&db, 1).await;
    provider(&db, 2).await;
    let runtime = db.runtime();
    let original = model(10, 1, &[ModelCapability::Conversation]);
    Catalog::insert_model(&runtime, original.clone())
        .await
        .unwrap();
    Catalog::insert_model(&runtime, model(11, 1, &[ModelCapability::HostedImageTool]))
        .await
        .unwrap();
    Catalog::insert_model(&runtime, model(12, 2, &[ModelCapability::HostedImageTool]))
        .await
        .unwrap();
    let trigger = match db.backend() {
        DatabaseBackendKind::Sqlite => {
            "CREATE TRIGGER phase1_model_fault BEFORE INSERT ON model_version WHEN NEW.id=2500 BEGIN SELECT RAISE(ABORT,'synthetic model write failure'); END;"
        }
        DatabaseBackendKind::Postgres => {
            "CREATE FUNCTION phase1_model_fault_fn() RETURNS TRIGGER LANGUAGE plpgsql AS $$ BEGIN IF NEW.id=2500 THEN RAISE EXCEPTION 'synthetic model write failure'; END IF; RETURN NEW; END $$; CREATE TRIGGER phase1_model_fault BEFORE INSERT ON model_version FOR EACH ROW EXECUTE FUNCTION phase1_model_fault_fn();"
        }
    };
    db.execute_batch(trigger).await.unwrap();
    let mut changed = draft(&original);
    changed.is_enabled = false;
    changed.capabilities = ModelCapabilitySet::try_from_vec(vec![
        ModelCapability::Conversation,
        ModelCapability::Embedding,
    ])
    .unwrap();
    let plan = original.plan_update(0, 2500, NOW + 1, changed).unwrap();
    assert!(
        Catalog::commit_model_with_accounting_profiles(&runtime, 10, plan.clone(), vec![], NOW + 1)
            .await
            .is_err()
    );
    assert_eq!(Catalog::get_model(&runtime, 10).await.unwrap(), original);
    assert!(
        fixture::rows(
            &db,
            "SELECT capability AS value FROM model_version_capability WHERE model_version_id=2500"
        )
        .is_empty()
    );
    assert_eq!(
        Catalog::list_model_versions(&runtime, 10)
            .await
            .unwrap()
            .len(),
        1
    );
    db.execute_batch(match db.backend(){DatabaseBackendKind::Sqlite=>"DROP TRIGGER phase1_model_fault;",DatabaseBackendKind::Postgres=>"DROP TRIGGER phase1_model_fault ON model_version; DROP FUNCTION phase1_model_fault_fn();"}).await.unwrap();
    assert!(matches!(
        Catalog::commit_model_with_accounting_profiles(&runtime, 11, plan.clone(), vec![], NOW + 1)
            .await,
        Err(CatalogV2PersistenceError::InvalidBinding)
    ));
    Catalog::commit_model_with_accounting_profiles(&runtime, 10, plan, vec![], NOW + 1)
        .await
        .unwrap();
    assert_eq!(
        Catalog::get_model(&runtime, 10)
            .await
            .unwrap()
            .root
            .revision,
        1
    );
    let sql = "INSERT INTO model_version(id,model_id,provider_id,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) VALUES(2600,10,2,'invalid-owner','upstream',TRUE,TRUE,1700000000001)";
    assert!(db.execute_batch(sql).await.is_err());
    let sql = "UPDATE model SET current_version_id=1011 WHERE id=10";
    assert!(db.execute_batch(sql).await.is_err());
    // A default image tool must remain in the same Provider ownership boundary.
    let mut current = Catalog::get_model(&runtime, 10).await.unwrap();
    let mut changed = draft(&current);
    changed.default_image_tool_model_id = Some(12);
    let invalid = current.plan_update(1, 2700, NOW + 2, changed).unwrap();
    assert!(
        Catalog::commit_model(&runtime, invalid, NOW + 2)
            .await
            .is_err()
    );
    assert_eq!(Catalog::get_model(&runtime, 10).await.unwrap(), current);
    current.current.default_image_tool_model_id = Some(11);
    current
        .validate_default_image_tool_reference(Some(
            &Catalog::get_model(&runtime, 11).await.unwrap(),
        ))
        .unwrap();
    let current = Catalog::get_model(&runtime, 10).await.unwrap();
    let allow = logical(20, 10, LogicalCapabilityPolicy::FollowTarget);
    Catalog::insert_logical_model(&runtime, allow.clone(), &current)
        .await
        .unwrap();
    let other = logical(21, 10, LogicalCapabilityPolicy::FollowTarget);
    Catalog::insert_logical_model(&runtime, other, &current)
        .await
        .unwrap();
    assert!(
        db.execute_batch("UPDATE logical_model SET current_version_id=1021 WHERE id=20")
            .await
            .is_err()
    );
    let mut note = CapabilityLogicalModelDraft {
        public_name: allow.current.public_name.clone(),
        target_model_id: 10,
        is_enabled: true,
        capability_policy: LogicalCapabilityPolicy::FollowTarget,
        description: allow.root.description.clone(),
    };
    note.public_name = "forged-target".into();
    let mut plan = allow
        .plan_update(0, 2800, NOW + 3, note, &current, &current)
        .unwrap();
    if let CapabilityLogicalModelMutationPlan::AppendVersion { version, .. } = &mut plan {
        version.logical_model_id = 21;
    }
    assert!(matches!(
        Catalog::commit_logical_model(&runtime, 20, plan, NOW + 3).await,
        Err(CatalogV2PersistenceError::InvalidBinding)
    ));
    assert_eq!(
        Catalog::get_logical_model(&runtime, 20).await.unwrap(),
        allow
    );
    runtime.close_and_drain().await;
}
paired!(
    sqlite_phase1_model_versions_atomic,
    postgres17_phase1_model_versions_atomic,
    model_write_atomicity_and_composite_ownership
);

async fn current_directory_registry_preserves_name_reservations(db: TestDatabase) {
    use cyder_database::logical_public_name::{
        LogicalPublicNameRepository, LogicalPublicNameRepositoryError, build_logical_rename_impact,
        ensure_public_name_available,
    };
    provider(&db, 1).await;
    let runtime = db.runtime();
    let target = model(10, 1, &[ModelCapability::Conversation]);
    Catalog::insert_model(&runtime, target.clone())
        .await
        .unwrap();
    Catalog::insert_logical_model(
        &runtime,
        logical(20, 10, LogicalCapabilityPolicy::FollowTarget),
        &target,
    )
    .await
    .unwrap();
    Catalog::insert_logical_model(
        &runtime,
        logical(21, 10, LogicalCapabilityPolicy::FollowTarget),
        &target,
    )
    .await
    .unwrap();
    let snapshot = LogicalPublicNameRepository::snapshot(&runtime)
        .await
        .unwrap();
    assert_eq!(snapshot.registry.entries.len(), 2);
    assert!(matches!(
        ensure_public_name_available(&snapshot, "logical-20", None),
        Err(LogicalPublicNameRepositoryError::NameConflict { .. })
    ));
    ensure_public_name_available(&snapshot, "logical-20", Some(20)).unwrap();
    assert!(matches!(
        build_logical_rename_impact(&snapshot, 20, "logical-21".into()),
        Err(LogicalPublicNameRepositoryError::NameConflict { .. })
    ));
    ensure_public_name_available(&snapshot, "Logical-20", None).unwrap();
    let impact = build_logical_rename_impact(&snapshot, 20, "renamed-logical".into()).unwrap();
    assert!(!impact.preconditions().is_empty());
    assert_eq!(
        Catalog::get_logical_model(&runtime, 20)
            .await
            .unwrap()
            .current
            .public_name,
        "logical-20"
    );
    runtime.close_and_drain().await;
}
paired!(
    sqlite_phase1_model_versions_registry,
    postgres17_phase1_model_versions_registry,
    current_directory_registry_preserves_name_reservations
);
