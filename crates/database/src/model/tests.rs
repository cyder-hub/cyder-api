use super::*;
use crate::_sqlite_schema::*;
use crate::TestDatabase;
use crate::provider::NewProvider;
use crate::request_patch::RequestPatchVariantRepository;
use cyder_domain::enums::{
    ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement, UpstreamProfileType,
};
use cyder_domain::request_patch::{RequestPatchRuleInput, RequestPatchVariantInput};
use serde_json::Value;

struct TestSqliteDb {
    _temp_dir: tempfile::TempDir,
    conn: diesel::SqliteConnection,
}

fn sqlite_connection() -> TestSqliteDb {
    let (temp_dir, conn) =
        crate::open_test_sqlite_connection_with_migrations("model-summary.sqlite");
    TestSqliteDb {
        _temp_dir: temp_dir,
        conn,
    }
}

fn seed_provider(
    conn: &mut diesel::SqliteConnection,
    id: i64,
    provider_key_val: &str,
    name_val: &str,
) {
    use crate::provider::_sqlite_model::*;
    use crate::provider::NewUpstreamSource;
    use crate::provider::source::_sqlite_model::NewUpstreamSourceDb;

    let now = 1_000_000;
    let data = NewProvider {
        id,
        provider_key: provider_key_val.to_string(),
        name: name_val.to_string(),
        is_enabled: true,
        created_at: now,
        updated_at: now,
        provider_api_key_mode: ProviderApiKeyMode::Queue,
    };

    diesel::insert_into(provider::table)
        .values(NewProviderDb::to_db(&data))
        .execute(conn)
        .expect("provider seed should succeed");

    let source = NewUpstreamSource {
        id,
        provider_id: id,
        profile_type: UpstreamProfileType::Openai,
        base_url: "https://example.com/v1".to_string(),
        use_proxy: false,
        is_enabled: true,
        is_default: true,
        created_at: now,
        updated_at: now,
        ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
    };
    diesel::insert_into(upstream_source::table)
        .values(NewUpstreamSourceDb::to_db(&source))
        .execute(conn)
        .expect("upstream source seed should succeed");
}

fn seed_model(
    conn: &mut diesel::SqliteConnection,
    id: i64,
    provider_id_val: i64,
    model_name_val: &str,
    real_model_name_val: Option<&str>,
    is_enabled_val: bool,
) {
    use crate::model::_sqlite_model::*;

    let now = 1_000_000;
    let data = NewModel {
        id,
        provider_id: provider_id_val,
        model_name: model_name_val.to_string(),
        real_model_name: real_model_name_val.map(ToString::to_string),
        model_kind: ModelKind::Chat,
        source_selection_mode: "INHERIT_ALL".to_string(),
        billing_mode: BillingMode::Metered,
        is_enabled: is_enabled_val,
        is_direct_access_enabled: true,
        created_at: now,
        updated_at: now,
    };

    diesel::insert_into(model::table)
        .values(NewModelDb::to_db(&data))
        .execute(conn)
        .expect("model seed should succeed");
}

fn model_summaries(conn: &mut diesel::SqliteConnection) -> Vec<ModelSummaryItem> {
    let rows = model::table
        .inner_join(provider::table.on(provider::dsl::id.eq(model::dsl::provider_id)))
        .filter(provider::dsl::deleted_at.is_null())
        .filter(model::dsl::deleted_at.is_null())
        .order((provider::dsl::name.asc(), model::dsl::model_name.asc()))
        .select((
            model::dsl::id,
            model::dsl::provider_id,
            provider::dsl::provider_key,
            provider::dsl::name,
            model::dsl::model_name,
            model::dsl::real_model_name,
            model::dsl::model_kind,
            model::dsl::source_selection_mode,
            model::dsl::billing_mode,
            model::dsl::is_enabled,
            model::dsl::is_direct_access_enabled,
        ))
        .load::<(
            i64,
            i64,
            String,
            String,
            String,
            Option<String>,
            DbModelKind,
            String,
            DbBillingMode,
            bool,
            bool,
        )>(conn)
        .expect("model summary rows should load");

    rows.into_iter()
        .map(
            |(
                id,
                provider_id,
                provider_key,
                provider_name,
                model_name,
                real_model_name,
                model_kind,
                source_selection_mode,
                billing_mode,
                is_enabled,
                is_direct_access_enabled,
            )| ModelSummaryItem {
                id,
                provider_id,
                provider_key,
                provider_name,
                model_name,
                real_model_name,
                model_kind: model_kind.into(),
                source_selection_mode,
                billing_mode: billing_mode.into(),
                is_enabled,
                is_direct_access_enabled,
            },
        )
        .collect()
}

