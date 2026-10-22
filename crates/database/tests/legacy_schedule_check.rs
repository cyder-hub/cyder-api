#[path = "fixtures/periodic_pricing/mod.rs"]
mod fixture;

use cyder_database::{
    TestDatabase, catalog_v2::CatalogV2Repository, legacy_schedule_check::LegacyScheduleClass,
};
use cyder_domain::{
    cost::rate_card::{
        v2::{RateCardAggregateV2, ValidatedPricingPayloadV2},
        v3::{PricingPayloadV3, ValidatedPricingPayloadV3},
    },
    model::BillingScene,
};

fn old_periodic_card(
    id: i64,
    effective_from: i64,
    cancelled: bool,
    archived: bool,
) -> RateCardAggregateV2 {
    let mut card = fixture::retained_card();
    card.root.id = id;
    card.root.name_key = format!("legacy-{id}");
    card.root.name = format!("Legacy {id}");
    card.root.revision = 0;
    card.root.archived_at = archived.then(|| fixture::at("2026-09-22T00:00:00Z"));
    let mut version = card.versions[1].clone();
    version.id = id + 1;
    version.rate_card_id = id;
    version.version_no = 1;
    version.effective_from = effective_from;
    version.cancelled_at = cancelled.then(|| fixture::at("2026-09-22T00:00:00Z"));
    version.cancellation_reason = cancelled.then(|| "retained cancellation".into());
    card.versions = vec![version];
    card
}

#[tokio::test]
async fn retained_database_scan_covers_current_future_historical_cancelled_archived_and_binding() {
    let db = TestDatabase::new_sqlite_source16_default("legacy-schedule-scan.sqlite").await;
    fixture::seed(&db).await;
    let checked_at = fixture::at("2026-09-23T00:00:00Z");
    let runtime = db.runtime();
    let before =
        CatalogV2Repository::get_rate_card_mixed(&runtime, fixture::RATE_CARD_ID, checked_at)
            .await
            .unwrap();
    for card in [
        old_periodic_card(400, fixture::at("2026-10-10T00:00:00Z"), false, false),
        old_periodic_card(600, fixture::at("2026-10-10T00:00:00Z"), true, false),
        old_periodic_card(800, fixture::at("2026-09-01T00:00:00Z"), false, true),
    ] {
        CatalogV2Repository::insert_rate_card(&runtime, card, checked_at)
            .await
            .unwrap();
    }
    let past = fixture::at("2026-09-10T00:00:00Z");
    let mut historical = old_periodic_card(500, fixture::at("2026-09-01T00:00:00Z"), false, false);
    historical.root.updated_at = past;
    CatalogV2Repository::insert_rate_card(&runtime, historical, past)
        .await
        .unwrap();
    let current = CatalogV2Repository::get_rate_card_mixed(&runtime, 500, past)
        .await
        .unwrap();
    let old_standard = fixture::retained_card().versions[0].clone();
    let standard = ValidatedPricingPayloadV2::decode(
        BillingScene::Conversation,
        &old_standard.pricing_payload,
        old_standard.payload_hash,
    )
    .unwrap()
    .payload()
    .standard
    .clone()
    .unwrap();
    let v3 = ValidatedPricingPayloadV3::try_new(
        BillingScene::Conversation,
        PricingPayloadV3 {
            standard: Some(standard),
            scheduled: None,
        },
    )
    .unwrap();
    let plan = current
        .plan_v3_version(0, 502, fixture::at("2026-09-20T00:00:00Z"), v3, past)
        .unwrap();
    CatalogV2Repository::commit_rate_card_version_v3(
        &runtime,
        500,
        BillingScene::Conversation,
        plan,
        past,
    )
    .await
    .unwrap();

    let before_all = CatalogV2Repository::list_rate_cards_mixed(&runtime, checked_at)
        .await
        .unwrap();

    let result = CatalogV2Repository::check_legacy_schedules(&runtime, checked_at)
        .await
        .unwrap();
    assert!(result.scan_complete);
    assert_eq!(result.checked_at, checked_at);
    assert_eq!(result.rate_card_count, 7);
    assert_eq!(result.version_count, 11);
    assert_eq!(result.legacy_version_count, 5);
    assert_eq!(result.counts.current, 2);
    assert_eq!(result.counts.future, 1);
    assert_eq!(result.counts.historical, 1);
    assert_eq!(result.counts.cancelled, 1);
    assert_eq!(result.blocking_count, 3);
    assert!(!result.configuration_transition_ready);
    assert_eq!(
        result
            .details
            .iter()
            .map(|value| value.classification)
            .collect::<Vec<_>>(),
        vec![
            LegacyScheduleClass::Current,
            LegacyScheduleClass::Current,
            LegacyScheduleClass::Future,
            LegacyScheduleClass::Historical,
            LegacyScheduleClass::Cancelled
        ]
    );
    let bound = result
        .details
        .iter()
        .find(|value| value.rate_card_id == 100)
        .unwrap();
    assert_eq!(bound.bound_model_ids, vec![10]);
    assert_eq!(bound.rate_card_link, "/rate-card/edit/100");
    let archived = result
        .details
        .iter()
        .find(|value| value.rate_card_id == 800)
        .unwrap();
    assert!(archived.rate_card_archived_at.is_some());
    assert_eq!(archived.bound_model_count, 0);
    assert_eq!(
        CatalogV2Repository::get_rate_card_mixed(&runtime, fixture::RATE_CARD_ID, checked_at)
            .await
            .unwrap(),
        before
    );
    assert_eq!(
        CatalogV2Repository::list_rate_cards_mixed(&runtime, checked_at)
            .await
            .unwrap(),
        before_all
    );
    db.runtime().close_and_drain().await;
}
