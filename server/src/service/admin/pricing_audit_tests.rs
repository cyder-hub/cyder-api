use super::*;
use cyder_domain::{
    cost::{
        pricing_schedule::{BaseDayKindV1, BaseRuleV1, MinuteIntervalV1, PricingSchedulePayloadV1},
        rate_card::v3::PricingPayloadV3,
    },
    model::BillingScene,
    user::UserOperation,
};
use diesel::{QueryableByName, sql_types::Text};
use model::audit_tests::{actor, current_database};
use pricing_schedule::CreatePricingScheduleInput;
use rate_card::CreateRateCardV3Input;

#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type = Text)]
    phase: String,
}
fn phases(url: &str) -> Vec<String> {
    let mut conn = cyder_database::test_support::SqliteFixtureConnection::connect(url).unwrap();
    conn.load::<Row>("SELECT phase FROM operation_audit_stage ORDER BY operation_id,sequence")
        .unwrap()
        .into_iter()
        .map(|value| value.phase)
        .collect()
}
async fn contract(is_schedule: bool) {
    let db = current_database(if is_schedule {
        "schedule-audit-owner.sqlite"
    } else {
        "rate-audit-owner.sqlite"
    })
    .await;
    let catalog = Arc::new(crate::service::catalog::CatalogService::new(db.runtime(), true).await);
    let runner = Arc::new(mutation::AdminMutationRunner::new(Arc::clone(&catalog)));
    let current_actor = actor(UserOperation::PricingManagement);
    let signal_actor = current_actor.clone();
    let held = catalog.begin_pricing_write().await;
    let now = chrono::Utc::now().timestamp_millis() + 600_000;
    let task = tokio::spawn(async move {
        if is_schedule {
            pricing_schedule::PricingScheduleAdminService::new(runner)
                .create_audited(
                    &current_actor,
                    CreatePricingScheduleInput {
                        name_key: "saved-schedule".into(),
                        name: "Private schedule".into(),
                        description: None,
                        effective_from: now,
                        payload: PricingSchedulePayloadV1 {
                            timezone: "UTC".into(),
                            rules: vec![BaseRuleV1 {
                                rule_key: "every".into(),
                                name: "Private rule".into(),
                                day_kind: BaseDayKindV1::EveryDay,
                                intervals: vec![MinuteIntervalV1 {
                                    start_minute: 0,
                                    end_minute: 1440,
                                }],
                            }],
                            include_dates: vec![],
                            exclude_dates: vec![],
                        },
                    },
                )
                .await
                .map(|value| value.id)
                .map_err(|error| error.to_string())
        } else {
            let pricing: PricingPayloadV3 = serde_json::from_value(serde_json::json!({"standard":{"tier_basis":null,
                "base":{"min_basis_quantity":0,"items":[{"selector":{"kind":"REQUEST_COUNT"},"unit_price":{"mode":"FLAT","amount_picos":1,"pricing_quantity":1},"charge_trigger":"UPSTREAM_DISPATCHED"}]},"tiers":[]},"scheduled":null})).unwrap();
            rate_card::RateCardAdminService::new(runner)
                .create_v3_audited(
                    &current_actor,
                    CreateRateCardV3Input {
                        name: "Private rate".into(),
                        description: None,
                        scene: BillingScene::Conversation,
                        currency_code: "USD".into(),
                        effective_from: now,
                        pricing,
                    },
                )
                .await
                .map(|value| value.id)
                .map_err(|error| error.to_string())
        }
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !signal_actor.command_started() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert!(phases(db.database_url()).is_empty());
    drop(held);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while phases(db.database_url()).last().map(String::as_str) != Some("RUNTIME_SYNCHRONIZED") {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        phases(db.database_url()),
        ["COMMITTED", "RUNTIME_SYNCHRONIZED"]
    );
    if is_schedule {
        assert_eq!(
            cyder_database::pricing_schedule::PricingScheduleRepository::list(&db.runtime(), now)
                .await
                .unwrap()
                .len(),
            1
        );
    } else {
        assert_eq!(
            cyder_database::catalog_v2::CatalogV2Repository::list_rate_cards_mixed(
                &db.runtime(),
                now
            )
            .await
            .unwrap()
            .len(),
            1
        );
    }
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn cancelled_rate_card_command_finishes_its_owned_commit_and_audit() {
    contract(false).await;
}
#[tokio::test]
async fn cancelled_pricing_schedule_command_finishes_its_owned_publication_and_audit() {
    contract(true).await;
}
