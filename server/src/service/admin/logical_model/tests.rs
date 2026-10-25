use super::*;
use crate::service::admin::model::{
    CreateModelInput,
    audit_tests::{actor, fixture},
};
use cyder_domain::model::ModelCapabilitySet;
use diesel::{QueryableByName, sql_types::Text};

#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type = Text)]
    value: String,
}
fn rows(url: &str, sql: &str) -> Vec<String> {
    cyder_database::test_support::SqliteFixtureConnection::connect(url)
        .unwrap()
        .load::<Row>(sql)
        .unwrap()
        .into_iter()
        .map(|r| r.value)
        .collect()
}
async fn setup(name: &str) -> (Arc<crate::service::app_state::AppState>, String, i64) {
    let (state, url, provider_id) = fixture(name).await;
    let target = state
        .admin()
        .model
        .create_model(CreateModelInput {
            provider_id,
            public_name: "LogicalTarget".into(),
            upstream_model_name: "synthetic-upstream".into(),
            is_enabled: true,
            direct_access_enabled: true,
            capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
            default_image_tool_model_id: None,
            billing_profiles: vec![],
        })
        .await
        .unwrap();
    let sql = "CREATE TRIGGER logical_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT, 'synthetic log failure'); END;";
    cyder_database::test_support::SqliteFixtureConnection::connect(&url)
        .unwrap()
        .batch_execute(sql)
        .unwrap();
    (state, url, target.id)
}
fn input(target: i64, name: &str) -> CreateLogicalModelInput {
    CreateLogicalModelInput {
        public_name: name.into(),
        description: None,
        target_model_id: target,
        is_enabled: true,
        capability_policy: LogicalCapabilityPolicy::FollowTarget,
    }
}
fn draft(target: i64, name: &str, note: Option<&str>) -> CapabilityLogicalModelDraft {
    CapabilityLogicalModelDraft {
        public_name: name.into(),
        description: note.map(str::to_owned),
        target_model_id: target,
        is_enabled: true,
        capability_policy: LogicalCapabilityPolicy::FollowTarget,
    }
}

