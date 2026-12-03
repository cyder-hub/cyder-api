use super::*;
use diesel::{
    RunQueryDsl,
    sql_types::{BigInt, Text},
};

pub(super) async fn verify(
    router: &Router,
    _database: &DatabaseRuntime,
    db: &str,
    admin: &str,
    manager: &str,
    user: &str,
    user_id: i64,
) {
    // The ordinary request is already committed. Statistics resolves reads at a
    // second-aligned, exclusive cutoff, so wait only until that saved timestamp
    // belongs to the range before comparing the response with the SQL oracle.
    #[derive(diesel::QueryableByName)]
    struct SavedClock {
        #[diesel(sql_type = BigInt)]
        received_at: i64,
    }
    let mut connection = diesel::SqliteConnection::establish(db).unwrap();
    let saved = diesel::sql_query(
        "SELECT received_at FROM request_record WHERE user_id=$1 AND request_source='STANDARD' ORDER BY received_at DESC LIMIT 1",
    )
    .bind::<BigInt, _>(user_id)
    .get_result::<SavedClock>(&mut connection)
    .unwrap();
    let cutoff = (saved.received_at / 1000 + 1) * 1000;
    let remaining_ms = (cutoff - chrono::Utc::now().timestamp_millis()).max(0);
    if remaining_ms > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(remaining_ms as u64)).await;
    }
    let mut owned = Value::Null;
    for actor in [admin, manager, user] {
        let view = verify_chunks(router, actor).await;
        if actor == user {
            owned = view;
        }
        let (status, context, no_store) = send(
            router,
            request(
                Method::GET,
                "/api/me/statistics/context?kind=API_KEY",
                Some(actor),
                None,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{context}");
        assert!(no_store);
        assert_eq!(context["data"]["options"]["limit"], 20);
        assert_eq!(
            context["data"]["presets"].as_array().unwrap().len(),
            6,
            "retained option-directory metadata, not analysis presets"
        );
    }
    let view = json!({"data":owned});
    let input = json!({"time":{"kind":"PRESET","preset":"LAST_SEVEN_DAYS"},"as_of_ms":view["data"]["as_of_ms"]});
    let from = view["data"]["range"]["start_ms"].as_i64().unwrap();
    let to = view["data"]["range"]["end_ms"].as_i64().unwrap();
    #[derive(diesel::QueryableByName)]
    struct Count {
        #[diesel(sql_type=BigInt)]
        count: i64,
    }
    #[derive(diesel::QueryableByName)]
    struct Id {
        #[diesel(sql_type=Text)]
        id: String,
    }
    let mut connection = diesel::SqliteConnection::establish(db).unwrap();
    let expected=diesel::sql_query("SELECT COUNT(*) AS count FROM request_record WHERE user_id=$1 AND request_source='STANDARD' AND received_at>=$2 AND received_at<$3").bind::<BigInt,_>(user_id).bind::<BigInt,_>(from).bind::<BigInt,_>(to).get_result::<Count>(&mut connection).unwrap().count;
    assert!(expected > 0);
    assert_eq!(
        view["data"]["summary"]["request_count"],
        expected.to_string()
    );
    let owned=diesel::sql_query("SELECT CAST(api_key_id AS TEXT) AS id FROM request_record WHERE user_id=$1 AND request_source='STANDARD' ORDER BY received_at DESC LIMIT 1").bind::<BigInt,_>(user_id).get_result::<Id>(&mut connection).unwrap().id;
    let (status,filtered,_)=send(router,request(Method::POST,"/api/me/statistics/current",Some(user),Some(json!({"time":input["time"],"as_of_ms":input["as_of_ms"],"filters":{"api_key_id":owned,"operation":"CONVERSATION"}})))).await;
    assert_eq!(status, StatusCode::OK, "{filtered}");
    assert_eq!(
        filtered["data"]["summary"]["request_count"],
        expected.to_string()
    );
    let record_uri = format!(
        "/api/me/request-records?api_key_id={owned}&operation=CONVERSATION&received_at_from={from}&received_at_to={to}"
    );
    let (status, records, no_store) =
        send(router, request(Method::GET, &record_uri, Some(user), None)).await;
    assert_eq!(status, StatusCode::OK, "{records}");
    assert!(no_store);
    assert_eq!(
        records["data"]["total"].as_u64().unwrap().to_string(),
        filtered["data"]["summary"]["request_count"]
    );
    let (status, foreign_records, _) = send(
        router,
        request(Method::GET, &record_uri, Some(manager), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{foreign_records}");
    assert_eq!(foreign_records["data"]["total"], 0);
    assert!(
        foreign_records["data"]["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let (status, invalid, _) = send(
        router,
        request(
            Method::GET,
            "/api/me/request-records?api_key_id=0",
            Some(user),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}");
    let (status, empty, _) = send(
        router,
        request(
            Method::POST,
            "/api/me/statistics/current",
            Some(manager),
            Some(json!({"time":input["time"],"as_of_ms":input["as_of_ms"],"filters":{"api_key_id":owned}})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{empty}");
    assert_eq!(empty["data"]["summary"]["request_count"], "0");
    for body in [
        json!({"owner":user_id}),
        json!({"filters":{"provider_id":"1"}}),
        json!({"preset":"THIS_WEEK"}),
        json!({"logical_page":{"limit":101}}),
        json!({"range":{"start_ms":from,"end_ms":to}}),
        json!({"filters":{"model":{"kind":"LOGICAL","id":0}}}),
    ] {
        let (status, body, no_store) = send(
            router,
            request(
                Method::POST,
                "/api/me/statistics/current",
                Some(user),
                Some(body),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(no_store);
    }
    for query in ["owner=1", "kind=PROVIDER", "limit=101", "cost=true"] {
        assert_eq!(
            send(
                router,
                request(
                    Method::GET,
                    &format!("/api/me/statistics/context?{query}"),
                    Some(user),
                    None
                )
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        send(
            router,
            request(
                Method::POST,
                "/api/me/statistics/current?owner=1",
                Some(user),
                Some(json!({}))
            )
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    for (method, path, body) in [
        (Method::POST, "/api/me/statistics/current", Some(json!({}))),
        (Method::GET, "/api/me/statistics/context", None),
    ] {
        let (status, _, no_store) = send(router, request(method, path, None, body)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(no_store);
    }
}

async fn verify_chunks(router: &Router, actor: &str) -> Value {
    for preset in ["TODAY", "THIS_MONTH"] {
        let (status, calendar, no_store) = send(
            router,
            request(
                Method::POST,
                "/api/me/statistics/resolve",
                Some(actor),
                Some(json!({"time":{"kind":"PRESET","preset":preset}})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{calendar}");
        assert!(no_store);
        assert_eq!(
            calendar["data"]["previous"]["end_ms"], calendar["data"]["current"]["start_ms"],
            "{preset} must include the entire preceding calendar period"
        );
        let (status, previous, _) = send(
            router,
            request(Method::POST, "/api/me/statistics/previous", Some(actor), Some(json!({"time":calendar["data"]["time"],"as_of_ms":calendar["data"]["as_of_ms"]}))),
        ).await;
        assert_eq!(status, StatusCode::OK, "{previous}");
        assert_eq!(previous["data"]["range"], calendar["data"]["previous"]);
    }
    let (status, resolved, no_store) = send(
        router,
        request(
            Method::POST,
            "/api/me/statistics/resolve",
            Some(actor),
            Some(json!({})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resolved}");
    assert!(no_store);
    let time = &resolved["data"]["time"];
    let anchor = resolved["data"]["as_of_ms"].as_i64().unwrap();
    assert_eq!(anchor % 1000, 0);
    assert_eq!(time["preset"], "LAST_SEVEN_DAYS");
    assert_eq!(
        resolved["data"]["previous"]["end_ms"],
        resolved["data"]["current"]["start_ms"]
    );
    let input = json!({"time":time,"as_of_ms":anchor});
    let mut current = Value::Null;
    for suffix in ["current", "previous", "models"] {
        let (status, block, no_store) = send(
            router,
            request(
                Method::POST,
                &format!("/api/me/statistics/{suffix}"),
                Some(actor),
                Some(input.clone()),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{suffix}/{block}");
        assert!(no_store);
        let data = &block["data"];
        assert_eq!(data["as_of_ms"], anchor);
        assert_eq!(data["query_complete"], true);
        if suffix == "previous" {
            assert_eq!(data["range"], resolved["data"]["previous"]);
        } else {
            assert_eq!(data["range"], resolved["data"]["current"]);
        }
        if suffix == "current" {
            current = data.clone();
            assert!(data["requests"].get("failed").is_none());
            assert!(data["trend"].as_array().unwrap().len() <= 1000);
        }
        if suffix == "models" {
            assert!(data.get("summary").is_none());
            assert!(data.get("performance").is_none());
            assert!(data["models"]["items"].as_array().unwrap().len() <= 100);
        }
        if suffix == "previous" {
            assert!(data.get("trend").is_none());
            assert!(data.get("tokens").is_none());
            assert!(data.get("models").is_none());
        }
        for hidden in [
            "credential_epoch",
            "SECRET_UPSTREAM",
            "actual_upstream_url",
            "rating_context",
            "cost_fact",
            "valuation",
        ] {
            assert!(!data.to_string().contains(hidden), "{suffix}/{hidden}");
        }
        let mut bad = input.clone();
        bad["user_id"] = json!(1);
        let (status, _, no_store) = send(
            router,
            request(
                Method::POST,
                &format!("/api/me/statistics/{suffix}"),
                Some(actor),
                Some(bad),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(no_store);
    }
    for suffix in ["today", "lifetime"] {
        let (status, block, no_store) = send(
            router,
            request(
                Method::GET,
                &format!("/api/me/statistics/{suffix}"),
                Some(actor),
                None,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{suffix}/{block}");
        assert!(no_store);
        assert!(block["data"].get("trend").is_none());
        let (status, _, no_store) = send(
            router,
            request(
                Method::GET,
                &format!("/api/me/statistics/{suffix}?owner=1"),
                Some(actor),
                None,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(no_store);
    }
    for body in [
        json!({"timezone":"UTC"}),
        json!({"time":{"kind":"CUSTOM","start_date":"2024-01-01","end_date":"2024-02-01"}}),
        json!({"as_of_ms":anchor}),
    ] {
        let (status, _, no_store) = send(
            router,
            request(
                Method::POST,
                "/api/me/statistics/resolve",
                Some(actor),
                Some(body),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(no_store);
    }
    for (method, suffix) in [
        (Method::GET, "today"),
        (Method::GET, "lifetime"),
        (Method::POST, "resolve"),
        (Method::POST, "current"),
        (Method::POST, "previous"),
        (Method::POST, "models"),
    ] {
        let (status, _, no_store) = send(
            router,
            request(
                method,
                &format!("/api/me/statistics/{suffix}"),
                None,
                Some(input.clone()),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(no_store);
    }
    current
}
