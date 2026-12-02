use super::*;
use diesel::RunQueryDsl;

pub(super) async fn verify(
    router: &Router,
    database: &DatabaseRuntime,
    db: &str,
    admin: &str,
    manager: &str,
    user: &str,
    user_id: i64,
) {
    // Retained-evidence projection fixture: clone the actual owned mock terminal
    // row's attribution. This tests historical DTOs, not ten upstream failures.
    let cases = [
        (
            "ERROR",
            "authentication_error",
            "CREDENTIAL",
            json!(["CHECK_KEYS", "CONTACT_ADMIN"]),
        ),
        (
            "ERROR",
            "permission_error",
            "ACCESS",
            json!(["VIEW_MODELS", "CONTACT_ADMIN"]),
        ),
        (
            "ERROR",
            "rate_limit_error",
            "LIMIT",
            json!(["WAIT_AND_RETRY", "CONTACT_ADMIN"]),
        ),
        (
            "ERROR",
            "credit_balance_exhausted",
            "BALANCE",
            json!(["VIEW_CREDIT", "CONTACT_ADMIN"]),
        ),
        (
            "ERROR",
            "invalid_request_error",
            "REQUEST",
            json!(["CHECK_REQUEST", "VIEW_MODELS", "CONTACT_ADMIN"]),
        ),
        (
            "ERROR",
            "upstream_timeout_error",
            "UPSTREAM_TIMEOUT",
            json!(["WAIT_AND_RETRY", "CONTACT_ADMIN"]),
        ),
        (
            "ERROR",
            "upstream_rate_limit_error",
            "UPSTREAM_LIMIT",
            json!(["WAIT_AND_RETRY", "CONTACT_ADMIN"]),
        ),
        (
            "ERROR",
            "upstream_response_error",
            "UPSTREAM",
            json!(["CONTACT_ADMIN"]),
        ),
        ("ERROR", "server_error", "GATEWAY", json!(["CONTACT_ADMIN"])),
        (
            "CANCELLED",
            "client_cancelled_error",
            "CANCELLED",
            json!(["CHECK_REQUEST", "CONTACT_ADMIN"]),
        ),
    ];
    let mut seed = diesel::SqliteConnection::establish(db).unwrap();
    #[derive(diesel::QueryableByName)]
    struct SourceId {
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        value: i64,
    }
    let source_id = diesel::sql_query(format!("SELECT record_id AS value FROM request_record WHERE user_id={user_id} AND status='SUCCESS' ORDER BY record_id LIMIT 1")).get_result::<SourceId>(&mut seed).unwrap().value;
    for (offset, (status, code, category, actions)) in cases.iter().enumerate() {
        let id = 9_920_001 + offset;
        let request_id = format!("00000000-0000-0000-0000-{id:012x}");
        seed.batch_execute(&format!("
            BEGIN;
            INSERT INTO request_record(record_id,request_id,client_request_id,user_id,api_key_id,api_key_credential_id,logical_model_id,logical_model_version_id,model_id,model_version_id,provider_id,provider_version_id,provider_credential_id,api_id,requested_model_name,resolved_patch_suffix,upstream_reported_model,operation,downstream_protocol,status,visibility,error_code,upstream_outcome,actual_response_mode,upstream_http_status,received_at,persisted_at,total_duration_ms,request_source,upstream_request_sent_after_ms)
            SELECT {id},'{request_id}',client_request_id,user_id,api_key_id,api_key_credential_id,logical_model_id,logical_model_version_id,model_id,model_version_id,provider_id,provider_version_id,provider_credential_id,api_id,requested_model_name,resolved_patch_suffix,upstream_reported_model,operation,downstream_protocol,'{status}',visibility,'{code}','FAILED',actual_response_mode,upstream_http_status,received_at,persisted_at,total_duration_ms,request_source,upstream_request_sent_after_ms FROM request_record WHERE record_id={source_id};
            INSERT INTO request_record_data(request_record_id,first_response_body_after_ms,first_token_after_ms,primary_usage_flags,primary_token_lower_bound,primary_input_tokens,primary_output_tokens,primary_uncached_input_tokens,primary_cache_read_input_tokens,primary_cache_write_input_tokens,primary_input_images,primary_output_images,primary_pricing_currency_code,wallet_currency_code,primary_amount_picos,primary_wallet_amount_picos,primary_usd_amount_picos,primary_pricing_status,primary_cost_status,primary_wallet_settlement_status,accounting_flags,pricing_flags,rate_card_version_id,pricing_adjustment_id,request_transform_status,response_transform_status,detail_json,billing_json,diagnostic_json)
            SELECT {id},first_response_body_after_ms,first_token_after_ms,primary_usage_flags,primary_token_lower_bound,primary_input_tokens,primary_output_tokens,primary_uncached_input_tokens,primary_cache_read_input_tokens,primary_cache_write_input_tokens,primary_input_images,primary_output_images,primary_pricing_currency_code,wallet_currency_code,primary_amount_picos,primary_wallet_amount_picos,primary_usd_amount_picos,primary_pricing_status,primary_cost_status,primary_wallet_settlement_status,accounting_flags,pricing_flags,rate_card_version_id,pricing_adjustment_id,request_transform_status,response_transform_status,json_set(detail_json,'$.terminal_stage','UPSTREAM','$.error_summary','SECRET_UPSTREAM_BODY_OTHER_USER_ADMIN_NOTE','$.actual_upstream_url','https://synthetic.invalid/SECRET_INTERNAL_ROUTE'),billing_json,diagnostic_json FROM request_record_data WHERE request_record_id={source_id};
            COMMIT;
        ")).unwrap();
        // The native detail query validates the closed native body and ordinary facts.
        cyder_database::query::RequestQueryRepository::get_user_detail(
            database,
            user_id,
            request_id.clone(),
        )
        .await
        .expect("cloned native error fixture must satisfy ")
        .unwrap();
        let path = format!("/api/me/request-records/{request_id}");
        let (http, body, no_store) =
            send(router, request(Method::GET, &path, Some(user), None)).await;
        assert!(no_store);
        {
            assert_eq!(http, StatusCode::OK, "{body}");
            let summary = &body["data"]["summary"];
            assert_eq!(summary["request_id"], request_id);
            assert_eq!(summary["error"]["category"], *category);
            assert_eq!(summary["error"]["actions"], *actions);
            assert_eq!(summary["error"].as_object().unwrap().len(), 3);
        }
        for private in [
            "SECRET_",
            "error_summary",
            "upstream_url",
            "route_id",
            "operator",
            "user_id",
            "raw_error",
            "retry_url",
        ] {
            assert!(!body.to_string().contains(private), "{private}/{body}");
        }
        for foreign in [admin, manager] {
            let (http, body, no_store) =
                send(router, request(Method::GET, &path, Some(foreign), None)).await;
            assert_eq!(http, StatusCode::NOT_FOUND, "{body}");
            assert!(no_store);
            assert_eq!(
                body["error"],
                json!({"reason":"NOT_FOUND","actions":["CONTACT_ADMIN"]})
            );
            assert!(!body.to_string().contains(&request_id));
        }
    }
    drop(seed);
    let (status, listed, no_store) = send(
        router,
        request(
            Method::GET,
            "/api/me/request-records?limit=100",
            Some(user),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert!(no_store);
    assert!(!listed.to_string().contains("SECRET_"));
    for (offset, (_, _, category, actions)) in cases.iter().enumerate() {
        let request_id = format!("00000000-0000-0000-0000-{:012x}", 9_920_001 + offset);
        let row = listed["data"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["request_id"] == request_id)
            .unwrap();
        assert_eq!(row["error"]["category"], *category);
        assert_eq!(row["error"]["actions"], *actions);
    }
    for access in [admin, manager, user] {
        let path = "/api/me/request-records/ffffffff-ffff-ffff-ffff-ffffffffffff";
        let (http, body, no_store) =
            send(router, request(Method::GET, path, Some(access), None)).await;
        assert_eq!(http, StatusCode::NOT_FOUND);
        assert!(no_store);
        assert_eq!(body["error"]["reason"], "NOT_FOUND");
        assert!(!body.to_string().contains("ffffffff"));
    }
}
