use super::*;

#[tokio::test]
async fn go_command_saved_session_survives_fresh_database_and_app_runtime_and_versions_stay_frozen()
{
    use cyder_database::startup::StartupDatabaseConnection;
    use cyder_domain::channel::ChannelConfig;
    let (kind, body) = crate::proxy::channel_extension_regression::go_command_upstream_response(
        ChannelApiId::ChatCompletions,
        false,
    );
    let upstream = MockUpstream::spawn_raw(kind, body).await;
    let original = ImageRouterFixture::new_for_conversation_api(
        "go-command-restart.db",
        ChannelType::OpencodeGo,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
    )
    .await;
    let version_a = original
        .update_channel_config(|c| {
            let ChannelConfig::OpencodeGo(c) = c else {
                unreachable!()
            };
            c.options.fixed_session_id = Some("fixed-a".into());
        })
        .await;
    let payload =
        || json!({"model":original.requested_model(),"messages":[{"role":"user","content":"hi"}]});
    let (response, old_id) = original
        .post_json("/openai/v1/chat/completions", payload())
        .await;
    assert_eq!(consume(response).await.0, StatusCode::OK);
    original
        .assert_native_terminal(&old_id, "CONVERSATION", "SUCCESS", true)
        .await;
    original.app_state.flush_request_records().await;
    original.database.runtime().close_and_drain().await;
    // The original fixture stays alive until the reopened runtime closes, owning this file.
    drop(
        StartupDatabaseConnection::establish_for_test(
            original.database.database_url(),
            Duration::from_secs(5),
        )
        .unwrap(),
    );
    let database = TestDatabase::from_existing_sqlite(
        tempfile::tempdir().unwrap(),
        original.database.database_url().to_owned(),
        4,
        Default::default(),
    )
    .await;
    let app_state = create_test_app_state(database.clone()).await;
    app_state.catalog().reload().await;
    app_state
        .infra()
        .set_provider_url_rewrite_for_test("https://images.example", &upstream.base_url);
    let reopened = ImageRouterFixture {
        database,
        app_state,
        downstream_key: original.downstream_key.clone(),
        downstream_key_id: original.downstream_key_id,
        downstream_user_id: original.downstream_user_id,
        provider_id: original.provider_id,
        physical_model_id: original.physical_model_id,
        requested_model: original.requested_model.clone(),
    };
    let (response, restart_id) = reopened
        .post_json("/openai/v1/chat/completions", payload())
        .await;
    assert_eq!(consume(response).await.0, StatusCode::OK);
    assert_eq!(
        reopened
            .committed_terminal(&restart_id)
            .await
            .input()
            .record
            .provider_version_id
            .unwrap()
            .get(),
        version_a
    );
    let version_d = reopened
        .update_channel_config(|c| {
            let ChannelConfig::OpencodeGo(c) = c else {
                unreachable!()
            };
            c.options.fixed_session_id = Some("fixed-d".into());
        })
        .await;
    assert_ne!(version_a, version_d);
    let (response, new_id) = reopened
        .post_json("/openai/v1/chat/completions", payload())
        .await;
    assert_eq!(consume(response).await.0, StatusCode::OK);
    assert_eq!(
        reopened
            .committed_terminal(&new_id)
            .await
            .input()
            .record
            .provider_version_id
            .unwrap()
            .get(),
        version_d
    );
    assert_eq!(
        reopened
            .committed_terminal(&old_id)
            .await
            .input()
            .record
            .provider_version_id
            .unwrap()
            .get(),
        version_a
    );
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 3);
    assert_eq!(
        requests
            .iter()
            .map(|r| r
                .headers
                .get("x-opencode-session")
                .unwrap()
                .to_str()
                .unwrap())
            .collect::<Vec<_>>(),
        ["fixed-a", "fixed-a", "fixed-d"]
    );
    upstream.stop().await;
    reopened.close().await;
    original.close().await;
}
