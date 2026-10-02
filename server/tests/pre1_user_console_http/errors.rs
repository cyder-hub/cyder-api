use super::*;

pub(super) async fn verify(
    router: &Router,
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
        (
            "ERROR",
            "upstream_SECRET_INTERNAL_ROUTE_ADMIN_NOTE",
            "GATEWAY",
            json!(["CONTACT_ADMIN"]),
        ),
        (
            "CANCELLED",
            "SECRET_CANCELLED_TEXT",
            "CANCELLED",
            json!(["CHECK_REQUEST", "CONTACT_ADMIN"]),
        ),
    ];
    let mut seed = diesel::SqliteConnection::establish(db).unwrap();
    for (offset, (status, code, category, actions)) in cases.iter().enumerate() {
        let id = 9_920_001 + offset;
        let request_id = format!("00000000-0000-0000-0000-{id:012x}");
        seed.batch_execute(&format!("
            INSERT INTO request_record(record_id,request_id,user_id,username_snapshot,api_key_id,api_key_version_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,error_code,received_at,persisted_at,total_duration_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256)
            SELECT {id},'{request_id}',user_id,username_snapshot,api_key_id,api_key_version_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,'{status}',terminal_stage,visibility,'{code}',received_at,persisted_at,total_duration_ms,evidence_schema_version,X'{id:064x}',X'{id:064x}'
            FROM request_record WHERE user_id={user_id} ORDER BY record_id LIMIT 1;
            INSERT INTO request_record_detail(request_record_id,downstream_route_id,upstream_outcome,actual_response_mode,error_summary)
            VALUES({id},'SECRET_INTERNAL_ROUTE','FAILED','NON_STREAMING','SECRET_UPSTREAM_BODY_OTHER_USER_ADMIN_NOTE');
        ")).unwrap();
        let path = format!("/api/me/request-records/{request_id}");
        let (http, body, no_store) =
            send(router, request(Method::GET, &path, Some(user), None)).await;
        assert_eq!(http, StatusCode::OK, "{body}");
        assert!(no_store);
        let summary = &body["data"]["summary"];
        assert_eq!(summary["request_id"], request_id);
        assert_eq!(summary["error"]["category"], *category);
        assert_eq!(summary["error"]["actions"], *actions);
        assert_eq!(summary["error"].as_object().unwrap().len(), 3);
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
    let (_, listed, _) = send(
        router,
        request(
            Method::GET,
            "/api/me/request-records?limit=100",
            Some(user),
            None,
        ),
    )
    .await;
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
