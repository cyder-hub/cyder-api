use super::*;
use cyder_database::{
    credit_replenishment::v2::{PlanRepositoryV2, PlanSaveV2},
    user::{UserWalletAdjustmentInput, UserWalletRepository},
};
use cyder_domain::credit::{CreditAdjustmentOperation, v2::CreditPlanInputV2};
use cyder_domain::enums::{CreditReplenishmentInterval, CreditReplenishmentMode};

pub(super) async fn verify(
    router: &Router,
    database: &DatabaseRuntime,
    admin: &str,
    manager: &str,
    user: &str,
    user_id: i64,
) {
    for access in [admin, manager, user] {
        for path in [
            "/api/me/credit-account",
            "/api/me/credit-account/transactions",
            "/api/me/credit-account/cycles",
        ] {
            let (status, value, no_store) =
                send(router, request(Method::GET, path, Some(access), None)).await;
            assert_eq!(status, StatusCode::OK, "{value}");
            assert!(no_store);
            for field in [
                "reason",
                "remark",
                "operator",
                "manager_operation_id",
                "user_id",
                "api_key_id",
                "credit_account_id",
                "balance_after",
                "credential_epoch",
                "revision",
            ] {
                assert!(
                    !value.to_string().contains(&format!("\"{field}\"")),
                    "{field}: {value}"
                );
            }
            assert_eq!(
                send(
                    router,
                    request(Method::POST, path, Some(access), Some(json!({})))
                )
                .await
                .0,
                StatusCode::METHOD_NOT_ALLOWED
            );
        }
    }
    let adjust = |operation, amount| UserWalletAdjustmentInput {
        user_id,
        operation_id: uuid::Uuid::new_v4(),
        operation,
        amount: ManagerAmountMicros::try_new(amount).unwrap(),
        reason: "SECRET_PERSONAL_CREDIT_ADMIN_REASON".into(),
        created_at: chrono::Utc::now().timestamp_millis(),
    };
    UserWalletRepository::adjust(database, adjust(CreditAdjustmentOperation::Add, 50))
        .await
        .unwrap();
    let debit =
        UserWalletRepository::adjust(database, adjust(CreditAdjustmentOperation::Deduct, 1000))
            .await
            .unwrap();
    let (status, summary, _) = send(
        router,
        request(Method::GET, "/api/me/credit-account", Some(user), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{summary}");
    assert_eq!(
        summary["data"]["balance_picos"],
        debit.receipt.resulting_available_amount_picos().to_string()
    );
    assert!(
        summary["data"]["balance_picos"]
            .as_str()
            .unwrap()
            .starts_with('-')
    );
    assert_eq!(summary["data"]["currency"], "USD");
    assert!(summary["data"]["plan"].is_null());
    let (status, first, _) = send(
        router,
        request(
            Method::GET,
            "/api/me/credit-account/transactions?limit=2",
            Some(user),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["data"]["limit"], 2);
    assert_eq!(first["data"]["items"][0]["kind"], "MANUAL_DEDUCT");
    assert!(
        first["data"]["items"][0]["amount_picos"]
            .as_str()
            .unwrap()
            .starts_with('-')
    );
    assert!(!first.to_string().contains("SECRET_PERSONAL"));
    let cursor = first["data"]["next_cursor"].as_str().unwrap();
    let mut seen = first["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap().to_owned())
        .collect::<std::collections::HashSet<_>>();
    UserWalletRepository::adjust(database, adjust(CreditAdjustmentOperation::Add, 1))
        .await
        .unwrap();
    let (status, next, _) = send(
        router,
        request(
            Method::GET,
            &format!("/api/me/credit-account/transactions?limit=2&cursor={cursor}"),
            Some(user),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{next}");
    assert_eq!(next["data"]["as_of_ms"], first["data"]["as_of_ms"]);
    for row in next["data"]["items"].as_array().unwrap() {
        assert!(seen.insert(row["id"].as_str().unwrap().to_owned()));
    }
    let (_, other, _) = send(
        router,
        request(
            Method::GET,
            &format!("/api/me/credit-account/transactions?cursor={cursor}"),
            Some(manager),
            None,
        ),
    )
    .await;
    for row in other["data"]["items"].as_array().unwrap() {
        assert!(!seen.contains(row["id"].as_str().unwrap()));
    }
    let account = cyder_database::user::UserRepository::get(database, user_id)
        .await
        .unwrap();
    let plan = PlanRepositoryV2::save(
        database,
        PlanSaveV2 {
            user_id,
            expected_revision: None,
            initial_enabled: Some(true),
            now: chrono::Utc::now()
                .timestamp_millis()
                .max(account.wallet.updated_at()),
            rules: CreditPlanInputV2 {
                mode: CreditReplenishmentMode::TopUpTo,
                interval: CreditReplenishmentInterval::Weekly,
                grant_amount_micros: None,
                cap_amount_micros: None,
                target_amount_micros: Some(100),
            }
            .validate(chrono_tz::Asia::Shanghai)
            .unwrap(),
        },
    )
    .await
    .unwrap();
    let (_, summary, _) = send(
        router,
        request(Method::GET, "/api/me/credit-account", Some(user), None),
    )
    .await;
    assert_eq!(summary["data"]["plan"]["mode"], "TOP_UP_TO");
    assert_eq!(summary["data"]["plan"]["timezone"], "Asia/Shanghai");
    assert_eq!(
        summary["data"]["plan"]["next_scheduled_at"],
        plan.snapshot.plan.next_scheduled_at().unwrap()
    );
    assert!(summary["data"]["plan"]["cap_amount_picos"].is_null());
    assert!(summary["data"].get("balance").is_none());
    assert!(summary["data"]["plan"].get("amount").is_none());
    let (status, cycles, no_store) = send(
        router,
        request(
            Method::GET,
            "/api/me/credit-account/cycles?limit=1",
            Some(user),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{cycles}");
    assert!(no_store);
    let row = &cycles["data"]["items"][0];
    assert_eq!(row["id"], plan.cycle.as_ref().unwrap().id().to_string());
    assert_eq!(
        row["plan_version_id"],
        plan.snapshot.version.id().to_string()
    );
    assert_eq!(
        row["balance_before_picos"],
        account.wallet.amounts().available().to_string()
    );
    assert_eq!(row["amount_picos"], plan.granted_amount_picos.to_string());
    assert_eq!(row["timezone"], "Asia/Shanghai");
    assert_eq!(row["execution_reason"], "PLAN_ENABLED");
    let (_, foreign, _) = send(
        router,
        request(
            Method::GET,
            "/api/me/credit-account/cycles",
            Some(manager),
            None,
        ),
    )
    .await;
    assert!(foreign["data"]["items"].as_array().unwrap().is_empty());
    for path in [
        "/api/me/credit-account?owner=1",
        "/api/me/credit-account?user_id=1",
        "/api/me/credit-account/transactions?credit_account_id=1",
        "/api/me/credit-account/transactions?limit=101",
        "/api/me/credit-account/transactions?limit=0",
        "/api/me/credit-account/transactions?cursor=v1:1:2:3",
        "/api/me/credit-account/transactions?cursor=v1:1:0:0",
        "/api/me/credit-account/transactions?cursor=bad",
        "/api/me/credit-account/cycles?user_id=1",
        "/api/me/credit-account/cycles?limit=0",
        "/api/me/credit-account/cycles?cursor=v1:1:0:1",
        "/api/me/credit-account/transactions?cursor=c1:1:0:1",
    ] {
        assert_eq!(
            send(router, request(Method::GET, path, Some(user), None))
                .await
                .0,
            StatusCode::BAD_REQUEST,
            "{path}"
        );
    }
    assert_eq!(
        send(
            router,
            request(Method::GET, "/api/me/credit-account", None, None)
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
}
