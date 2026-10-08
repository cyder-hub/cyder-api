//! Historical Key filtering uses the retained request root and the ordinary
//! OperationsRead guard, with no access to Key management configuration.
use super::*;
use diesel::{
    RunQueryDsl,
    sql_types::{BigInt, Text},
};

#[derive(diesel::QueryableByName)]
struct HistoricalRequest {
    #[diesel(sql_type = Text)]
    request_id: String,
    #[diesel(sql_type = BigInt)]
    key_id: i64,
    #[diesel(sql_type = BigInt)]
    user_id: i64,
    #[diesel(sql_type = Text)]
    key_name: String,
}

pub(super) async fn verify(router: &Router, db: &str, admin: &str, manager: &str, user: &str) {
    let mut connection = diesel::SqliteConnection::establish(db).unwrap();
    let rows = diesel::sql_query("SELECT r.request_id, r.api_key_id AS key_id, r.user_id, kv.name AS key_name FROM request_record r JOIN api_key_version kv ON kv.id=r.api_key_version_id AND kv.api_key_id=r.api_key_id ORDER BY r.received_at,r.record_id")
        .load::<HistoricalRequest>(&mut connection).unwrap();
    assert!(
        !rows.is_empty(),
        "the real diagnostic has persisted evidence"
    );
    drop(connection);
    let first = &rows[0];
    let expected = rows
        .iter()
        .filter(|r| r.key_id == first.key_id)
        .map(|r| r.request_id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let path = format!(
        "/api/admin/request-records?api_key_id={}&page=1&page_size=100",
        first.key_id
    );
    let before = business_snapshot(db);
    let mut views = Vec::new();
    for actor in [admin, manager] {
        let (status, result, no_store) =
            send(router, request(Method::GET, &path, Some(actor), None)).await;
        assert_eq!(status, StatusCode::OK, "{result}");
        assert!(no_store);
        assert_eq!(
            result["data"]["total"].as_u64().unwrap() as usize,
            expected.len()
        );
        let observed = result["data"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                assert_eq!(r["api_key_id"], first.key_id);
                let frozen = rows
                    .iter()
                    .find(|x| x.request_id == r["request_id"].as_str().unwrap())
                    .unwrap();
                assert_eq!(r["api_key_name"], frozen.key_name);
                r["request_id"].as_str().unwrap()
            })
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(observed, expected);
        views.push(result["data"]["items"].clone());
        let conjunction = format!("{path}&user_id={}", first.user_id);
        let (status, result, _) = send(
            router,
            request(Method::GET, &conjunction, Some(actor), None),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{result}");
        assert_eq!(
            result["data"]["total"].as_u64().unwrap() as usize,
            rows.iter()
                .filter(|r| r.key_id == first.key_id && r.user_id == first.user_id)
                .count()
        );
        let (status, empty, _) = send(
            router,
            request(
                Method::GET,
                "/api/admin/request-records?api_key_id=9223372036854775807&page=1",
                Some(actor),
                None,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{empty}");
        assert_eq!(empty["data"]["total"], 0);
        for invalid in [
            "api_key_id=0&page=1",
            "api_key_id=-1&page=1",
            "api_key_id=01&page=1",
            "api_key_id=1e3&page=1",
            "api_key_id=9223372036854775808&page=1",
            "api_key_id=1&api_key_id=2&page=1",
            "api_key_id=1&limit=50",
        ] {
            let (status, body, _) = send(
                router,
                request(
                    Method::GET,
                    &format!("/api/admin/request-records?{invalid}"),
                    Some(actor),
                    None,
                ),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}: {body}");
        }
    }
    assert_eq!(
        views[0], views[1],
        "both management roles read the same historical shape"
    );
    assert_eq!(
        send(router, request(Method::GET, &path, Some(user), None))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(router, request(Method::GET, &path, None, None))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let config_path = format!("/api/admin/user/{}/keys", first.user_id);
    assert_eq!(
        send(
            router,
            request(Method::GET, &config_path, Some(manager), None)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        business_snapshot(db),
        before,
        "historical reads preserve source and financial facts"
    );
}
