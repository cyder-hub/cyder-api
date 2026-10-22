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
    // The diagnostic is already committed. Statistics coalesces reads at a
    // second-aligned, exclusive cutoff, so wait only until that saved timestamp
    // belongs to the range before comparing the response with the SQL oracle.
    #[derive(diesel::QueryableByName)]
    struct SavedClock {
        #[diesel(sql_type = BigInt)]
        received_at: i64,
    }
    let mut connection = diesel::SqliteConnection::establish(db).unwrap();
    let saved = diesel::sql_query(
        "SELECT received_at FROM request_record WHERE user_id=$1 ORDER BY received_at DESC LIMIT 1",
    )
    .bind::<BigInt, _>(user_id)
    .get_result::<SavedClock>(&mut connection)
    .unwrap();
    let cutoff = (saved.received_at / 1000 + 1) * 1000;
    let remaining_ms = (cutoff - chrono::Utc::now().timestamp_millis()).max(0);
    if remaining_ms > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(remaining_ms as u64)).await;
    }
    for actor in [admin, manager, user] {
        let (status, view, no_store) = send(
            router,
            request(
                Method::POST,
                "/api/me/statistics/usage",
                Some(actor),
                Some(json!({"preset":"LAST_SEVEN_DAYS"})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{view}");
        assert!(no_store);
        assert!(view["data"]["trend"].as_array().unwrap().len() <= 1000);
        for field in ["physical", "logical"] {
            assert!(view["data"][field]["items"].as_array().unwrap().len() <= 100);
        }
        for forbidden in [
            "credential_epoch",
            "cursor_request_record_id",
            "upper_received_at",
            "SECRET_UPSTREAM",
            "actual_upstream_url",
            "rating_context",
            "cost_fact",
            "valuation",
        ] {
            assert!(!view.to_string().contains(forbidden), "{forbidden}/{view}");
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
        assert_eq!(context["data"]["presets"].as_array().unwrap().len(), 6);
    }
    let (_, view, _) = send(
        router,
        request(
            Method::POST,
            "/api/me/statistics/usage",
            Some(user),
            Some(json!({"preset":"LAST_SEVEN_DAYS"})),
        ),
    )
    .await;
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
    let expected=diesel::sql_query("SELECT COUNT(*) AS count FROM request_record WHERE user_id=$1 AND received_at>=$2 AND received_at<$3").bind::<BigInt,_>(user_id).bind::<BigInt,_>(from).bind::<BigInt,_>(to).get_result::<Count>(&mut connection).unwrap().count;
    assert!(expected > 0);
    assert_eq!(
        view["data"]["totals"]["requests"]["total"],
        expected.to_string()
    );
    let owned=diesel::sql_query("SELECT CAST(api_key_id AS TEXT) AS id FROM request_record WHERE user_id=$1 ORDER BY received_at DESC LIMIT 1").bind::<BigInt,_>(user_id).get_result::<Id>(&mut connection).unwrap().id;
    let (status,filtered,_)=send(router,request(Method::POST,"/api/me/statistics/usage",Some(user),Some(json!({"preset":"LAST_SEVEN_DAYS","filters":{"api_key_id":owned,"operation":"CONVERSATION"},"physical_page":{"limit":1}})))).await;
    assert_eq!(status, StatusCode::OK, "{filtered}");
    assert_eq!(
        filtered["data"]["totals"]["requests"]["total"],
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
        filtered["data"]["totals"]["requests"]["total"]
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
            "/api/me/statistics/usage",
            Some(manager),
            Some(json!({"preset":"LAST_SEVEN_DAYS","filters":{"api_key_id":owned}})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{empty}");
    assert_eq!(empty["data"]["totals"]["requests"]["total"], "0");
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
                "/api/me/statistics/usage",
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
                "/api/me/statistics/usage?owner=1",
                Some(user),
                Some(json!({}))
            )
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    for (method, path, body) in [
        (Method::POST, "/api/me/statistics/usage", Some(json!({}))),
        (Method::GET, "/api/me/statistics/context", None),
    ] {
        let (status, _, no_store) = send(router, request(method, path, None, body)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(no_store);
    }
}
