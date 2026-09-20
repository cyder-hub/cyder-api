use super::*;

#[test]
fn cache_backend_status_reports_memory_without_redis_configuration() {
    let status = select_catalog_cache_backend_status(CacheBackendType::Memory, false, false, false);
    assert_eq!(status.effective_backend, CacheBackendType::Memory);
    assert!(status.fallback_reason.is_none());
}

#[tokio::test]
async fn models_catalog_reload_retains_current_billing_profiles() {
    let database = cyder_database::TestDatabase::new_sqlite_default(
        "r102-models-catalog-billing-profiles.sqlite",
    )
    .await;
    database
        .execute_batch(
            "BEGIN;
             INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at)
             VALUES(1,2,'deepseek','DeepSeek',0,1,1);
             INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json)
             VALUES(2,1,1,'DeepSeek',TRUE,'QUEUE',1,'DEEPSEEK',2,'{\"base_url_override\":null,\"use_proxy\":false,\"generation_api_policy\":{\"default_api\":\"chat_completions\",\"disabled_apis\":[]}}');
             INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at)
             VALUES(10,1,11,'deepseek-flash',0,1,1);
             INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at)
             VALUES(11,10,1,1,'deepseek-flash','deepseek-flash',TRUE,TRUE,1);
             INSERT INTO model_version_capability(model_version_id,capability)
             VALUES(11,'CONVERSATION');
             INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at)
             VALUES(30,10,'CONVERSATION',31,1,1,2);
             INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,created_at)
             VALUES(31,30,10,2,'FREE',2);
             COMMIT;",
        )
        .await
        .unwrap();

    let catalog = CatalogService::new(database.runtime(), true).await;
    let snapshot = catalog
        .load_models_catalog()
        .await
        .expect("a runtime catalog reload should include billing profiles");
    let model = snapshot
        .models
        .iter()
        .find(|model| model.id == 10)
        .expect("fixture model should be present");
    let profile = model
        .billing_profile(cyder_domain::model::BillingScene::Conversation)
        .expect("the current Conversation billing profile must survive catalog reload");
    assert_eq!(profile.profile_id, 30);
    assert_eq!(profile.profile_version_id, 31);
    assert_eq!(profile.billing_mode, cyder_domain::enums::BillingMode::Free);

    database.runtime().close_and_drain().await;
}
