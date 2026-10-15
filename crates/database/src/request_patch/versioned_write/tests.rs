use super::*;
use crate::request_patch::RequestPatchVersionedRepository;
use cyder_domain::request_patch::{
    RequestPatchRulesPayload, RequestPatchVariantInput, RequestPatchVariantVersion,
};

#[derive(diesel::QueryableByName)]
struct CountRow {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    count: i64,
}

async fn rejected_version_count(database: &crate::TestDatabase) -> i64 {
    database.run_db(DatabaseWorkload::Foreground, |connection| {
        Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                diesel_async::RunQueryDsl::get_result::<CountRow>(diesel::sql_query(
                    "SELECT COUNT(*) AS count FROM request_patch_variant_version WHERE id IN (103,104,301,401)"
                ), &mut **conn).await.map(|row| row.count).map_err(PersistenceError::from)
            })
        })
    }).await.unwrap()
}

async fn database(name: &str) -> crate::TestDatabase {
    let database = crate::TestDatabase::new_sqlite_phase1_for_test(name, 1_700_000_000_000).await;
    for (provider_id, model_id) in [(1, 2), (6, 7)] {
        super::super::tests::seed_provider(&database, provider_id).await;
        use cyder_domain::model::{
            CapabilityModelRoot, CapabilityModelVersion, ModelCapability, ModelCapabilitySet,
            VersionedCapabilityModel,
        };
        let model = VersionedCapabilityModel {
            root: CapabilityModelRoot {
                id: model_id,
                provider_id,
                current_version_id: model_id + 30_000,
                current_public_name: format!("Model {model_id}"),
                revision: 0,
                deleted_at: None,
                created_at: 2,
                updated_at: 2,
            },
            current: CapabilityModelVersion {
                id: model_id + 30_000,
                model_id,
                provider_id,
                public_name: format!("Model {model_id}"),
                upstream_model_name: format!("upstream-{model_id}"),
                is_enabled: true,
                direct_access_enabled: true,
                capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
                default_image_tool_model_id: None,
                created_at: 2,
            },
        };
        crate::catalog_v2::CatalogV2Repository::insert_model(&database, model)
            .await
            .unwrap();
    }
    database
}

fn aggregate(
    id: i64,
    version_id: i64,
    provider_id: i64,
    model_id: i64,
) -> VersionedRequestPatchVariant {
    let payload = RequestPatchRulesPayload::from_inputs(&[]).unwrap();
    VersionedRequestPatchVariant {
        root: RequestPatchVariantRoot {
            id,
            provider_id,
            request_contract: ApiRequestContractId::Responses,
            model_id: Some(model_id),
            current_version_id: version_id,
            current_suffix: Some("quiet".into()),
            revision: 0,
            deleted_at: None,
            created_at: 0,
            updated_at: 0,
        },
        current: RequestPatchVariantVersion {
            id: version_id,
            variant_id: id,
            suffix: Some("quiet".into()),
            is_enabled: false,
            expose_in_models: false,
            rules_schema_version: 1,
            rules_payload: payload.canonical().into(),
            payload_hash: payload.digest(),
            created_at: 0,
        },
    }
}

fn input(current: &VersionedRequestPatchVariant, suffix: &str) -> RequestPatchVariantInput {
    RequestPatchVariantInput {
        provider_id: current.root.provider_id,
        request_contract: current.root.request_contract,
        model_id: current.root.model_id,
        suffix: Some(suffix.into()),
        enabled: false,
        expose_in_models: false,
        rules: Vec::new(),
    }
}

