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
fn context_preserves_subject_directory_and_bounded_options_without_management_fields() {
    let owner = subject(10, "epoch-a");
    let timezone = StatisticsTimezone::parse("UTC").unwrap();
    let now = 1_800_000_000_000;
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
            serde_json::from_value::<SelfStatisticsContextInput>(json!({(field):1})).is_err(),
            "{field}"
        );
    }
    for page in [
        SelfStatisticsPageInput {
            limit: 101,
            offset: 0,
        },
        SelfStatisticsPageInput {
            limit: 1,
            offset: -1,
        },
    ] {
        assert!(page.database().is_err());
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
            serde_json::from_value::<SelfStatisticsFilterInput>(
                json!({"model":{"kind":"LOGICAL","id":id}})
            )
            .is_err()
        );
    }
}

#[test]
fn chunk_plans_revalidate_fixed_anchor_subject_filters_and_pages() {
    use super::chunks::*;
    let owner = subject(10, "epoch-a");
    let timezone = StatisticsTimezone::parse("UTC").unwrap();
    let now = 1_800_000_000_000;
    let resolved = resolve(serde_json::from_value(json!({})).unwrap(), timezone, now).unwrap();
    assert_eq!(resolved.as_of_ms, now);
    let body = json!({"time":resolved.time,"as_of_ms":now,"filters":{"model":{"kind":"LOGICAL","id":"20"},"api_key_id":"50","operation":"EMBEDDING"}});
    let plan = serde_json::from_value::<ReadInput>(body.clone())
        .unwrap()
        .plan(&owner, timezone, now)
        .unwrap();
    assert_eq!(plan.scope.user_id, 10);
    assert_eq!(plan.scope.filters.api_key_id, Some(50));
    assert_eq!(
        plan.scope.filters.operation,
        Some(RequestOperation::Embedding)
    );
    assert_eq!(
        plan.scope.filters.model,
        Some(SelfStatisticsModelFilter::Logical { id: 20 })
    );
    let retry = serde_json::from_value::<ReadInput>(body.clone())
        .unwrap()
        .plan(&owner, timezone, now + 86400000)
        .unwrap();
    assert_eq!(plan.time, retry.time);
    assert_eq!(plan.scope.filters, plan.previous_query().unwrap().filters);
    assert_eq!(
        serde_json::from_value::<ReadInput>(body)
            .unwrap()
            .plan(&subject(20, "other"), timezone, now)
            .unwrap()
            .scope
            .user_id,
        20
    );
    for bad in [
        json!({"time":{"kind":"PRESET","preset":"TODAY"},"as_of_ms":now+1000}),
        json!({"time":{"kind":"PRESET","preset":"TODAY"},"as_of_ms":now+1}),
        json!({"time":{"kind":"CUSTOM","start_date":"2024-01-01","end_date":"2024-02-01"},"as_of_ms":now}),
        json!({"time":{"kind":"PRESET","preset":"TODAY"},"as_of_ms":now,"filters":{"api_key_id":"01"}}),
    ] {
        assert!(
            serde_json::from_value::<ReadInput>(bad)
                .unwrap()
                .plan(&owner, timezone, now)
                .is_err()
        );
    }
    let base = json!({"time":{"kind":"PRESET","preset":"TODAY"},"as_of_ms":now});
    for field in [
        "user_id",
        "owner",
        "provider_id",
        "timezone",
        "range",
        "cost",
        "previous",
    ] {
        let mut bad = base.clone();
        bad[field] = json!(1);
        assert!(
            serde_json::from_value::<ReadInput>(bad.clone()).is_err(),
            "{field}"
        );
        assert!(
            serde_json::from_value::<ModelsInput>(bad).is_err(),
            "{field}"
        );
    }
    for values in [
        json!({"order":"OUTPUT_TOKENS"}),
        json!({"order":"MONEY"}),
        json!({"grouping":"USER"}),
    ] {
        let mut bad = base.clone();
        bad.as_object_mut()
            .unwrap()
            .extend(values.as_object().unwrap().clone());
        assert!(serde_json::from_value::<ModelsInput>(bad).is_err());
    }
    for page in [json!({"limit":101}), json!({"offset":-1})] {
        let mut bad = base.clone();
        bad["page"] = page;
        assert!(
            serde_json::from_value::<ModelsInput>(bad)
                .unwrap()
                .plan(&owner, timezone, now)
                .is_err()
        );
    }
    let key_plan = SelfStatisticsContextPlan::resolve(
        &owner,
        serde_json::from_value(json!({"kind":"API_KEY"})).unwrap(),
        timezone,
        now,
    )
    .unwrap();
    assert_eq!(
        key_plan.query.from_ms, key_plan.query.to_ms,
        "Key options have no fact date range"
    );
}
