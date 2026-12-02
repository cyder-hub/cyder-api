use super::*;
use cyder_domain::{
    cost::{
        pricing_schedule::{BaseDayKind, BaseRule, MinuteInterval, PricingSchedulePayload},
        rate_card::PricingPayload,
    },
    model::BillingScene,
    user::UserOperation,
};
use diesel::{QueryableByName, sql_types::Text};
use model::audit_tests::{actor, current_database};
use pricing_schedule::CreatePricingScheduleInput;
use rate_card::CreateRateCardInput;

#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type = Text)]
    phase: String,
}
fn rate_pricing() -> PricingPayload {
    serde_json::from_value(serde_json::json!({"standard":{"tier_mode":"NONE",
        "base":{"min_basis_quantity":0,"items":[{"selector":{"kind":"REQUEST_COUNT"},"unit_price":{"mode":"FLAT","amount_picos":1},"charge_trigger":"UPSTREAM_DISPATCHED"}]},"tiers":[]},"scheduled":null})).unwrap()
}
#[tokio::test]
async fn cancelled_rate_card_command_finishes_owned_commit_when_logging_fails() {
    use cyder_database::catalog::rate_card::RateCardPricingRepository as Repo;
    let db = current_database("rate-publication-owner.sqlite").await;
    db.execute_batch("CREATE TRIGGER rate_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT, 'synthetic log failure'); END;").await.unwrap();
    let catalog = Arc::new(crate::service::catalog::CatalogService::new(db.runtime(), true).await);
    let runner = Arc::new(mutation::AdminMutationRunner::new(Arc::clone(&catalog)));
    let service = rate_card::RateCardAdminService::new(runner);
    let current_actor = actor(UserOperation::PricingManagement);
    let initial_generation = catalog.pricing_generation();
    let held = catalog.begin_pricing_write().await;
    let at = chrono::Utc::now().timestamp_millis() + 600_000;
    let input = CreateRateCardInput {
        name: "Owned rate".into(),
        description: None,
        scene: BillingScene::Conversation,
        currency_code: "USD".into(),
        effective_from: at,
        pricing: rate_pricing(),
        schedule_id: None,
    };
    let mut request = Box::pin(service.create_audited(&current_actor, input));
    std::future::poll_fn(|cx| {
        assert!(std::future::Future::poll(request.as_mut(), cx).is_pending());
        std::task::Poll::Ready(())
    })
    .await;
    drop(request);
    assert!(Repo::list(&db.runtime(), at).await.unwrap().is_empty());
    drop(held);
    let id = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let cards = Repo::list(&db.runtime(), at).await.unwrap();
            if let [card] = cards.as_slice() {
                if catalog.pricing_generation() == initial_generation + 4 {
                    return card.root.id;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let saved = service.get(id).await.unwrap();
    assert_eq!(saved.revision, 0);
    assert_eq!(saved.versions.len(), 1);
    let mut conn =
        cyder_database::test_support::SqliteFixtureConnection::connect(db.database_url()).unwrap();
    assert_eq!(
        conn.load::<Row>("SELECT CAST(COUNT(*) AS TEXT) AS phase FROM operation_audit")
            .unwrap()[0]
            .phase,
        "0"
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn rate_and_adjustment_writes_require_the_current_grant_without_logging() {
    use rate_card::{
        CreatePricingAdjustmentInput, CreateRateCardVersionInput, RateCardAdminError as Error,
    };
    let db = current_database("pricing-grants.sqlite").await;
    db.execute_batch("CREATE TRIGGER rate_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT, 'synthetic log failure'); END;").await.unwrap();
    let catalog = Arc::new(crate::service::catalog::CatalogService::new(db.runtime(), true).await);
    let service = rate_card::RateCardAdminService::new(Arc::new(
        mutation::AdminMutationRunner::new(Arc::clone(&catalog)),
    ));
    let wrong = actor(UserOperation::ProviderManagement);
    let permitted = actor(UserOperation::PricingManagement);
    let at = chrono::Utc::now().timestamp_millis() + 600_000;
    let input = CreateRateCardInput {
        name: "Permitted rate".into(),
        description: None,
        scene: BillingScene::Conversation,
        currency_code: "USD".into(),
        effective_from: at,
        pricing: rate_pricing(),
        schedule_id: None,
    };
    let generation = catalog.pricing_generation();
    assert!(matches!(
        service.create_audited(&wrong, input.clone()).await,
        Err(Error::PermissionDenied)
    ));
    assert!(matches!(
        service
            .create_version_audited(
                &wrong,
                -1,
                CreateRateCardVersionInput {
                    expected_revision: -1,
                    effective_from: -1,
                    schedule_id: None,
                    pricing: rate_pricing()
                }
            )
            .await,
        Err(Error::PermissionDenied)
    ));
    assert!(matches!(
        service
            .cancel_version_audited(&wrong, -1, -1, -1, "".into())
            .await,
        Err(Error::PermissionDenied)
    ));
    assert!(matches!(
        service
            .create_adjustment_audited(
                &wrong,
                CreatePricingAdjustmentInput {
                    model_id: -1,
                    name: "".into(),
                    description: None,
                    factor_permille: -1,
                    starts_at: -1,
                    ends_at: -1
                }
            )
            .await,
        Err(Error::PermissionDenied)
    ));
    assert!(matches!(
        service.stop_adjustment_audited(&wrong, -1).await,
        Err(Error::PermissionDenied)
    ));
    assert!(matches!(
        service.delete_adjustment_audited(&wrong, -1).await,
        Err(Error::PermissionDenied)
    ));
    assert_eq!(catalog.pricing_generation(), generation);
    assert!(service.list().await.unwrap().is_empty());
    let created = service.create_audited(&permitted, input).await.unwrap();
    let cancelled = service
        .cancel_version_audited(
            &permitted,
            created.id,
            created.versions[0].id,
            0,
            "Replacement".into(),
        )
        .await
        .unwrap();
    assert_eq!(cancelled.revision, 1);
    let published = service
        .create_version_audited(
            &permitted,
            created.id,
            CreateRateCardVersionInput {
                expected_revision: 1,
                effective_from: at + 1000,
                schedule_id: None,
                pricing: rate_pricing(),
            },
        )
        .await
        .unwrap();
    assert_eq!(published.revision, 2);
    assert_eq!(published.versions[0].pricing, created.versions[0].pricing);
    assert_eq!(
        published.versions[0].cancelled_at,
        cancelled.versions[0].cancelled_at
    );
    assert_eq!(service.get(created.id).await.unwrap().revision, 2);
    let mut conn =
        cyder_database::test_support::SqliteFixtureConnection::connect(db.database_url()).unwrap();
    assert_eq!(
        conn.load::<Row>("SELECT CAST(COUNT(*) AS TEXT) AS phase FROM operation_audit")
            .unwrap()[0]
            .phase,
        "0"
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn cancelled_pricing_schedule_command_finishes_owned_publication_when_logging_fails() {
    use cyder_database::pricing_schedule::PricingScheduleRepository;
    let db = current_database("schedule-publication-owner.sqlite").await;
    db.execute_batch("CREATE TRIGGER schedule_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT, 'synthetic log failure'); END;").await.unwrap();
    let catalog = Arc::new(crate::service::catalog::CatalogService::new(db.runtime(), true).await);
    let runner = Arc::new(mutation::AdminMutationRunner::new(Arc::clone(&catalog)));
    let service = pricing_schedule::PricingScheduleAdminService::new(runner);
    let current_actor = actor(UserOperation::PricingManagement);
    let initial_generation = catalog.pricing_generation();
    let held = catalog.begin_pricing_write().await;
    let at = chrono::Utc::now().timestamp_millis() + 600_000;
    let input = CreatePricingScheduleInput {
        name: "Owned calendar".into(),
        description: None,
        effective_from: at,
        payload: PricingSchedulePayload {
            timezone: "UTC".into(),
            rules: vec![BaseRule {
                rule_key: "every".into(),
                name: "Every day".into(),
                day_kind: BaseDayKind::EveryDay,
                intervals: vec![MinuteInterval {
                    start_minute: 0,
                    end_minute: 1440,
                }],
            }],
            include_dates: vec![],
            exclude_dates: vec![],
        },
    };
    // The first poll transfers work to the owned task while publication is fenced.
    let mut request = Box::pin(service.create_audited(&current_actor, input));
    std::future::poll_fn(|cx| {
        assert!(std::future::Future::poll(request.as_mut(), cx).is_pending());
        std::task::Poll::Ready(())
    })
    .await;
    drop(request);
    assert!(
        PricingScheduleRepository::list(&db.runtime(), at)
            .await
            .unwrap()
            .is_empty()
    );
    drop(held);
    let id = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let schedules = PricingScheduleRepository::list(&db.runtime(), at)
                .await
                .unwrap();
            if let [schedule] = schedules.as_slice() {
                if catalog.pricing_generation() == initial_generation + 4 {
                    return schedule.root.id;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let saved = service.get(id).await.unwrap();
    assert_eq!(saved.revision, 0);
    assert_eq!(saved.versions.len(), 1);
    let (timeline, _) = catalog.get_pricing_schedule_timeline(id, at).await.unwrap();
    assert_eq!(timeline.root.revision, saved.revision);
    assert_eq!(timeline.versions[0].id, saved.versions[0].id);
    let mut conn =
        cyder_database::test_support::SqliteFixtureConnection::connect(db.database_url()).unwrap();
    let rows = conn
        .load::<Row>("SELECT CAST(COUNT(*) AS TEXT) AS phase FROM operation_audit")
        .unwrap();
    assert_eq!(rows[0].phase, "0");
    db.runtime().close_and_drain().await;
}
