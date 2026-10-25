use super::*;
use cyder_database::user_group::GroupDraft;
use cyder_domain::{
    cost::{
        pricing_schedule::{BaseDayKindV1, BaseRuleV1, MinuteIntervalV1, PricingSchedulePayloadV1},
        rate_card::v5::PricingPayloadV5,
    },
    model::{BillingScene, ModelCapability, ModelCapabilitySet},
    operation_audit::records::RecordDetail,
    user::UserOperation,
    user_group::{GroupAction, GroupModelRule, GroupRuleTarget, MembershipDelta},
};
use diesel::{QueryableByName, sql_types::Text};
use model::audit_tests::{actor, fixture};
use serde_json::{Value, json};

#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type=Text)]
    value: String,
}
fn records(url: &str) -> Vec<Value> {
    cyder_database::test_support::SqliteFixtureConnection::connect(url).unwrap()
        .load::<Row>("SELECT json_object('kind',operation_kind,'result',result,'target',CAST(target_id AS TEXT),'detail',json(detail_json)) AS value FROM operation_audit ORDER BY id").unwrap()
        .into_iter().map(|row| { let value:Value=serde_json::from_str(&row.value).unwrap(); RecordDetail::decode(value["detail"].to_string().as_bytes()).unwrap(); value }).collect()
}
fn changes(row: &Value) -> &Value {
    &row["detail"]["content"]["changes"]
}
fn pricing() -> PricingPayloadV5 {
    serde_json::from_value(json!({"standard":{"tier_mode":"NONE","base":{"min_basis_quantity":0,"items":[{"selector":{"kind":"REQUEST_COUNT"},"unit_price":{"mode":"FLAT","amount_picos":1},"charge_trigger":"UPSTREAM_DISPATCHED"}]},"tiers":[]},"scheduled":null})).unwrap()
}
fn calendar() -> PricingSchedulePayloadV1 {
    PricingSchedulePayloadV1 {
        timezone: "UTC".into(),
        rules: vec![BaseRuleV1 {
            rule_key: "every".into(),
            name: "Every day".into(),
            day_kind: BaseDayKindV1::EveryDay,
            intervals: vec![MinuteIntervalV1 {
                start_minute: 0,
                end_minute: 1440,
            }],
        }],
        include_dates: vec![],
        exclude_dates: vec![],
    }
}
async fn target(state: &crate::service::app_state::AppState, provider_id: i64) -> i64 {
    state
        .admin()
        .model
        .create_model(model::CreateModelInput {
            provider_id,
            public_name: "ConfigTarget".into(),
            upstream_model_name: "synthetic-upstream".into(),
            is_enabled: true,
            direct_access_enabled: true,
            capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
            default_image_tool_model_id: None,
            billing_profiles: vec![],
        })
        .await
        .unwrap()
        .id
}

