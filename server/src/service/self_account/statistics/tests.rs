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
fn cache_identity_contains_namespace_subject_epoch_exact_range_filters_and_both_pages() {
    let owner = subject(10, "epoch-a");
    let timezone = StatisticsTimezone::parse("UTC").unwrap();
    let now = chrono::DateTime::parse_from_rfc3339("2026-10-02T09:00:00Z")
        .unwrap()
        .timestamp_millis();
    let input = || serde_json::from_value::<SelfStatisticsUsageInput>(json!({})).unwrap();
    let key = |owner: &SelfSubject, input, timezone, now| {
        SelfStatisticsPlan::resolve(owner, input, timezone, now)
            .unwrap()
            .1
    };
    let base = key(&owner, input(), timezone, now);
    assert_ne!(base, key(&subject(20, "epoch-a"), input(), timezone, now));
    assert_ne!(base, key(&subject(10, "epoch-b"), input(), timezone, now));
    assert_ne!(base, key(&owner, input(), timezone, now + 1000));
    assert_ne!(
        base,
        key(
            &owner,
            input(),
            StatisticsTimezone::parse("Asia/Shanghai").unwrap(),
            now
        )
    );
    for change in [
        json!({"preset":"YESTERDAY"}),
        json!({"physical_page":{"offset":1}}),
        json!({"logical_page":{"limit":1}}),
        json!({"filters":{"api_key_id":"50"}}),
        json!({"filters":{"operation":"EMBEDDING"}}),
        json!({"filters":{"model":{"kind":"PHYSICAL","id":"20"}}}),
        json!({"filters":{"model":{"kind":"LOGICAL","id":"20"}}}),
    ] {
        assert_ne!(
            base,
            key(
                &owner,
                serde_json::from_value(change).unwrap(),
                timezone,
                now
            )
        );
    }
    let context: SelfStatisticsContextInput = serde_json::from_value(json!({})).unwrap();
    assert_eq!(context.limit, 20);
    let context_key = SelfStatisticsContextPlan::resolve(&owner, context, timezone, now)
        .unwrap()
        .1;
    assert_ne!(base, context_key);
    for change in [
        json!({"search":"old%_"}),
        json!({"kind":"LOGICAL"}),
        json!({"offset":1}),
        json!({"limit":1}),
    ] {
        let plan = serde_json::from_value(change).unwrap();
        assert_ne!(
            context_key,
            SelfStatisticsContextPlan::resolve(&owner, plan, timezone, now)
                .unwrap()
                .1
        );
    }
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
