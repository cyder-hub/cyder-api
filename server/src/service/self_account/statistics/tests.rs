use super::*;
use crate::service::auth::UserMeView;
use cyder_domain::user::UserRole;
use serde_json::json;

fn subject(user_id: i64, epoch: &str) -> SelfSubject {
    SelfSubject {
        view: UserMeView {
            user_id,
            username: "statistics-self".into(),
            nickname: "Statistics".into(),
            role: UserRole::User,
            is_enabled: true,
        },
        credential_epoch: epoch.into(),
        session_id: 1,
    }
}

#[test]
fn independent_plans_bind_the_live_subject_and_preserve_exact_dimensions() {
    let owner = subject(10, "epoch-a");
    let timezone = StatisticsTimezone::parse("UTC").unwrap();
    let now = chrono::DateTime::parse_from_rfc3339("2026-10-02T09:00:00Z")
        .unwrap()
        .timestamp_millis();
    let input = || serde_json::from_value::<SelfStatisticsUsageInput>(json!({})).unwrap();
    let base = SelfStatisticsPlan::resolve(&owner, input(), timezone, now).unwrap();
    assert_eq!(base.query.user_id, 10);
    assert_eq!(
        SelfStatisticsPlan::resolve(&subject(20, "epoch-a"), input(), timezone, now)
            .unwrap()
            .query
            .user_id,
        20
    );
    assert_eq!(
        SelfStatisticsPlan::resolve(&subject(10, "epoch-b"), input(), timezone, now)
            .unwrap()
            .query
            .user_id,
        10
    );
    assert_ne!(
        SelfStatisticsPlan::resolve(&owner, input(), timezone, now + 1000)
            .unwrap()
            .range
            .end_ms,
        base.range.end_ms
    );
    assert_ne!(
        SelfStatisticsPlan::resolve(
            &owner,
            input(),
            StatisticsTimezone::parse("Asia/Shanghai").unwrap(),
            now
        )
        .unwrap()
        .range
        .start_ms,
        base.range.start_ms
    );
    let plan=SelfStatisticsPlan::resolve(&owner,serde_json::from_value(json!({"physical_page":{"offset":1},"logical_page":{"limit":1},"filters":{"api_key_id":"50","operation":"EMBEDDING","model":{"kind":"PHYSICAL","id":"20"}}})).unwrap(),timezone,now).unwrap();
    assert_eq!(plan.query.user_id, 10);
    assert_eq!(plan.query.physical_page.offset, 1);
    assert_eq!(plan.query.logical_page.limit, 1);
    assert_eq!(plan.query.filters.api_key_id, Some(50));
    assert_eq!(
        plan.query.filters.operation,
        Some(RequestOperation::Embedding)
    );
    assert!(matches!(
        plan.query.filters.model,
        Some(SelfStatisticsModelFilter::Physical { id: 20 })
    ));
    let default: SelfStatisticsContextInput = serde_json::from_value(json!({})).unwrap();
    assert_eq!(default.limit, 20);
    let context = SelfStatisticsContextPlan::resolve(
        &owner,
        serde_json::from_value(json!({"kind":"LOGICAL","search":"old%_","offset":1,"limit":1}))
            .unwrap(),
        timezone,
        now,
    )
    .unwrap();
    assert_eq!(context.query.user_id, 10);
    assert_eq!(context.query.search, "old%_");
    assert_eq!(context.query.page.offset, 1);
    assert_eq!(context.query.page.limit, 1);
    assert!(
        serde_json::to_value(owner.view())
            .unwrap()
            .get("credential_epoch")
            .is_none()
    );
}

#[test]
fn inputs_reject_owner_cost_custom_ranges_noncanonical_ids_and_unbounded_pages() {
    for field in [
        "user_id",
        "owner",
        "provider",
        "provider_id",
        "cost",
        "range",
        "from_ms",
        "as_of_ms",
        "timezone",
        "grouping",
    ] {
        assert!(
            serde_json::from_value::<SelfStatisticsUsageInput>(json!({(field):1})).is_err(),
            "{field}"
        );
        assert!(
            serde_json::from_value::<SelfStatisticsContextInput>(json!({(field):1})).is_err(),
            "{field}"
        );
    }
    for id in [
        json!(0),
        json!(20),
        json!("0"),
        json!("01"),
        json!("+1"),
        json!(" 1"),
        json!("9223372036854775808"),
    ] {
        assert!(
            serde_json::from_value::<SelfStatisticsUsageInput>(
                json!({"filters":{"model":{"kind":"LOGICAL","id":id}}})
            )
            .is_err()
        );
    }
    assert!(
        serde_json::from_value::<SelfStatisticsUsageInput>(json!({"preset":"THIS_WEEK"})).is_err()
    );
    let owner = subject(10, "epoch-a");
    let timezone = StatisticsTimezone::parse("UTC").unwrap();
    let now = 1_800_000_000_000;
    for input in [
        json!({"physical_page":{"limit":101}}),
        json!({"logical_page":{"offset":-1}}),
        json!({"filters":{"api_key_id":"01"}}),
        json!({"filters":{"api_key_id":"-1"}}),
    ] {
        assert!(
            SelfStatisticsPlan::resolve(
                &owner,
                serde_json::from_value(input).unwrap(),
                timezone,
                now
            )
            .is_err()
        );
    }
}