#[tokio::test]
async fn selected_patch_results_follow_actual_versions_noop_stale_preview_and_deletion_without_rule_payload()
 {
    let (state, url, provider) = fixture("selected-patch-records.sqlite").await;
    let service = &state.admin().request_patch;
    let actor = actor(UserOperation::RequestPatchManagement);
    let input:cyder_domain::request_patch::RequestPatchVariantInput = serde_json::from_value(json!({"provider_id":provider,"request_contract":"CHAT_COMPLETIONS","model_id":null,"suffix":null,"enabled":true,"expose_in_models":false,"rules":[{"placement":"BODY","target":"/user","operation":"SET","value_json":"private-patch-payload-never-record","description":null}]})).unwrap();
    let preview = service
        .preview_create_public_names(provider, None, input.clone())
        .await
        .unwrap();
    assert!(records(&url).is_empty());
    let saved = service
        .apply_create_audited(
            &actor,
            provider,
            None,
            preview.impact.root().id,
            input.clone(),
            preview.impact.contract_version(),
            preview.state_fingerprint,
        )
        .await
        .unwrap();
    assert_eq!(
        changes(&records(&url)[0])["versions"][0]["after"],
        saved.variant.current_version_id.to_string()
    );
    service
        .replace_variant_audited(&actor, provider, None, saved.variant.id, input.clone())
        .await
        .unwrap();
    assert_eq!(records(&url).len(), 1);
    let mut next = input;
    next.rules[0].value_json = Some(Some(json!("different private-patch-payload")));
    let stale = service
        .preview_replace_public_names(provider, None, saved.variant.id, next.clone())
        .await
        .unwrap();
    let changed = service
        .replace_variant_audited(&actor, provider, None, saved.variant.id, next.clone())
        .await
        .unwrap();
    let rows = records(&url);
    assert_eq!(
        changes(&rows[1])["versions"][0]["before"],
        saved.variant.current_version_id.to_string()
    );
    assert_eq!(
        changes(&rows[1])["versions"][0]["after"],
        changed.variant.current_version_id.to_string()
    );
    assert!(
        service
            .apply_replace_audited(
                &actor,
                provider,
                None,
                saved.variant.id,
                next,
                stale.impact.contract_version(),
                stale.state_fingerprint
            )
            .await
            .is_err()
    );
    assert_eq!(records(&url)[2]["result"], "FAILED");
    assert_eq!(records(&url)[2]["detail"]["content"]["reason"], "CONFLICT");
    let delete = service
        .preview_delete_public_names(provider, None, saved.variant.id)
        .await
        .unwrap();
    service
        .apply_delete_audited(
            &actor,
            provider,
            None,
            saved.variant.id,
            delete.impact.contract_version(),
            delete.state_fingerprint,
        )
        .await
        .unwrap();
    let rows = records(&url);
    assert_eq!(
        changes(&rows[3])["versions"][0]["id"],
        changed.variant.current_version_id.to_string()
    );
    assert_eq!(changes(&rows[3])["lifecycle"], json!(["DELETED"]));
    assert!(
        !serde_json::to_string(&rows)
            .unwrap()
            .contains("private-patch-payload")
    );
    state.shutdown_persistence().await;
}

