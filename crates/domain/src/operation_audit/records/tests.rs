use super::*;
use crate::user::UserRole;
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn id(id: i64) -> EntityId {
    EntityId::new(id).unwrap()
}
fn context(kind: OperationKind) -> RecordContext {
    RecordContext {
        id: id(9007199254740993),
        occurred_at: 1800000000000,
        actor_user_id: id(2),
        operation_kind: kind,
        target: RecordTarget {
            kind: kind.target_kind(),
            id: if kind.target_kind().is_global() {
                None
            } else {
                Some(id(3))
            },
        },
    }
}
fn name(before: Option<&str>, after: Option<&str>) -> Changes {
    Changes {
        fields: vec![FieldChange::Name(ValueChange {
            before: before.map(str::to_owned),
            after: after.map(str::to_owned),
        })],
        ..Default::default()
    }
}
fn applied(changes: Changes) -> SingleOutcome {
    SingleOutcome::Applied {
        changes,
        post_commit_failure: None,
    }
}
fn noop_item(target: i64) -> BatchItem {
    BatchItem {
        target: RecordTarget {
            kind: TargetKind::PhysicalModel,
            id: Some(id(target)),
        },
        unresolved_public_name: None,
        outcome: BatchItemOutcome::Noop,
    }
}
fn changed_item(target: i64) -> BatchItem {
    let mut item = noop_item(target);
    item.outcome = BatchItemOutcome::Applied {
        changes: Changes {
            fields: vec![FieldChange::PublicName(ValueChange {
                before: Some("before".into()),
                after: Some("after".into()),
            })],
            ..Default::default()
        },
        post_commit_failure: None,
    };
    item
}
fn failed_item(target: i64) -> BatchItem {
    let mut item = noop_item(target);
    item.outcome = BatchItemOutcome::Failed {
        reason: FailureReason::Conflict,
    };
    item
}
fn unknown_item(target: i64) -> BatchItem {
    let mut item = noop_item(target);
    item.outcome = BatchItemOutcome::Unknown {
        reason: UnknownReason::CommitUnconfirmed,
    };
    item
}

