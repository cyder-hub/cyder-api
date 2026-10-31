use super::*;
pub(super) async fn verify(router: &Router, admin: &str, manager: &str, user: &str, user_id: i64) {
    let now = (chrono::Utc::now().timestamp_millis() + 999) / 1000 * 1000;
    let wait = now - chrono::Utc::now().timestamp_millis();
    if wait > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(wait as u64)).await;
    }
    let path = "/api/admin/statistics/current";
    let base = json!({"time":{"kind":"PRESET","preset":"LAST_TWENTY_FOUR_HOURS"},"as_of_ms":now,"filters":{"user_id":user_id.to_string()}});
    for actor in [admin, manager] {
        let (status, response, _) = send(
            router,
            request(Method::POST, path, Some(actor), Some(base.clone())),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{response}");
        let data = &response["data"];
        let totals = &data["summary"];
        assert_eq!(data["definition"]["statistics_epoch"], 4);
        assert_eq!(totals["requests"]["total"], "16");
        assert_eq!(totals["requests"]["success"], "8");
        for (metric, expected) in [("pricing", 44u128), ("cost", 22), ("wallet", 22)] {
            let amount = totals["money"][metric]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| {
                    v["usd_amount_picos"]
                        .as_str()
                        .unwrap()
                        .parse::<u128>()
                        .unwrap()
                })
                .sum::<u128>();
            assert_eq!(amount, expected, "{metric} {response}");
        }
        assert!(totals["usage"]["cache_read_input"].is_object());
        assert!(data["performance"]["generation_output_rate"].is_object());
        assert!(data["performance"]["end_to_end_output_rate"].is_object());
        assert!(data.get("include_usage_details").is_none() && totals.get("quantities").is_none());
        let mut retired = base.clone();
        retired["include_usage_details"] = json!(true);
        assert_eq!(
            send(
                router,
                request(Method::POST, path, Some(actor), Some(retired))
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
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
