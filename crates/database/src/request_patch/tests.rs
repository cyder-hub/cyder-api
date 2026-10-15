use super::*;
use crate::TestDatabase;
use crate::catalog_v2::CatalogV2Repository;
use crate::provider::NewProvider;
use cyder_domain::request_patch::{RequestPatchRuleInput, RequestPatchVariantInput};
use cyder_domain::{
    enums::ProviderApiKeyMode,
    logical_model::capability::{
        CapabilityLogicalModelRoot, CapabilityLogicalModelVersion, VersionedCapabilityLogicalModel,
    },
    model::{
        CapabilityModelRoot, CapabilityModelVersion, LogicalCapabilityPolicy, ModelCapability,
        ModelCapabilitySet, VersionedCapabilityModel,
    },
};
use serde_json::json;

pub(super) async fn seed_provider(database: &DatabaseRuntime, provider_id: i64) {
    let channel_config = cyder_domain::channel::ChannelConfig::Openai(Default::default());
    crate::provider::ProviderRepository::create(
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
            config_structure_version: cyder_domain::channel::CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config,
        },
    )
    .await
    .expect("Channel Provider fixture should persist");
}

async fn seed_model(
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
    CatalogV2Repository::insert_model(database, model.clone())
        .await
        .unwrap();
    model
}

