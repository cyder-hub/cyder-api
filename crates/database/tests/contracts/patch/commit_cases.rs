use cyder_database::{
    TestDatabase, catalog::CatalogRepository, logical_public_name::LogicalPublicNameRepository,
    provider::NewProvider, request_patch::RequestPatchVariantRepository, runtime::DatabaseRuntime,
};
use cyder_domain::{
    channel::ApiRequestContractId,
    enums::{ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement},
    logical_model::capability::{
        CapabilityLogicalModelRoot, CapabilityLogicalModelVersion, VersionedCapabilityLogicalModel,
    },
    model::{
        CapabilityModelRoot, CapabilityModelVersion, LogicalCapabilityPolicy, ModelCapability,
        ModelCapabilitySet, VersionedCapabilityModel,
    },
    request_patch::{RequestPatchRuleInput, RequestPatchVariantInput},
};
use serde_json::json;

pub(super) async fn seed_provider(database: &DatabaseRuntime, provider_id: i64) {
    let channel_config = cyder_domain::channel::ChannelConfig::Openai(Default::default());
    cyder_database::provider::ProviderRepository::create(
        database,
        &NewProvider {
            id: provider_id,
            provider_key: format!("patch-provider-{provider_id}"),
            name: format!("Patch Provider {provider_id}"),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: channel_config.channel_type(),
            channel_config,
        },
    )
    .await
    .expect("Channel Provider fixture should persist");
}

pub(super) async fn seed_model(
    database: &DatabaseRuntime,
    provider_id: i64,
    public_name: &str,
) -> VersionedCapabilityModel {
    let model_id = provider_id + 10_000;
    let version_id = provider_id + 20_000;
    let model = VersionedCapabilityModel {
        root: CapabilityModelRoot {
            id: model_id,
            provider_id,
            current_version_id: version_id,
            current_public_name: public_name.into(),
            revision: 0,
            deleted_at: None,
            created_at: 2,
            updated_at: 2,
        },
        current: CapabilityModelVersion {
            id: version_id,
            model_id,
            provider_id,
            public_name: public_name.into(),
            upstream_model_name: public_name.into(),
            is_enabled: true,
            direct_access_enabled: true,
            capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
            default_image_tool_model_id: None,
            created_at: 2,
        },
    };
    CatalogRepository::insert_model(database, model.clone())
        .await
        .unwrap();
    model
}

pub(super) async fn seed_logical_model(
    database: &DatabaseRuntime,
    target: &VersionedCapabilityModel,
    public_name: &str,
) {
    let logical_id = target.root.id + 30_000;
    let version_id = target.root.id + 40_000;
    CatalogRepository::insert_logical_model(
        database,
        VersionedCapabilityLogicalModel {
            root: CapabilityLogicalModelRoot {
                id: logical_id,
                current_version_id: version_id,
                current_public_name: public_name.into(),
                description: None,
                revision: 0,
                deleted_at: None,
                created_at: 3,
                updated_at: 3,
            },
            current: CapabilityLogicalModelVersion {
                id: version_id,
                logical_model_id: logical_id,
                public_name: public_name.into(),
                target_model_id: target.root.id,
                is_enabled: true,
                capability_policy: LogicalCapabilityPolicy::FollowTarget,
                created_at: 3,
            },
        },
        target,
    )
    .await
    .unwrap();
}

fn input(provider_id: i64, suffix: Option<&str>, target: &str) -> RequestPatchVariantInput {
    RequestPatchVariantInput {
        provider_id,
        request_contract: ApiRequestContractId::ChatCompletions,
        model_id: None,
        suffix: suffix.map(str::to_string),
        enabled: true,
        expose_in_models: false,
        rules: vec![RequestPatchRuleInput {
            placement: RequestPatchPlacement::Body,
            target: target.to_string(),
            operation: RequestPatchOperation::Set,
            value_json: Some(Some(json!(0.2))),
            description: None,
        }],
    }
}

async fn version_count(database: &TestDatabase) -> i64 {
    crate::support::rows(
        database,
        "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_patch_variant_version",
    )[0]
    .parse()
    .unwrap()
}

