#[path = "fixtures/database_refactor_phase1/mod.rs"]
mod fixture;
use cyder_database::{
    TestDatabase,
    provider::{NewProvider, ProviderRepository},
    request_patch::{
        RequestPatchVersionedRepository as Reads, RequestPatchVersionedWriteError,
        RequestPatchVersionedWriter as Writes,
    },
    runtime::DatabaseBackendKind,
};
use cyder_domain::model::*;
use cyder_domain::{
    channel::{
        ApiRequestContractId, CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelConfig, ChannelType,
        KnownApiRootConfig,
    },
    enums::{ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement},
    request_patch::*,
};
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
const NOW: i64 = 1_700_000_000_000;
async fn provider(db: &TestDatabase, id: i64) {
    ProviderRepository::create(
        &db.runtime(),
        &NewProvider {
            id,
            provider_key: format!("patch-provider-{id}"),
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
fn rule(target: &str, value: serde_json::Value) -> RequestPatchRuleInput {
    RequestPatchRuleInput {
        placement: RequestPatchPlacement::Body,
        target: target.into(),
        operation: RequestPatchOperation::Set,
        value_json: Some(Some(value)),
        description: None,
    }
}
fn aggregate(
    id: i64,
    provider_id: i64,
    suffix: Option<&str>,
    rules: Vec<RequestPatchRuleInput>,
) -> VersionedRequestPatchVariant {
    let payload = RequestPatchRulesPayload::from_inputs(&rules).unwrap();
    VersionedRequestPatchVariant {
        root: RequestPatchVariantRoot {
            id,
            provider_id,
            request_contract: ApiRequestContractId::ChatCompletions,
            model_id: None,
            current_version_id: id + 1000,
            current_suffix: suffix.map(str::to_owned),
            revision: 0,
            deleted_at: None,
            created_at: NOW,
            updated_at: NOW,
        },
        current: RequestPatchVariantVersion {
            id: id + 1000,
            variant_id: id,
            suffix: suffix.map(str::to_owned),
            is_enabled: true,
            expose_in_models: suffix.is_some(),
            rules_schema_version: REQUEST_PATCH_RULES_SCHEMA_VERSION,
            rules_payload: payload.canonical().into(),
            payload_hash: payload.digest(),
            created_at: NOW,
        },
    }
}
fn input(current: &VersionedRequestPatchVariant) -> RequestPatchVariantInput {
    RequestPatchVariantInput {
        provider_id: current.root.provider_id,
        request_contract: current.root.request_contract,
        model_id: current.root.model_id,
        suffix: current.current.suffix.clone(),
        enabled: current.current.is_enabled,
        expose_in_models: current.current.expose_in_models,
        rules: RequestPatchRulesPayload::decode(
            &current.current.rules_payload,
            current.current.payload_hash,
        )
        .unwrap()
        .rules()
        .iter()
        .map(RequestPatchRulePayloadV1::to_input)
        .collect(),
    }
}
async fn root_scope_and_version_content_are_immutable(db: TestDatabase) {
    provider(&db, 1).await;
    provider(&db, 2).await;
    let runtime = db.runtime();
    let first = aggregate(
        10,
        1,
        None,
        vec![rule("/metadata", serde_json::json!({"b":2,"a":1}))],
    );
    Writes::create(&runtime, first.clone()).await.unwrap();
    for sql in [
        "UPDATE request_patch_variant SET provider_id=2 WHERE id=10",
        "UPDATE request_patch_variant SET request_contract='RESPONSES' WHERE id=10",
        "UPDATE request_patch_variant SET id=11 WHERE id=10",
    ] {
        assert!(
            db.execute_batch(sql).await.is_err(),
            "scope mutation succeeded: {sql}"
        );
    }
    for sql in [
        "UPDATE request_patch_variant_version SET rules_payload='[]' WHERE id=1010",
        "UPDATE request_patch_variant_version SET suffix='forged' WHERE id=1010",
        "UPDATE request_patch_variant_version SET is_enabled=FALSE WHERE id=1010",
        "UPDATE request_patch_variant_version SET rules_schema_version=2 WHERE id=1010",
        "UPDATE request_patch_variant_version SET payload_hash=payload_hash WHERE id=1010",
        "UPDATE request_patch_variant_version SET variant_id=12 WHERE id=1010",
        "DELETE FROM request_patch_variant_version WHERE id=1010",
    ] {
        assert!(
            db.execute_batch(sql).await.is_err(),
            "published version mutation succeeded: {sql}"
        );
    }
    assert_eq!(Reads::get(&runtime, 10).await.unwrap(), first);
    assert_eq!(first.rule_identity(1).unwrap().version_id, 1010);
    assert!(first.rule_identity(0).is_err());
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
    sqlite_phase1_patch_versions_immutable,
    postgres17_phase1_patch_versions_immutable,
    root_scope_and_version_content_are_immutable
);

async fn canonical_history_and_concurrent_cas(db: TestDatabase) {
    provider(&db, 1).await;
    let runtime = db.runtime();
    let first = aggregate(
        10,
        1,
        None,
        vec![rule("/metadata", serde_json::json!({"b":2,"a":1}))],
    );
    let same = aggregate(
        11,
        1,
        None,
        vec![rule("/metadata", serde_json::json!({"a":1,"b":2}))],
    );
    assert_eq!(first.current.rules_payload, same.current.rules_payload);
    assert_eq!(first.current.payload_hash, same.current.payload_hash);
    Writes::create(&runtime, first.clone()).await.unwrap();
    let scope = RequestPatchScopeState {
        provider_id: 1,
        model_provider_id: None,
    };
    let noop = first
        .plan_update(0, 2000, NOW + 1, input(&first), scope)
        .unwrap();
    assert_eq!(noop, RequestPatchVersionMutationPlan::Noop);
    assert_eq!(
        Writes::commit_version(&runtime, first.root.clone(), noop, NOW + 1)
            .await
            .unwrap(),
        None
    );
    let mut a = input(&first);
    a.rules = vec![rule("/top_p", serde_json::json!(0.5))];
    let mut b = input(&first);
    b.rules = vec![rule("/top_p", serde_json::json!(0.7))];
    let a = first.plan_update(0, 2200, NOW + 1, a, scope).unwrap();
    let b = first.plan_update(0, 2100, NOW + 1, b, scope).unwrap();
    let (left, right) = tokio::join!(
        Writes::commit_version(&runtime, first.root.clone(), a, NOW + 1),
        Writes::commit_version(&runtime, first.root.clone(), b, NOW + 1)
    );
    assert_eq!(usize::from(left.is_ok()) + usize::from(right.is_ok()), 1);
    let loser = if left.is_ok() {
        right.unwrap_err()
    } else {
        left.unwrap_err()
    };
    assert!(
        matches!(loser, RequestPatchVersionedWriteError::RevisionConflict),
        "CAS loser: {loser:?}"
    );
    let current = Reads::get(&runtime, 10).await.unwrap();
    assert_eq!(current.root.revision, 1);
    assert_eq!(current.root.id, first.root.id);
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT rules_payload AS value FROM request_patch_variant_version WHERE id=1010"
        ),
        vec![first.current.rules_payload.clone()]
    );
    assert!(
        db.execute_batch(
            "UPDATE request_patch_variant_version SET rules_payload='[]' WHERE id=1010"
        )
        .await
        .is_err()
    );
    assert_ne!(current.current.id, first.current.id);
    assert_eq!(
        current.rule_identity(1).unwrap().version_id,
        current.current.id
    );
    let mut changed = input(&current);
    changed.rules = vec![rule("/temperature", serde_json::json!(0.1))];
    let tied = current
        .plan_update(1, 2000, NOW + 1, changed, scope)
        .unwrap();
    Writes::commit_version(&runtime, current.root, tied, NOW + 1)
        .await
        .unwrap();
    assert_eq!(Reads::get(&runtime, 10).await.unwrap().current.id, 2000);
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT CAST(id AS TEXT) AS value FROM request_patch_variant_version WHERE variant_id=10 ORDER BY created_at,id"
        ),
        vec![
            "1010".to_string(),
            "2000".to_string(),
            current.current.id.to_string()
        ]
    );
    let sql = match db.backend() {
        DatabaseBackendKind::Postgres => {
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM information_schema.columns WHERE table_schema=current_schema() AND table_name IN ('request_patch_variant','request_patch_variant_version')"
        }
        DatabaseBackendKind::Sqlite => {
            "SELECT CAST((SELECT COUNT(*) FROM pragma_table_info('request_patch_variant'))+(SELECT COUNT(*) FROM pragma_table_info('request_patch_variant_version')) AS TEXT) AS value"
        }
    };
    assert_eq!(fixture::rows(&db, sql), vec!["19"]);
    runtime.close_and_drain().await;
}

