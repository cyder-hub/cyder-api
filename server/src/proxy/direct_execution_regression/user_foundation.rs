use super::*;
use crate::service::admin::user::{CreateUserKeyRequest, CreateUserRequest, UpdateUserRequest};
use cyder_database::{
    provider::ProviderVersionedRepository, statistics::StatisticsRepository, user::UserRepository,
};
use cyder_domain::{
    credit::{CreditAdjustmentOperation, CreditReplenishmentPlanPayload},
    enums::{CreditReplenishmentInterval, CreditReplenishmentMode},
    usage::v2::IMAGE_OUTPUT_FINAL,
};
use std::sync::atomic::{AtomicUsize, Ordering};

#[tokio::test]
async fn user_foundation_model_and_provider_disables_after_admission_preserve_frozen_request() {
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let dispatches = Arc::new(AtomicUsize::new(0));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_url = format!("http://{}", listener.local_addr().unwrap());
    let app = axum::Router::new().fallback(any({
        let started = Arc::clone(&started);
        let release = Arc::clone(&release);
        let dispatches = Arc::clone(&dispatches);
        move || {
            let started = Arc::clone(&started);
            let release = Arc::clone(&release);
            let dispatches = Arc::clone(&dispatches);
            async move {
                dispatches.fetch_add(1, Ordering::SeqCst);
                started.notify_one();
                release.notified().await;
                axum::Json(
                    json!({"created":1,"data":[{"url":"https://images.example.invalid/final.png"}]}),
                )
            }
        }
    }));
    let upstream_task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let fixture = Arc::new(
        ImageRouterFixture::new(
            "user-foundation-model-provider-inflight.sqlite",
            ChannelType::NewApi,
            &upstream_url,
            image_capabilities(),
        )
        .await,
    );
    fixture
        .make_scenes_metered(&[(BillingScene::ImageGeneration, IMAGE_OUTPUT_FINAL, 7)])
        .await;
    let before = UserRepository::get(fixture.database(), fixture.downstream_user_id)
        .await
        .unwrap();
    let notified = started.notified();
    let request_fixture = Arc::clone(&fixture);
    let pending = tokio::spawn(async move {
        request_fixture
            .post_json(
                "/openai/v1/images/generations",
                json!({"model":request_fixture.requested_model,"prompt":"frozen target"}),
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(5), notified)
        .await
        .expect("upstream dispatch proves AdmissionCommit completed");

    let public_name = fixture
        .requested_model
        .split_once('/')
        .expect("direct model namespace")
        .1
        .to_owned();
    let model_draft = |is_enabled| cyder_domain::model::CapabilityModelDraft {
        public_name: public_name.clone(),
        upstream_model_name: "upstream-image-model".into(),
        is_enabled,
        direct_access_enabled: true,
        capabilities: image_capabilities(),
        default_image_tool_model_id: None,
    };
    let disabled_model = fixture
        .app_state
        .admin()
        .model
        .update_model(
            fixture.physical_model_id,
            UpdateModelInput {
                expected_revision: 0,
                draft: model_draft(false),
            },
        )
        .await
        .unwrap();
    let (model_denied, _) =
        image_request(&fixture, &fixture.downstream_key, "model disabled").await;
    assert!(model_denied.status().is_client_error());
    assert_eq!(dispatches.load(Ordering::SeqCst), 1);
    fixture
        .app_state
        .admin()
        .model
        .update_model(
            fixture.physical_model_id,
            UpdateModelInput {
                expected_revision: disabled_model.revision,
                draft: model_draft(true),
            },
        )
        .await
        .unwrap();

    let provider = ProviderVersionedRepository::get(fixture.database(), fixture.provider_id)
        .await
        .unwrap();
    fixture
        .app_state
        .admin()
        .provider
        .update_provider(
            fixture.provider_id,
            crate::service::admin::provider::ProviderUpdateInput {
                expected_revision: provider.root.revision,
                name: provider.root.name,
                is_enabled: false,
                credential_selection_mode: provider.current.credential_selection_mode,
                channel_type: provider.current.channel_type,
                channel_config: provider.current.channel_config,
            },
        )
        .await
        .unwrap();
    let (provider_denied, _) =
        image_request(&fixture, &fixture.downstream_key, "provider disabled").await;
    assert!(provider_denied.status().is_client_error());
    assert_eq!(dispatches.load(Ordering::SeqCst), 1);

    release.notify_one();
    let (response, request_id) = pending.await.unwrap();
    assert_eq!(consume(response).await.0, StatusCode::OK);
    fixture
        .assert_v21(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let after = UserRepository::get(fixture.database(), fixture.downstream_user_id)
        .await
        .unwrap();
    assert_eq!(
        before.available_amount_picos - after.available_amount_picos,
        7
    );
    assert_eq!(dispatches.load(Ordering::SeqCst), 1);
    let fixture = Arc::try_unwrap(fixture).unwrap_or_else(|_| panic!("fixture is still shared"));
    fixture.close().await;
    upstream_task.abort();
    let _ = upstream_task.await;
}

fn key_request(name: &str) -> CreateUserKeyRequest {
    CreateUserKeyRequest {
        name: name.into(),
        description: None,
        is_enabled: true,
        expires_at: None,
    }
}

async fn image_request(
    fixture: &ImageRouterFixture,
    secret: &str,
    prompt: &str,
) -> (Response<Body>, String) {
    fixture
        .post_json_with_key(
            secret,
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":prompt}),
        )
        .await
}

#[tokio::test]
async fn user_foundation_real_proxy_shares_rpm_and_wallet_across_keys_without_crossing_users() {
    let upstream = MockUpstream::spawn(
        json!({"created":1,"data":[{"url":"https://images.example.invalid/final.png"}]}),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "user-foundation-multi-key-proxy.sqlite",
        ChannelType::NewApi,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    fixture
        .make_scenes_metered(&[(BillingScene::ImageGeneration, IMAGE_OUTPUT_FINAL, 7)])
        .await;
    let admin = &fixture.app_state.admin().user;
    let original = admin.get_user(fixture.downstream_user_id).await.unwrap();
    let same_user_key = admin
        .issue_key(original.id, key_request("same-user-second-key"))
        .await
        .unwrap();
    let other = admin
        .create_user(CreateUserRequest {
            username: "proxy_other_user".into(),
            nickname: "Other proxy user".into(),
            currency_code: AccountCurrency::Usd,
            opening_balance_micros: 1_000_000,
        })
        .await
        .unwrap();
    let other_key = admin
        .issue_key(other.id, key_request("other-user-key"))
        .await
        .unwrap();
    let fixture_membership = fixture
        .app_state
        .user_group_admin()
        .membership(fixture.downstream_user_id())
        .await
        .unwrap();
    let revision = fixture
        .app_state
        .user_model_access()
        .trusted_lease()
        .await
        .unwrap()
        .access_state_id();
    fixture
        .app_state
        .user_group_admin()
        .patch_members(
            other.id,
            cyder_domain::user_group::MembershipDelta {
                add_group_ids: fixture_membership.group_ids,
                remove_group_ids: vec![],
            },
            chrono::Utc::now().timestamp_millis(),
        )
        .await
        .expect("other fixture User needs an explicit group grant");
    let original_before = UserRepository::get(fixture.database(), original.id)
        .await
        .unwrap();
    let other_before = UserRepository::get(fixture.database(), other.id)
        .await
        .unwrap();
    let limited = admin
        .update_user(
            original.id,
            UpdateUserRequest {
                expected_policy_revision: original.policy_revision,
                expected_revision: original.revision,
                nickname: original.nickname.clone(),
                is_enabled: true,
                rate_limit_rpm: Some(1),
                max_concurrent_requests: None,
            },
        )
        .await
        .unwrap();
    let start_ms = chrono::Utc::now().timestamp_millis() - 5_000;
    let (first, first_id) = image_request(&fixture, &fixture.downstream_key, "first key").await;
    assert_eq!(consume(first).await.0, StatusCode::OK);
    fixture
        .assert_v21(&first_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let (denied, _) = image_request(&fixture, &same_user_key.api_key, "shared rpm").await;
    assert!(denied.status().is_client_error());
    assert_eq!(upstream.requests().await.len(), 1);

    let unlimited = admin
        .update_user(
            original.id,
            UpdateUserRequest {
                expected_policy_revision: limited.policy_revision,
                expected_revision: limited.revision,
                nickname: limited.nickname,
                is_enabled: true,
                rate_limit_rpm: None,
                max_concurrent_requests: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(unlimited.revision, limited.revision);
    assert!(unlimited.policy_revision > limited.policy_revision);
    let (second, second_id) = image_request(&fixture, &same_user_key.api_key, "second key").await;
    assert_eq!(consume(second).await.0, StatusCode::OK);
    fixture
        .assert_v21(&second_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let (third, third_id) = image_request(&fixture, &other_key.api_key, "other user").await;
    assert_eq!(consume(third).await.0, StatusCode::OK);
    fixture
        .assert_v21(&third_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;

    let original_after = UserRepository::get(fixture.database(), original.id)
        .await
        .unwrap();
    let other_after = UserRepository::get(fixture.database(), other.id)
        .await
        .unwrap();
    assert_eq!(
        original_before.available_amount_picos - original_after.available_amount_picos,
        14
    );
    assert_eq!(
        other_before.available_amount_picos - other_after.available_amount_picos,
        7
    );
    let requests = [
        (&first_id, original.id),
        (&second_id, original.id),
        (&third_id, other.id),
    ];
    for (request_id, expected_user) in requests {
        let record = QueryV2Repository::get_request(fixture.database(), request_id.clone())
            .await
            .unwrap();
        let attribution =
            UserRepository::request_attributions(fixture.database(), &[record.record_id])
                .await
                .unwrap();
        assert_eq!(attribution[0].user_id, expected_user);
    }
    let end_ms = chrono::Utc::now().timestamp_millis() + 1;
    for (user_id, expected) in [(original.id, 14), (other.id, 7)] {
        use cyder_database::statistics::facts::{FactReadPlan, StatisticsFacts};
        use cyder_domain::statistics::{StatisticsRange, operations::*};
        let selected = OperationsSelection {
            view: OperationsView::Request,
            grouping: OperationsGrouping::Physical,
            money_metric: OperationsMoneyMetric::WalletDebit,
            filters: OperationsFilters {
                user_id: Some(user_id),
                ..Default::default()
            },
        };
        let amount = StatisticsFacts::fold(
            fixture.database(),
            FactReadPlan::ranges(selected, vec![StatisticsRange { start_ms, end_ms }])
                .unwrap()
                .for_user(user_id)
                .unwrap(),
            0_i128,
            |sum, source| {
                *sum +=
                    cyder_domain::statistics::self_statistics::SelfStatisticsWalletTotals::observe(
                        source.personal_wallet,
                    )
                    .known_debit_picos;
                Ok(())
            },
        )
        .await
        .unwrap();
        assert_eq!(amount, expected);
    }
    assert_eq!(upstream.requests().await.len(), 3);
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn user_foundation_disable_after_dispatch_rejects_new_key_without_rewriting_stream() {
    let started = Arc::new(tokio::sync::Notify::new());
    let first_chunk = Bytes::from_static(
        b"event: image_generation.partial_image\ndata: {\"type\":\"image_generation.partial_image\",\"partial_image_index\":0,\"b64_json\":\"cHJldmlldw==\"}\n\n",
    );
    let upstream =
        MockUpstream::spawn_pending_stream("text/event-stream", first_chunk, Arc::clone(&started))
            .await;
    let fixture = ImageRouterFixture::new(
        "user-foundation-disable-inflight.sqlite",
        ChannelType::NewApi,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let admin = &fixture.app_state.admin().user;
    let original = admin.get_user(fixture.downstream_user_id).await.unwrap();
    let second_key = admin
        .issue_key(original.id, key_request("inflight-second-key"))
        .await
        .unwrap();
    let notified = started.notified();
    let (stream, request_id) = fixture
        .post_json_with_key(
            &fixture.downstream_key,
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"stream","stream":true}),
        )
        .await;
    assert_eq!(stream.status(), StatusCode::OK);
    tokio::time::timeout(Duration::from_secs(5), notified)
        .await
        .expect("upstream stream started after admission");
    fixture
        .update_user_key_metadata(UpdateApiKeyMetadataPayload {
            is_enabled: Some(false),
            ..Default::default()
        })
        .await
        .unwrap();
    let (same_user_stream, second_id) = fixture
        .post_json_with_key(
            &second_key.api_key,
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"other Key","stream":true}),
        )
        .await;
    assert_eq!(same_user_stream.status(), StatusCode::OK);
    let disabled = admin
        .update_user(
            original.id,
            UpdateUserRequest {
                expected_policy_revision: original.policy_revision,
                expected_revision: original.revision,
                nickname: original.nickname,
                is_enabled: false,
                rate_limit_rpm: None,
                max_concurrent_requests: None,
            },
        )
        .await
        .unwrap();
    assert!(!disabled.is_enabled);
    let (denied, _) = image_request(&fixture, &second_key.api_key, "after disable").await;
    assert!(denied.status().is_client_error());
    assert_eq!(upstream.requests().await.len(), 2);
    drop(stream);
    drop(same_user_stream);
    fixture
        .assert_v21(&request_id, "IMAGE_GENERATION", "CANCELLED", true)
        .await;
    fixture
        .assert_v21(&second_id, "IMAGE_GENERATION", "CANCELLED", true)
        .await;
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn user_foundation_inflight_debit_survives_wallet_reduction_and_fences_the_next_request() {
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let dispatches = Arc::new(AtomicUsize::new(0));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_url = format!("http://{}", listener.local_addr().unwrap());
    let app = axum::Router::new().fallback(any({
        let started = Arc::clone(&started);
        let release = Arc::clone(&release);
        let dispatches = Arc::clone(&dispatches);
        move || {
            let started = Arc::clone(&started);
            let release = Arc::clone(&release);
            let dispatches = Arc::clone(&dispatches);
            async move {
                dispatches.fetch_add(1, Ordering::SeqCst);
                started.notify_one();
                release.notified().await;
                axum::Json(
                    json!({"created":1,"data":[{"url":"https://images.example.invalid/final.png"}]}),
                )
            }
        }
    }));
    let upstream_task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let fixture = Arc::new(
        ImageRouterFixture::new(
            "user-foundation-inflight-wallet.sqlite",
            ChannelType::NewApi,
            &upstream_url,
            image_capabilities(),
        )
        .await,
    );
    fixture
        .make_scenes_metered(&[(BillingScene::ImageGeneration, IMAGE_OUTPUT_FINAL, 7)])
        .await;
    let notified = started.notified();
    let request_fixture = Arc::clone(&fixture);
    let pending = tokio::spawn(async move {
        request_fixture
            .post_json(
                "/openai/v1/images/generations",
                json!({"model":request_fixture.requested_model,"prompt":"committed debit"}),
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(5), notified)
        .await
        .expect("upstream request followed admission commit");
    let adjusted = fixture
        .app_state
        .admin()
        .user
        .adjust_wallet(
            fixture.downstream_user_id,
            crate::service::admin::user::AdjustUserWalletRequest {
                operation_id: uuid::Uuid::new_v4().to_string(),
                operation: CreditAdjustmentOperation::SetTo,
                amount_micros: 0,
                reason: "inflight wallet boundary".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(adjusted.wallet.available_amount_micros, 0);
    release.notify_one();
    let (response, request_id) = pending.await.unwrap();
    assert_eq!(consume(response).await.0, StatusCode::OK);
    fixture
        .assert_v21(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let account = UserRepository::get(fixture.database(), fixture.downstream_user_id)
        .await
        .unwrap();
    assert_eq!(account.available_amount_picos, -7);
    assert_eq!(account.consumed_amount_picos, 7);
    let (denied, _) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"negative balance"}),
        )
        .await;
    assert!(denied.status().is_client_error());
    assert_eq!(dispatches.load(Ordering::SeqCst), 1);
    fixture
        .app_state
        .admin()
        .user
        .adjust_wallet(
            fixture.downstream_user_id,
            crate::service::admin::user::AdjustUserWalletRequest {
                operation_id: uuid::Uuid::new_v4().to_string(),
                operation: CreditAdjustmentOperation::SetTo,
                amount_micros: 1_000_000,
                reason: "restore before grant boundary".into(),
            },
        )
        .await
        .unwrap();
    let notified = started.notified();
    let request_fixture = Arc::clone(&fixture);
    let pending_grant = tokio::spawn(async move {
        request_fixture
            .post_json(
                "/openai/v1/images/generations",
                json!({"model":request_fixture.requested_model,"prompt":"grant and debit"}),
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(5), notified)
        .await
        .expect("second request reached upstream before the grant");
    fixture
        .app_state
        .admin()
        .user
        .replace_plan(
            fixture.downstream_user_id,
            0,
            CreditReplenishmentPlanPayload {
                mode: CreditReplenishmentMode::TopUpTo,
                interval: CreditReplenishmentInterval::Daily,
                grant_amount_micros: None,
                cap_amount_micros: None,
                target_amount_micros: Some(1_000_001),
            },
        )
        .await
        .unwrap();
    let granted = UserRepository::get(fixture.database(), fixture.downstream_user_id)
        .await
        .unwrap();
    assert_eq!(granted.available_amount_picos, 1_000_001_000_000);
    release.notify_one();
    let (response, request_id) = pending_grant.await.unwrap();
    assert_eq!(consume(response).await.0, StatusCode::OK);
    fixture
        .assert_v21(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let after_grant_and_debit = UserRepository::get(fixture.database(), fixture.downstream_user_id)
        .await
        .unwrap();
    assert_eq!(
        after_grant_and_debit.available_amount_picos,
        1_000_001_000_000 - 7
    );
    assert_eq!(after_grant_and_debit.consumed_amount_picos, 14);
    assert_eq!(dispatches.load(Ordering::SeqCst), 2);
    let fixture = Arc::try_unwrap(fixture).unwrap_or_else(|_| panic!("fixture is still shared"));
    fixture.close().await;
    upstream_task.abort();
    let _ = upstream_task.await;
}