#[tokio::test]
async fn logical_grants_cas_rollback_and_publication_are_independent_of_logging() {
    let (state, url, target) = setup("logical-business.sqlite").await;
    let service = state.admin().logical_model.clone();
    let wrong = actor(UserOperation::PricingManagement);
    let permitted = actor(UserOperation::ModelManagement);
    assert!(matches!(
        service
            .create_audited(&wrong, input(target, "WrongGrant"))
            .await,
        Err(LogicalModelAdminError::PermissionDenied)
    ));
    assert!(matches!(
        service
            .update_audited(
                &wrong,
                -1,
                UpdateLogicalModelInput {
                    expected_revision: -1,
                    draft: draft(-1, "", None)
                }
            )
            .await,
        Err(LogicalModelAdminError::PermissionDenied)
    ));
    assert!(matches!(
        service.delete_audited(&wrong, -1, -1).await,
        Err(LogicalModelAdminError::PermissionDenied)
    ));
    assert!(service.list().await.unwrap().is_empty());
    let created = service
        .create_audited(&permitted, input(target, "PublicLogical"))
        .await
        .unwrap();
    let noted = service
        .update_audited(
            &permitted,
            created.id,
            UpdateLogicalModelInput {
                expected_revision: 0,
                draft: draft(target, "PublicLogical", Some("Operator note")),
            },
        )
        .await
        .unwrap();
    assert_eq!(noted.revision, 1);
    assert_eq!(noted.version_id, created.version_id);
    let noop = service
        .update_audited(
            &permitted,
            created.id,
            UpdateLogicalModelInput {
                expected_revision: 1,
                draft: draft(target, "PublicLogical", Some("Operator note")),
            },
        )
        .await
        .unwrap();
    assert_eq!(noop.revision, 1);
    assert_eq!(noop.version_id, noted.version_id);
    assert!(matches!(
        service
            .update_audited(
                &permitted,
                created.id,
                UpdateLogicalModelInput {
                    expected_revision: 0,
                    draft: draft(target, "PublicLogical", Some("Stale"))
                }
            )
            .await,
        Err(LogicalModelAdminError::RevisionConflict {
            actual_revision: 1,
            ..
        })
    ));
    let failure = "CREATE TRIGGER logical_version_fault BEFORE INSERT ON logical_model_version BEGIN SELECT RAISE(ABORT, 'synthetic version failure'); END;";
    cyder_database::test_support::SqliteFixtureConnection::connect(&url)
        .unwrap()
        .batch_execute(failure)
        .unwrap();
    let update = UpdateLogicalModelInput {
        expected_revision: 1,
        draft: draft(target, "RenamedLogical", Some("Operator note")),
    };
    assert!(matches!(
        service
            .update_audited(&permitted, created.id, update.clone())
            .await,
        Err(LogicalModelAdminError::Persistence(_))
    ));
    let unchanged = service.get(created.id).await.unwrap();
    assert_eq!(unchanged.revision, 1);
    assert_eq!(unchanged.version_id, created.version_id);
    assert_eq!(unchanged.public_name, "PublicLogical");
    let published = state.catalog().get_models_catalog().await.unwrap();
    assert_eq!(
        published
            .logical_models
            .iter()
            .find(|l| l.id == created.id)
            .unwrap()
            .name,
        "PublicLogical"
    );
    cyder_database::test_support::SqliteFixtureConnection::connect(&url)
        .unwrap()
        .batch_execute("DROP TRIGGER logical_version_fault;")
        .unwrap();
    let renamed = service
        .update_audited(&permitted, created.id, update)
        .await
        .unwrap();
    assert_eq!(renamed.revision, 2);
    assert_ne!(renamed.version_id, created.version_id);
    assert_eq!(renamed.public_name, "RenamedLogical");
    assert!(
        service
            .create_audited(&permitted, input(target, "RenamedLogical"))
            .await
            .is_err()
    );
    assert_eq!(service.list().await.unwrap().len(), 1);
    assert_eq!(
        state
            .catalog()
            .get_models_catalog()
            .await
            .unwrap()
            .logical_models
            .len(),
        1
    );
    service
        .delete_audited(&permitted, created.id, 2)
        .await
        .unwrap();
    assert!(
        state
            .catalog()
            .get_models_catalog()
            .await
            .unwrap()
            .logical_models
            .is_empty()
    );
    assert!(service.list().await.unwrap().is_empty());
    let deleted = CatalogV2Repository::get_logical_model(state.database(), created.id)
        .await
        .unwrap();
    assert_eq!(deleted.root.revision, 3);
    assert!(deleted.root.deleted_at.is_some());
    assert_eq!(deleted.current.id, renamed.version_id);
    assert_eq!(
        rows(
            &url,
            &format!(
                "SELECT public_name AS value FROM logical_model_version WHERE id={}",
                created.version_id
            )
        ),
        ["PublicLogical"]
    );
    assert_eq!(
        rows(
            &url,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit"
        ),
        ["0"]
    );
    state.database().close_and_drain().await;
}

#[tokio::test]
async fn cancelled_logical_writer_keeps_owned_commit_and_runtime_publication_without_log() {
    let (state, url, target) = setup("logical-owned.sqlite").await;
    let service = state.admin().logical_model.clone();
    let gate = service
        .mutation_runner()
        .pause_after_models_fence_for_test();
    let caller = tokio::spawn(async move {
        service
            .create_audited(
                &actor(UserOperation::ModelManagement),
                input(target, "OwnedLogical"),
            )
            .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), gate.wait_until_reached())
        .await
        .unwrap();
    assert_eq!(
        state.catalog().models_catalog_trust_state_for_test().await,
        "mutating"
    );
    caller.abort();
    assert!(caller.await.unwrap_err().is_cancelled());
    assert_eq!(
        rows(
            &url,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM logical_model"
        ),
        ["0"]
    );
    gate.resume();
    let id = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if let Ok(catalog) = state.catalog().get_models_catalog().await {
                if let [logical] = catalog.logical_models.as_slice() {
                    if logical.name == "OwnedLogical" {
                        break logical.id;
                    }
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let saved = state.admin().logical_model.get(id).await.unwrap();
    assert_eq!(saved.revision, 0);
    assert_eq!(saved.public_name, "OwnedLogical");
    assert_eq!(
        rows(
            &url,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit"
        ),
        ["0"]
    );
    state.database().close_and_drain().await;
}