#[test]
fn model_summary_list_returns_provider_context() {
    let mut db = sqlite_connection();
    seed_provider(&mut db.conn, 11, "alpha", "Alpha Provider");
    seed_provider(&mut db.conn, 12, "beta", "Beta Provider");
    seed_model(&mut db.conn, 21, 12, "zeta", Some("zeta-real"), true);
    seed_model(&mut db.conn, 22, 11, "alpha-model", None, false);
    seed_model(&mut db.conn, 23, 11, "beta-model", Some("beta-real"), true);

    let rows = model_summaries(&mut db.conn);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].provider_name, "Alpha Provider");
    assert_eq!(rows[0].model_name, "alpha-model");
    assert_eq!(rows[0].provider_key, "alpha");
    assert_eq!(rows[0].real_model_name, None);
    assert!(!rows[0].is_enabled);
    assert!(rows[0].is_direct_access_enabled);

    assert_eq!(rows[1].model_name, "beta-model");
    assert_eq!(rows[1].provider_key, "alpha");
    assert_eq!(rows[2].provider_name, "Beta Provider");
    assert_eq!(rows[2].model_name, "zeta");
    assert_eq!(rows[2].real_model_name.as_deref(), Some("zeta-real"));
    assert!(rows.iter().all(|model| model.is_direct_access_enabled));
}

#[test]
fn model_detail_contract_uses_variant_aggregate_fields() {
    let detail = StoredModelDetail {
        model: Model {
            id: 22,
            provider_id: 11,
            model_name: "alpha-model".to_string(),
            real_model_name: None,
            model_kind: ModelKind::Chat,
            source_selection_mode: "INHERIT_ALL".to_string(),
            billing_mode: BillingMode::Metered,
            deleted_at: None,
            is_enabled: true,
            is_direct_access_enabled: false,
            created_at: 1,
            updated_at: 1,
        },
        request_patch_variants: vec![],
    };

    let value = serde_json::to_value(detail).expect("model detail should serialize");
    let object = value
        .as_object()
        .expect("detail should serialize as object");
    assert!(matches!(
        object.get("request_patch_variants"),
        Some(Value::Array(_))
    ));
    assert!(object.get("request_patches").is_none());
    assert!(object.get("custom_fields").is_none());
}

