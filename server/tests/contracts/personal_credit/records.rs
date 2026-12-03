use super::*;
use diesel::{Connection, QueryableByName, RunQueryDsl, sql_types::Text};

#[derive(QueryableByName)]
struct IdRow {
    #[diesel(sql_type=Text)]
    value: String,
}
pub(super) async fn verify_admin(
    router: &Router,
    database: &DatabaseRuntime,
    admin: &str,
    manager: &str,
    user: &str,
    user_id: i64,
    db_url: &str,
) {
    let wallet_before = cyder_database::user::UserRepository::get(database, user_id)
        .await
        .unwrap()
        .wallet;
    let mut connection = diesel::SqliteConnection::establish(db_url).unwrap();
    let id=diesel::sql_query("SELECT r.request_id AS value FROM request_record r JOIN request_record_data d ON d.request_record_id=r.record_id JOIN model_billing_profile_version p ON p.id=CAST(json_extract(d.billing_json,'$.billing_profile_version_id') AS INTEGER) WHERE r.status='SUCCESS' AND p.accounting_mode='COST_ONLY' AND d.primary_pricing_currency_code='USD' ORDER BY r.record_id LIMIT 1").get_result::<IdRow>(&mut connection).unwrap().value;
    let converted = diesel::sql_query(
        "SELECT r.request_id AS value FROM request_record r JOIN request_record_data d ON d.request_record_id=r.record_id
          WHERE r.status='SUCCESS' AND d.primary_pricing_currency_code='CNY' ORDER BY r.record_id LIMIT 1",
    ).get_result::<IdRow>(&mut connection).unwrap().value;
    let list_path = format!(
        "/api/admin/request-records?page=1&page_size=2&user_id={user_id}&money_metric=WALLET_DEBIT&has_tool=false"
    );
    for actor in [admin, manager] {
        let (runtime_status, runtime, no_store) = send(
            router,
            request(
                Method::GET,
                "/api/admin/request-evidence/runtime",
                Some(actor),
                None,
            ),
        )
        .await;
        assert_eq!(runtime_status, StatusCode::OK, "{runtime}");
        assert!(no_store);

        for retired in [
            "amount_min=0",
            "amount_max=1",
            "amount_picos_min=0",
            "amount_picos_max=1",
            "known_token_lower_bound_min=0",
            "known_token_lower_bound_max=1",
            "stream_mode=STREAMING",
            "upstream_protocol=OPENAI",
            "upstream_protocol_is_null=true",
            "terminal_stage=connect",
            "transform_outcome=FAILED",
            "transform_segment=REQUEST",
            "transform_issue_outcome=LOSSY",
            "transform_action=DROP",
            "transform_reason_code=ANY",
            "transform_failure_origin=UPSTREAM_PAYLOAD",
            "transform_failure_origin_is_null=true",
        ] {
            let (status, body, no_store) = send(
                router,
                request(
                    Method::GET,
                    &format!("/api/admin/request-records?page=1&{retired}"),
                    Some(actor),
                    None,
                ),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{retired}: {body}");
            assert!(no_store);
        }
        let (status, list, no_store) =
            send(router, request(Method::GET, &list_path, Some(actor), None)).await;
        assert_eq!(status, StatusCode::OK, "{list}");
        assert!(no_store);
        assert_eq!(list["data"]["total"], 16);
        let items = list["data"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        for item in items {
            assert_eq!(item["user_id"], user_id.to_string());
            assert!(
                item["totals"]["wallet_amount_picos"]
                    .as_str()
                    .unwrap()
                    .parse::<i64>()
                    .unwrap()
                    >= 0
            );
            assert!(item.get("detail").is_none() && item.get("billing").is_none());
        }
        for suffix in ["", "/cost-facts"] {
            let path = format!("/api/admin/request-records/{id}{suffix}");
            let (status, body, _) =
                send(router, request(Method::GET, &path, Some(actor), None)).await;
            assert_eq!(status, StatusCode::OK, "{path}: {body}");
            let data = &body["data"];

            assert_eq!(data["request_id"], id);
            assert_eq!(data["primary_amount_picos"], "10");
            assert_eq!(data["accounting_flags"].as_u64().unwrap() & 1, 1);
            assert_eq!(data["primary_wallet_amount_picos"], "0");
            assert_eq!(data["primary_usd_amount_picos"], "10");
            assert_eq!(data["billing"]["request_charge"]["amount_picos"], "10");
            let golden: Value = serde_json::from_str(include_str!(
                "../../../../front/tests/fixtures/record-detail.json"
            ))
            .unwrap();
            assert_golden_subset(data, &golden, "detail");
            for retired in [
                "cost_components",
                "cost_lines",
                "usage_quantities",
                "image_results",
                "credit_settlement",
                "valuation_usd",
            ] {
                assert!(
                    data.get(retired).is_none(),
                    "retired parallel detail array: {retired}"
                );
            }
        }
        let (status, detail, _) = send(
            router,
            request(
                Method::GET,
                &format!("/api/admin/request-records/{converted}"),
                Some(actor),
                None,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{detail}");
        let facts = detail["data"]["fx_facts"].as_array().unwrap();
        assert_eq!(facts.len(), 1);
        assert_eq!(facts[0]["source"], "PRESET");
        assert_eq!(facts[0]["rate_numerator"], "72691");
        assert_eq!(facts[0]["rate_denominator"], "10907");
        let (status, facts, _) = send(
            router,
            request(
                Method::GET,
                &format!("/api/admin/request-records/{id}/diagnostics"),
                Some(actor),
                None,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{facts}");

        assert_eq!(facts["data"]["status"], "SUCCESS");
    }
    assert_eq!(
        send(router, request(Method::GET, &list_path, Some(user), None))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let wallet_after = cyder_database::user::UserRepository::get(database, user_id)
        .await
        .unwrap()
        .wallet;
    assert_eq!(
        wallet_before, wallet_after,
        "native monetary reads cannot change the wallet or its revision"
    );
    verify_personal(router, admin, manager, user).await;
}

async fn verify_personal(router: &Router, admin: &str, manager: &str, user: &str) {
    for actor in [admin, manager] {
        let (status, page, no_store) = send(
            router,
            request(Method::GET, "/api/me/request-records", Some(actor), None),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(no_store);
        assert_eq!(page["data"]["total"], 0);
        assert!(page["data"]["items"].as_array().unwrap().is_empty());
        let (status, options, _) = send(
            router,
            request(
                Method::GET,
                "/api/me/request-records/filters",
                Some(actor),
                None,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{options}");
        assert_eq!(options["data"]["total"], 0);
    }
    let mut path = "/api/me/request-records?limit=3".to_owned();
    let mut ids = std::collections::BTreeSet::new();
    let mut snapshot = None;
    loop {
        let (status, page, no_store) =
            send(router, request(Method::GET, &path, Some(user), None)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(no_store);
        assert_eq!(page["data"]["total"], 16);
        let at = page["data"]["snapshot_at"].as_i64().unwrap();
        if let Some(snapshot) = snapshot {
            assert_eq!(at, snapshot)
        } else {
            snapshot = Some(at)
        };
        for item in page["data"]["items"].as_array().unwrap() {
            let id = item["request_id"].as_str().unwrap();
            assert!(ids.insert(id.to_owned()), "repeated cursor root");
            assert!(item.get("billing").is_none());
            let (status, detail, no_store) = send(
                router,
                request(
                    Method::GET,
                    &format!("/api/me/request-records/{id}"),
                    Some(user),
                    None,
                ),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{detail}");
            assert!(no_store);
            let data = &detail["data"];

            assert_eq!(&data["summary"], item);
            for retired in ["usage_quantities", "wallet_pricing_components"] {
                assert!(data.get(retired).is_none());
            }
            assert_public_keys(data);
            let billing = &data["billing"];
            let name = item["requested_model_name"].as_str().unwrap();
            if item["status"] == "SUCCESS" && name.contains("wallet") {
                assert_eq!(billing["request_charge"]["amount_picos"], "10");
                assert_eq!(billing["pricing"]["subtotal_before_picos"], "10");
                assert_eq!(billing["pricing"]["subtotal_after_picos"], "10");
                assert_eq!(billing["pricing"]["status"], "PARTIALLY_RATED");
                assert_eq!(
                    billing["pricing"]["wallet_settlement_status"],
                    "PARTIALLY_SETTLED"
                );
                assert_eq!(item["consumption"]["state"], "DEBITED");
                assert_eq!(
                    item["consumption"]["settlement_status"],
                    "PARTIALLY_SETTLED"
                );
                if name.contains("cny") {
                    assert_eq!(billing["pricing"]["currency"], "CNY");
                    assert_eq!(billing["pricing"]["wallet_amount_picos"], "2");
                    assert_eq!(billing["pricing"]["fx"]["numerator"], "10907");
                    assert_eq!(billing["pricing"]["fx"]["denominator"], "72691");
                } else {
                    assert_eq!(billing["pricing"]["currency"], "USD");
                    assert_eq!(billing["pricing"]["wallet_amount_picos"], "10");
                }
            } else if item["status"] == "SUCCESS" {
                assert!(billing["request_charge"].is_null());
                assert!(billing["pricing"].is_null());
                for quantity in billing["usage"].as_array().unwrap() {
                    assert!(quantity.get("price").is_none());
                }
                assert_eq!(item["consumption"]["amount"], "0");
            }
        }
        let Some(cursor) = page["data"]["next_cursor"].as_str() else {
            break;
        };
        assert_eq!(cursor.split(':').count(), 3);
        path = format!("/api/me/request-records?limit=3&cursor={cursor}");
        assert!(ids.len() < 16, "cursor failed to terminate");
    }
    assert_eq!(ids.len(), 16);
    let id = ids.first().unwrap();
    for actor in [admin, manager] {
        let (status, body, _) = send(
            router,
            request(
                Method::GET,
                &format!("/api/me/request-records/{id}"),
                Some(actor),
                None,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    }
    for path in [
        "/api/me/request-records?user_id=1",
        &format!("/api/me/request-records/{id}?user_id=1"),
    ] {
        assert_eq!(
            send(router, request(Method::GET, path, Some(user), None))
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
    }
    let (status, options, _) = send(
        router,
        request(
            Method::GET,
            "/api/me/request-records/filters?limit=2&offset=100",
            Some(user),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{options}");
    assert_eq!(options["data"]["total"], 8);
    assert!(options["data"]["items"].as_array().unwrap().is_empty());
}
fn assert_public_keys(value: &Value) {
    match value {
        Value::Object(object) => {
            for (key, value) in object {
                assert!(
                    ![
                        "user_id",
                        "provider_id",
                        "provider_credential_id",
                        "provider_credential_mask",
                        "cost_amount_picos",
                        "cost_usd_amount_picos",
                        "pricing_usd_amount_picos",
                        "billing_profile_version_id",
                        "rate_card_version_id",
                        "fx_rate_fact_id",
                        "accounting_mode",
                        "billing_mode",
                        "cost_attribution",
                        "valuation_amount"
                    ]
                    .contains(&key.as_str()),
                    "private field {key}"
                );
                assert_public_keys(value);
            }
        }
        Value::Array(items) => {
            for value in items {
                assert_public_keys(value)
            }
        }
        _ => {}
    }
}

fn assert_golden_subset(actual: &Value, expected: &Value, path: &str) {
    if let Some(fields) = expected.as_object() {
        for (key, value) in fields {
            assert!(
                actual.get(key).is_some(),
                "missing golden field {path}.{key}"
            );
            assert_golden_subset(&actual[key], value, &format!("{path}.{key}"));
        }
    } else {
        assert_eq!(actual, expected, "golden mismatch at {path}");
    }
}
