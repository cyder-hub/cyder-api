use super::*;

#[test]
fn bootstrap_provider_defaults_name_and_requires_explicit_key() {
    assert_eq!(
        super::generated_provider_name(&UpstreamProfileType::Openai, "https://api.example.com/v1"),
        "OpenAI api.example.com"
    );

    let (provider_name, provider_key) = super::resolve_bootstrap_identity(
        &UpstreamProfileType::Openai,
        "https://api.example.com/v1",
        None,
        Some("  ds  ".to_string()),
    )
    .expect("explicit provider key should be accepted");
    assert_eq!(
        (provider_name.as_str(), provider_key.as_str()),
        ("OpenAI api.example.com", "ds")
    );

    let err = super::resolve_bootstrap_identity(
        &UpstreamProfileType::Openai,
        "https://api.example.com/v1",
        None,
        Some("  ".to_string()),
    )
    .expect_err("blank provider key should be rejected");

    assert!(super::base_error_message(&err).contains("provider_key must be provided"));
}

#[test]
fn bootstrap_provider_preserves_explicit_name_and_key() {
    let (provider_name, provider_key) = super::resolve_bootstrap_identity(
        &UpstreamProfileType::Openai,
        "https://api.example.com/v1",
        Some("  DeepSeek Main  ".to_string()),
        Some("  ds  ".to_string()),
    )
    .expect("explicit provider identity should be accepted");

    assert_eq!(
        (provider_name.as_str(), provider_key.as_str()),
        ("DeepSeek Main", "ds")
    );
}

#[tokio::test]
async fn gemini_bootstrap_save_and_test_uses_validated_native_probe_without_proxy_logs() {
    let test_db_context =
        TestDatabase::new_sqlite_default("controller-gemini-bootstrap-check-http.sqlite").await;
    (async {
                let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
                let address = listener.local_addr().unwrap();
                let (request_tx, request_rx) = oneshot::channel();
                let upstream = tokio::spawn(async move {
                    let (mut socket, _) = listener.accept().await.unwrap();
                    let mut request = vec![0u8; 8192];
                    let read = socket.read(&mut request).await.unwrap();
                    let _ = request_tx.send(String::from_utf8_lossy(&request[..read]).to_string());
                    let body = br#"{"responseId":"bootstrap-response","candidates":[{"index":0,"content":{"role":"model","parts":[{"text":"ok"}]},"finishReason":"STOP"}]}"#;
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        String::from_utf8_lossy(body)
                    );
                    socket.write_all(response.as_bytes()).await.unwrap();
                });
                let app_state = create_test_app_state(test_db_context.clone()).await;
                let secret = "gemini-bootstrap-private-key";
                let response = send(
                    &app_state,
                    json_request(
                        Method::POST,
                        "/provider/bootstrap",
                        json!({
                            "initial_source":{
                                "profile_type":"GEMINI",
                                "base_url":format!("http://{address}/v1beta/models"),
                                "use_proxy":false,
                                "is_enabled":true,
                                "is_default":true
                            },
                            "credential_secret": secret,
                            "public_name":"gemini-bootstrap-model",
                            "model_kind":"CHAT",
                            "billing_mode":"METERED",
                            "key":"gemini-bootstrap-provider",
                            "save_and_test":true
                        }),
                    ),
                )
                .await;
                assert_eq!(response.status(), StatusCode::OK);
                let body = response_json(response).await;
                assert_eq!(body["data"]["check_result"]["status"], "success");
                assert!(!body.to_string().contains(secret));

                let request = request_rx.await.expect("one Gemini bootstrap check");
                let request_lower = request.to_ascii_lowercase();
                assert!(request_lower.starts_with(
                    "post /v1beta/models/gemini-bootstrap-model:generatecontent http/1.1"
                ));
                assert!(request_lower.contains("x-goog-api-key: gemini-bootstrap-private-key"));
                timeout(Duration::from_secs(2), upstream)
                    .await
                    .expect("Gemini bootstrap check should finish")
                    .expect("Gemini bootstrap fixture should join");
                assert!(RequestRecordRepository::list(
                    &test_db_context,
                    RequestRecordListQuery {
                        limit: Some(10),
                        ..Default::default()
                    },
                )
                .await
                .expect("RequestRecords should query")
                .items
                .is_empty());
            })
            .await;
}