#[test]
fn eight_columns_have_no_phase_actor_snapshot_parent_or_request_revision() {
    let record = context(OperationKind::ProviderUpdate)
        .finish(applied(name(Some("old"), Some("new"))))
        .unwrap()
        .unwrap();
    let value = serde_json::to_value(&record).unwrap();
    let fields = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    assert_eq!(
        fields,
        "id occurred_at actor_user_id operation_kind result target_kind target_id detail_json"
            .split_whitespace()
            .collect()
    );
    assert_eq!(value["id"], "9007199254740993");
    assert_eq!(
        value["detail_json"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<BTreeSet<_>>(),
        ["content"].into_iter().collect()
    );
    let forbidden = [
        "phase",
        "parent_operation_id",
        "actor_role",
        "actor_username",
        "request_id",
        "revision",
        "stage_payload",
        "root_payload",
    ];
    fn no_forbidden(value: &Value, forbidden: &[&str]) {
        match value {
            Value::Object(fields) => {
                for (name, v) in fields {
                    assert!(!forbidden.contains(&name.as_str()), "{name}");
                    no_forbidden(v, forbidden)
                }
            }
            Value::Array(items) => {
                for item in items {
                    no_forbidden(item, forbidden)
                }
            }
            _ => {}
        }
    }
    no_forbidden(&value, &forbidden);
    let mut invalid = value.clone();
    invalid["phase"] = json!("STARTED");
    assert!(serde_json::from_value::<OperationRecordInput>(invalid).is_err());
    let restored = serde_json::from_value(value).unwrap();
    assert_eq!(OperationRecord::try_new(restored).unwrap(), record);
}

#[test]
fn ordinary_noop_is_absent_and_root_rename_does_not_invent_a_provider_version() {
    assert!(
        context(OperationKind::ProviderUpdate)
            .finish(SingleOutcome::Noop)
            .unwrap()
            .is_none()
    );
    let renamed = context(OperationKind::ProviderUpdate)
        .finish(applied(name(Some("original"), Some("renamed"))))
        .unwrap()
        .unwrap();
    let RecordContent::Applied { changes, .. } = &renamed.input().detail_json.content else {
        panic!()
    };
    assert!(changes.versions.is_empty());
    assert_eq!(renamed.input().result, OperationResult::Success);
    assert_eq!(
        context(OperationKind::ProviderUpdate)
            .finish(applied(name(Some("same"), Some("same"))))
            .unwrap_err(),
        RecordError::EmptyChange
    );
}

#[test]
fn create_initial_facts_delete_default_group_and_cancel_existing_version_are_distinct() {
    let create = Changes {
        lifecycle: vec![LifecycleChange::Created],
        versions: vec![VersionReference::Advanced {
            version_kind: VersionKind::Provider,
            before: None,
            after: id(10),
        }],
        ..name(None, Some("initial"))
    };
    let create = context(OperationKind::ProviderCreate)
        .finish(applied(create))
        .unwrap()
        .unwrap();
    assert_eq!(create.input().result, OperationResult::Success);
    let deleted = Changes {
        lifecycle: vec![LifecycleChange::Deleted],
        fields: vec![FieldChange::DefaultGroup(ValueChange {
            before: Some(id(3)),
            after: None,
        })],
        ..Default::default()
    };
    let deleted = context(OperationKind::UserGroupDelete)
        .finish(applied(deleted))
        .unwrap()
        .unwrap();
    let json = serde_json::to_value(deleted).unwrap();
    assert_eq!(
        json["detail_json"]["content"]["changes"]["fields"][0]["change"]["before"],
        "3"
    );
    assert!(json["detail_json"]["content"]["changes"]["fields"][0]["change"]["after"].is_null());
    let cancel = Changes {
        lifecycle: vec![LifecycleChange::VersionCancelled],
        versions: vec![VersionReference::Retained {
            version_kind: VersionKind::RateCard,
            id: id(44),
        }],
        ..Default::default()
    };
    assert!(
        context(OperationKind::RateCardVersionCancel)
            .finish(applied(cancel))
            .unwrap()
            .is_some()
    );
    let empty = Changes {
        versions: vec![VersionReference::Advanced {
            version_kind: VersionKind::RateCard,
            before: Some(id(44)),
            after: id(44),
        }],
        ..Default::default()
    };
    assert_eq!(
        context(OperationKind::RateCardVersionCreate)
            .finish(applied(empty))
            .unwrap_err(),
        RecordError::EmptyChange
    );
}

#[test]
fn disabling_the_selected_group_can_record_its_actual_default_clear() {
    let changes = Changes {
        fields: vec![
            FieldChange::Enabled(ValueChange {
                before: Some(true),
                after: Some(false),
            }),
            FieldChange::DefaultGroup(ValueChange {
                before: Some(id(3)),
                after: None,
            }),
        ],
        ..Default::default()
    };
    assert!(
        context(OperationKind::UserGroupUpdate)
            .finish(applied(changes.clone()))
            .unwrap()
            .is_some()
    );
    assert!(
        context(OperationKind::ProviderUpdate)
            .finish(applied(changes))
            .is_err()
    );
    assert!(
        context(OperationKind::UserGroupUpdate)
            .finish(applied(Changes {
                fields: vec![FieldChange::DefaultGroup(ValueChange {
                    before: None,
                    after: Some(id(3))
                })],
                ..Default::default()
            }))
            .is_err()
    );
}

#[test]
fn batch_all_changed_all_noop_partial_all_failed_and_unknown_follow_actual_items() {
    for (items, result, counts) in [
        (
            vec![changed_item(5), changed_item(6)],
            OperationResult::Success,
            (2, 0, 0, 0),
        ),
        (
            vec![noop_item(5), noop_item(6)],
            OperationResult::Success,
            (0, 2, 0, 0),
        ),
        (
            vec![noop_item(5), failed_item(6)],
            OperationResult::Partial,
            (0, 1, 1, 0),
        ),
        (
            vec![changed_item(5), failed_item(6)],
            OperationResult::Partial,
            (1, 0, 1, 0),
        ),
        (
            vec![failed_item(5), failed_item(6)],
            OperationResult::Failed,
            (0, 0, 2, 0),
        ),
        (
            vec![changed_item(5), failed_item(6), unknown_item(7)],
            OperationResult::Unknown,
            (1, 0, 1, 1),
        ),
    ] {
        let original = items.clone();
        let record = context(OperationKind::ModelBatchUpdate)
            .finish_batch(items)
            .unwrap();
        assert_eq!(record.input().result, result);
        let c = record.input().detail_json.batch_counts().unwrap();
        assert_eq!((c.modified, c.noop, c.failed, c.unknown), counts);
        let RecordContent::Batch { items } = &record.input().detail_json.content else {
            panic!()
        };
        assert_eq!(items, &original);
    }
    assert!(
        context(OperationKind::ModelBatchUpdate)
            .finish_batch(vec![])
            .is_err()
    );
    let record = context(OperationKind::ModelBatchUpdate)
        .finish_batch(vec![noop_item(5)])
        .unwrap();
    let mut forged = record.into_input();
    forged.result = OperationResult::Failed;
    assert_eq!(
        OperationRecord::try_new(forged.clone()).unwrap_err(),
        RecordError::ResultMismatch
    );
    forged.detail_json.content = RecordContent::Failed {
        reason: FailureReason::DatabaseFailure,
    };
    assert_eq!(
        OperationRecord::try_new(forged).unwrap_err(),
        RecordError::ContentMismatch
    );
}

#[test]
fn committed_follow_up_failure_keeps_real_changes_and_success_without_http_inference() {
    let record = context(OperationKind::ProviderUpdate)
        .finish(SingleOutcome::Applied {
            changes: name(Some("old"), Some("new")),
            post_commit_failure: Some(PostCommitFailure::CacheSynchronizationFailed),
        })
        .unwrap()
        .unwrap();
    assert_eq!(record.input().result, OperationResult::Success);
    let RecordContent::Applied {
        post_commit_failure,
        changes,
    } = &record.input().detail_json.content
    else {
        panic!()
    };
    assert_eq!(
        *post_commit_failure,
        Some(PostCommitFailure::CacheSynchronizationFailed)
    );
    assert!(changes.has_effect());
    let unknown = context(OperationKind::ProviderUpdate)
        .finish(SingleOutcome::Unknown {
            reason: UnknownReason::CompletionLost,
        })
        .unwrap()
        .unwrap();
    assert_eq!(unknown.input().result, OperationResult::Unknown);
}

#[test]
fn target_matching_uses_only_root_or_explicit_batch_targets_never_other_numbers() {
    let mut item = changed_item(8);
    let BatchItemOutcome::Applied { changes, .. } = &mut item.outcome else {
        panic!()
    };
    changes.owner = Some(RelatedOwner::Provider(id(42)));
    changes.versions.push(VersionReference::Advanced {
        version_kind: VersionKind::PhysicalModel,
        before: Some(id(43)),
        after: id(44),
    });
    let record = context(OperationKind::ModelImport)
        .finish_batch(vec![item, noop_item(9), failed_item(10)])
        .unwrap();
    assert!(record.matches_target(TargetKind::Provider, Some(id(3))));
    for target in [8, 9, 10] {
        assert!(record.matches_target(TargetKind::PhysicalModel, Some(id(target))))
    }
    for other in [42, 43, 44] {
        assert!(!record.matches_target(TargetKind::PhysicalModel, Some(id(other))))
    }
    assert!(!record.matches_target(TargetKind::Provider, Some(id(42))));
    assert!(!record.matches_target(TargetKind::User, Some(id(8))));
    let unresolved = BatchItem {
        target: RecordTarget {
            kind: TargetKind::PhysicalModel,
            id: None,
        },
        unresolved_public_name: Some("not-created".into()),
        outcome: BatchItemOutcome::Failed {
            reason: FailureReason::Conflict,
        },
    };
    let record = context(OperationKind::ModelImport)
        .finish_batch(vec![unresolved])
        .unwrap();
    assert_eq!(record.input().result, OperationResult::Failed);
    assert!(!record.matches_target(TargetKind::PhysicalModel, Some(id(1))));
}

#[test]
fn typed_secret_actions_and_reveal_results_have_no_secret_or_body_value_slot() {
    let record = context(OperationKind::UserPasswordReset)
        .finish(applied(Changes {
            secrets: vec![SecretChange {
                field: SecretField::UserPassword,
                action: SecretAction::Replaced,
            }],
            lifecycle: vec![LifecycleChange::SessionsInvalidated],
            ..Default::default()
        }))
        .unwrap()
        .unwrap();
    let body = serde_json::to_value(record.input().detail_json.clone()).unwrap();
    assert_eq!(
        body["content"]["changes"]["secrets"][0],
        json!({"field":"USER_PASSWORD","action":"REPLACED"})
    );
    for key in [
        "password",
        "secret",
        "plaintext",
        "ciphertext",
        "body",
        "raw_dto",
    ] {
        let mut invalid = body.clone();
        invalid["content"]["changes"][key] = json!("must-not-be-saved");
        assert!(
            RecordDetail::decode(&serde_json::to_vec(&invalid).unwrap()).is_err(),
            "{key}"
        );
    }
    for kind in [
        OperationKind::ProviderCredentialReveal,
        OperationKind::UserKeyReveal,
    ] {
        let reveal = context(kind)
            .finish(SingleOutcome::SecretReleased)
            .unwrap()
            .unwrap();
        assert_eq!(reveal.input().result, OperationResult::Success);
        assert_eq!(
            serde_json::to_value(&reveal.input().detail_json).unwrap(),
            json!({"content":{"kind":"SECRET_RELEASED"}})
        );
        assert!(context(kind).finish(SingleOutcome::Noop).is_err());
    }
    assert!(
        context(OperationKind::ProviderUpdate)
            .finish(SingleOutcome::SecretReleased)
            .is_err()
    );
}

#[test]
fn current_reader_scope_is_independent_of_the_actor_current_role_and_owner_lifecycle() {
    assert!(OperationKind::ProviderUpdate.readable_by(UserRole::Manager));
    assert!(!OperationKind::UserWalletAdjust.readable_by(UserRole::Manager));
    assert!(!OperationKind::UserKeyReveal.readable_by(UserRole::Manager));
    assert!(!OperationKind::ProviderUpdate.readable_by(UserRole::User));
    let membership = Changes {
        sets: vec![SetFieldChange::UserGroups(SetChange {
            added: vec![id(21)],
            removed: vec![id(22)],
        })],
        ..Default::default()
    };
    let saved = context(OperationKind::UserGroupMembersReplace)
        .finish(applied(membership))
        .unwrap()
        .unwrap();
    assert!(saved.input().operation_kind.readable_by(UserRole::Manager));
    assert!(!saved.input().target_kind.allows_link(UserRole::Manager));
    // Restoring has no current actor object, role snapshot or enabled/root lookup.
    assert_eq!(
        OperationRecord::try_new(saved.input().clone()).unwrap(),
        saved
    );
    assert!(
        context(OperationKind::UserGroupMembersReplace)
            .finish(applied(Changes {
                fields: vec![FieldChange::Role(ValueChange {
                    before: Some(UserRole::User),
                    after: Some(UserRole::Manager)
                })],
                ..Default::default()
            }))
            .is_err()
    );
}

#[test]
fn action_registry_excludes_phased_denials_personal_reads_execution_and_retired_m13() {
    for raw in [
        "SELF_PASSWORD_CHANGE",
        "SELF_TOTP_RECOVERY",
        "SELF_LOGOUT_ALL",
        "ARTIFACT_READ",
        "DIAGNOSTIC_EXECUTE",
        "PROVIDER_CHECK",
        "FX_REFRESH",
        "NOTIFICATION_SETTINGS_UPDATE",
        "NOTIFICATION_TEST",
        "OPERATIONS_EVENT_RESEND",
        "STATISTICS_REPAIR",
        "COST_RECONCILE",
        "MODEL_IMPORT_COMMAND",
        "REQUEST_PATCH_APPLY_COMMAND",
    ] {
        assert!(
            serde_json::from_value::<OperationKind>(json!(raw)).is_err(),
            "{raw}"
        );
    }
    for kind in OperationKind::ALL {
        assert!(kind.readable_by(UserRole::Admin));
        assert!(!kind.readable_by(UserRole::User));
        assert_eq!(
            serde_json::from_value::<OperationKind>(serde_json::to_value(kind).unwrap()).unwrap(),
            *kind
        );
    }
    for code in ["SUCCESS", "PARTIAL", "FAILED", "UNKNOWN"] {
        let result: OperationResult = serde_json::from_value(json!(code)).unwrap();
        assert_eq!(result.as_str(), code);
    }
    for code in ["STARTED", "DENIED", "COMMITTED", "RUNNING"] {
        assert!(serde_json::from_value::<OperationResult>(json!(code)).is_err());
    }
}

#[test]
fn financial_and_version_references_are_typed_and_not_generic_revisions() {
    let adjustment = Changes {
        financial: vec![FinancialReference::WalletAdjustment {
            adjustment_receipt_id: uuid::Uuid::from_u128(1),
            transaction_id: Some(id(7)),
        }],
        ..Default::default()
    };
    let saved = context(OperationKind::UserWalletAdjust)
        .finish(applied(adjustment))
        .unwrap()
        .unwrap();
    assert_eq!(
        saved.input().target_id,
        Some(id(3)),
        "wallet identity is the User ID"
    );
    let mut value = serde_json::to_value(&saved.input().detail_json).unwrap();
    value["content"]["changes"]["financial"][0]["revision"] = json!(42);
    assert!(RecordDetail::decode(&serde_json::to_vec(&value).unwrap()).is_err());
    assert!(
        context(OperationKind::ProviderUpdate)
            .finish(applied(Changes {
                financial: vec![FinancialReference::ManualFx { fact_id: id(4) }],
                ..Default::default()
            }))
            .is_err()
    );
    assert!(
        context(OperationKind::UserWalletAdjust)
            .finish(applied(Changes {
                financial: vec![FinancialReference::WalletAdjustment {
                    adjustment_receipt_id: uuid::Uuid::nil(),
                    transaction_id: None
                }],
                ..Default::default()
            }))
            .is_err()
    );
}

#[test]
fn group_rule_projection_preserves_full_width_ids_and_rejects_non_model_targets() {
    use crate::user_group::{GroupAction, GroupModelRule, GroupRuleTarget};
    let rule = GroupRule::try_from(GroupModelRule {
        effect: GroupAction::Deny,
        target: GroupRuleTarget::Model(i64::MAX),
    })
    .unwrap();
    let changes = Changes {
        sets: vec![SetFieldChange::GroupRules(SetChange {
            added: vec![rule],
            removed: vec![],
        })],
        ..Default::default()
    };
    let record = context(OperationKind::UserGroupUpdate)
        .finish(applied(changes))
        .unwrap()
        .unwrap();
    let value = serde_json::to_value(record.input()).unwrap();
    assert_eq!(
        value["detail_json"]["content"]["changes"]["sets"][0]["change"]["added"][0]["target"]["id"],
        i64::MAX.to_string()
    );
    assert!(
        GroupRule::try_from(GroupModelRule {
            effect: GroupAction::Deny,
            target: GroupRuleTarget::Provider(0)
        })
        .is_err()
    );
    let mut invalid = record.into_input();
    let RecordContent::Applied { changes, .. } = &mut invalid.detail_json.content else {
        panic!()
    };
    let SetFieldChange::GroupRules(rules) = &mut changes.sets[0] else {
        panic!()
    };
    rules.added[0].target.kind = TargetKind::UserKey;
    assert_eq!(
        OperationRecord::try_new(invalid).unwrap_err(),
        RecordError::InvalidChange
    );
}

#[test]
fn strict_decode_rejects_unknown_fields_duplicate_keys_unknown_kinds_and_positional_shapes() {
    for raw in [
        r#"{"content":{"kind":"SECRET_RELEASED"},"content":{"kind":"SECRET_RELEASED"}}"#,
        r#"{"content":{"kind":"UNKNOWN_KIND"}}"#,
        r#"{"unexpected_property":2,"content":{"kind":"SECRET_RELEASED"}}"#,
        r#"{"content":{"kind":"SECRET_RELEASED"},"unexpected_property":"value"}"#,
        r#"[1,{"kind":"SECRET_RELEASED"}]"#,
    ] {
        assert!(RecordDetail::decode(raw.as_bytes()).is_err(), "{raw}");
    }
    for raw in ["0", "-1", "01", "+1", "1.0"] {
        assert!(EntityId::try_from(raw.to_owned()).is_err());
    }
    assert_eq!(
        EntityId::try_from(i64::MAX.to_string()).unwrap().get(),
        i64::MAX
    );
    let mut ctx = context(OperationKind::ProviderCreate);
    ctx.occurred_at = -1;
    assert_eq!(
        ctx.finish(applied(name(None, Some("created"))))
            .unwrap_err(),
        RecordError::InvalidTime
    );
    let mut ctx = context(OperationKind::ProviderUpdate);
    ctx.target.kind = TargetKind::User;
    assert_eq!(
        ctx.finish(applied(name(Some("old"), Some("new"))))
            .unwrap_err(),
        RecordError::InvalidTarget
    );
}

#[test]
fn failed_new_import_can_omit_unsafe_or_unavailable_name_without_a_fabricated_id() {
    let item = BatchItem {
        target: RecordTarget {
            kind: TargetKind::PhysicalModel,
            id: None,
        },
        unresolved_public_name: None,
        outcome: BatchItemOutcome::Failed {
            reason: FailureReason::BusinessRejected,
        },
    };
    let record = context(OperationKind::ModelImport)
        .finish_batch(vec![item.clone()])
        .unwrap();
    assert_eq!(record.input().detail_json.batch_counts().unwrap().failed, 1);
    assert!(
        context(OperationKind::ModelBatchUpdate)
            .finish_batch(vec![item.clone()])
            .is_err()
    );
    let mut noop = item;
    noop.outcome = BatchItemOutcome::Noop;
    assert!(
        context(OperationKind::ModelImport)
            .finish_batch(vec![noop])
            .is_err()
    );
}

#[test]
fn current_read_scope_uses_current_permission_and_never_historical_actor_role() {
    use crate::{
        operation_audit::{OperationActor, OperationReadScope},
        user::{UserIdentity, UserRole},
    };
    let scope = |role| {
        OperationReadScope::from_verified_actor(
            OperationActor::from_verified_identity(
                UserIdentity::try_new(7, "reader").unwrap(),
                role,
            )
            .unwrap(),
        )
    };
    for kind in OperationKind::ALL {
        assert!(scope(UserRole::Admin).allows_record_kind(*kind));
        assert!(!kind.readable_by(UserRole::User));
        assert_eq!(
            scope(UserRole::Manager).allows_record_kind(*kind),
            kind.readable_by(UserRole::Manager)
        );
    }
    assert!(
        OperationActor::from_verified_identity(
            UserIdentity::try_new(7, "ordinary").unwrap(),
            UserRole::User
        )
        .is_err()
    );
    assert!(scope(UserRole::Manager).allows_record_kind(OperationKind::UserGroupMembersReplace));
    assert!(!scope(UserRole::Manager).allows_record_kind(OperationKind::UserKeyReveal));
    assert!(!scope(UserRole::Manager).allows_record_kind(OperationKind::UserWalletAdjust));
    assert!(!TargetKind::User.allows_link(UserRole::Manager));
}

#[test]
fn native_detail_keeps_content_and_nested_outcome_kind_without_unknown_changes() {
    let record = context(OperationKind::ModelBatchUpdate)
        .finish_batch(vec![unknown_item(7), noop_item(8)])
        .unwrap();
    let mut value = serde_json::to_value(&record.input().detail_json).unwrap();
    assert_eq!(value.as_object().unwrap().len(), 1);
    assert_eq!(value["content"]["kind"], "BATCH");
    assert_eq!(
        value["content"]["items"][0]["outcome"],
        json!({"kind":"UNKNOWN","reason":"COMMIT_UNCONFIRMED"})
    );
    assert_eq!(
        value["content"]["items"][1]["outcome"],
        json!({"kind":"NOOP"})
    );
    assert_eq!(
        RecordDetail::decode(&serde_json::to_vec(&value).unwrap()).unwrap(),
        record.input().detail_json
    );
    value["content"]["items"][0]["outcome"]["known_changes"] = Value::Null;
    assert!(RecordDetail::decode(&serde_json::to_vec(&value).unwrap()).is_err());
    assert!(
        RecordDetail::decode(
            br#"{"content":{"kind":"UNKNOWN","reason":"RESULT_UNAVAILABLE","known_changes":null}}"#
        )
        .is_err()
    );
    assert!(serde_json::from_value::<BatchItemOutcome>(json!({"outcome":"NOOP"})).is_err());
}

#[test]
fn plan_grant_requires_its_real_transaction_but_zero_wallet_adjustment_keeps_null() {
    let reference = FinancialReference::PlanGrant {
        cycle_id: id(4),
        transaction_id: id(i64::MAX),
    };
    let record = context(OperationKind::UserPlanReplace)
        .finish(applied(Changes {
            financial: vec![reference],
            ..Default::default()
        }))
        .unwrap()
        .unwrap();
    let value = serde_json::to_value(&record.input().detail_json).unwrap();
    assert_eq!(
        value["content"]["changes"]["financial"][0]["transaction_id"],
        i64::MAX.to_string()
    );
    for value in [
        json!({"kind":"PLAN_GRANT","cycle_id":"4"}),
        json!({"kind":"PLAN_GRANT","cycle_id":"4","transaction_id":null}),
        json!({"kind":"PLAN_GRANT","cycle_id":"4","transaction_id":"0"}),
    ] {
        assert!(serde_json::from_value::<FinancialReference>(value).is_err());
    }
    let zero = FinancialReference::WalletAdjustment {
        adjustment_receipt_id: uuid::Uuid::from_u128(1),
        transaction_id: None,
    };
    assert!(serde_json::to_value(zero).unwrap()["transaction_id"].is_null());
}

#[test]
fn archive_is_schedule_only_and_permille_boundaries_match_the_financial_contract() {
    let archive = || Changes {
        lifecycle: vec![LifecycleChange::Archived],
        ..Default::default()
    };
    assert!(
        context(OperationKind::PricingScheduleUpdate)
            .finish(applied(archive()))
            .is_ok()
    );
    assert!(
        context(OperationKind::RateCardCreate)
            .finish(applied(archive()))
            .is_err()
    );
    for factor in [0, 1000, 1_000_000, 1_000_001] {
        let result = context(OperationKind::PricingAdjustmentCreate).finish(applied(Changes {
            fields: vec![FieldChange::AdjustmentFactorPermille(ValueChange {
                before: None,
                after: Some(factor),
            })],
            ..Default::default()
        }));
        assert_eq!(result.is_ok(), factor <= 1_000_000);
        if let Ok(Some(record)) = result {
            let value = serde_json::to_value(&record.input().detail_json).unwrap();
            assert_eq!(
                value["content"]["changes"]["fields"][0]["field"],
                "ADJUSTMENT_FACTOR_PERMILLE"
            );
            assert_eq!(
                value["content"]["changes"]["fields"][0]["change"]["after"],
                factor
            );
        }
    }
}