async fn terminal_variant_create_persists_version_and_ordinal_identity(database: &TestDatabase) {
    seed_provider(&database, 8101).await;
    let created = RequestPatchVariantRepository::create(
        &database,
        &input(8101, Some("fast"), "/options/temperature"),
    )
    .await
    .expect("Variant should persist");

    assert_eq!(
        created.variant.current_version_id,
        created.rules[0].version_id
    );
    assert_eq!(created.variant.current_suffix.as_deref(), Some("fast"));
    assert_eq!(created.variant.revision, 0);
    assert_eq!(created.rules[0].ordinal, 1);
    assert_eq!(created.rules[0].target, "/options/temperature");
}

async fn terminal_replace_appends_version_and_preserves_root_identity(database: &TestDatabase) {
    seed_provider(&database, 8201).await;
    let created = RequestPatchVariantRepository::create(
        &database,
        &input(8201, None, "/options/temperature"),
    )
    .await
    .unwrap();
    let replaced = RequestPatchVariantRepository::replace(
        &database,
        created.variant.id,
        &input(8201, None, "/options/top_p"),
    )
    .await
    .unwrap();

    assert_eq!(replaced.variant.id, created.variant.id);
    assert_eq!(replaced.variant.revision, created.variant.revision + 1);
    assert_ne!(
        replaced.variant.current_version_id,
        created.variant.current_version_id
    );
    assert_eq!(replaced.rules[0].ordinal, 1);
    assert_eq!(replaced.rules[0].target, "/options/top_p");
}

async fn model_scoped_variant_requires_actual_provider_owner(database: &TestDatabase) {
    seed_provider(&database, 8401).await;
    seed_provider(&database, 8402).await;
    let model = seed_model(database, 8401, "patch-model").await;
    let mut cross_provider = input(8402, Some("fast"), "/options/temperature");
    cross_provider.model_id = Some(model.root.id);
    assert!(
        RequestPatchVariantRepository::create(&database, &cross_provider)
            .await
            .is_err()
    );
    assert!(
        RequestPatchVariantRepository::list_by_provider(&database, 8402)
            .await
            .unwrap()
            .is_empty()
    );
}

async fn instance_and_contract_slots_are_independent_but_disabled_slots_stay_reserved(
    database: &TestDatabase,
) {
    seed_provider(&database, 8601).await;
    seed_provider(&database, 8602).await;
    let first =
        RequestPatchVariantRepository::create(&database, &input(8601, Some("fast"), "/options"))
            .await
            .unwrap();
    let other = RequestPatchVariantRepository::create(
        &database,
        &input(8602, Some("fast"), "/options/temperature"),
    )
    .await
    .unwrap();
    let mut different_contract = input(8601, Some("fast"), "/options/temperature");
    different_contract.request_contract = ApiRequestContractId::Responses;
    let responses = RequestPatchVariantRepository::create(&database, &different_contract)
        .await
        .unwrap();
    assert_ne!(first.variant.id, other.variant.id);
    assert_ne!(first.variant.id, responses.variant.id);
    assert_eq!(
        responses.variant.request_contract,
        ApiRequestContractId::Responses
    );
    let mut disabled = input(8601, Some("disabled"), "/disabled");
    disabled.enabled = false;
    RequestPatchVariantRepository::create(&database, &disabled)
        .await
        .unwrap();
    assert!(
        RequestPatchVariantRepository::create(&database, &disabled)
            .await
            .is_err()
    );
    assert_eq!(version_count(&database).await, 4);
    assert_eq!(
        RequestPatchVariantRepository::list_by_provider_ids(&database, &[8601])
            .await
            .unwrap()
            .len(),
        3
    );
    assert!(
        RequestPatchVariantRepository::list_by_provider_ids(&database, &[])
            .await
            .unwrap()
            .is_empty()
    );
    let mut illegal = different_contract;
    illegal.request_contract = ApiRequestContractId::GeminiCountTokens;
    assert!(
        RequestPatchVariantRepository::create(&database, &illegal)
            .await
            .is_err()
    );
    assert_eq!(version_count(&database).await, 4);
}