#[tokio::test]
async fn selected_rate_card_and_calendar_results_separate_root_edits_publication_and_cancellation()
{
    let (state, url, _) = fixture("selected-pricing-records.sqlite").await;
    let actor = actor(UserOperation::PricingManagement);
    let service = &state.admin().rate_card;
    let at = chrono::Utc::now().timestamp_millis() + 1000;
    let card = service
        .create_v5_audited(
            &actor,
            rate_card::CreateRateCardV5Input {
                name: "Recorded Rate".into(),
                description: Some("private pricing description".into()),
                scene: BillingScene::Conversation,
                currency_code: "USD".into(),
                effective_from: at,
                schedule_id: None,
                pricing: pricing(),
            },
        )
        .await
        .unwrap();
    let initial = card.versions[0].id;
    tokio::time::sleep(std::time::Duration::from_millis(
        (at - chrono::Utc::now().timestamp_millis() + 1).max(0) as u64,
    ))
    .await;
    let future = service
        .create_version_v5_audited(
            &actor,
            card.id,
            rate_card::CreateRateCardVersionV5Input {
                expected_revision: 0,
                effective_from: at + 600_000,
                schedule_id: None,
                pricing: pricing(),
            },
        )
        .await
        .unwrap();
    let version = future.versions.iter().find(|v| v.id != initial).unwrap().id;
    let rows = records(&url);
    assert_eq!(
        changes(&rows[0])["versions"][0]["after"],
        initial.to_string()
    );
    assert_eq!(
        changes(&rows[1])["versions"][0]["before"],
        initial.to_string()
    );
    assert_eq!(
        changes(&rows[1])["versions"][0]["after"],
        version.to_string()
    );
    assert!(
        service
            .cancel_version_audited(
                &actor,
                card.id,
                version,
                0,
                "private cancellation text".into()
            )
            .await
            .is_err()
    );
    assert_eq!(records(&url)[2]["detail"]["content"]["reason"], "CONFLICT");
    service
        .cancel_version_audited(
            &actor,
            card.id,
            version,
            1,
            "private cancellation text".into(),
        )
        .await
        .unwrap();
    let rows = records(&url);
    assert_eq!(changes(&rows[3])["versions"][0]["id"], version.to_string());
    assert_eq!(changes(&rows[3])["lifecycle"], json!(["VERSION_CANCELLED"]));
    let service = &state.admin().pricing_schedule;
    let at = chrono::Utc::now().timestamp_millis() + 1000;
    let saved = service
        .create_audited(
            &actor,
            pricing_schedule::CreatePricingScheduleInput {
                name: "Recorded Calendar".into(),
                description: None,
                effective_from: at,
                payload: calendar(),
            },
        )
        .await
        .unwrap();
    let old = saved.versions[0].id;
    tokio::time::sleep(std::time::Duration::from_millis(
        (at - chrono::Utc::now().timestamp_millis() + 1).max(0) as u64,
    ))
    .await;
    let noted = service
        .update_audited(
            &actor,
            saved.id,
            pricing_schedule::UpdatePricingScheduleInput {
                expected_revision: 0,
                name: saved.name.clone(),
                description: Some("private calendar description".into()),
                archive: false,
            },
        )
        .await
        .unwrap();
    let rows = records(&url);
    assert_eq!(
        changes(&rows[5])["fields"],
        json!([{"field":"DESCRIPTION_EDITED"}])
    );
    assert!(changes(&rows[5]).get("versions").is_none());
    let noop = service
        .update_audited(
            &actor,
            saved.id,
            pricing_schedule::UpdatePricingScheduleInput {
                expected_revision: noted.revision,
                name: noted.name.clone(),
                description: noted.description.clone(),
                archive: false,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        records(&url).len(),
        6,
        "ordinary revision increments alone are not immutable versions or selected changes"
    );
    let future = service
        .publish_audited(
            &actor,
            saved.id,
            pricing_schedule::PublishPricingScheduleInput {
                expected_revision: noop.revision,
                effective_from: at + 600_000,
                payload: calendar(),
            },
        )
        .await
        .unwrap();
    let new = future.versions.iter().find(|v| v.id != old).unwrap().id;
    let rows = records(&url);
    assert_eq!(changes(&rows[6])["versions"][0]["before"], old.to_string());
    assert_eq!(changes(&rows[6])["versions"][0]["after"], new.to_string());
    assert!(
        service
            .cancel_audited(&actor, saved.id, new, 0, "stale".into())
            .await
            .is_err()
    );
    assert_eq!(records(&url)[7]["detail"]["content"]["reason"], "CONFLICT");
    service
        .cancel_audited(
            &actor,
            saved.id,
            new,
            future.revision,
            "private calendar cancellation".into(),
        )
        .await
        .unwrap();
    let rows = records(&url);
    assert_eq!(changes(&rows[8])["versions"][0]["id"], new.to_string());
    assert_eq!(changes(&rows[8])["lifecycle"], json!(["VERSION_CANCELLED"]));
    let rendered = serde_json::to_string(&rows).unwrap();
    assert!(!rendered.contains("private"));
    assert!(!rendered.contains("pricing_payload"));
    assert!(!rendered.contains("payload_sha256"));
    state.shutdown_persistence().await;
}

#[tokio::test]
async fn selected_adjustments_record_immutable_owner_factor_interval_stop_delete_and_known_rejection()
 {
    let (state, url, provider) = fixture("selected-adjustment-records.sqlite").await;
    let model_id = target(&state, provider).await;
    let actor = actor(UserOperation::PricingManagement);
    let service = &state.admin().rate_card;
    let at = chrono::Utc::now().timestamp_millis();
    let input = |start| rate_card::CreatePricingAdjustmentInput {
        model_id,
        name: "Private adjustment name".into(),
        description: Some("private adjustment description".into()),
        factor_ppm: 800_000,
        starts_at: start,
        ends_at: at + 1_000_000,
    };
    let scheduled = service
        .create_adjustment_audited(&actor, input(at + 600_000))
        .await
        .unwrap();
    assert!(
        service
            .stop_adjustment_audited(&actor, scheduled.id)
            .await
            .is_err()
    );
    assert_eq!(records(&url)[1]["result"], "FAILED");
    service
        .delete_adjustment_audited(&actor, scheduled.id)
        .await
        .unwrap();
    let active = service
        .create_adjustment_audited(&actor, input(chrono::Utc::now().timestamp_millis() + 1000))
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(
        (active.starts_at - chrono::Utc::now().timestamp_millis() + 1).max(0) as u64,
    ))
    .await;
    service
        .stop_adjustment_audited(&actor, active.id)
        .await
        .unwrap();
    assert!(
        service
            .stop_adjustment_audited(&actor, active.id)
            .await
            .is_err()
    );
    let rows = records(&url);
    assert_eq!(
        changes(&rows[0])["owner"],
        json!({"kind":"PHYSICAL_MODEL","id":model_id.to_string()})
    );
    assert_eq!(changes(&rows[0])["fields"][0]["change"]["after"], 800_000);
    assert_eq!(changes(&rows[2])["lifecycle"], json!(["DELETED"]));
    assert_eq!(changes(&rows[4])["lifecycle"], json!(["STOPPED"]));
    assert_eq!(rows[5]["result"], "FAILED");
    assert!(
        rows.iter()
            .all(|row| changes(row).get("versions").is_none())
    );
    assert!(
        !serde_json::to_string(&rows)
            .unwrap()
            .contains("private adjustment")
    );
    state.shutdown_persistence().await;
}

