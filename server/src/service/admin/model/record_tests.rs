use super::audit_tests::{actor, fixture};
use super::*;
use crate::service::admin::logical_model::{
    CreateLogicalModelInput, LogicalModelAdminError, UpdateLogicalModelInput,
};
use cyder_domain::{
    logical_model::capability::CapabilityLogicalModelDraft, model::LogicalCapabilityPolicy,
};
use diesel::{QueryableByName, sql_types::Text};
use serde_json::Value;

#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type=Text)]
    value: String,
}
pub(super) fn records(url: &str) -> Vec<Value> {
    cyder_database::test_support::SqliteFixtureConnection::connect(url).unwrap()
        .load::<Row>("SELECT json_object('kind',operation_kind,'result',result,'detail',json(detail_json)) AS value FROM operation_audit ORDER BY id").unwrap()
        .into_iter().map(|row| { let value:Value=serde_json::from_str(&row.value).unwrap();
            RecordDetail::decode(value["detail"].to_string().as_bytes()).unwrap(); value }).collect()
}
fn input(provider_id: i64) -> CreateModelInput {
    CreateModelInput {
        provider_id,
        public_name: "RecordedModel".into(),
        upstream_model_name: "synthetic-upstream".into(),
        is_enabled: true,
        direct_access_enabled: true,
        capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
        default_image_tool_model_id: None,
        billing_profiles: vec![],
    }
}
fn draft(name: &str) -> CapabilityModelDraft {
    CapabilityModelDraft {
        public_name: name.into(),
        upstream_model_name: "synthetic-upstream".into(),
        is_enabled: true,
        direct_access_enabled: true,
        capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
        default_image_tool_model_id: None,
    }
}

#[tokio::test]
async fn selected_models_keep_exact_physical_and_scene_versions_noop_conflict_and_retained_deletion()
 {
    let (state, url, provider) = fixture("selected-model-results.sqlite").await;
    let service = &state.admin().model;
    let actor = actor(UserOperation::ModelManagement);
    let created = service
        .create_model_audited(&actor, input(provider))
        .await
        .unwrap();
    let rows = records(&url);
    let versions = rows[0]["detail"]["content"]["changes"]["versions"]
        .as_array()
        .unwrap();
    assert_eq!(versions.len(), 2);
    assert_eq!(versions[0]["after"], created.version_id.to_string());
    assert_eq!(
        versions[1]["after"],
        created.billing_profiles[0].version_id.to_string()
    );
    service
        .update_model_audited(
            &actor,
            created.id,
            UpdateModelInput {
                expected_revision: 0,
                draft: draft("RecordedModel"),
            },
        )
        .await
        .unwrap();
    assert_eq!(records(&url).len(), 1);
    let renamed = service
        .update_model_audited(
            &actor,
            created.id,
            UpdateModelInput {
                expected_revision: 0,
                draft: draft("RecordedModelRenamed"),
            },
        )
        .await
        .unwrap();
    let rows = records(&url);
    let versions = rows[1]["detail"]["content"]["changes"]["versions"]
        .as_array()
        .unwrap();
    assert_eq!(
        versions.len(),
        1,
        "unchanged billing profiles are not adopted as new versions"
    );
    assert_eq!(versions[0]["before"], created.version_id.to_string());
    assert_eq!(versions[0]["after"], renamed.version_id.to_string());
    assert!(
        service
            .update_model_audited(
                &actor,
                created.id,
                UpdateModelInput {
                    expected_revision: 0,
                    draft: draft("Stale")
                }
            )
            .await
            .is_err()
    );
    assert_eq!(records(&url)[2]["result"], "FAILED");
    assert_eq!(records(&url)[2]["detail"]["content"]["reason"], "CONFLICT");
    let billing = service
        .update_billing_profile_audited(
            &actor,
            created.id,
            BillingScene::Conversation,
            UpdateBillingProfileInput {
                expected_revision: 0,
                draft: ModelAccountingProfileDraft {
                    accounting_mode: AccountingMode::ValuationOnly,
                    rate_card_id: None,
                },
            },
        )
        .await
        .unwrap();
    let rows = records(&url);
    assert_eq!(rows[3]["kind"], "MODEL_BILLING_UPDATE");
    assert_eq!(
        rows[3]["detail"]["content"]["changes"]["versions"][0]["before"],
        created.billing_profiles[0].version_id.to_string()
    );
    assert_eq!(
        rows[3]["detail"]["content"]["changes"]["versions"][0]["after"],
        billing.version_id.to_string()
    );
    service
        .update_billing_profile_audited(
            &actor,
            created.id,
            BillingScene::Conversation,
            UpdateBillingProfileInput {
                expected_revision: billing.revision,
                draft: ModelAccountingProfileDraft {
                    accounting_mode: AccountingMode::ValuationOnly,
                    rate_card_id: None,
                },
            },
        )
        .await
        .unwrap();
    assert_eq!(records(&url).len(), 4);
    service
        .delete_model_audited(&actor, created.id, renamed.revision)
        .await
        .unwrap();
    let rows = records(&url);
    assert_eq!(
        rows[4]["detail"]["content"]["changes"]["versions"][0]["id"],
        renamed.version_id.to_string()
    );
    assert_eq!(
        rows[4]["detail"]["content"]["changes"]["lifecycle"],
        serde_json::json!(["DELETED"])
    );
    // References still resolve to immutable history after the current root is deleted.
    let saved = CatalogV2Repository::get_model(state.database(), created.id)
        .await
        .unwrap();
    assert_eq!(saved.current.id, renamed.version_id);
    assert!(
        !serde_json::to_string(&rows)
            .unwrap()
            .contains("synthetic-upstream")
    );
    state.shutdown_persistence().await;
}