async fn model_tombstone_overrides_inheritance_without_releasing_cross_contract_name(
    database: &TestDatabase,
) {
    seed_provider(&database, 8801).await;
    let model = seed_model(database, 8801, "physical-model").await;
    seed_logical_model(database, &model, "logical").await;
    let provider = RequestPatchVariantRepository::create(
        &database,
        &input(8801, Some("quiet"), "/temperature"),
    )
    .await
    .unwrap();
    let mut responses = input(8801, Some("quiet"), "/top_p");
    responses.request_contract = ApiRequestContractId::Responses;
    let responses = RequestPatchVariantRepository::create(&database, &responses)
        .await
        .unwrap();
    let mut tombstone = input(8801, Some("quiet"), "/unused");
    tombstone.model_id = Some(model.root.id);
    tombstone.enabled = false;
    tombstone.rules.clear();
    let tombstone = RequestPatchVariantRepository::create(&database, &tombstone)
        .await
        .unwrap();
    let registry = LogicalPublicNameRepository::report(&database)
        .await
        .unwrap();
    assert!(registry.is_trusted());
    let derived = registry.find_trusted("logical-quiet").unwrap().unwrap();
    assert_eq!(
        registry
            .entries
            .iter()
            .filter(|entry| entry.public_name == "logical-quiet")
            .count(),
        1
    );
    assert_eq!(derived.provenance.len(), 2);
    assert!(
        derived
            .provenance
            .iter()
            .any(|p| p.variant_id == tombstone.variant.id
                && p.kind
                    == cyder_domain::logical_model::LogicalPublicNameProvenanceKind::ModelSuffix)
    );
    assert!(
        derived
            .provenance
            .iter()
            .any(|p| p.variant_id == responses.variant.id)
    );
    assert!(
        !derived
            .provenance
            .iter()
            .any(|p| p.variant_id == provider.variant.id)
    );
    let mut empty_enabled = input(8801, Some("missing"), "/unused");
    empty_enabled.model_id = Some(model.root.id);
    empty_enabled.rules.clear();
    let before = version_count(&database).await;
    assert!(
        RequestPatchVariantRepository::create(&database, &empty_enabled)
            .await
            .is_err()
    );
    assert_eq!(version_count(&database).await, before);
    empty_enabled.suffix = Some("quiet".into());
    let enabled =
        RequestPatchVariantRepository::replace(database, tombstone.variant.id, &empty_enabled)
            .await
            .unwrap();
    assert!(enabled.variant.is_enabled);
    assert!(enabled.rules.is_empty());
}

async fn main_replace_rolls_back_root_cas_when_version_insert_fails(database: &TestDatabase) {
    seed_provider(&database, 8901).await;
    let original = input(8901, None, "/temperature");
    let created = RequestPatchVariantRepository::create(&database, &original)
        .await
        .unwrap();
    let noop = RequestPatchVariantRepository::replace(&database, created.variant.id, &original)
        .await
        .unwrap();
    assert_eq!(noop, created);
    assert_eq!(version_count(&database).await, 1);
    let failure_trigger = match database.runtime().backend() {
        cyder_database::runtime::DatabaseBackendKind::Sqlite =>
            "CREATE TRIGGER fixture_reject_patch_append BEFORE INSERT ON request_patch_variant_version
             WHEN NEW.id <> {initial_version_id} BEGIN SELECT RAISE(ABORT, 'fixture version insert rejection'); END;",
        cyder_database::runtime::DatabaseBackendKind::Postgres =>
            "CREATE FUNCTION fixture_reject_patch_append() RETURNS trigger LANGUAGE plpgsql AS $b$
             BEGIN IF NEW.id <> {initial_version_id} THEN RAISE EXCEPTION 'fixture version insert rejection'; END IF;
             RETURN NEW; END $b$;
             CREATE TRIGGER fixture_reject_patch_append BEFORE INSERT ON request_patch_variant_version
             FOR EACH ROW EXECUTE FUNCTION fixture_reject_patch_append();",
    };
    database
        .execute_batch(failure_trigger.replace(
            "{initial_version_id}",
            &created.variant.current_version_id.to_string(),
        ))
        .await
        .unwrap();
    let replacement = input(8901, None, "/top_p");
    assert!(
        RequestPatchVariantRepository::replace(&database, created.variant.id, &replacement)
            .await
            .is_err()
    );
    assert_eq!(
        RequestPatchVariantRepository::get(&database, created.variant.id)
            .await
            .unwrap(),
        created
    );
    assert_eq!(version_count(&database).await, 1);
}

