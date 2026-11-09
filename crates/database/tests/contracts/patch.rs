use crate::support::{rows, snapshot};
use cyder_database::{
    TestDatabase,
    provider::{NewProvider, ProviderRepository as Providers},
    request_patch::{
        RequestPatchVariantRepository as Patches, RequestPatchVersionedRepository as Versions,
    },
};
use cyder_domain::{
    channel::{ApiRequestContractId as Contract, ChannelConfig, ChannelType, KnownApiRootConfig},
    enums::{ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement},
    request_patch::{RequestPatchRuleInput, RequestPatchVariantInput},
};

async fn provider(db: &TestDatabase) {
    Providers::create(
        db,
        &NewProvider {
            id: 1,
            provider_key: "patch-provider".into(),
            name: "Provider".into(),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig::default()),
        },
    )
    .await
    .unwrap();
}
fn input(contract: Contract, suffix: Option<&str>) -> RequestPatchVariantInput {
    RequestPatchVariantInput {
        provider_id: 1,
        request_contract: contract,
        model_id: None,
        suffix: suffix.map(str::to_owned),
        enabled: true,
        expose_in_models: suffix.is_some(),
        rules: vec![RequestPatchRuleInput {
            placement: RequestPatchPlacement::Body,
            target: "/temperature".into(),
            operation: RequestPatchOperation::Set,
            value_json: Some(Some(serde_json::json!({"b":2,"a":1}))),
            description: None,
        }],
    }
}

async fn canonical_body_noop_and_business_history(db: TestDatabase) {
    provider(&db).await;
    let original = input(Contract::ChatCompletions, None);
    let first = Patches::create(&db, &original).await.unwrap();
    let mut same = original.clone();
    same.rules[0].value_json = Some(Some(serde_json::json!({"a":1,"b":2})));
    let noop = Patches::replace(&db, first.variant.id, &same)
        .await
        .unwrap();
    assert_eq!(noop, first);
    let value = serde_json::to_value(&noop.rules[0]).unwrap();
    assert_eq!(value["value_json"], "{\"a\":1,\"b\":2}");
    for field in ["deleted_at", "created_at", "updated_at"] {
        assert!(value.get(field).is_none());
    }
    same.rules[0].value_json = Some(Some(serde_json::Value::Null));
    let changed = Patches::replace(&db, first.variant.id, &same)
        .await
        .unwrap();
    assert_eq!(changed.variant.revision, 1);
    assert_ne!(
        changed.variant.current_version_id,
        first.variant.current_version_id
    );
    assert_eq!(changed.rules[0].value_json.as_deref(), Some("null"));
    assert_eq!(
        rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_patch_variant_version"
        ),
        ["2"]
    );
    let saved = Versions::get(&db, first.variant.id).await.unwrap();
    assert!(saved.current.rules_payload.contains("\"value_json\":null"));
    db.runtime().close_and_drain().await;
}

async fn all_eight_contracts_roundtrip_and_openrouter_background(db: TestDatabase) {
    provider(&db).await;
    for (ordinal, contract) in [
        Contract::ChatCompletions,
        Contract::Responses,
        Contract::AnthropicMessages,
        Contract::GeminiGenerateContent,
        Contract::ImagesGenerations,
        Contract::ImagesEdits,
        Contract::SiliconflowImages,
        Contract::OpenrouterImages,
    ]
    .into_iter()
    .enumerate()
    {
        let mut candidate = input(contract, Some(&format!("contract-{ordinal}")));
        candidate.rules[0].placement = RequestPatchPlacement::Header;
        candidate.rules[0].target = "X-Custom".into();
        candidate.rules[0].value_json = Some(Some(serde_json::json!("value")));
        if contract == Contract::OpenrouterImages {
            candidate.rules[0].placement = RequestPatchPlacement::Body;
            candidate.rules[0].target = "/background".into();
            candidate.rules[0].value_json = Some(Some(serde_json::json!("transparent")));
        }
        let saved = Patches::create(&db, &candidate).await.unwrap();
        assert_eq!(saved.variant.request_contract, contract);
        assert_eq!(
            Versions::get(&db, saved.variant.id)
                .await
                .unwrap()
                .root
                .request_contract,
            contract
        );
    }
    let registry = cyder_database::logical_public_name::LogicalPublicNameRepository::snapshot(&db)
        .await
        .unwrap();
    assert_eq!(registry.state.patch_variants.len(), 8);
    assert!(
        registry
            .state
            .patch_variants
            .iter()
            .any(|p| p.request_contract == Contract::OpenrouterImages)
    );
    db.runtime().close_and_drain().await;
}

