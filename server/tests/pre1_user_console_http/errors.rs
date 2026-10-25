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
            INSERT INTO request_record_data(request_record_id,record_format_version,first_response_body_after_ms,first_token_after_ms,usage_status,known_token_lower_bound,known_input_tokens,known_cache_read_input_tokens,known_output_tokens,known_input_images,known_output_images,primary_output_tokens,pricing_currency_code,wallet_currency_code,pricing_amount_picos,cost_amount_picos,wallet_amount_picos,pricing_usd_amount_picos,cost_usd_amount_picos,wallet_usd_amount_picos,pricing_status,cost_status,wallet_settlement_status,has_pricing_adjustment,primary_pricing_issue_flags,detail_json,billing_json,request_transform_status,response_transform_status,diagnostic_json)
            SELECT {id},record_format_version,first_response_body_after_ms,first_token_after_ms,usage_status,known_token_lower_bound,known_input_tokens,known_cache_read_input_tokens,known_output_tokens,known_input_images,known_output_images,primary_output_tokens,pricing_currency_code,wallet_currency_code,pricing_amount_picos,cost_amount_picos,wallet_amount_picos,pricing_usd_amount_picos,cost_usd_amount_picos,wallet_usd_amount_picos,pricing_status,cost_status,wallet_settlement_status,has_pricing_adjustment,primary_pricing_issue_flags,json_set(detail_json,'$.terminal_stage','UPSTREAM','$.error_summary','SECRET_UPSTREAM_BODY_OTHER_USER_ADMIN_NOTE','$.actual_upstream_url','https://synthetic.invalid/SECRET_INTERNAL_ROUTE'),billing_json,request_transform_status,response_transform_status,diagnostic_json FROM request_record_data WHERE request_record_id={source_id};
            COMMIT;
        ")).unwrap();
        let summary = cyder_database::query_v2::v22::RequestQueryRepositoryV22::get_user_request(
            database,
            user_id,
            request_id.clone(),
        )
        .await
        .unwrap()
        .unwrap();
        #[derive(diesel::QueryableByName)]
        struct SavedJson {
            #[diesel(sql_type = diesel::sql_types::Text)]
            detail_json: String,
            #[diesel(sql_type = diesel::sql_types::Text)]
            billing_json: String,
            #[diesel(sql_type = diesel::sql_types::Nullable<diesel::sql_types::Text>)]
            diagnostic_json: Option<String>,
        }
        let saved = diesel::sql_query(format!(
            "SELECT detail_json,billing_json,request_transform_status,response_transform_status,diagnostic_json FROM request_record_data WHERE request_record_id={id}"
        ))
        .get_result::<SavedJson>(&mut seed)
        .unwrap();
        let root = serde_json::to_value(&summary.record).unwrap();
        let mut data = serde_json::to_value(&summary.data).unwrap();
        data["request_record_id"] = root["record_id"].clone();
        data["detail_json"] = serde_json::from_str(&saved.detail_json).unwrap();
        data["billing_json"] = serde_json::from_str(&saved.billing_json).unwrap();
        data["diagnostic_json"] = saved
            .diagnostic_json
            .as_ref()
            .map(|json| serde_json::from_str::<Value>(json).unwrap())
            .unwrap_or(Value::Null);
        let input = serde_json::from_value::<
            cyder_domain::request_evidence::v23::TerminalRecordInputV23,
        >(json!({"record": root,"data": data,"tool": null,"artifacts": []}));
        // Only this deliberate corruption case has an arbitrary root code.
        let corrupt = *code == "upstream_SECRET_INTERNAL_ROUTE_ADMIN_NOTE";
        if corrupt {
            assert!(input.is_err(), "V23 must reject arbitrary root error text");
        } else {
            cyder_domain::request_evidence::v23::TerminalRecordV23::try_new(input.unwrap())
                .expect("cloned terminal must satisfy the V23 domain contract");
        }
        let detail = cyder_database::query_v2::v22::RequestQueryRepositoryV22::get_user_detail(
            database,
            user_id,
            request_id.clone(),
        )
        .await;
        if corrupt {
            assert!(detail.is_err(), "corrupt native detail must fail closed");
        } else {
            detail
                .expect("cloned V22 projection fixture must retain all native invariants")
                .unwrap();
        }
        let path = format!("/api/me/request-records/{request_id}");
        let (http, body, no_store) =
            send(router, request(Method::GET, &path, Some(user), None)).await;
        assert!(no_store);
        if corrupt {
            assert_eq!(http, StatusCode::SERVICE_UNAVAILABLE, "{body}");
            assert_eq!(body["error"]["reason"], "UNAVAILABLE");
        } else {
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