#[tokio::test]
async fn patch_owned_create_preserves_disabled_reservations_and_distinct_contract_slots() {
    let database = database("patch-owned-create.sqlite").await;
    let first = aggregate(10, 101, 1, 2);
    RequestPatchVersionedWriter::create(&database, first.clone())
        .await
        .unwrap();
    let other = aggregate(20, 201, 6, 7);
    RequestPatchVersionedWriter::create(&database, other.clone())
        .await
        .unwrap();
    assert_eq!(
        RequestPatchVersionedRepository::get(&database, 10)
            .await
            .unwrap(),
        first
    );
    assert_eq!(
        RequestPatchVersionedRepository::get(&database, 20)
            .await
            .unwrap(),
        other
    );
    assert_eq!(
        RequestPatchVersionedRepository::list_by_provider_ids(&database, &[1])
            .await
            .unwrap()
            .len(),
        1
    );
    // Disabled configuration still occupies its exact Provider/contract/Model slot.
    assert!(
        RequestPatchVersionedWriter::create(&database, aggregate(30, 301, 1, 2))
            .await
            .is_err()
    );
    assert!(
        RequestPatchVersionedRepository::get(&database, 30)
            .await
            .is_err()
    );
    let mut different_contract = aggregate(31, 311, 1, 2);
    different_contract.root.request_contract = ApiRequestContractId::ChatCompletions;
    RequestPatchVersionedWriter::create(&database, different_contract)
        .await
        .unwrap();
    assert_eq!(
        RequestPatchVersionedRepository::list_by_provider_ids(&database, &[1])
            .await
            .unwrap()
            .len(),
        2
    );
    assert!(
        RequestPatchVersionedWriter::create(&database, aggregate(40, 401, 1, 7))
            .await
            .is_err()
    );
    assert!(
        RequestPatchVersionedRepository::get(&database, 40)
            .await
            .is_err()
    );
    assert_eq!(rejected_version_count(&database).await, 0);
}

#[tokio::test]
async fn patch_append_rejects_stale_or_forged_plan_and_rolls_back_sql_failure_after_cas() {
    let database = database("patch-owned-cas.sqlite").await;
    let first = aggregate(10, 101, 1, 2);
    let scope = RequestPatchScopeState {
        provider_id: 1,
        model_provider_id: Some(1),
    };
    RequestPatchVersionedWriter::create(&database, first.clone())
        .await
        .unwrap();
    let winner = first
        .plan_update(0, 102, 1, input(&first, "next"), scope)
        .unwrap();
    let stale = first
        .plan_update(0, 103, 1, input(&first, "stale"), scope)
        .unwrap();
    assert_eq!(
        RequestPatchVersionedWriter::commit_version(&database, first.root.clone(), winner, 1)
            .await
            .unwrap(),
        Some(102)
    );
    assert!(matches!(
        RequestPatchVersionedWriter::commit_version(&database, first.root, stale, 1).await,
        Err(RequestPatchVersionedWriteError::RevisionConflict)
    ));
    let current = RequestPatchVersionedRepository::get(&database, 10)
        .await
        .unwrap();
    let mut forged = current
        .plan_update(1, 104, 2, input(&current, "forged"), scope)
        .unwrap();
    if let RequestPatchVersionMutationPlan::AppendVersion { new_revision, .. } = &mut forged {
        *new_revision += 1;
    }
    assert!(matches!(
        RequestPatchVersionedWriter::commit_version(&database, current.root.clone(), forged, 2)
            .await,
        Err(RequestPatchVersionedWriteError::InvalidAggregate)
    ));
    assert_eq!(
        RequestPatchVersionedRepository::get(&database, 10)
            .await
            .unwrap(),
        current
    );
    // A valid plan referencing a historical PK reaches INSERT after root CAS.
    let duplicate_history = current
        .plan_update(1, 101, 2, input(&current, "sql-rollback"), scope)
        .unwrap();
    assert!(matches!(
        RequestPatchVersionedWriter::commit_version(
            &database,
            current.root.clone(),
            duplicate_history,
            2
        )
        .await,
        Err(RequestPatchVersionedWriteError::Persistence(_))
    ));
    assert_eq!(
        RequestPatchVersionedRepository::get(&database, 10)
            .await
            .unwrap(),
        current
    );
    assert_eq!(rejected_version_count(&database).await, 0);
    RequestPatchVersionedWriter::soft_delete(&database, 10, 1, 3)
        .await
        .unwrap();
    assert!(
        RequestPatchVersionedRepository::get(&database, 10)
            .await
            .is_err()
    );
    assert!(matches!(
        RequestPatchVersionedWriter::soft_delete(&database, 10, 1, 3).await,
        Err(RequestPatchVersionedWriteError::RevisionConflict)
    ));
}
