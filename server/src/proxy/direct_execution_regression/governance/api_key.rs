use super::*;

#[test]
fn acl_rejection_precedes_missing_proxy_preflight() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::OK,
            body: fixture.non_stream.upstream_response.clone(),
        })
        .await;
        let mut router = RouterFixture::new_with_default_action(
            context,
            &fixture,
            &upstream.base_url,
            Action::Deny,
        )
        .await;
        let mut app_state = (*router.app_state).clone();
        *app_state.infra_mut_for_test() = Arc::new(
            AppInfra::new_with_config(
                OutboundHttpConfig::default(),
                ProxyRequestConfig::default(),
                None,
            )
            .await,
        );
        router.app_state = Arc::new(app_state);
        crate::database::provider::UpstreamSourceRepository::update(
            &router.app_state.database(),
            router.source_id,
            router.provider_id,
            &UpdateUpstreamSourceData {
                base_url: None,
                use_proxy: Some(true),
                is_enabled: None,
                is_default: None,
                updated_at: chrono::Utc::now().timestamp_millis(),
                ..UpdateUpstreamSourceData::test_defaults()
            },
        )
        .await
        .expect("proxy requirement should be seeded directly");
        router
            .app_state
            .catalog()
            .invalidate_provider(router.provider_id, Some(&router.provider_key))
            .await
            .expect("provider cache should invalidate");
        router
            .app_state
            .secret_encryption()
            .reset_decrypt_call_count();

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;

        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
        assert!(upstream.requests().await.is_empty());
        let log = router
            .wait_for_record_without_source(RequestRecordStatus::Error)
            .await;
        assert_eq!(log.error_code.as_deref(), Some("permission_error"));
        assert!(
            log.error_summary
                .as_deref()
                .is_some_and(|message| message.contains("Access denied"))
        );
        upstream.shutdown().await;
    });
}