async fn nullable_scope_slots_and_atomic_failure(db: TestDatabase) {
    provider(&db, 1).await;
    provider(&db, 2).await;
    let runtime = db.runtime();
    let first = aggregate(
        10,
        1,
        None,
        vec![rule("/temperature", serde_json::json!(0.5))],
    );
    Writes::create(&runtime, first.clone()).await.unwrap();
    assert!(
        Writes::create(
            &runtime,
            aggregate(
                11,
                1,
                None,
                vec![rule("/temperature", serde_json::json!(0.5))]
            )
        )
        .await
        .is_err()
    );
    assert!(Reads::get(&runtime, 11).await.is_err());
    let other = aggregate(
        12,
        2,
        None,
        vec![rule("/temperature", serde_json::json!(0.5))],
    );
    Writes::create(&runtime, other).await.unwrap();
    let mut contract = aggregate(
        13,
        1,
        None,
        vec![rule("/temperature", serde_json::json!(0.5))],
    );
    contract.root.request_contract = ApiRequestContractId::Responses;
    Writes::create(&runtime, contract).await.unwrap();
    let named = aggregate(
        14,
        1,
        Some("fast"),
        vec![rule("/temperature", serde_json::json!(0.5))],
    );
    Writes::create(&runtime, named).await.unwrap();
    let mut disabled = aggregate(
        15,
        1,
        Some("fast"),
        vec![rule("/temperature", serde_json::json!(0.5))],
    );
    disabled.current.is_enabled = false;
    disabled.current.expose_in_models = false;
    assert!(Writes::create(&runtime, disabled).await.is_err());
    let fault = match db.backend() {
        DatabaseBackendKind::Sqlite => {
            "CREATE TRIGGER phase1_patch_fault BEFORE INSERT ON request_patch_variant_version WHEN NEW.id=2500 BEGIN SELECT RAISE(ABORT,'synthetic patch failure'); END;"
        }
        DatabaseBackendKind::Postgres => {
            "CREATE FUNCTION phase1_patch_fault_fn() RETURNS TRIGGER LANGUAGE plpgsql AS $$ BEGIN IF NEW.id=2500 THEN RAISE EXCEPTION 'synthetic patch failure'; END IF; RETURN NEW; END $$; CREATE TRIGGER phase1_patch_fault BEFORE INSERT ON request_patch_variant_version FOR EACH ROW EXECUTE FUNCTION phase1_patch_fault_fn();"
        }
    };
    db.execute_batch(fault).await.unwrap();
    let mut changed = input(&first);
    changed.rules = vec![rule("/temperature", serde_json::json!(0.2))];
    let scope = RequestPatchScopeState {
        provider_id: 1,
        model_provider_id: None,
    };
    let plan = first.plan_update(0, 2500, NOW + 1, changed, scope).unwrap();
    assert!(
        Writes::commit_version(&runtime, first.root.clone(), plan.clone(), NOW + 1)
            .await
            .is_err()
    );
    assert_eq!(Reads::get(&runtime, 10).await.unwrap(), first);
    assert!(
        fixture::rows(
            &db,
            "SELECT CAST(id AS TEXT) AS value FROM request_patch_variant_version WHERE id=2500"
        )
        .is_empty()
    );
    db.execute_batch(match db.backend(){DatabaseBackendKind::Sqlite=>"DROP TRIGGER phase1_patch_fault;",DatabaseBackendKind::Postgres=>"DROP TRIGGER phase1_patch_fault ON request_patch_variant_version; DROP FUNCTION phase1_patch_fault_fn();"}).await.unwrap();
    Writes::commit_version(&runtime, first.root.clone(), plan, NOW + 1)
        .await
        .unwrap();
    Writes::soft_delete(&runtime, 10, 1, NOW + 2).await.unwrap();
    assert!(Reads::get(&runtime, 10).await.is_err());
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT CAST(id AS TEXT) AS value FROM request_patch_variant_version WHERE variant_id=10 ORDER BY id"
        ),
        vec!["1010", "2500"]
    );
    Writes::create(
        &runtime,
        aggregate(
            16,
            1,
            None,
            vec![rule("/temperature", serde_json::json!(0.5))],
        ),
    )
    .await
    .unwrap();
    assert!(
        db.execute_batch("UPDATE request_patch_variant SET current_version_id=1012 WHERE id=16")
            .await
            .is_err()
    );
    assert!(db.execute_batch("INSERT INTO request_patch_variant_version(id,variant_id,suffix,is_enabled,expose_in_models,rules_schema_version,rules_payload,payload_hash,created_at) SELECT 1010,variant_id,suffix,is_enabled,expose_in_models,rules_schema_version,rules_payload,payload_hash,created_at FROM request_patch_variant_version WHERE id=1010").await.is_err());
    runtime.close_and_drain().await;
}
paired!(
    sqlite_phase1_patch_versions_history,
    postgres17_phase1_patch_versions_history,
    canonical_history_and_concurrent_cas
);
paired!(
    sqlite_phase1_patch_versions_slots,
    postgres17_phase1_patch_versions_slots,
    nullable_scope_slots_and_atomic_failure
);

