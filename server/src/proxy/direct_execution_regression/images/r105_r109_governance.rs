use super::*;
use cyder_database::credit_account::CreditAccountRepository;
use cyder_domain::credit::{CreditAdjustmentOperation, ManagerAmountMicros};

async fn update_key(fixture: &ImageRouterFixture, mut payload: UpdateApiKeyMetadataPayload) {
    let key = ApiKeyRepository::get_by_id(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap();
    payload.expected_revision = key.revision;
    fixture
        .app_state
        .admin()
        .api_key
        .update_api_key(fixture.downstream_key_id, payload)
        .await
        .unwrap();
    fixture.app_state.catalog().clear_cache().await;
    fixture.app_state.catalog().reload().await;
}

#[tokio::test]
async fn r105_r109_governance_direct_logical_suffix_and_acl_preserve_one_target() {
    for (channel, name) in [(ChannelType::Xai, "xai"), (ChannelType::NewApi, "newapi")] {
        let upstream = MockUpstream::spawn(
            json!({"created":1,"data":[{"url":"https://images.example.invalid/final.png"}]}),
        )
        .await;
        let mut fixture = ImageRouterFixture::new(
            &format!("r10509-{name}-namespaces.sqlite"),
            channel,
            &upstream.base_url,
            image_capabilities(),
        )
        .await;
        let physical_name = fixture.requested_model.clone();
        let (response, request_id) = fixture
            .post_json(
                "/openai/v1/images/generations",
                json!({"model":physical_name,"prompt":"direct"}),
            )
            .await;
        let (status, body) = consume(response).await;
        assert_eq!(status, StatusCode::OK, "{name}: {body}");
        fixture
            .assert_v17(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
            .await;
        let expected_dispatches = if channel == ChannelType::Xai {
            let unsupported = fixture
                .app_state
                .admin()
                .request_patch
                .create_variant(
                    fixture.provider_id,
                    None,
                    RequestPatchVariantInput {
                        provider_id: fixture.provider_id,
                        request_contract:
                            cyder_domain::channel::ApiRequestContractId::XaiImagesGenerations,
                        model_id: None,
                        suffix: Some("governed".into()),
                        enabled: true,
                        expose_in_models: true,
                        rules: vec![RequestPatchRuleInput {
                            placement: RequestPatchPlacement::Header,
                            target: "x-r102-image-suffix".into(),
                            operation: RequestPatchOperation::Set,
                            value_json: Some(Some(json!("applied"))),
                            description: None,
                        }],
                    },
                )
                .await;
            assert!(unsupported.is_err());
            2
        } else {
            fixture.select_generation_suffix("governed").await;
            let (response, request_id) = fixture
                .post_json(
                    "/openai/v1/images/generations",
                    json!({"model":fixture.requested_model,"prompt":"suffix"}),
                )
                .await;
            let (status, body) = consume(response).await;
            assert_eq!(status, StatusCode::OK, "{name}: {body}");
            fixture
                .assert_v17(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
                .await;
            assert_eq!(
                upstream.requests().await[1].headers["x-r102-image-suffix"],
                "applied"
            );
            3
        };
        let logical_id = fixture
            .create_follow_target_logical(&format!("{name}-logical-image"))
            .await;
        fixture.allow_only_logical(logical_id).await;
        let (response, request_id) = fixture
            .post_json(
                "/openai/v1/images/generations",
                json!({"model":fixture.requested_model,"prompt":"logical"}),
            )
            .await;
        assert_eq!(consume(response).await.0, StatusCode::OK);
        fixture
            .assert_v17(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
            .await;
        let (response, request_id) = fixture
            .post_json(
                "/openai/v1/images/generations",
                json!({"model":physical_name,"prompt":"denied"}),
            )
            .await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        fixture
            .assert_v17(&request_id, "IMAGE_GENERATION", "ERROR", false)
            .await;
        assert_eq!(upstream.requests().await.len(), expected_dispatches);
        upstream.stop().await;
        fixture.close().await;
    }
}

#[tokio::test]
async fn r105_r109_xai_chat_suffix_uses_applicable_conversation_contract() {
    let upstream=MockUpstream::spawn(json!({"id":"chat-1","object":"chat.completion","created":1,"model":"upstream-image-model","choices":[{"index":0,"message":{"role":"assistant","content":"answer"},"finish_reason":"stop"}],"usage":{"prompt_tokens":3,"prompt_tokens_details":{"cached_tokens":0},"completion_tokens":2,"total_tokens":5}})).await;
    let mut fixture = ImageRouterFixture::new_for_conversation_api(
        "r10509-xai-chat-suffix.sqlite",
        ChannelType::Xai,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
    )
    .await;
    fixture
        .app_state
        .admin()
        .request_patch
        .create_variant(
            fixture.provider_id,
            None,
            RequestPatchVariantInput {
                provider_id: fixture.provider_id,
                request_contract: cyder_domain::channel::ApiRequestContractId::ChatCompletions,
                model_id: None,
                suffix: Some("chat-suffix".into()),
                enabled: true,
                expose_in_models: true,
                rules: vec![RequestPatchRuleInput {
                    placement: RequestPatchPlacement::Header,
                    target: "x-r10509-chat-suffix".into(),
                    operation: RequestPatchOperation::Set,
                    value_json: Some(Some(json!("applied"))),
                    description: None,
                }],
            },
        )
        .await
        .unwrap();
    fixture.app_state.catalog().clear_cache().await;
    fixture.app_state.catalog().reload().await;
    fixture.requested_model.push_str("-chat-suffix");
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/chat/completions",
            json!({"model":fixture.requested_model,"messages":[{"role":"user","content":"hello"}]}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    fixture
        .assert_v17(&request_id, "CONVERSATION", "SUCCESS", true)
        .await;
    assert_eq!(upstream.requests().await.len(), 1);
    assert_eq!(
        upstream.requests().await[0].headers["x-r10509-chat-suffix"],
        "applied"
    );
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_governance_disabled_expired_and_quota_keys_dispatch_zero_when_denied() {
    for (channel, name) in [(ChannelType::Xai, "xai"), (ChannelType::NewApi, "newapi")] {
        let upstream = MockUpstream::spawn(
            json!({"created":1,"data":[{"url":"https://images.example.invalid/final.png"}]}),
        )
        .await;
        let fixture = ImageRouterFixture::new(
            &format!("r10509-{name}-key-governance.sqlite"),
            channel,
            &upstream.base_url,
            image_capabilities(),
        )
        .await;
        update_key(
            &fixture,
            UpdateApiKeyMetadataPayload {
                is_enabled: Some(false),
                ..Default::default()
            },
        )
        .await;
        let (response, _) = fixture
            .post_json(
                "/openai/v1/images/generations",
                json!({"model":fixture.requested_model,"prompt":"disabled"}),
            )
            .await;
        assert!(response.status().is_client_error());
        update_key(
            &fixture,
            UpdateApiKeyMetadataPayload {
                is_enabled: Some(true),
                expires_at: Some(Some(chrono::Utc::now().timestamp_millis() - 1)),
                ..Default::default()
            },
        )
        .await;
        let (response, _) = fixture
            .post_json(
                "/openai/v1/images/generations",
                json!({"model":fixture.requested_model,"prompt":"expired"}),
            )
            .await;
        assert!(response.status().is_client_error());
        update_key(
            &fixture,
            UpdateApiKeyMetadataPayload {
                expires_at: Some(None),
                quota_daily_requests: Some(Some(1)),
                ..Default::default()
            },
        )
        .await;
        let (response, request_id) = fixture
            .post_json(
                "/openai/v1/images/generations",
                json!({"model":fixture.requested_model,"prompt":"first"}),
            )
            .await;
        assert_eq!(consume(response).await.0, StatusCode::OK);
        fixture
            .assert_v17(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
            .await;
        let (response, _) = fixture
            .post_json(
                "/openai/v1/images/generations",
                json!({"model":fixture.requested_model,"prompt":"quota"}),
            )
            .await;
        assert!(response.status().is_client_error());
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.stop().await;
        fixture.close().await;
    }
}

#[tokio::test]
async fn r105_r109_governance_zero_credit_and_duplicate_manager_receipt() {
    let upstream = MockUpstream::spawn(
        json!({"created":1,"data":[{"url":"https://images.example.invalid/final.png"}]}),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "r10509-newapi-zero-credit.sqlite",
        ChannelType::NewApi,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    fixture
        .make_scenes_metered(&[(BillingScene::ImageGeneration, IMAGE_OUTPUT_FINAL, 7)])
        .await;
    let account =
        CreditAccountRepository::load_by_api_key(fixture.database(), fixture.downstream_key_id)
            .await
            .unwrap()
            .unwrap();
    let operation_id = uuid::Uuid::new_v4();
    let amount = ManagerAmountMicros::try_new(0).unwrap();
    let first = fixture
        .app_state
        .admin()
        .credit_account
        .adjust(
            account.id,
            operation_id,
            CreditAdjustmentOperation::SetTo,
            amount,
            "test zero balance".into(),
        )
        .await
        .unwrap();
    assert!(first.created);
    let replay = fixture
        .app_state
        .admin()
        .credit_account
        .adjust(
            account.id,
            operation_id,
            CreditAdjustmentOperation::SetTo,
            amount,
            "test zero balance".into(),
        )
        .await
        .unwrap();
    assert!(!replay.created);
    assert_eq!(first.receipt, replay.receipt);
    let (response, _) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"credit denied"}),
        )
        .await;
    assert!(response.status().is_client_error());
    assert!(upstream.requests().await.is_empty());
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_governance_rpm_and_stream_concurrency_are_pre_dispatch() {
    let upstream = MockUpstream::spawn(
        json!({"created":1,"data":[{"url":"https://images.example.invalid/final.png"}]}),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "r10509-newapi-rpm.sqlite",
        ChannelType::NewApi,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    update_key(
        &fixture,
        UpdateApiKeyMetadataPayload {
            rate_limit_rpm: Some(Some(1)),
            ..Default::default()
        },
    )
    .await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"first"}),
        )
        .await;
    assert_eq!(consume(response).await.0, StatusCode::OK);
    fixture
        .assert_v17(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let (response, _) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"rate limited"}),
        )
        .await;
    assert!(response.status().is_client_error());
    assert_eq!(upstream.requests().await.len(), 1);
    upstream.stop().await;
    fixture.close().await;

    let started = Arc::new(tokio::sync::Notify::new());
    let first=Bytes::from_static(b"event: image_generation.partial_image\ndata: {\"type\":\"image_generation.partial_image\",\"partial_image_index\":0,\"b64_json\":\"cHJldmlldw==\"}\n\n");
    let upstream =
        MockUpstream::spawn_pending_stream("text/event-stream", first, Arc::clone(&started)).await;
    let fixture = ImageRouterFixture::new(
        "r10509-newapi-concurrency.sqlite",
        ChannelType::NewApi,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    update_key(
        &fixture,
        UpdateApiKeyMetadataPayload {
            max_concurrent_requests: Some(Some(1)),
            ..Default::default()
        },
    )
    .await;
    let (first_response, first_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"first","stream":true}),
        )
        .await;
    assert_eq!(first_response.status(), StatusCode::OK);
    let (second_response, _) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"second","stream":true}),
        )
        .await;
    assert!(
        second_response.status().is_client_error(),
        "{}",
        second_response.status()
    );
    assert_eq!(upstream.requests().await.len(), 1);
    drop(first_response);
    fixture
        .assert_v17(&first_id, "IMAGE_GENERATION", "CANCELLED", true)
        .await;
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_upgrade_keeps_old_manager_key_and_diagnostic_selection_executable() {
    use argon2::{
        Algorithm, Argon2, Params, Version,
        password_hash::{PasswordHasher, SaltString},
    };
    use diesel::{Connection, RunQueryDsl, connection::SimpleConnection, sqlite::SqliteConnection};

    let temp_dir = tempfile::tempdir().unwrap();
    let db_url = temp_dir
        .path()
        .join("retained-r10509.sqlite")
        .to_string_lossy()
        .into_owned();
    let migrations = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../crates/database/migrations/sqlite_r102");
    let mut dirs = std::fs::read_dir(migrations)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .collect::<Vec<_>>();
    dirs.sort();
    assert_eq!(dirs.len(), 13);
    assert!(
        dirs[11]
            .file_name()
            .unwrap()
            .to_string_lossy()
            .contains("r105_r109")
    );
    let old_key = "cy-r10509-retained-application-key";
    let key_hash = cyder_domain::api_key::hash_api_key(old_key);
    let salt = SaltString::encode_b64(b"old-manager-salt").unwrap();
    let params = Params::new(65_536, 3, 4, Some(32)).unwrap();
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let password = "old manager password 123";
    let verifier = argon
        .hash_password(password.as_bytes(), &salt)
        .unwrap()
        .to_string();
    {
        let mut conn = SqliteConnection::establish(&db_url).unwrap();
        conn.batch_execute("PRAGMA foreign_keys=OFF;").unwrap();
        let mut versions = Vec::new();
        for dir in &dirs[..11] {
            let sql = std::fs::read_to_string(dir.join("up.sql")).unwrap();
            conn.batch_execute(&sql).unwrap();
            let version = dir
                .file_name()
                .unwrap()
                .to_string_lossy()
                .split('_')
                .next()
                .unwrap()
                .replace('-', "");
            versions.push(version);
        }
        conn.batch_execute("CREATE TABLE __diesel_schema_migrations (version VARCHAR(50) PRIMARY KEY NOT NULL, run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP);").unwrap();
        for version in versions {
            conn.batch_execute(&format!(
                "INSERT INTO __diesel_schema_migrations(version) VALUES('{version}');"
            ))
            .unwrap();
        }
        conn.batch_execute(&format!("BEGIN;
            INSERT INTO api_key(id,current_version_id,current_name,revision,created_at,updated_at) VALUES(990001,990002,'retained gateway key',0,1000,1000);
            INSERT INTO api_key_version(id,api_key_id,version_no,name,is_enabled,default_action,created_at) VALUES(990002,990001,1,'retained gateway key',1,'ALLOW',1000);
            INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_prefix,key_last4,created_at) VALUES(990003,990001,'{key_hash}','cy-old','-key',1000);
            INSERT INTO credit_account(id,api_key_id,currency_code,status,revision,created_at,updated_at) VALUES(990004,990001,'USD','OPEN',0,1000,1000);
            INSERT INTO credit_balance_projection(credit_account_id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at) VALUES(990004,0,1000000000000,0,0,1000);
            INSERT INTO manager_credential(singleton_id,password_verifier,credential_epoch,created_at,updated_at) VALUES(1,'{verifier}','00000000-0000-4000-8000-000000000777',1000,1000);
            UPDATE diagnostic_settings SET default_api_key_id=990001,revision=1,updated_at=1000 WHERE id=1;
            COMMIT;" )).unwrap();
    }
    let db_config = cyder_database::DatabaseIoConfig::default();
    drop(
        cyder_database::startup::StartupDatabaseConnection::establish(
            &db_url,
            db_config.sqlite_busy_timeout(),
        )
        .unwrap(),
    );
    let database = TestDatabase::from_existing_sqlite(temp_dir, db_url, 5, db_config).await;
    let upstream = MockUpstream::spawn(
        json!({"created":1,"data":[{"url":"https://images.example.invalid/final.png"}]}),
    )
    .await;
    let fixture = ImageRouterFixture::new_with_database(
        database,
        ChannelType::NewApi,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let tokens = fixture
        .app_state
        .admin()
        .auth
        .login("127.0.0.1".parse().unwrap(), password)
        .await
        .expect("retained Manager credential must authenticate after upgrade");
    let mut manager_request = Request::builder()
        .method(Method::GET)
        .uri("/manager/api/provider/list")
        .header("authorization", format!("Bearer {}", tokens.access_token))
        .body(Body::empty())
        .unwrap();
    manager_request.extensions_mut().insert(ConnectInfo(
        "127.0.0.1:31002".parse::<SocketAddr>().unwrap(),
    ));
    let manager_response = crate::controller::create_manager_router(
        Arc::clone(&fixture.app_state),
        Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
    )
    .with_state(Arc::clone(&fixture.app_state))
    .oneshot(manager_request)
    .await
    .unwrap();
    let manager_status = manager_response.status();
    let manager_body = axum::body::to_bytes(manager_response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(
        manager_status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&manager_body)
    );
    let (response, request_id) = fixture
        .post_json_with_key(
            old_key,
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"retained key calls new provider"}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    fixture
        .assert_v17(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    assert_eq!(upstream.requests().await.len(), 1);
    #[derive(diesel::QueryableByName)]
    struct DiagnosticDefault {
        #[diesel(sql_type=diesel::sql_types::BigInt)]
        default_api_key_id: i64,
    }
    let mut conn = SqliteConnection::establish(fixture.database.database_url()).unwrap();
    let row = diesel::sql_query("SELECT default_api_key_id FROM diagnostic_settings WHERE id=1")
        .get_result::<DiagnosticDefault>(&mut conn)
        .unwrap();
    assert_eq!(row.default_api_key_id, 990001);
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_newapi_shutdown_fence_rejects_before_upstream_dispatch() {
    use crate::service::lifecycle::ShutdownCause;
    let upstream = MockUpstream::spawn(
        json!({"created":1,"data":[{"url":"https://images.example.invalid/final.png"}]}),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "r10509-newapi-shutdown-fence.sqlite",
        ChannelType::NewApi,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    fixture
        .app_state
        .proxy_lifecycle()
        .begin_shutdown(ShutdownCause::ExternalSignal);
    let (response, _) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"after fence"}),
        )
        .await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(upstream.requests().await.is_empty());
    upstream.stop().await;
    fixture.close().await;
}