#[tokio::test]
async fn provider_http_write_paths_update_response_database_and_cache() {
    let test_db_context =
        TestDatabase::new_sqlite_default("controller-provider-write-http.sqlite").await;

    (async {
        let app_state = create_test_app_state(test_db_context.clone()).await;
        let tokens = app_state
            .admin()
            .auth
            .bootstrap("controller provider disabled TOTP password")
            .await
            .expect("manager bootstrap should succeed");
        let auth_context =
            decode_access_token(&tokens.access_token).expect("bootstrap access should decode");

        let legacy_flat_response = send(
            &app_state,
            json_request(
                Method::POST,
                "/provider",
                json!({
                    "name": "Legacy Flat Provider",
                    "key": "legacy-flat-provider",
                    "endpoint": "https://api.example.com/v1",
                    "use_proxy": false,
                    "provider_type": "OPENAI",
                    "credential_selection_mode": "QUEUE"
                }),
            ),
        )
        .await;
        assert_eq!(legacy_flat_response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(response_json(legacy_flat_response).await["code"], 1001);
        assert!(
            cyder_database::provider::ProviderRepository::list_all(&test_db_context,)
                .await
                .expect("providers should list")
                .is_empty()
        );

        let create_response = send(
            &app_state,
            json_request(
                Method::POST,
                "/provider",
                json!({
                    "name": "HTTP Provider",
                    "key": "http-provider",
                    "initial_source": {
                        "base_url": "  HTTPS://API.EXAMPLE.COM:443/v1///  ",
                        "use_proxy": false,
                        "profile_type": "OPENAI"
                    },
                    "credential_selection_mode": "QUEUE"
                }),
            ),
        )
        .await;
        assert_eq!(create_response.status(), StatusCode::OK);
        let create_body = response_json(create_response).await;
        assert_eq!(create_body["code"], 0);
        assert_eq!(create_body["data"]["provider_key"], "http-provider");
        assert_eq!(
            create_body["data"]["upstream_sources"][0]["base_url"],
            "https://api.example.com/v1"
        );
        assert!(create_body["data"].get("endpoint").is_none());
        assert!(create_body["data"].get("profile_type").is_none());

        let provider_id = create_body["data"]["id"]
            .as_i64()
            .expect("provider id should be returned");
        let provider =
            cyder_database::provider::ProviderRepository::get_by_id(&test_db_context, provider_id)
                .await
                .expect("provider should persist");
        assert_eq!(provider.name, "HTTP Provider");
        assert_eq!(
            provider.upstream_sources[0].base_url,
            "https://api.example.com/v1"
        );

        let provider_cached = app_state
            .catalog()
            .get_provider_by_id(provider_id)
            .await
            .expect("provider cache should load")
            .expect("provider should exist in cache");
        assert_eq!(provider_cached.provider_key, "http-provider");
        assert_eq!(
            provider_cached.upstream_sources[0].base_url,
            "https://api.example.com/v1"
        );

        let key_response = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("/provider/{provider_id}/credentials"),
                json!({
                    "api_key": "sk-http-provider",
                    "description": "primary"
                }),
            ),
        )
        .await;
        assert_eq!(key_response.status(), StatusCode::OK);
        let key_body = response_json(key_response).await;
        assert_eq!(key_body["code"], 0);
        assert_eq!(key_body["data"]["provider_id"], provider_id);
        assert_eq!(key_body["data"]["description"], "primary");
        assert!(key_body["data"].get("api_key").is_none());
        assert!(key_body["data"].get("secret_ciphertext").is_none());

        let key_id = key_body["data"]["id"]
            .as_i64()
            .expect("provider key id should be returned");
        let provider_keys_cached = app_state
            .catalog()
            .get_provider_api_keys(provider_id)
            .await
            .expect("provider key cache should load");
        assert_eq!(provider_keys_cached.len(), 1);
        assert_eq!(provider_keys_cached[0].id, key_id);
        cache_vertex_token_for_test(key_id, "stale-oauth-token");
        assert!(vertex_token_is_cached_for_test(key_id));

        let rotate_key_response = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("/provider/{provider_id}/credentials"),
                json!({
                    "api_key": "sk-http-provider-updated",
                    "description": "rotated"
                }),
            ),
        )
        .await;
        assert_eq!(rotate_key_response.status(), StatusCode::OK);
        let rotate_key_body = response_json(rotate_key_response).await;
        let rotated_key_id = rotate_key_body["data"]["id"]
            .as_i64()
            .expect("rotated credential id should be returned");
        assert_ne!(rotated_key_id, key_id);
        assert_eq!(rotate_key_body["data"]["description"], "rotated");
        assert_eq!(rotate_key_body["data"]["is_enabled"], true);
        assert!(rotate_key_body["data"].get("api_key").is_none());
        assert!(vertex_token_is_cached_for_test(key_id));
        let provider_keys_after_rotation = app_state
            .catalog()
            .get_provider_api_keys(provider_id)
            .await
            .expect("provider credential cache should refresh after rotation");
        assert_eq!(provider_keys_after_rotation.len(), 2);
        let rotated_key = provider_keys_after_rotation
            .iter()
            .find(|credential| credential.id == rotated_key_id)
            .expect("new credential identity should be cached");
        let rotated_plaintext = app_state
            .secret_encryption()
            .decrypt_current(
                SecretDomain::ProviderApiKey(rotated_key_id),
                &rotated_key
                    .encrypted_secret()
                    .expect("rotated encrypted secret should be valid"),
            )
            .expect("rotated secret should decrypt");
        assert_eq!(rotated_plaintext.expose(), "sk-http-provider-updated");

        let mut reveal_request = empty_request(
            Method::POST,
            &format!("/provider/{provider_id}/credentials/{rotated_key_id}/reveal"),
        );
        reveal_request.extensions_mut().insert(auth_context);
        reveal_request.extensions_mut().insert(ClientIdentity {
            client_ip: "127.0.0.1".parse().expect("test IP should parse"),
            peer_addr: SocketAddr::from(([127, 0, 0, 1], 31_201)),
            source: ClientIdentitySource::TcpPeer,
            trusted_proxy_hops: 0,
        });
        let reveal_response = send(&app_state, reveal_request).await;
        assert_eq!(reveal_response.status(), StatusCode::OK);
        let reveal_body = response_json(reveal_response).await;
        assert_eq!(reveal_body["data"]["api_key"], "sk-http-provider-updated");

        let get_reveal_response = send(
            &app_state,
            empty_request(
                Method::GET,
                &format!("/provider/{provider_id}/credentials/{rotated_key_id}/reveal"),
            ),
        )
        .await;
        assert_eq!(get_reveal_response.status(), StatusCode::METHOD_NOT_ALLOWED);

        let update_key_response = send(
            &app_state,
            json_request(
                Method::PUT,
                &format!("/provider/{provider_id}/credentials/{key_id}"),
                json!({
                    "description": "retired",
                    "is_enabled": false
                }),
            ),
        )
        .await;
        assert_eq!(update_key_response.status(), StatusCode::OK);
        let update_key_body = response_json(update_key_response).await;
        assert_eq!(update_key_body["data"]["description"], "retired");
        assert_eq!(update_key_body["data"]["is_enabled"], false);

        let updated_key =
            ProviderApiKeyRepository::get_summary_by_id(&test_db_context, provider_id, key_id)
                .await
                .expect("updated key should persist");
        assert!(!updated_key.is_enabled);
        assert!(
            !vertex_token_is_cached_for_test(key_id),
            "disabling a Provider Credential must invalidate its cached Vertex token"
        );

        let provider_keys_after_update = app_state
            .catalog()
            .get_provider_api_keys(provider_id)
            .await
            .expect("provider key cache should reload");
        assert_eq!(provider_keys_after_update.len(), 1);
        assert_eq!(provider_keys_after_update[0].id, rotated_key_id);

        let legacy_response = send(
            &app_state,
            empty_request(
                Method::GET,
                &format!("/provider/{provider_id}/provider_key/{key_id}"),
            ),
        )
        .await;
        assert_eq!(legacy_response.status(), StatusCode::NOT_FOUND);

        cache_vertex_token_for_test(key_id, "stale-token-before-delete");
        assert!(vertex_token_is_cached_for_test(key_id));

        let delete_key_response = send(
            &app_state,
            empty_request(
                Method::DELETE,
                &format!("/provider/{provider_id}/credentials/{key_id}"),
            ),
        )
        .await;
        assert_eq!(delete_key_response.status(), StatusCode::OK);
        assert!(
            ProviderApiKeyRepository::get_summary_by_id(&test_db_context, provider_id, key_id)
                .await
                .is_err()
        );
        assert!(
            !vertex_token_is_cached_for_test(key_id),
            "deleting a Provider Credential must invalidate its cached Vertex token"
        );

        let retired_delete = send(
            &app_state,
            empty_request(Method::DELETE, &format!("/provider/{provider_id}")),
        )
        .await;
        assert!(matches!(
            retired_delete.status(),
            StatusCode::METHOD_NOT_ALLOWED | StatusCode::NOT_FOUND
        ));
        assert!(
            cyder_database::provider::ProviderRepository::get_by_id(&test_db_context, provider_id)
                .await
                .is_ok(),
            "retired root DELETE must not mutate Provider state"
        );

        let preview = send(
            &app_state,
            empty_request(
                Method::POST,
                &format!("/provider/{provider_id}/deletion/preview"),
            ),
        )
        .await;
        assert_eq!(preview.status(), StatusCode::OK);
        let preview = response_json(preview).await;
        let fingerprint = preview["data"]["state_fingerprint"]
            .as_str()
            .expect("Provider deletion preview must return a fingerprint");
        let delete_response = send(
            &app_state,
            json_request(
                Method::POST,
                &format!("/provider/{provider_id}/deletion/apply"),
                json!({
                    "contract_version": 2,
                    "state_fingerprint": fingerprint,
                }),
            ),
        )
        .await;
        assert_eq!(delete_response.status(), StatusCode::OK);
        assert_eq!(
            response_json(delete_response).await["data"]["changed"],
            true
        );

        assert!(
            cyder_database::provider::ProviderRepository::get_by_id(&test_db_context, provider_id)
                .await
                .is_err()
        );
        assert!(
            ProviderApiKeyRepository::get_summary_by_id(&test_db_context, provider_id, key_id)
                .await
                .is_err()
        );
        let provider_after_delete = app_state
            .catalog()
            .get_provider_by_id(provider_id)
            .await
            .expect("provider cache should reload");
        let provider_keys_after_delete = app_state
            .catalog()
            .get_provider_api_keys(provider_id)
            .await
            .expect("provider key cache should reload after provider delete");
        assert!(provider_after_delete.is_none());
        assert!(provider_keys_after_delete.is_empty());
    })
    .await;
}