fn group(name: &str, enabled: bool, provider: i64) -> GroupDraft {
    GroupDraft {
        name: name.into(),
        description: None,
        default_action: GroupAction::Deny,
        is_enabled: enabled,
        rules: vec![
            GroupModelRule::try_new(GroupAction::Allow, GroupRuleTarget::Provider(provider))
                .unwrap(),
        ],
    }
}

#[tokio::test]
async fn selected_groups_record_actual_rules_noop_and_both_default_clear_cascades() {
    let (state, url, provider) = fixture("selected-group-records.sqlite").await;
    let actor = actor(UserOperation::GroupManagement);
    let service = state.user_group_admin();
    let created = service
        .create_audited(&actor, group("Selected Group", true, provider), 100)
        .await
        .unwrap();
    let noop = service
        .update_audited(
            &actor,
            created.state.id,
            0,
            group("Selected Group", true, provider),
            101,
        )
        .await
        .unwrap();
    assert_eq!(records(&url).len(), 1);
    assert_eq!(noop.state.revision, 1);
    let default = service.get_default().await.unwrap();
    service
        .set_default_audited(&actor, default.revision, Some(created.state.id), 102)
        .await
        .unwrap();
    let disabled = service
        .update_audited(
            &actor,
            created.state.id,
            1,
            group("Selected Group", false, provider),
            103,
        )
        .await
        .unwrap();
    assert!(
        service
            .get_default()
            .await
            .unwrap()
            .default_group_id
            .is_none()
    );
    let rows = records(&url);
    assert_eq!(
        changes(&rows[0])["sets"][0]["change"]["added"][0]["target"]["id"],
        provider.to_string()
    );
    assert_eq!(
        changes(&rows[2])["fields"][1],
        json!({"field":"DEFAULT_GROUP","change":{"before":created.state.id.to_string(),"after":null}})
    );
    assert!(
        service
            .update_audited(
                &actor,
                created.state.id,
                0,
                group("Stale", true, provider),
                104
            )
            .await
            .is_err()
    );
    assert_eq!(records(&url)[3]["detail"]["content"]["reason"], "CONFLICT");
    let enabled = service
        .update_audited(
            &actor,
            created.state.id,
            disabled.state.revision,
            group("Selected Group", true, provider),
            105,
        )
        .await
        .unwrap();
    let default = service.get_default().await.unwrap();
    service
        .set_default_audited(&actor, default.revision, Some(created.state.id), 106)
        .await
        .unwrap();
    service
        .delete_audited(&actor, created.state.id, enabled.state.revision, 107)
        .await
        .unwrap();
    let rows = records(&url);
    assert_eq!(
        changes(&rows[6])["fields"],
        json!([{"field":"DEFAULT_GROUP","change":{"before":created.state.id.to_string(),"after":null}}])
    );
    assert_eq!(changes(&rows[6])["lifecycle"], json!(["DELETED"]));
    assert!(
        rows.iter()
            .all(|row| changes(row).get("versions").is_none())
    );
    assert!(
        service
            .get_default()
            .await
            .unwrap()
            .default_group_id
            .is_none()
    );
    state.shutdown_persistence().await;
}