async fn seed_logical_model(
    database: &DatabaseRuntime,
    target: &VersionedCapabilityModel,
    public_name: &str,
) {
    let logical_id = target.root.id + 30_000;
    let version_id = target.root.id + 40_000;
    CatalogV2Repository::insert_logical_model(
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

#[tokio::test]
async fn terminal_variant_create_persists_version_and_ordinal_identity() {
    let database =
        TestDatabase::new_sqlite_phase1_for_test("patch-terminal-create.sqlite", 1_700_000_000_000)
            .await;
    exercise_terminal_variant_create_persists_version_and_ordinal_identity(&database).await;
}

async fn exercise_terminal_variant_create_persists_version_and_ordinal_identity(
    database: &TestDatabase,
) {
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

#[tokio::test]
async fn terminal_replace_appends_version_and_preserves_root_identity() {
    let database = TestDatabase::new_sqlite_phase1_for_test(
        "patch-terminal-replace.sqlite",
        1_700_000_000_000,
    )
    .await;
    exercise_terminal_replace_appends_version_and_preserves_root_identity(&database).await;
}

async fn exercise_terminal_replace_appends_version_and_preserves_root_identity(
    database: &TestDatabase,
) {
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

#[tokio::test]
async fn preview_reports_body_ancestor_conflict_without_writing() {
    let database = TestDatabase::new_sqlite_phase1_for_test(
        "patch-terminal-preview.sqlite",
        1_700_000_000_000,
    )
    .await;
    exercise_preview_reports_body_ancestor_conflict_without_writing(&database).await;
}

async fn exercise_preview_reports_body_ancestor_conflict_without_writing(database: &TestDatabase) {
    seed_provider(&database, 8301).await;
    RequestPatchVariantRepository::create(&database, &input(8301, Some("fast"), "/options"))
        .await
        .unwrap();
    let preview = RequestPatchVariantRepository::preview(
        &database,
        &input(8301, Some("fast"), "/options/temperature"),
        None,
    )
    .await
    .unwrap();
    assert!(!preview.valid);
    assert_eq!(preview.conflicts.len(), 1);
    assert_eq!(
        RequestPatchVariantRepository::list_by_provider(&database, 8301)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn model_scoped_variant_requires_actual_provider_owner() {
    let database =
        TestDatabase::new_sqlite_phase1_for_test("patch-terminal-scope.sqlite", 1_700_000_000_000)
            .await;
    exercise_model_scoped_variant_requires_actual_provider_owner(&database).await;
}

async fn exercise_model_scoped_variant_requires_actual_provider_owner(database: &TestDatabase) {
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

#[derive(diesel::QueryableByName)]
struct CountRow {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    count: i64,
}
async fn version_count(database: &DatabaseRuntime) -> i64 {
    database
        .run_db(DatabaseWorkload::Foreground, |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, no_models, {
                    diesel_async::RunQueryDsl::get_result::<CountRow>(
                        diesel::sql_query(
                            "SELECT count(*) AS count FROM request_patch_variant_version",
                        ),
                        &mut **conn,
                    )
                    .await
                    .map(|row| row.count)
                    .map_err(PersistenceError::from)
                })
            })
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn channel_round_trip_preserves_patch_bytes_and_rejects_each_stale_apply() {
    let database = TestDatabase::new_sqlite_phase1_for_test(
        "patch-channel-roundtrip.sqlite",
        1_700_000_000_000,
    )
    .await;
    exercise_channel_round_trip_preserves_patch_bytes_and_rejects_each_stale_apply(&database).await;
}

async fn exercise_channel_round_trip_preserves_patch_bytes_and_rejects_each_stale_apply(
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
        let preview = RequestPatchVariantRepository::preview_replace_public_names(
            &database,
            created.variant.id,
            &replacement,
        )
        .await
        .unwrap();
        let provider = crate::provider::ProviderVersionedRepository::get(&database, 8501)
            .await
            .unwrap();
        crate::provider::ProviderVersionedRepository::update_provider(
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
                config_structure_version: cyder_domain::channel::CHANNEL_CONFIG_STRUCTURE_VERSION,
                channel_config: config,
            },
        )
        .await
        .unwrap();
        assert!(matches!(
            RequestPatchVariantRepository::apply_replace(
                &database,
                created.variant.id,
                &replacement,
                preview.impact.contract_version(),
                preview.state_fingerprint
            )
            .await,
            Err(RequestPatchMutationError::PublicName(
                LogicalPublicNameRepositoryError::StateConflict { .. }
            ))
        ));
        assert_eq!(
            RequestPatchVariantRepository::get(&database, created.variant.id)
                .await
                .unwrap(),
            created
        );
        assert_eq!(version_count(&database).await, 1);
    }
    let preview = RequestPatchVariantRepository::preview_replace_public_names(
        &database,
        created.variant.id,
        &replacement,
    )
    .await
    .unwrap();
    let replaced = RequestPatchVariantRepository::apply_replace(
        &database,
        created.variant.id,
        &replacement,
        preview.impact.contract_version(),
        preview.state_fingerprint,
    )
    .await
    .unwrap();
    assert_eq!(replaced.variant.id, created.variant.id);
    assert_eq!(replaced.variant.revision, 1);
    assert_eq!(replaced.rules[0].value_json.as_deref(), Some("0.7"));
    assert_eq!(version_count(&database).await, 2);
}

#[tokio::test]
async fn instance_and_contract_slots_are_independent_but_disabled_slots_stay_reserved() {
    let database = TestDatabase::new_sqlite_phase1_for_test(
        "patch-instance-contract-slots.sqlite",
        1_700_000_000_000,
    )
    .await;
    exercise_instance_and_contract_slots_are_independent_but_disabled_slots_stay_reserved(
        &database,
    )
    .await;
}

async fn exercise_instance_and_contract_slots_are_independent_but_disabled_slots_stay_reserved(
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

#[tokio::test]
async fn concurrent_applies_recompute_fingerprint_inside_name_transaction() {
    let database = TestDatabase::new_sqlite_phase1_for_test(
        "patch-concurrent-applies.sqlite",
        1_700_000_000_000,
    )
    .await;
    exercise_concurrent_applies_recompute_fingerprint_inside_name_transaction(&database).await;
}

async fn exercise_concurrent_applies_recompute_fingerprint_inside_name_transaction(
    database: &TestDatabase,
) {
    seed_provider(&database, 8701).await;
    let created = RequestPatchVariantRepository::create(&database, &input(8701, None, "/options"))
        .await
        .unwrap();
    let left = input(8701, None, "/left");
    let right = input(8701, None, "/right");
    let lp = RequestPatchVariantRepository::preview_replace_public_names(
        &database,
        created.variant.id,
        &left,
    )
    .await
    .unwrap();
    let rp = RequestPatchVariantRepository::preview_replace_public_names(
        &database,
        created.variant.id,
        &right,
    )
    .await
    .unwrap();
    let variant_id = created.variant.id;
    let left_runtime = database.runtime();
    let right_runtime = database.runtime();
    let left = tokio::spawn(async move {
        RequestPatchVariantRepository::apply_replace(
            &left_runtime,
            variant_id,
            &left,
            lp.impact.contract_version(),
            lp.state_fingerprint,
        )
        .await
    });
    let right = tokio::spawn(async move {
        RequestPatchVariantRepository::apply_replace(
            &right_runtime,
            variant_id,
            &right,
            rp.impact.contract_version(),
            rp.state_fingerprint,
        )
        .await
    });
    let results = [left.await.unwrap(), right.await.unwrap()];
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|r| matches!(
                r,
                Err(RequestPatchMutationError::PublicName(
                    LogicalPublicNameRepositoryError::StateConflict { .. }
                ))
            ))
            .count(),
        1
    );
    assert_eq!(version_count(&database).await, 2);
    assert_eq!(
        RequestPatchVariantRepository::get(&database, variant_id)
            .await
            .unwrap()
            .variant
            .revision,
        1
    );
}

#[tokio::test]
async fn model_tombstone_overrides_inheritance_without_releasing_cross_contract_name() {
    let database =
        TestDatabase::new_sqlite_phase1_for_test("patch-model-tombstone.sqlite", 1_700_000_000_000)
            .await;
    exercise_model_tombstone_overrides_inheritance_without_releasing_cross_contract_name(&database)
        .await;
}

async fn exercise_model_tombstone_overrides_inheritance_without_releasing_cross_contract_name(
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
    let preview = RequestPatchVariantRepository::preview_replace_public_names(
        &database,
        tombstone.variant.id,
        &empty_enabled,
    )
    .await
    .unwrap();
    let enabled = RequestPatchVariantRepository::apply_replace(
        &database,
        tombstone.variant.id,
        &empty_enabled,
        preview.impact.contract_version(),
        preview.state_fingerprint,
    )
    .await
    .unwrap();
    assert!(enabled.variant.is_enabled);
    assert!(enabled.rules.is_empty());
}

#[tokio::test]
async fn main_replace_rolls_back_root_cas_when_version_insert_fails() {
    let database = TestDatabase::new_sqlite_phase1_for_test(
        "patch-main-cas-rollback.sqlite",
        1_700_000_000_000,
    )
    .await;
    exercise_main_replace_rolls_back_root_cas_when_version_insert_fails(&database).await;
}

async fn exercise_main_replace_rolls_back_root_cas_when_version_insert_fails(
    database: &TestDatabase,
) {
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
        crate::runtime::DatabaseBackendKind::Sqlite =>
            "CREATE TRIGGER fixture_reject_patch_append BEFORE INSERT ON request_patch_variant_version
             WHEN NEW.id <> {initial_version_id} BEGIN SELECT RAISE(ABORT, 'fixture version insert rejection'); END;",
        crate::runtime::DatabaseBackendKind::Postgres =>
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

#[tokio::test]
async fn destructive_suffix_replace_and_delete_require_preview_without_partial_writes() {
    let database = TestDatabase::new_sqlite_phase1_for_test(
        "patch-main-destructive-preview.sqlite",
        1_700_000_000_000,
    )
    .await;
    exercise_destructive_suffix_replace_and_delete_require_preview_without_partial_writes(
        &database,
    )
    .await;
}

async fn exercise_destructive_suffix_replace_and_delete_require_preview_without_partial_writes(
    database: &TestDatabase,
) {
    seed_provider(&database, 9001).await;
    let model = seed_model(database, 9001, "physical").await;
    seed_logical_model(database, &model, "logical").await;
    let created = RequestPatchVariantRepository::create(
        &database,
        &input(9001, Some("fast"), "/temperature"),
    )
    .await
    .unwrap();
    let replacement = input(9001, Some("safe"), "/temperature");
    assert!(matches!(
        RequestPatchVariantRepository::replace(&database, created.variant.id, &replacement).await,
        Err(RequestPatchMutationError::PreviewRequired {
            operation: RequestPatchPublicNameMutationOperation::Replace,
            ..
        })
    ));
    assert_eq!(
        RequestPatchVariantRepository::get(&database, created.variant.id)
            .await
            .unwrap(),
        created
    );
    assert_eq!(version_count(&database).await, 1);
    let preview = RequestPatchVariantRepository::preview_replace_public_names(
        &database,
        created.variant.id,
        &replacement,
    )
    .await
    .unwrap();
    assert_eq!(
        preview.classification,
        RequestPatchPublicNameMutationClass::Destructive
    );
    assert!(matches!(
        RequestPatchVariantRepository::apply_replace(
            &database,
            created.variant.id,
            &replacement,
            1,
            preview.state_fingerprint
        )
        .await,
        Err(RequestPatchMutationError::PublicName(
            LogicalPublicNameRepositoryError::UnsupportedContractVersion { actual: 1 }
        ))
    ));
    assert_eq!(version_count(&database).await, 1);
    let replaced = RequestPatchVariantRepository::apply_replace(
        &database,
        created.variant.id,
        &replacement,
        preview.impact.contract_version(),
        preview.state_fingerprint,
    )
    .await
    .unwrap();
    let report = LogicalPublicNameRepository::report(&database)
        .await
        .unwrap();
    assert!(report.find_trusted("logical-fast").unwrap().is_none());
    assert!(report.find_trusted("logical-safe").unwrap().is_some());
    assert!(matches!(
        RequestPatchVariantRepository::soft_delete(&database, created.variant.id).await,
        Err(RequestPatchMutationError::PreviewRequired {
            operation: RequestPatchPublicNameMutationOperation::Delete,
            ..
        })
    ));
    assert_eq!(
        RequestPatchVariantRepository::get(&database, created.variant.id)
            .await
            .unwrap(),
        replaced
    );
    let preview =
        RequestPatchVariantRepository::preview_delete_public_names(&database, created.variant.id)
            .await
            .unwrap();
    let deleted = RequestPatchVariantRepository::apply_soft_delete(
        &database,
        created.variant.id,
        preview.impact.contract_version(),
        preview.state_fingerprint,
    )
    .await
    .unwrap();
    assert!(deleted.variant.deleted_at.is_some());
    assert!(
        deleted.variant.is_enabled,
        "deletion must not rewrite the immutable user flag"
    );
    assert_eq!(
        deleted.variant.current_version_id,
        replaced.variant.current_version_id
    );
    assert_eq!(deleted.rules, replaced.rules);
    assert_eq!(version_count(&database).await, 2);
    assert!(
        LogicalPublicNameRepository::report(&database)
            .await
            .unwrap()
            .find_trusted("logical-safe")
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
#[ignore = "requires dedicated single-loopback PostgreSQL 17 CYDER_TEST_POSTGRES_URL; run this reset suite alone"]
async fn postgres_main_patch_repository_contract_suite() {
    const POSTGRES_DATABASE: &str = "cyder_database_refactor_phase1_test";
    let database_url =
        std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated test URL required");
    let host_port = database_url
        .strip_prefix("postgres://")
        .or_else(|| database_url.strip_prefix("postgresql://"))
        .and_then(|u| u.split_once('/'))
        .filter(|(_, db)| *db == POSTGRES_DATABASE)
        .map(|(authority, _)| authority.rsplit('@').next().unwrap_or_default());
    assert!(
        !database_url.contains('?')
            && !database_url.contains('#')
            && host_port.is_some_and(|h| h
                .strip_prefix("127.0.0.1:")
                .or_else(|| h.strip_prefix("localhost:"))
                .or_else(|| h.strip_prefix("[::1]:"))
                .is_some_and(|p| !p.is_empty()
                    && p.bytes().all(|b| b.is_ascii_digit())
                    && p.parse::<u16>().is_ok_and(|p| p != 0))),
        "main Patch PG reset requires dedicated single-loopback URL without overrides"
    );

    // Each existing contract case receives a fresh dedicated schema. Normal
    // SQLite cases remain default-parallel; this one destructive PG suite must
    // run alone, never concurrently with another dedicated reset test group.
    for case in 0..10 {
        let database =
            TestDatabase::new_postgres_phase1_for_test(&database_url, 1_700_000_000_000).await;
        match case {
            0 => exercise_terminal_variant_create_persists_version_and_ordinal_identity(&database).await,
            1 => exercise_terminal_replace_appends_version_and_preserves_root_identity(&database).await,
            2 => exercise_preview_reports_body_ancestor_conflict_without_writing(&database).await,
            3 => exercise_model_scoped_variant_requires_actual_provider_owner(&database).await,
            4 => exercise_channel_round_trip_preserves_patch_bytes_and_rejects_each_stale_apply(&database).await,
            5 => exercise_instance_and_contract_slots_are_independent_but_disabled_slots_stay_reserved(&database).await,
            6 => exercise_concurrent_applies_recompute_fingerprint_inside_name_transaction(&database).await,
            7 => exercise_model_tombstone_overrides_inheritance_without_releasing_cross_contract_name(&database).await,
            8 => exercise_main_replace_rolls_back_root_cas_when_version_insert_fails(&database).await,
            9 => exercise_destructive_suffix_replace_and_delete_require_preview_without_partial_writes(&database).await,
            _ => unreachable!(),
        }
    }
}