async fn body_ancestor_conflict_rejects_commit_without_writes(database: &TestDatabase) {
    seed_provider(database, 8301).await;
    RequestPatchVariantRepository::create(database, &input(8301, None, "/options"))
        .await
        .unwrap();
    let before = crate::support::snapshot(database);
    assert!(
        RequestPatchVariantRepository::create(
            database,
            &input(8301, Some("fast"), "/options/temperature")
        )
        .await
        .is_err()
    );
    assert_eq!(crate::support::snapshot(database), before);
}

async fn concurrent_direct_replaces_use_committed_current_revision(database: &TestDatabase) {
    seed_provider(database, 8701).await;
    let created = RequestPatchVariantRepository::create(database, &input(8701, None, "/options"))
        .await
        .unwrap();
    let variant = created.variant.id;
    let left_runtime = database.runtime();
    let right_runtime = database.runtime();
    let left = tokio::spawn(async move {
        RequestPatchVariantRepository::replace(&left_runtime, variant, &input(8701, None, "/left"))
            .await
    });
    let right = tokio::spawn(async move {
        RequestPatchVariantRepository::replace(
            &right_runtime,
            variant,
            &input(8701, None, "/right"),
        )
        .await
    });
    let left = left.await.unwrap().unwrap();
    let right = right.await.unwrap().unwrap();
    assert_ne!(
        left.variant.current_version_id,
        right.variant.current_version_id
    );
    let mut revisions = [left.variant.revision, right.variant.revision];
    revisions.sort();
    assert_eq!(revisions, [1, 2]);
    assert_eq!(version_count(database).await, 3);
    assert_eq!(
        RequestPatchVariantRepository::get(database, variant)
            .await
            .unwrap()
            .variant
            .revision,
        2
    );
}

async fn suffix_replace_delete_are_ordinary_atomic_commits(database: &TestDatabase) {
    seed_provider(database, 9001).await;
    let model = seed_model(database, 9001, "physical").await;
    seed_logical_model(database, &model, "logical").await;
    let created =
        RequestPatchVariantRepository::create(database, &input(9001, Some("fast"), "/temperature"))
            .await
            .unwrap();
    let replaced = RequestPatchVariantRepository::replace(
        database,
        created.variant.id,
        &input(9001, Some("safe"), "/temperature"),
    )
    .await
    .unwrap();
    let report = LogicalPublicNameRepository::report(database).await.unwrap();
    assert!(report.find_trusted("logical-fast").unwrap().is_none());
    assert!(report.find_trusted("logical-safe").unwrap().is_some());
    let deleted = RequestPatchVariantRepository::soft_delete(database, created.variant.id)
        .await
        .unwrap();
    assert!(deleted.variant.deleted_at.is_some());
    assert!(deleted.variant.is_enabled);
    assert_eq!(
        deleted.variant.current_version_id,
        replaced.variant.current_version_id
    );
    assert_eq!(deleted.rules, replaced.rules);
    assert_eq!(version_count(database).await, 2);
    assert!(
        LogicalPublicNameRepository::report(database)
            .await
            .unwrap()
            .find_trusted("logical-safe")
            .unwrap()
            .is_none()
    );
}

