use super::*;
use cyder_database::operation_audit::OperationRecordRepository;
use cyder_domain::operation_audit::records::*;
use diesel::{Connection, QueryableByName, RunQueryDsl};

async fn get(router: &Router, token: &str, path: &str) -> Value {
    let (status, body) = send(router, request(Method::GET, path, Some(token), None)).await;
    assert_eq!(status, StatusCode::OK, "{path}: {body}");
    body["data"].clone()
}
#[derive(QueryableByName)]
struct Receipt {
    #[diesel(sql_type=diesel::sql_types::Text)]
    operation_id: String,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    user_id: i64,
    #[diesel(sql_type=diesel::sql_types::Nullable<diesel::sql_types::BigInt>)]
    transaction_id: Option<i64>,
}
pub(super) async fn contract(
    router: &Router,
    state: &Arc<AppState>,
    database: &Arc<DatabaseRuntime>,
    url: &str,
    admin_id: i64,
    admin: &str,
    manager_id: i64,
    manager: &str,
    ordinary: &str,
) {
    provider::assert_no_logs(url);
    let mut connection = diesel::SqliteConnection::establish(url).unwrap();
    diesel::sql_query("DROP TRIGGER operation_http_log_fault")
        .execute(&mut connection)
        .unwrap();
    // Typed historical fixtures exercise pagination independently of the later
    // selected production record-content tasks. No retired actor/phase rows exist.
    let mut expected = std::collections::BTreeSet::new();
    for id in 1_000_000..1_000_105 {
        let record = RecordContext {
            id: EntityId::new(id).unwrap(),
            occurred_at: 100,
            actor_user_id: EntityId::new(manager_id).unwrap(),
            operation_kind: OperationKind::ProviderUpdate,
            target: RecordTarget {
                kind: TargetKind::Provider,
                id: Some(EntityId::new(id).unwrap()),
            },
        }
        .finish(SingleOutcome::Applied {
            changes: Changes {
                fields: vec![FieldChange::Name(ValueChange {
                    before: Some("Before".into()),
                    after: Some("After".into()),
                })],
                ..Default::default()
            },
            post_commit_failure: None,
        })
        .unwrap()
        .unwrap();
        OperationRecordRepository::insert(database, record)
            .await
            .unwrap();
        expected.insert(id.to_string());
    }
    let receipt=diesel::sql_query("SELECT r.operation_id,r.user_id,(SELECT t.id FROM credit_transaction t WHERE t.adjustment_operation_id=r.operation_id LIMIT 1) AS transaction_id FROM credit_adjustment_receipt r ORDER BY r.created_at,r.operation_id LIMIT 1").get_result::<Receipt>(&mut connection).unwrap();
    let financial = RecordContext {
        id: EntityId::new(1_000_200).unwrap(),
        occurred_at: 101,
        actor_user_id: EntityId::new(admin_id).unwrap(),
        operation_kind: OperationKind::UserWalletAdjust,
        target: RecordTarget {
            kind: TargetKind::UserWallet,
            id: Some(EntityId::new(receipt.user_id).unwrap()),
        },
    }
    .finish(SingleOutcome::Applied {
        changes: Changes {
            financial: vec![FinancialReference::WalletAdjustment {
                adjustment_receipt_id: uuid::Uuid::parse_str(&receipt.operation_id).unwrap(),
                transaction_id: receipt.transaction_id.map(|id| EntityId::new(id).unwrap()),
            }],
            ..Default::default()
        },
        post_commit_failure: None,
    })
    .unwrap()
    .unwrap();
    let expected_financial = serde_json::to_value(&financial.input().detail_json).unwrap();
    OperationRecordRepository::insert(database, financial)
        .await
        .unwrap();
    diesel::sql_query("CREATE TRIGGER operation_http_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'synthetic log storage failure'); END").execute(&mut connection).unwrap();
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
    let all = get(router, admin, base).await;
    assert_eq!(all["total"], 106);
    assert_eq!(all["items"].as_array().unwrap().len(), 50);
    let mut path = format!("{base}?limit=100");
    let mut seen = std::collections::BTreeSet::new();
    loop {
        let page = get(router, manager, &path).await;
        assert_eq!(page["total"], 105);
        for item in page["items"].as_array().unwrap() {
            assert!(seen.insert(item["id"].as_str().unwrap().to_owned()));
            assert_eq!(item["operation_kind"], "PROVIDER_UPDATE");
            assert_eq!(item["actor_user_id"], manager_id.to_string());
            assert!(
                item.get("stages").is_none()
                    && item.get("parent_operation_id").is_none()
                    && item.get("actor_role").is_none()
            );
        }
        let Some(cursor) = page["next_cursor"].as_str() else {
            break;
        };
        path = format!("{base}?limit=100&cursor={cursor}");
    }
    assert_eq!(seen, expected);
    let absent = send(
        router,
        request(Method::GET, &format!("{base}/99999"), Some(manager), None),
    )
    .await;
    assert_eq!(absent.0, StatusCode::NOT_FOUND);
    assert_eq!(
        send(
            router,
            request(Method::GET, &format!("{base}/1000200"), Some(manager), None)
        )
        .await,
        absent
    );
    let detail = get(router, admin, &format!("{base}/1000200")).await;
    assert_eq!(
        detail["record"]["detail_json"], expected_financial,
        "detail retains exact financial reference, without copied amounts"
    );
    for kind in ["USER_WALLET_ADJUST", "USER_CREATE", "USER_TOTP_CLEAR"] {
        let page = get(router, manager, &format!("{base}?kind={kind}")).await;
        assert_eq!(page["total"], 0);
        assert!(page["items"].as_array().unwrap().is_empty());
        let options = get(router, manager, &format!("{base}/options?kind={kind}")).await;
        for field in ["actors", "targets", "kinds", "results"] {
            assert!(options[field].as_array().unwrap().is_empty());
        }
    }
    let options = get(
        router,
        admin,
        &format!("{base}/options?kind=USER_WALLET_ADJUST"),
    )
    .await;
    let target = options["targets"][0]["value"].as_str().unwrap();
    assert_eq!(
        get(router, manager, &format!("{base}?target={target}")).await["total"],
        0
    );
    let options = get(router, manager, &format!("{base}/options")).await;
    assert!(options.get("phases").is_none());
    assert_eq!(options["kinds"], json!(["PROVIDER_UPDATE"]));
    for invalid in [
        "limit=101",
        "limit=0",
        "actor_user_id=-1",
        "from_ms=2&to_ms=1",
        "cursor=broken",
        "kind=ARBITRARY",
        "actor_role=admin",
        "target=secret",
        "phase=STARTED",
        "parent_operation_id=1000200",
        "request_id=7ff03923-1d4d-46df-9b84-70d3e5a4aaf8",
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
    assert_eq!(provider::count(url, "operation_audit", "1=1"), 106);
    state.take_operation_actors_for_test();
}
