use super::*;

#[test]
fn anthropic_final_validation_rejects_before_credentials_and_network() {
    let (_, fixture) = anthropic_target_fixtures()
        .into_iter()
        .find(|(name, _)| *name == "anthropic")
        .expect("Anthropic same-wire target fixture");
    let cases = [
        (
            "max-tokens-zero",
            json!({
                "model":"$REQUESTED_MODEL","max_tokens":0,
                "messages":[{"role":"user","content":"private-payload-marker"}]
            }),
            "/max_tokens",
        ),
        (
            "invalid-role",
            json!({
                "model":"$REQUESTED_MODEL","max_tokens":64,
                "messages":[{"role":"system","content":"private-payload-marker"}]
            }),
            "/messages/*/role",
        ),
        (
            "invalid-tool-schema",
            json!({
                "model":"$REQUESTED_MODEL","max_tokens":64,
                "messages":[{"role":"user","content":"private-payload-marker"}],
                "tools":[{"name":"lookup","input_schema":"private-payload-marker"}]
            }),
            "/tools/*/input_schema",
        ),
        (
            "invalid-thinking-output-combination",
            json!({
                "model":"$REQUESTED_MODEL","max_tokens":64,
                "messages":[{"role":"user","content":"private-payload-marker"}],
                "thinking":{"type":"disabled"},"output_config":{"effort":"high"}
            }),
            "/output_config/effort",
        ),
    ];

    for (case, request, _expected_path) in cases {
        let fixture = fixture.clone();
        run_case(case, move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();

            let response = router.send(&fixture, false, &request).await;

            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{case}");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("invalid target response should read");
            let body: Value = serde_json::from_slice(&body).expect("error response should be JSON");
            assert_eq!(
                downstream_error_code(&body, fixture.protocol),
                Some("invalid_request_error"),
                "{case}"
            );
            assert!(
                !body.to_string().contains("private-payload-marker"),
                "{case}"
            );
            assert_eq!(
                router.app_state.secret_encryption().decrypt_call_count(),
                0,
                "{case}: final validation must precede credentials"
            );
            assert!(upstream.requests().await.is_empty(), "{case}");
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(log.error_code.as_deref(), Some("invalid_request_error"));
            let error = log.error_summary.unwrap_or_default();
            assert_eq!(Some(error.as_str()), downstream_error_message(&body));
            assert!(!error.contains("private-payload-marker"), "{case}");
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}
