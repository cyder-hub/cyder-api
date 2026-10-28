use super::*;

pub(super) async fn verify(router: &Router, admin: &str, manager: &str, user: &str, user_id: i64) {
    let now = chrono::Utc::now().timestamp_millis();
    let path = "/api/admin/statistics/usage";
    let base = json!({"range":{"start_ms":now-86_400_000,"end_ms":now},
        "filters":{"user_id":user_id.to_string()}});
    for actor in [admin, manager] {
        for (metric, expected) in [("VALUATION", "44"), ("COST", "22"), ("WALLET_DEBIT", "22")] {
            let mut input = base.clone();
            input["metric"] = json!(metric);
            let (status, response, _) = send(
                router,
                request(Method::POST, path, Some(actor), Some(input)),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{response}");
            let page = &response["data"];
            assert_eq!(page["definition"]["quality_version"], 2);
            assert_eq!(page["include_usage_details"], false);
            let totals = &page["current"]["totals"];
            assert_eq!(totals["requests"]["total"], "16");
            assert_eq!(totals["requests"]["success"], "8");
            let money = match metric {
                "VALUATION" => &totals["valuation"],
                "COST" => &totals["cost"],
                _ => &totals["wallet_usd"],
            };
            assert_eq!(money["known_usd_picos"], expected);
            for removed in [
                "missing_fx",
                "pending_projection",
                "pending_settlement",
                "unclassified_policy",
            ] {
                assert!(
                    money["request_gaps"].get(removed).is_none(),
                    "{removed}: {money}"
                );
            }
            assert!(totals["quantities"].as_array().unwrap().is_empty());
            assert!(totals["quality"]["generation_output_rate"].is_object());
            assert!(totals["quality"]["end_to_end_output_rate"].is_object());
        }
        let mut details = base.clone();
        details["include_usage_details"] = json!(true);
        let (status, response, _) = send(
            router,
            request(Method::POST, path, Some(actor), Some(details)),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{response}");
        assert_eq!(response["data"]["include_usage_details"], true);
        assert!(
            !response["data"]["current"]["totals"]["quantities"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
    assert_eq!(
        send(router, request(Method::POST, path, Some(user), Some(base)))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    for (actor, count, debit) in [(admin, "0", "0"), (manager, "0", "0"), (user, "16", "22")] {
        let (status, response, _) = send(
            router,
            request(
                Method::POST,
                "/api/me/statistics/current",
                Some(actor),
                Some(json!({"time":{"kind":"PRESET","preset":"LAST_SEVEN_DAYS"},"as_of_ms":now/1000*1000})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{response}");
        let totals = &response["data"]["summary"];
        assert_eq!(totals["request_count"], count);
        assert_eq!(totals["wallet"]["known_debit_picos"], debit);
        for removed in [
            "valuation",
            "cost",
            "wallet_usd",
            "billing_profile_version_id",
            "rate_card_version_id",
        ] {
            assert!(
                !response["data"]
                    .to_string()
                    .contains(&format!("\"{removed}\"")),
                "{response}"
            );
        }
        assert!(response["data"]["performance"]["generation_output_rate"].is_object());
        assert!(response["data"]["performance"]["end_to_end_output_rate"].is_object());
    }
    let (status, body, _) = send(
        router,
        request(
            Method::POST,
            "/api/me/statistics/current",
            Some(user),
            Some(json!({"user_id":"1"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}