#[tokio::test]
async fn selected_logical_models_record_description_only_as_marker_and_keep_exact_versions() {
    let (state, url, provider) = fixture("selected-logical-results.sqlite").await;
    let target = state
        .admin()
        .model
        .create_model(input(provider))
        .await
        .unwrap();
    let service = &state.admin().logical_model;
    let actor = actor(UserOperation::ModelManagement);
    let created = service
        .create_audited(
            &actor,
            CreateLogicalModelInput {
                public_name: "RecordedLogical".into(),
                description: None,
                target_model_id: target.id,
                is_enabled: true,
                capability_policy: LogicalCapabilityPolicy::FollowTarget,
            },
        )
        .await
        .unwrap();
    let draft = |name: &str| CapabilityLogicalModelDraft {
        public_name: name.into(),
        description: Some("private free form description".into()),
        target_model_id: target.id,
        is_enabled: true,
        capability_policy: LogicalCapabilityPolicy::FollowTarget,
    };
    let noted = service
        .update_audited(
            &actor,
            created.id,
            UpdateLogicalModelInput {
                expected_revision: 0,
                draft: draft("RecordedLogical"),
            },
        )
        .await
        .unwrap();
    assert_eq!(noted.version_id, created.version_id);
    let rows = records(&url);
    assert_eq!(
        rows[1]["detail"]["content"]["changes"]["fields"],
        serde_json::json!([{"field":"DESCRIPTION_EDITED"}])
    );
    assert!(
        rows[1]["detail"]["content"]["changes"]
            .get("versions")
            .is_none()
    );
    service
        .update_audited(
            &actor,
            created.id,
            UpdateLogicalModelInput {
                expected_revision: noted.revision,
                draft: draft("RecordedLogical"),
            },
        )
        .await
        .unwrap();
    assert_eq!(records(&url).len(), 2);
    assert!(matches!(
        service
            .update_audited(
                &actor,
                created.id,
                UpdateLogicalModelInput {
                    expected_revision: 0,
                    draft: draft("Stale")
                }
            )
            .await,
        Err(LogicalModelAdminError::RevisionConflict { .. })
    ));
    assert_eq!(records(&url)[2]["detail"]["content"]["reason"], "CONFLICT");
    let renamed = service
        .update_audited(
            &actor,
            created.id,
            UpdateLogicalModelInput {
                expected_revision: noted.revision,
                draft: draft("RenamedLogical"),
            },
        )
        .await
        .unwrap();
    let rows = records(&url);
    assert_eq!(
        rows[3]["detail"]["content"]["changes"]["versions"][0]["before"],
        created.version_id.to_string()
    );
    assert_eq!(
        rows[3]["detail"]["content"]["changes"]["versions"][0]["after"],
        renamed.version_id.to_string()
    );
    service
        .delete_audited(&actor, created.id, renamed.revision)
        .await
        .unwrap();
    let rows = records(&url);
    assert_eq!(
        rows[4]["detail"]["content"]["changes"]["versions"][0]["id"],
        renamed.version_id.to_string()
    );
    assert_eq!(
        rows[4]["detail"]["content"]["changes"]["lifecycle"],
        serde_json::json!(["DELETED"])
    );
    assert!(
        !serde_json::to_string(&rows)
            .unwrap()
            .contains("private free form")
    );
    state.shutdown_persistence().await;
}

#[tokio::test]
async fn selected_model_capabilities_record_set_changes_and_only_new_scene_versions() {
    let (state, url, provider) = fixture("selected-model-capability-results.sqlite").await;
    let service = &state.admin().model;
    let actor = actor(UserOperation::ModelManagement);
    let initial = service.create_model(input(provider)).await.unwrap();
    let mut expanded = draft("RecordedModel");
    expanded.capabilities =
        ModelCapabilitySet::from_array([ModelCapability::Conversation, ModelCapability::Embedding]);
    let saved = service
        .update_model_audited(
            &actor,
            initial.id,
            UpdateModelInput {
                expected_revision: 0,
                draft: expanded,
            },
        )
        .await
        .unwrap();
    let embedding = saved
        .billing_profiles
        .iter()
        .find(|profile| profile.scene == BillingScene::Embedding)
        .unwrap();
    let rows = records(&url);
    let changes = &rows[0]["detail"]["content"]["changes"];
    assert_eq!(
        changes["sets"],
        serde_json::json!([{"field":"MODEL_CAPABILITIES","change":{"added":["EMBEDDING"],"removed":[]}}])
    );
    assert_eq!(changes["versions"].as_array().unwrap().len(), 2);
    assert_eq!(
        changes["versions"][1]["after"],
        embedding.version_id.to_string()
    );
    assert!(changes["versions"][1]["before"].is_null());
    let narrowed = service
        .update_model_audited(
            &actor,
            initial.id,
            UpdateModelInput {
                expected_revision: saved.revision,
                draft: draft("RecordedModel"),
            },
        )
        .await
        .unwrap();
    let rows = records(&url);
    let changes = &rows[1]["detail"]["content"]["changes"];
    assert_eq!(
        changes["sets"],
        serde_json::json!([{"field":"MODEL_CAPABILITIES","change":{"added":[],"removed":["EMBEDDING"]}}])
    );
    assert_eq!(changes["versions"].as_array().unwrap().len(), 1);
    assert!(
        narrowed
            .billing_profiles
            .iter()
            .any(|profile| profile.version_id == embedding.version_id)
    );
    assert_eq!(
        narrowed
            .billing_profiles
            .iter()
            .find(|profile| profile.scene == BillingScene::Conversation)
            .unwrap()
            .version_id,
        initial.billing_profiles[0].version_id
    );
    state.shutdown_persistence().await;
}
