use super::*;
use cyder_domain::operation_audit::{OperationActor, OperationKind, OperationReadScope};
use cyder_domain::user::UserIdentity;

async fn get(router: &Router, token: &str, path: &str) -> Value {
    let (status, body) = send(router, request(Method::GET, path, Some(token), None)).await;
    assert_eq!(status, StatusCode::OK, "{path}: {body}");
    body["data"].clone()
}
pub(super) async fn contract(
    router: &Router,
    state: &Arc<AppState>,
    url: &str,
    admin: &str,
    manager_id: i64,
    manager: &str,
    ordinary: &str,
) {
    let before = provider::records(url);
    let scope = OperationReadScope::from_verified_actor(
        OperationActor::from_verified_identity(
            UserIdentity::try_new(manager_id, "current_manager").unwrap(),
            UserRole::Manager,
        )
        .unwrap(),
    );
    let expected = before
        .iter()
        .filter(|(root, _)| {
            let kind: OperationKind = serde_json::from_value(root["kind"].clone()).unwrap();
            scope.allows(kind, root["actor"]["identity"]["user_id"].as_i64().unwrap())
        })
        .collect::<Vec<_>>();
    assert!(
        before.len() > 50 && expected.len() > 50,
        "exercise real default pagination"
    );
    let base = "/api/admin/operation-records";
    for path in [
        base,
        "/api/admin/operation-records/options",
        "/api/admin/operation-records/99999",
    ] {
        assert_eq!(
            send(router, request(Method::GET, path, Some(ordinary), None))
                .await
                .0,
            StatusCode::FORBIDDEN
        );
    }
    let page = get(router, admin, base).await;
    assert_eq!(page["total"].as_u64().unwrap() as usize, before.len());
    assert_eq!(page["items"].as_array().unwrap().len(), 50);
    let mut path = format!("{base}?limit=100");
    let mut seen = std::collections::BTreeSet::new();
    loop {
        let page = get(router, manager, &path).await;
        assert_eq!(page["total"].as_u64().unwrap() as usize, expected.len());
        for item in page["items"].as_array().unwrap() {
            assert!(seen.insert(item["id"].as_i64().unwrap()));
            let kind: OperationKind = serde_json::from_value(item["kind"].clone()).unwrap();
            assert!(scope.allows(kind, item["actor"]["identity"]["user_id"].as_i64().unwrap()));
            assert!(!item.to_string().contains("private-"));
            assert!(!item["stages"].as_array().unwrap().is_empty());
        }
        let Some(cursor) = page["next_cursor"].as_str() else {
            break;
        };
        path = format!("{base}?limit=100&cursor={cursor}");
    }
    assert_eq!(
        seen,
        expected
            .iter()
            .map(|(root, _)| root["id"].as_i64().unwrap())
            .collect()
    );
    let absent = send(
        router,
        request(Method::GET, &format!("{base}/99999"), Some(manager), None),
    )
    .await;
    assert_eq!(absent.0, StatusCode::NOT_FOUND);
    for (root, _) in &before {
        let id = root["id"].as_i64().unwrap();
        if seen.contains(&id) {
            continue;
        }
        let hidden = send(
            router,
            request(Method::GET, &format!("{base}/{id}"), Some(manager), None),
        )
        .await;
        assert_eq!(
            hidden, absent,
            "hidden known ID {id} has exactly the missing response"
        );
    }
    let wallet = before
        .iter()
        .find(|(root, _)| root["kind"] == "USER_WALLET_ADJUST" && root["revision"].is_number())
        .unwrap()
        .0
        .clone();
    let wallet_id = wallet["id"].as_i64().unwrap();
    let detail = get(router, admin, &format!("{base}/{wallet_id}")).await;
    assert_eq!(
        detail["record"]["summary"]["currency"],
        wallet["summary"]["currency"]
    );
    for field in ["requested_amount_picos", "amount_picos"] {
        assert_eq!(
            detail["record"]["summary"][field].as_str().unwrap(),
            wallet["summary"][field].as_i64().unwrap().to_string()
        );
    }
    for suffix in [
        "kind=USER_WALLET_ADJUST".to_string(),
        "kind=USER_CREATE".to_string(),
        "kind=NOTIFICATION_SETTINGS_UPDATE".to_string(),
        format!("parent_operation_id={wallet_id}"),
    ] {
        let page = get(router, manager, &format!("{base}?{suffix}")).await;
        assert_eq!(page["total"], 0);
        assert!(page["items"].as_array().unwrap().is_empty());
        let options = get(router, manager, &format!("{base}/options?{suffix}")).await;
        for field in ["actors", "targets", "kinds", "phases", "results"] {
            assert!(options[field].as_array().unwrap().is_empty());
        }
    }
    let admin_options = get(
        router,
        admin,
        &format!("{base}/options?kind=USER_WALLET_ADJUST"),
    )
    .await;
    let target = admin_options["targets"][0]["value"].as_str().unwrap();
    assert_eq!(
        get(router, manager, &format!("{base}?target={target}")).await["total"],
        0
    );
    let options = get(router, manager, &format!("{base}/options")).await;
    let expected_actors = expected
        .iter()
        .map(|(root, _)| root["actor"]["identity"]["user_id"].as_i64().unwrap())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        options["actors"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["user_id"].as_i64().unwrap())
            .collect::<std::collections::BTreeSet<_>>(),
        expected_actors
    );
    for kind in options["kinds"].as_array().unwrap() {
        let kind: OperationKind = serde_json::from_value(kind.clone()).unwrap();
        assert!(scope.allows(kind, manager_id));
    }
    // A request link added in the terminal stage is filterable without widening
    // the allowed operation categories to a governance record.
    let diagnostic = get(router, manager, &format!("{base}?kind=DIAGNOSTIC_EXECUTE")).await;
    let diagnostic_id = diagnostic["items"][0]["id"].as_i64().unwrap();
    let diagnostic = get(router, manager, &format!("{base}/{diagnostic_id}")).await;
    let request_id = diagnostic["record"]["stages"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|s| s["request_id"].as_str())
        .unwrap();
    assert!(
        get(router, manager, &format!("{base}?request_id={request_id}")).await["total"]
            .as_u64()
            .unwrap()
            > 0
    );
    for invalid in [
        "limit=101",
        "limit=0",
        "actor_user_id=-1",
        "from_ms=2&to_ms=1",
        "cursor=broken",
        "request_id=bad",
        "kind=ARBITRARY",
        "actor_role=admin",
        "target=secret",
    ] {
        assert_eq!(
            send(
                router,
                request(
                    Method::GET,
                    &format!("{base}?{invalid}"),
                    Some(manager),
                    None
                )
            )
            .await
            .0,
            StatusCode::BAD_REQUEST,
            "{invalid}"
        );
    }
    for method in [Method::POST, Method::PUT, Method::DELETE] {
        assert_eq!(
            send(router, request(method, base, Some(admin), None))
                .await
                .0,
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(
        provider::records(url),
        before,
        "read/invalid/excluded method paths create no audit commands"
    );
    state.take_operation_actors_for_test();
}