async fn empty_base_and_provider_suffix_are_rejected_atomically(db: TestDatabase) {
    provider(&db).await;
    let first = Patches::create(&db, &input(Contract::ChatCompletions, None))
        .await
        .unwrap();
    let before = snapshot(&db);
    for enabled in [false, true] {
        let mut empty = input(Contract::ChatCompletions, None);
        empty.rules.clear();
        empty.enabled = enabled;
        empty.expose_in_models = false;
        assert!(
            Patches::replace(&db, first.variant.id, &empty)
                .await
                .is_err()
        );
        empty.request_contract = Contract::Responses;
        assert!(Patches::create(&db, &empty).await.is_err());
        assert_eq!(snapshot(&db), before);
    }
    let mut empty_suffix = input(Contract::Responses, Some("empty"));
    empty_suffix.rules.clear();
    assert!(Patches::create(&db, &empty_suffix).await.is_err());
    assert_eq!(snapshot(&db), before);
    db.runtime().close_and_drain().await;
}

async fn version_insert_failure_rolls_back_claimed_root(db: TestDatabase) {
    provider(&db).await;
    let postgres = db.database_url().starts_with("postgres");
    db.execute_batch(if postgres {
        "CREATE FUNCTION native_patch_fault() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic version failure'; END $$; CREATE TRIGGER native_patch_fault BEFORE INSERT ON request_patch_variant_version FOR EACH ROW EXECUTE FUNCTION native_patch_fault();"
    } else {
        "CREATE TRIGGER native_patch_fault BEFORE INSERT ON request_patch_variant_version BEGIN SELECT RAISE(ABORT,'synthetic version failure'); END;"
    }).await.unwrap();
    let before = snapshot(&db);
    let candidate = input(Contract::ChatCompletions, Some("suffix"));
    assert!(Patches::create(&db, &candidate).await.is_err());
    assert_eq!(snapshot(&db), before);
    db.execute_batch(if postgres { "DROP TRIGGER native_patch_fault ON request_patch_variant_version; DROP FUNCTION native_patch_fault();" } else { "DROP TRIGGER native_patch_fault;" }).await.unwrap();
    let saved = Patches::create(&db, &candidate).await.unwrap();
    assert_eq!(saved.variant.revision, 0);
    db.runtime().close_and_drain().await;
}

async fn provider_cascade_clamps_patch_time(db: TestDatabase) {
    provider(&db).await;
    let saved = Patches::create(&db, &input(Contract::ChatCompletions, None))
        .await
        .unwrap();
    let future = 9_007_199_254_740_990_i64;
    db.execute_batch(format!(
        "UPDATE request_patch_variant SET updated_at={future} WHERE id={}",
        saved.variant.id
    ))
    .await
    .unwrap();
    Providers::delete_with_dependents(&db, 1).await.unwrap();
    assert_eq!(
        rows(
            &db,
            &format!(
                "SELECT CAST(updated_at AS TEXT) AS value FROM request_patch_variant WHERE id={} AND deleted_at IS NOT NULL",
                saved.variant.id
            )
        ),
        [future.to_string()]
    );
    assert_eq!(
        rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_patch_variant_version"
        ),
        ["1"]
    );
    db.runtime().close_and_drain().await;
}

macro_rules! both {
    ($sqlite:ident, $postgres:ident, $body:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            let mut resource = crate::bootstrap::Fixture::new(false);
            $body(resource.repository().await).await;
        }
        #[tokio::test]
        #[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
        async fn $postgres() {
            let mut resource = crate::bootstrap::Fixture::new(true);
            $body(resource.repository().await).await;
        }
    };
}
both!(
    sqlite_canonical_body_noop,
    postgres_canonical_body_noop,
    canonical_body_noop_and_business_history
);
both!(
    sqlite_eight_contracts,
    postgres_eight_contracts,
    all_eight_contracts_roundtrip_and_openrouter_background
);
both!(
    sqlite_empty_rules_rollback,
    postgres_empty_rules_rollback,
    empty_base_and_provider_suffix_are_rejected_atomically
);
both!(
    sqlite_failed_version_rollback,
    postgres_failed_version_rollback,
    version_insert_failure_rolls_back_claimed_root
);
both!(
    sqlite_provider_time_clamp,
    postgres_provider_time_clamp,
    provider_cascade_clamps_patch_time
);

#[path = "patch/commit_cases.rs"]
mod commit_cases;

#[path = "patch/registry_cases.rs"]
mod registry_cases;
#[path = "patch/version_cases.rs"]
mod version_cases;

async fn empty_owner_collection_does_not_access_closed_database(db: TestDatabase) {
    db.runtime().close_and_drain().await;
    assert!(
        Versions::list_by_provider_ids(&db, &[])
            .await
            .unwrap()
            .is_empty()
    );
    assert!(Versions::get(&db, 1).await.is_err());
}
both!(
    sqlite_empty_owner_collection,
    postgres_empty_owner_collection,
    empty_owner_collection_does_not_access_closed_database
);