#[tokio::test]
async fn selected_memberships_keep_real_deltas_and_committed_access_publication_failure() {
    use cyder_database::user::{CreateUserInput, UserRepository};
    use cyder_domain::credit::{AccountCurrency, ManagerAmountMicros};
    let (state, url, provider) = fixture("selected-membership-records.sqlite").await;
    let owner = UserRepository::create_with_account(
        state.database(),
        CreateUserInput {
            username: "membership_owner".into(),
            nickname: "Owner".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            created_at: 100,
        },
    )
    .await
    .unwrap()
    .user
    .id();
    let service = state.user_group_admin();
    let group = service
        .create(group("Members", true, provider), 100)
        .await
        .unwrap();
    let actor = actor(UserOperation::GroupManagement);
    let add = MembershipDelta {
        add_group_ids: vec![group.state.id],
        remove_group_ids: vec![],
    };
    service
        .patch_members_audited(&actor, owner, add.clone(), 101)
        .await
        .unwrap();
    service
        .patch_members_audited(&actor, owner, add, 102)
        .await
        .unwrap();
    assert_eq!(records(&url).len(), 1);
    state.user_model_access().fail_next_publication_for_test();
    assert!(
        service
            .patch_members_audited(
                &actor,
                owner,
                MembershipDelta {
                    add_group_ids: vec![],
                    remove_group_ids: vec![group.state.id]
                },
                103
            )
            .await
            .is_err()
    );
    let rows = records(&url);
    assert_eq!(rows[1]["result"], "SUCCESS");
    assert_eq!(
        rows[1]["detail"]["content"]["post_commit_failure"],
        "CACHE_SYNCHRONIZATION_FAILED"
    );
    assert_eq!(
        changes(&rows[1])["sets"],
        json!([{"field":"USER_GROUPS","change":{"added":[],"removed":[group.state.id.to_string()]}}])
    );
    assert!(
        service
            .membership(owner)
            .await
            .unwrap()
            .group_ids
            .is_empty()
    );
    service.recover().await.unwrap();
    assert!(
        service
            .patch_members_audited(
                &actor,
                owner,
                MembershipDelta {
                    add_group_ids: vec![1],
                    remove_group_ids: vec![]
                },
                104
            )
            .await
            .is_err()
    );
    let rows = records(&url);
    assert_eq!(rows[2]["detail"]["content"]["reason"], "NOT_FOUND");
    assert!(rows.iter().all(|row| row["target"] == owner.to_string()));
    assert!(
        !serde_json::to_string(&rows)
            .unwrap()
            .contains("membership_owner")
    );
    state.shutdown_persistence().await;
}

#[tokio::test]
async fn unreadable_old_group_rules_do_not_prevent_a_valid_business_replacement() {
    let (state, url, provider) = fixture("selected-group-construction-failure.sqlite").await;
    let service = state.user_group_admin();
    let actor = actor(UserOperation::GroupManagement);
    let created = service
        .create_audited(&actor, group("Repairable", true, provider), 100)
        .await
        .unwrap();
    let mut connection =
        cyder_database::test_support::SqliteFixtureConnection::connect(&url).unwrap();
    connection.batch_execute(&format!("PRAGMA ignore_check_constraints=ON; UPDATE user_group_model_rule SET effect='INVALID' WHERE group_id={}; PRAGMA ignore_check_constraints=OFF;", created.state.id)).unwrap();
    let saved = service
        .update_audited(
            &actor,
            created.state.id,
            0,
            group("Repaired", true, provider),
            101,
        )
        .await
        .unwrap();
    assert_eq!(saved.state.name, "Repaired");
    assert_eq!(saved.state.revision, 1);
    assert_eq!(service.get(created.state.id).await.unwrap(), saved);
    assert_eq!(
        records(&url).len(),
        1,
        "unavailable old facts cause a record-construction warning, not guessed before values"
    );
    assert!(state.user_model_access().trusted_lease().await.is_ok());
    state.shutdown_persistence().await;
}