#[tokio::test]
async fn model_soft_delete_preserves_source_bound_variants_for_recovery() {
    let database = TestDatabase::new_sqlite_default("model-delete-preserves-variants.sqlite").await;
    (async {
        let provider = crate::provider::ProviderRepository::create(
            &database,
            &NewProvider {
                id: 71,
                provider_key: "model-delete-provider".to_string(),
                name: "Model Delete Provider".to_string(),
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
                provider_api_key_mode: ProviderApiKeyMode::Queue,
            },
            &crate::provider::NewUpstreamSource {
                id: 72,
                provider_id: 71,
                profile_type: UpstreamProfileType::Openai,
                base_url: "https://model-delete.example/v1".to_string(),
                use_proxy: false,
                is_enabled: true,
                is_default: true,
                created_at: 1,
                updated_at: 1,
                ..crate::provider::NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
            },
        )
        .await
        .expect("provider should be created");
        let model = crate::model::ModelRepository::create(
            &database,
            provider.provider.id,
            "recoverable-model",
            None,
            ModelKind::Chat,
            cyder_domain::enums::BillingMode::Metered,
            true,
        )
        .await
        .expect("model should be created");
        let variant = RequestPatchVariantRepository::create(
            &database,
            &RequestPatchVariantInput {
                source_id: 72,
                model_id: Some(model.id),
                suffix: Some("fast".to_string()),
                enabled: true,
                expose_in_models: false,
                rules: vec![RequestPatchRuleInput {
                    placement: RequestPatchPlacement::Body,
                    target: "/options/temperature".to_string(),
                    operation: RequestPatchOperation::Set,
                    value_json: Some(Some(serde_json::json!(0.2))),
                    description: None,
                }],
            },
        )
        .await
        .expect("model Variant should be created");

        assert_eq!(
            crate::model::ModelRepository::delete_with_dependents(&database, model.id)
                .await
                .expect("model delete")
                .updated,
            1
        );
        assert!(
            crate::model::ModelRepository::get_by_id(&database, model.id)
                .await
                .is_err()
        );
        let historical = RequestPatchVariantRepository::list_by_model_ids_including_deleted(
            &database,
            &[model.id],
        )
        .await
        .expect("historical model Variants should load");
        assert_eq!(historical.len(), 1);
        assert_eq!(historical[0].variant.id, variant.variant.id);
        assert!(historical[0].variant.deleted_at.is_none());
        assert_eq!(historical[0].rules.len(), 1);
    })
    .await;
}

#[tokio::test]
async fn model_direct_access_defaults_updates_and_soft_delete_closes_it() {
    let database = TestDatabase::new_sqlite_default("model-direct-access.sqlite").await;
    (async {
        let provider = crate::provider::ProviderRepository::create(
            &database,
            &NewProvider {
                id: 91,
                provider_key: "direct-provider".to_string(),
                name: "Direct Provider".to_string(),
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
                provider_api_key_mode: ProviderApiKeyMode::Queue,
            },
            &crate::provider::NewUpstreamSource {
                id: 92,
                provider_id: 91,
                profile_type: UpstreamProfileType::Openai,
                base_url: "https://direct.example/v1".to_string(),
                use_proxy: false,
                is_enabled: true,
                is_default: true,
                created_at: 1,
                updated_at: 1,
                ..crate::provider::NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
            },
        )
        .await
        .expect("provider should be created");
        let created = ModelRepository::create(
            &database,
            provider.provider.id,
            "direct-model",
            None,
            ModelKind::Chat,
            BillingMode::Free,
            true,
        )
        .await
        .expect("model should be created");
        assert!(created.is_direct_access_enabled);

        let closed = ModelRepository::update(
            &database,
            created.id,
            &UpdateModelData {
                model_name: None,
                real_model_name: None,
                billing_mode: None,
                is_enabled: None,
                is_direct_access_enabled: Some(false),
            },
        )
        .await
        .expect("direct access should close");
        assert!(!closed.is_direct_access_enabled);
        assert_eq!(closed.model_kind, ModelKind::Chat);

        let reopened = ModelRepository::update(
            &database,
            created.id,
            &UpdateModelData {
                model_name: None,
                real_model_name: None,
                billing_mode: None,
                is_enabled: None,
                is_direct_access_enabled: Some(true),
            },
        )
        .await
        .expect("direct access should reopen");
        assert!(reopened.is_direct_access_enabled);

        ModelRepository::delete_with_dependents(&database, created.id)
            .await
            .expect("model should soft delete");
        let model_id = created.id;
        let row = database
            .runtime()
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::first::<(DbModelKind, bool, bool, Option<i64>)>(
                            model::table.find(model_id).select((
                                model::dsl::model_kind,
                                model::dsl::is_enabled,
                                model::dsl::is_direct_access_enabled,
                                model::dsl::deleted_at,
                            )),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)
                    })
                })
            })
            .await
            .expect("soft-deleted Model row should remain");
        assert_eq!(ModelKind::from(row.0.into()), ModelKind::Chat);
        assert!(!row.1);
        assert!(!row.2);
        assert!(row.3.is_some());
    })
    .await;
}