async fn model_scope_and_content_validation(db: TestDatabase) {
    provider(&db, 1).await;
    provider(&db, 2).await;
    let runtime = db.runtime();
    for (id, pid) in [(20, 1), (21, 1), (22, 2)] {
        cyder_database::catalog_v2::CatalogV2Repository::insert_model(
            &runtime,
            model(id, pid, &[ModelCapability::Conversation]),
        )
        .await
        .unwrap();
    }
    let mut scoped = aggregate(
        10,
        1,
        Some("quiet"),
        vec![rule("/temperature", serde_json::json!(0.5))],
    );
    scoped.root.model_id = Some(20);
    Writes::create(&runtime, scoped.clone()).await.unwrap();
    for sql in [
        "UPDATE request_patch_variant SET model_id=21 WHERE id=10",
        "UPDATE request_patch_variant SET model_id=NULL WHERE id=10",
        "UPDATE request_patch_variant SET created_at=created_at+1 WHERE id=10",
    ] {
        assert!(
            db.execute_batch(sql).await.is_err(),
            "scope mutation succeeded: {sql}"
        );
    }
    let mut foreign = aggregate(
        11,
        1,
        Some("quiet"),
        vec![rule("/temperature", serde_json::json!(0.5))],
    );
    foreign.root.model_id = Some(22);
    assert!(matches!(
        Writes::create(&runtime, foreign).await,
        Err(RequestPatchVersionedWriteError::InvalidAggregate)
    ));
    assert!(db.execute_transactional_fixture_batch("INSERT INTO request_patch_variant(id,provider_id,request_contract,model_id,current_version_id,current_suffix,revision,created_at,updated_at) VALUES(11,1,'CHAT_COMPLETIONS',22,1011,'quiet',0,1700000000000,1700000000000); INSERT INTO request_patch_variant_version(id,variant_id,suffix,is_enabled,expose_in_models,rules_schema_version,rules_payload,payload_hash,created_at) SELECT 1011,11,suffix,is_enabled,expose_in_models,rules_schema_version,rules_payload,payload_hash,created_at FROM request_patch_variant_version WHERE id=1010;").await.is_err());
    assert!(Reads::get(&runtime, 11).await.is_err());
    let mut other = aggregate(
        12,
        1,
        Some("quiet"),
        vec![rule("/temperature", serde_json::json!(0.5))],
    );
    other.root.model_id = Some(21);
    Writes::create(&runtime, other).await.unwrap();
    let valid = aggregate(
        13,
        1,
        None,
        vec![rule("/temperature", serde_json::json!(0.1))],
    );
    for mutation in 0..5 {
        let mut invalid = valid.clone();
        match mutation {
            0 => invalid.current.rules_schema_version = 2,
            1 => invalid.current.rules_payload = "[]".into(),
            2 => {
                invalid.current.payload_hash =
                    cyder_domain::canonical::ContentDigest::try_from_slice(&[9; 32]).unwrap()
            }
            3 => invalid.root.current_suffix = Some("different".into()),
            4 => invalid.current.variant_id = 99,
            _ => unreachable!(),
        };
        assert!(matches!(
            Writes::create(&runtime, invalid).await,
            Err(RequestPatchVersionedWriteError::InvalidAggregate)
        ));
    }
    assert!(Reads::get(&runtime, 13).await.is_err());
    assert_eq!(Reads::get(&runtime, 10).await.unwrap(), scoped);
    runtime.close_and_drain().await;
}
paired!(
    sqlite_phase1_patch_versions_model_scope,
    postgres17_phase1_patch_versions_model_scope,
    model_scope_and_content_validation
);