async fn channel_round_trip_preserves_patch_bytes_and_allows_direct_replace(
    database: &TestDatabase,
) {
    seed_provider(&database, 8501).await;
    let model = seed_model(database, 8501, "patch-model").await;
    let mut original = input(8501, None, "/options/temperature");
    original.model_id = Some(model.root.id);
    let created = RequestPatchVariantRepository::create(&database, &original)
        .await
        .unwrap();
    let mut replacement = original.clone();
    replacement.rules[0].value_json = Some(Some(json!(0.7)));
    for (id, config) in [
        (
            8502,
            cyder_domain::channel::ChannelConfig::Gemini(
                cyder_domain::channel::KnownApiRootConfig::for_channel(
                    cyder_domain::channel::ChannelType::Gemini,
                ),
            ),
        ),
        (
            8503,
            cyder_domain::channel::ChannelConfig::Openai(Default::default()),
        ),
    ] {
        let provider = cyder_database::provider::ProviderVersionedRepository::get(&database, 8501)
            .await
            .unwrap();
        cyder_database::provider::ProviderVersionedRepository::update_provider(
            &database,
            8501,
            provider.root.revision,
            id,
            id,
            cyder_domain::provider::ProviderVersionDraft {
                name: provider.root.name.clone(),
                is_enabled: provider.current.is_enabled,
                credential_selection_mode: provider.current.credential_selection_mode.clone(),
                channel_type: config.channel_type(),
                channel_config: config,
            },
        )
        .await
        .unwrap();
        assert_eq!(
            RequestPatchVariantRepository::get(&database, created.variant.id)
                .await
                .unwrap(),
            created
        );
        assert_eq!(version_count(&database).await, 1);
    }
    let replaced =
        RequestPatchVariantRepository::replace(database, created.variant.id, &replacement)
            .await
            .unwrap();
    assert_eq!(replaced.variant.id, created.variant.id);
    assert_eq!(replaced.variant.revision, 1);
    assert_eq!(replaced.rules[0].value_json.as_deref(), Some("0.7"));
    assert_eq!(version_count(&database).await, 2);
}

macro_rules! main_cases {
    ($sqlite:ident, $postgres:ident, $body:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            let mut resource = crate::bootstrap::Fixture::new(false);
            let database = resource.repository().await;
            $body(&database).await;
            database.runtime().close_and_drain().await;
        }
        #[tokio::test]
        #[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
        async fn $postgres() {
            let mut resource = crate::bootstrap::Fixture::new(true);
            let database = resource.repository().await;
            $body(&database).await;
            database.runtime().close_and_drain().await;
        }
    };
}
main_cases!(
    sqlite_terminal_variant_create_persists_version_and_ordinal_identity,
    postgres_terminal_variant_create_persists_version_and_ordinal_identity,
    terminal_variant_create_persists_version_and_ordinal_identity
);
main_cases!(
    sqlite_terminal_replace_appends_version_and_preserves_root_identity,
    postgres_terminal_replace_appends_version_and_preserves_root_identity,
    terminal_replace_appends_version_and_preserves_root_identity
);
main_cases!(
    sqlite_model_scoped_variant_requires_actual_provider_owner,
    postgres_model_scoped_variant_requires_actual_provider_owner,
    model_scoped_variant_requires_actual_provider_owner
);
main_cases!(
    sqlite_instance_and_contract_slots_are_independent_but_disabled_slots_stay_reserved,
    postgres_instance_and_contract_slots_are_independent_but_disabled_slots_stay_reserved,
    instance_and_contract_slots_are_independent_but_disabled_slots_stay_reserved
);
main_cases!(
    sqlite_model_tombstone_overrides_inheritance_without_releasing_cross_contract_name,
    postgres_model_tombstone_overrides_inheritance_without_releasing_cross_contract_name,
    model_tombstone_overrides_inheritance_without_releasing_cross_contract_name
);
main_cases!(
    sqlite_main_replace_rolls_back_root_cas_when_version_insert_fails,
    postgres_main_replace_rolls_back_root_cas_when_version_insert_fails,
    main_replace_rolls_back_root_cas_when_version_insert_fails
);
main_cases!(
    sqlite_body_ancestor_conflict_rejects_commit_without_writes,
    postgres_body_ancestor_conflict_rejects_commit_without_writes,
    body_ancestor_conflict_rejects_commit_without_writes
);
main_cases!(
    sqlite_concurrent_direct_replaces_use_committed_current_revision,
    postgres_concurrent_direct_replaces_use_committed_current_revision,
    concurrent_direct_replaces_use_committed_current_revision
);
main_cases!(
    sqlite_suffix_replace_delete_are_ordinary_atomic_commits,
    postgres_suffix_replace_delete_are_ordinary_atomic_commits,
    suffix_replace_delete_are_ordinary_atomic_commits
);
main_cases!(
    sqlite_channel_round_trip_preserves_patch_bytes_and_allows_direct_replace,
    postgres_channel_round_trip_preserves_patch_bytes_and_allows_direct_replace,
    channel_round_trip_preserves_patch_bytes_and_allows_direct_replace
);
