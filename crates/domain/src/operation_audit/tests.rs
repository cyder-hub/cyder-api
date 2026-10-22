use super::*;
use crate::user::UserIdentity;

fn actor(id: i64, role: UserRole) -> OperationActor {
    OperationActor::from_verified_identity(UserIdentity::try_new(id, "operator").unwrap(), role)
        .unwrap()
}

#[test]
fn wallet_evidence_keeps_requested_and_actual_zero_amounts_and_rejects_invalid_direction() {
    use crate::credit::{AccountCurrency, CreditAdjustmentOperation};
    let operation_id = uuid::Uuid::new_v4();
    let summary = |operation, requested_amount_picos, amount_picos, id| AuditSummary::Wallet {
        operation_id: id,
        operation,
        requested_amount_picos,
        amount_picos,
        currency: AccountCurrency::Usd,
    };
    let zero = summary(
        CreditAdjustmentOperation::SetTo,
        10_000_000,
        0,
        operation_id,
    );
    let root = AuditedOperation::new(
        OperationId::new(501).unwrap(),
        actor(7, UserRole::Admin),
        OperationKind::UserWalletAdjust,
        OperationTarget::UserWallet {
            user_id: 8,
            id: Some(9),
        },
        zero.clone(),
        100,
        Some(2),
        OperationLinks::default(),
    )
    .unwrap();
    assert_eq!(root.summary(), &zero);
    let payload = serde_json::to_value(root.summary()).unwrap();
    assert_eq!(payload["operation_id"], operation_id.to_string());
    assert_eq!(payload["amount_picos"], 0);
    assert_eq!(payload["requested_amount_picos"], 10_000_000);
    for invalid in [
        summary(CreditAdjustmentOperation::Add, 1, -1, operation_id),
        summary(CreditAdjustmentOperation::Deduct, 1, 1, operation_id),
        summary(CreditAdjustmentOperation::SetTo, -1, 0, operation_id),
        summary(CreditAdjustmentOperation::SetTo, 0, 0, uuid::Uuid::nil()),
    ] {
        assert!(!OperationKind::UserWalletAdjust.accepts_summary(&invalid));
    }
    assert!(OperationKind::UserWalletAdjust.accepts_summary(&summary(
        CreditAdjustmentOperation::Deduct,
        1,
        -1,
        operation_id
    )));
}

#[test]
fn user_security_evidence_keeps_both_counters_and_rejects_a_negative_credential_revision() {
    let user = AuditSummary::User {
        is_enabled: None,
        role: Some(UserRole::Manager),
        limits_changed: false,
        credential_revision: Some(9),
    };
    let security = AuditSummary::Security {
        password_changed: false,
        totp_changed: true,
        sessions_invalidated: true,
        credential_revision: Some(9),
    };
    for (kind, summary) in [
        (OperationKind::UserRoleChange, user),
        (OperationKind::UserTotpClear, security),
    ] {
        let root = AuditedOperation::new(
            OperationId::new(800).unwrap(),
            actor(7, UserRole::Admin),
            kind,
            OperationTarget::User { id: 8 },
            summary.clone(),
            100,
            Some(4),
            OperationLinks::default(),
        )
        .unwrap();
        assert_eq!(root.revision(), Some(4));
        assert!(serde_json::to_value(root.summary()).unwrap()["credential_revision"] == 9);
        let invalid = match summary {
            AuditSummary::User {
                is_enabled,
                role,
                limits_changed,
                ..
            } => AuditSummary::User {
                is_enabled,
                role,
                limits_changed,
                credential_revision: Some(-1),
            },
            AuditSummary::Security {
                password_changed,
                totp_changed,
                sessions_invalidated,
                ..
            } => AuditSummary::Security {
                password_changed,
                totp_changed,
                sessions_invalidated,
                credential_revision: Some(-1),
            },
            _ => unreachable!(),
        };
        assert!(!kind.accepts_summary(&invalid));
    }
}

#[test]
fn self_security_failures_bind_the_requested_user_and_cannot_become_business_commits() {
    for role in [UserRole::Admin, UserRole::Manager] {
        for kind in [
            OperationKind::SelfPasswordChange,
            OperationKind::SelfTotpSecretIssue,
            OperationKind::SelfTotpEnroll,
            OperationKind::SelfTotpReplace,
            OperationKind::SelfTotpDisable,
            OperationKind::SelfTotpRecovery,
            OperationKind::SelfLogoutAll,
        ] {
            let target = OperationTarget::Unresolved {
                target_kind: TargetKind::User,
                requested_id: Some(OperationId::new(7).unwrap()),
            };
            let root = AuditedOperation::new(
                OperationId::new(801).unwrap(),
                actor(7, role),
                kind,
                target,
                AuditSummary::Attempt {},
                100,
                None,
                OperationLinks::default(),
            )
            .unwrap();
            assert!(
                OperationStage::first(
                    &root,
                    OperationPhase::Failed,
                    OperationResult::Conflict,
                    100,
                    None
                )
                .is_ok()
            );
            assert!(
                OperationStage::first(
                    &root,
                    OperationPhase::Committed,
                    OperationResult::Committed,
                    100,
                    None
                )
                .is_err()
            );
            assert!(
                AuditedOperation::new(
                    OperationId::new(802).unwrap(),
                    actor(7, role),
                    kind,
                    OperationTarget::Unresolved {
                        target_kind: TargetKind::User,
                        requested_id: Some(OperationId::new(8).unwrap())
                    },
                    AuditSummary::Attempt {},
                    100,
                    None,
                    OperationLinks::default()
                )
                .is_err()
            );
        }
    }
    assert!(
        OperationActor::from_verified_identity(
            UserIdentity::try_new(9, "ordinary").unwrap(),
            UserRole::User
        )
        .is_err()
    );
}

#[test]
fn pricing_audit_preserves_zero_adjustments_and_rejects_out_of_range_amount_or_time() {
    let zero = AuditSummary::Pricing {
        version_id: None,
        factor_ppm: Some(0),
        currency: None,
        effective_from: Some(0),
    };
    assert!(OperationKind::PricingAdjustmentCreate.accepts_summary(&zero));
    let excessive = AuditSummary::Pricing {
        version_id: None,
        factor_ppm: Some(10_000_001),
        currency: None,
        effective_from: Some(1),
    };
    assert!(!OperationKind::PricingAdjustmentCreate.accepts_summary(&excessive));
    let invalid_time = AuditSummary::Pricing {
        version_id: Some(OperationId::new(9).unwrap()),
        factor_ppm: None,
        currency: Some(crate::cost::rate_card::CurrencyCode::parse("USD").unwrap()),
        effective_from: Some(-1),
    };
    assert!(!OperationKind::RateCardVersionCreate.accepts_summary(&invalid_time));
    assert!(serde_json::from_str::<AuditSummary>(r#"{"kind":"PRICING","version_id":9,"factor_ppm":null,"currency":"XXX","effective_from":1}"#).is_err());
}

#[test]
fn fx_audit_distinguishes_manual_rate_from_source_configuration_without_free_text() {
    let manual = AuditSummary::Fx {
        base_currency: Some(crate::cost::rate_card::CurrencyCode::parse("USD").unwrap()),
        quote_currency: Some(crate::cost::rate_card::CurrencyCode::parse("CNY").unwrap()),
        rate_numerator: Some(7),
        rate_denominator: Some(1),
        automatic_enabled: None,
    };
    assert!(OperationKind::FxManualRecord.accepts_summary(&manual));
    assert!(!OperationKind::FxSourceConfigure.accepts_summary(&manual));
    let configuration = AuditSummary::Fx {
        base_currency: None,
        quote_currency: None,
        rate_numerator: None,
        rate_denominator: None,
        automatic_enabled: Some(false),
    };
    assert!(OperationKind::FxSourceConfigure.accepts_summary(&configuration));
    assert!(!OperationKind::FxManualRecord.accepts_summary(&configuration));
    let invalid_rate = AuditSummary::Fx {
        base_currency: Some(crate::cost::rate_card::CurrencyCode::parse("USD").unwrap()),
        quote_currency: Some(crate::cost::rate_card::CurrencyCode::parse("USD").unwrap()),
        rate_numerator: Some(0),
        rate_denominator: Some(-1),
        automatic_enabled: None,
    };
    assert!(!OperationKind::FxManualRecord.accepts_summary(&invalid_rate));
    assert!(serde_json::from_str::<AuditSummary>(r#"{"kind":"FX","base_currency":null,"quote_currency":null,"rate_numerator":null,"rate_denominator":null,"automatic_enabled":true,"reason":"private"}"#).is_err());
}

#[test]
fn unresolved_attempts_cannot_claim_commit_access_or_execution_and_carry_no_body() {
    let operation = AuditedOperation::new(
        OperationId::new(90).unwrap(),
        actor(7, UserRole::Manager),
        OperationKind::ModelUpdate,
        OperationTarget::Unresolved {
            target_kind: TargetKind::PhysicalModel,
            requested_id: Some(OperationId::new(30).unwrap()),
        },
        AuditSummary::Attempt {},
        100,
        None,
        OperationLinks::default(),
    )
    .unwrap();
    for (phase, result) in [
        (OperationPhase::Committed, OperationResult::Committed),
        (OperationPhase::Started, OperationResult::Accepted),
        (
            OperationPhase::AccessAuthorized,
            OperationResult::Authorized,
        ),
    ] {
        assert!(OperationStage::first(&operation, phase, result, 100, None).is_err());
    }
    let failed = OperationStage::first(
        &operation,
        OperationPhase::Failed,
        OperationResult::Conflict,
        100,
        None,
    )
    .unwrap();
    assert!(
        failed
            .follow(
                OperationPhase::Committed,
                OperationResult::Committed,
                101,
                None
            )
            .is_err()
    );
    assert!(
        serde_json::from_str::<AuditSummary>(r#"{"kind":"ATTEMPT","body":"private"}"#).is_err()
    );
    assert!(
        AuditedOperation::new(
            OperationId::new(91).unwrap(),
            actor(7, UserRole::Manager),
            OperationKind::ModelUpdate,
            OperationTarget::PhysicalModel {
                provider_id: 20,
                id: 30
            },
            AuditSummary::Attempt {},
            100,
            None,
            OperationLinks::default()
        )
        .is_err()
    );
}

#[test]
fn billing_audit_summary_requires_a_paired_scene_and_profile_in_a_billing_command() {
    let valid = AuditSummary::Model {
        is_enabled: None,
        billing_changed: true,
        public_names_changed: false,
        billing_scene: Some(crate::model::BillingScene::Conversation),
        billing_profile_id: Some(OperationId::new(30).unwrap()),
    };
    assert!(OperationKind::ModelBillingUpdate.accepts_summary(&valid));
    assert!(OperationKind::ModelBatchUpdate.accepts_summary(&valid));
    assert!(!OperationKind::ModelCreate.accepts_summary(&valid));
    assert!(!OperationKind::LogicalModelUpdate.accepts_summary(&valid));
    let unpaired = AuditSummary::Model {
        is_enabled: None,
        billing_changed: true,
        public_names_changed: false,
        billing_scene: Some(crate::model::BillingScene::Conversation),
        billing_profile_id: None,
    };
    assert!(!OperationKind::ModelBillingUpdate.accepts_summary(&unpaired));
    let unchanged = AuditSummary::Model {
        is_enabled: None,
        billing_changed: false,
        public_names_changed: false,
        billing_scene: Some(crate::model::BillingScene::Conversation),
        billing_profile_id: Some(OperationId::new(30).unwrap()),
    };
    assert!(!OperationKind::ModelBillingUpdate.accepts_summary(&unchanged));
}

#[test]
fn batch_parent_is_bounded_and_never_substitutes_for_child_committed_facts() {
    let parent = |count| {
        AuditedOperation::new(
            OperationId::new(501).unwrap(),
            actor(7, UserRole::Manager),
            OperationKind::ModelBatchCommand,
            OperationTarget::ModelBatch {},
            AuditSummary::Batch { item_count: count },
            100,
            None,
            OperationLinks::default(),
        )
    };
    assert!(parent(0).is_err());
    assert!(parent(101).is_err());
    let parent = parent(2).unwrap();
    assert!(
        OperationStage::first(
            &parent,
            OperationPhase::Committed,
            OperationResult::Committed,
            100,
            None
        )
        .is_err()
    );
    let started = OperationStage::first(
        &parent,
        OperationPhase::Started,
        OperationResult::Accepted,
        100,
        None,
    )
    .unwrap();
    let failed = started
        .follow(
            OperationPhase::Failed,
            OperationResult::RuntimeSyncFailed,
            101,
            None,
        )
        .unwrap();
    assert_eq!(failed.phase(), OperationPhase::Failed);
    let child = AuditedOperation::new(
        OperationId::new(502).unwrap(),
        parent.actor().clone(),
        OperationKind::ModelBatchUpdate,
        OperationTarget::PhysicalModel {
            provider_id: 20,
            id: 30,
        },
        AuditSummary::Model {
            is_enabled: Some(true),
            billing_changed: false,
            public_names_changed: false,
            billing_scene: None,
            billing_profile_id: None,
        },
        100,
        Some(1),
        OperationLinks {
            parent_operation_id: Some(parent.id()),
            request_id: None,
        },
    )
    .unwrap();
    let committed = OperationStage::first(
        &child,
        OperationPhase::Committed,
        OperationResult::Committed,
        100,
        None,
    )
    .unwrap();
    assert_eq!(committed.phase(), OperationPhase::Committed);
    assert_eq!(child.links().parent_operation_id, Some(parent.id()));
    assert!(
        OperationReadScope::from_verified_actor(actor(8, UserRole::Manager))
            .allows(parent.kind(), 7)
    );
    assert!(
        serde_json::from_str::<AuditSummary>(r#"{"kind":"BATCH","item_count":2,"body":"private"}"#)
            .is_err()
    );
}

fn provider_operation() -> AuditedOperation {
    AuditedOperation::new(
        OperationId::new(100).unwrap(),
        actor(7, UserRole::Manager),
        OperationKind::ProviderUpdate,
        OperationTarget::Provider { id: 20 },
        AuditSummary::Provider {
            is_enabled: Some(true),
            channel: None,
            credential_changed: false,
            balance_config_changed: true,
        },
        1_790_924_000_000,
        Some(3),
        OperationLinks::default(),
    )
    .unwrap()
}

#[test]
fn operation_audit_actor_requires_a_management_identity_and_keeps_frozen_username() {
    assert_eq!(
        OperationActor::from_verified_identity(
            UserIdentity::try_new(7, "user").unwrap(),
            UserRole::User
        ),
        Err(OperationAuditError::Forbidden)
    );
    assert!(UserIdentity::try_new(7, "https://secret.example").is_err());
    let frozen = actor(7, UserRole::Manager);
    let encoded = serde_json::to_value(&frozen).unwrap();
    assert_eq!(encoded["identity"]["user_id"], 7);
    assert_eq!(encoded["identity"]["username"], "operator");
    assert_eq!(encoded["role"], "manager");
    assert_eq!(encoded.as_object().unwrap().len(), 2);
}

#[test]
fn operation_audit_ids_and_unknown_categories_are_rejected() {
    for bad in [i64::MIN, -1, 0] {
        assert_eq!(OperationId::new(bad), Err(OperationAuditError::InvalidId));
        assert!(serde_json::from_str::<OperationId>(&bad.to_string()).is_err());
    }
    for bad in [
        "REPLAY",
        "CUSTOM",
        "provider_update",
        "SYSTEM_CONFIG_UPDATE",
    ] {
        assert!(serde_json::from_value::<OperationKind>(serde_json::json!(bad)).is_err());
    }
    let mut seen = std::collections::HashSet::new();
    for kind in OperationKind::ALL {
        let wire = serde_json::to_string(kind).unwrap();
        assert!(seen.insert(wire.clone()));
        assert_eq!(serde_json::from_str::<OperationKind>(&wire).unwrap(), *kind);
        assert!(UserRole::Admin.allows(kind.permission()));
    }
    assert!(seen.len() > 60);
}

#[test]
fn operation_audit_summaries_reject_secret_body_url_header_and_generic_dto_fields() {
    for field in [
        "secret", "password", "body", "url", "headers", "dto", "diff", "reason",
    ] {
        for mut payload in [
            serde_json::json!({"kind":"PROVIDER", "is_enabled":true, "channel":null,
                "credential_changed":true, "balance_config_changed":false}),
            serde_json::json!({"kind":"ACCESS"}),
            serde_json::json!({"kind":"EXECUTION"}),
            serde_json::json!({"kind":"SECURITY", "password_changed":true,
                "totp_changed":false, "sessions_invalidated":true}),
        ] {
            payload[field] = serde_json::json!("secret-bearing arbitrary input");
            assert!(
                serde_json::from_value::<AuditSummary>(payload.clone()).is_err(),
                "{payload}"
            );
        }
    }
    assert!(
        serde_json::from_value::<AuditSummary>(serde_json::json!({
            "kind":"PROVIDER", "is_enabled":true, "channel":"https://example.test",
            "credential_changed":false, "balance_config_changed":false
        }))
        .is_err()
    );
}

#[test]
fn operation_audit_manager_reads_other_actors_granted_work_but_no_account_governance() {
    let manager = OperationReadScope::from_verified_actor(actor(7, UserRole::Manager));
    let admin = OperationReadScope::from_verified_actor(actor(1, UserRole::Admin));
    for kind in OperationKind::ALL {
        assert!(admin.allows(*kind, 99), "{kind:?}");
        assert_eq!(
            manager.allows(*kind, 99),
            UserRole::Manager.allows(kind.permission()) && !kind.is_self(),
            "{kind:?}"
        );
        assert_eq!(
            manager.allows(*kind, 7),
            UserRole::Manager.allows(kind.permission()),
            "{kind:?}"
        );
        assert!(!manager.allows(*kind, 0));
    }
    for kind in [
        OperationKind::UserKeyReveal,
        OperationKind::UserRoleChange,
        OperationKind::UserWalletAdjust,
        OperationKind::NotificationSettingsUpdate,
        OperationKind::DiagnosticSettingsUpdate,
    ] {
        assert!(!manager.allows(kind, 7));
    }
    for kind in [
        OperationKind::ProviderCredentialReveal,
        OperationKind::ArtifactRead,
        OperationKind::DiagnosticExecute,
        OperationKind::FxRefresh,
    ] {
        assert!(manager.allows(kind, 99));
    }
    assert_eq!(admin.permitted_kinds().count(), OperationKind::ALL.len());
}

#[test]
fn operation_audit_self_security_cannot_target_another_user_even_for_admin() {
    for role in [UserRole::Admin, UserRole::Manager] {
        for kind in OperationKind::ALL
            .iter()
            .copied()
            .filter(|kind| kind.is_self())
        {
            for (id, expected) in [(7, true), (8, false)] {
                let result = AuditedOperation::new(
                    OperationId::new(100).unwrap(),
                    actor(7, role),
                    kind,
                    OperationTarget::User { id },
                    if kind == OperationKind::SelfTotpSecretIssue {
                        AuditSummary::Access {}
                    } else {
                        AuditSummary::Security {
                            password_changed: true,
                            totp_changed: false,
                            sessions_invalidated: true,
                            credential_revision: None,
                        }
                    },
                    100,
                    None,
                    OperationLinks::default(),
                );
                assert_eq!(result.is_ok(), expected, "{role:?}/{kind:?}/{id}");
                if !expected {
                    assert_eq!(result, Err(OperationAuditError::Forbidden));
                }
            }
        }
    }
}

#[test]
fn operation_audit_root_rejects_wrong_target_summary_revision_and_self_link() {
    let root = provider_operation();
    for (target, summary, time, revision, links, expected) in [
        (
            OperationTarget::Provider { id: 0 },
            root.summary().clone(),
            root.occurred_at(),
            None,
            OperationLinks::default(),
            OperationAuditError::InvalidTarget,
        ),
        (
            OperationTarget::User { id: 7 },
            root.summary().clone(),
            root.occurred_at(),
            None,
            OperationLinks::default(),
            OperationAuditError::ContractMismatch,
        ),
        (
            root.target().clone(),
            AuditSummary::Access {},
            root.occurred_at(),
            None,
            OperationLinks::default(),
            OperationAuditError::ContractMismatch,
        ),
        (
            root.target().clone(),
            root.summary().clone(),
            -1,
            None,
            OperationLinks::default(),
            OperationAuditError::InvalidState,
        ),
        (
            root.target().clone(),
            root.summary().clone(),
            root.occurred_at(),
            Some(-1),
            OperationLinks::default(),
            OperationAuditError::InvalidState,
        ),
        (
            root.target().clone(),
            root.summary().clone(),
            root.occurred_at(),
            None,
            OperationLinks {
                parent_operation_id: Some(root.id()),
                request_id: None,
            },
            OperationAuditError::InvalidLink,
        ),
    ] {
        assert_eq!(
            AuditedOperation::new(
                root.id(),
                root.actor().clone(),
                root.kind(),
                target,
                summary,
                time,
                revision,
                links
            ),
            Err(expected)
        );
    }
}

#[test]
fn operation_audit_target_ids_and_nested_fields_are_checked() {
    for target in [
        OperationTarget::ProviderCredential {
            provider_id: 0,
            id: 1,
        },
        OperationTarget::PhysicalModel {
            provider_id: 1,
            id: -1,
        },
        OperationTarget::RequestPatch {
            provider_id: 1,
            model_id: Some(0),
            id: 1,
        },
        OperationTarget::UserKey { user_id: 0, id: 1 },
        OperationTarget::Diagnostics {
            provider_id: 1,
            model_id: 0,
        },
    ] {
        assert_eq!(target.validate(), Err(OperationAuditError::InvalidTarget));
    }
    for payload in [
        serde_json::json!({"kind":"PROVIDER", "id":1, "secret":"injected"}),
        serde_json::json!({"kind":"FX", "url":"injected"}),
    ] {
        assert!(
            serde_json::from_value::<OperationTarget>(payload.clone()).is_err(),
            "{payload}"
        );
    }
    assert!(
        serde_json::from_value::<OperationLinks>(serde_json::json!({
            "parent_operation_id":null, "request_id":null, "actor":{"user_id":1}
        }))
        .is_err()
    );
}

#[test]
fn operation_audit_denied_attempt_cannot_be_promoted_to_execution() {
    for role in [UserRole::Admin, UserRole::Manager] {
        let denied = AuditedOperation::denied_attempt(
            OperationId::new(200).unwrap(),
            actor(7, role),
            OperationKind::UserRoleChange,
            OperationTarget::User { id: 8 },
            AuditSummary::User {
                is_enabled: None,
                role: Some(UserRole::Manager),
                limits_changed: false,
                credential_revision: None,
            },
            100,
            None,
            OperationLinks::default(),
        )
        .unwrap();
        let stage = OperationStage::first(
            &denied,
            OperationPhase::Denied,
            OperationResult::Forbidden,
            100,
            None,
        )
        .unwrap();
        assert_eq!(
            stage.follow(
                OperationPhase::Committed,
                OperationResult::Committed,
                101,
                None
            ),
            Err(OperationAuditError::InvalidTransition)
        );
        assert_eq!(
            OperationStage::first(
                &denied,
                OperationPhase::Committed,
                OperationResult::Committed,
                100,
                None
            ),
            Err(OperationAuditError::Forbidden)
        );
    }
}

#[test]
fn operation_audit_committed_change_cannot_be_described_as_a_rollback() {
    let root = provider_operation();
    let committed = OperationStage::first(
        &root,
        OperationPhase::Committed,
        OperationResult::Committed,
        root.occurred_at(),
        None,
    )
    .unwrap();
    let sync_failed = committed
        .follow(
            OperationPhase::CommittedSyncFailed,
            OperationResult::RuntimeSyncFailed,
            root.occurred_at() + 1,
            None,
        )
        .unwrap();
    assert_eq!(committed.sequence(), 0);
    assert_eq!(sync_failed.sequence(), 1);
    assert_eq!(committed.phase(), OperationPhase::Committed);
    assert_eq!(sync_failed.result(), OperationResult::RuntimeSyncFailed);
    assert_eq!(
        committed.follow(
            OperationPhase::Failed,
            OperationResult::Cancelled,
            root.occurred_at() + 1,
            None
        ),
        Err(OperationAuditError::InvalidTransition)
    );
    assert_eq!(
        sync_failed.follow(
            OperationPhase::Committed,
            OperationResult::Committed,
            root.occurred_at() + 2,
            None
        ),
        Err(OperationAuditError::InvalidTransition)
    );
}

#[test]
fn operation_audit_access_authorization_is_not_complete_transfer() {
    let root = AuditedOperation::new(
        OperationId::new(100).unwrap(),
        actor(7, UserRole::Manager),
        OperationKind::ProviderCredentialReveal,
        OperationTarget::ProviderCredential {
            provider_id: 20,
            id: 30,
        },
        AuditSummary::Access {},
        100,
        None,
        OperationLinks::default(),
    )
    .unwrap();
    let authorized = OperationStage::first(
        &root,
        OperationPhase::AccessAuthorized,
        OperationResult::Authorized,
        100,
        None,
    )
    .unwrap();
    assert_eq!(
        authorized.follow(
            OperationPhase::ReadCompleted,
            OperationResult::Completed,
            101,
            None
        ),
        Err(OperationAuditError::InvalidTransition)
    );
    let started = authorized
        .follow(
            OperationPhase::ReadStarted,
            OperationResult::Accepted,
            101,
            None,
        )
        .unwrap();
    let interrupted = started
        .follow(
            OperationPhase::ReadInterrupted,
            OperationResult::Cancelled,
            102,
            None,
        )
        .unwrap();
    assert_eq!(interrupted.phase(), OperationPhase::ReadInterrupted);
    assert_eq!(
        started
            .follow(
                OperationPhase::ReadCompleted,
                OperationResult::Completed,
                102,
                None
            )
            .unwrap()
            .sequence(),
        2
    );
    assert_eq!(
        OperationStage::first(
            &root,
            OperationPhase::Committed,
            OperationResult::Committed,
            100,
            None
        ),
        Err(OperationAuditError::InvalidTransition)
    );
}

#[test]
fn operation_audit_external_execution_can_end_unknown_without_claiming_completion() {
    let root = AuditedOperation::new(
        OperationId::new(100).unwrap(),
        actor(7, UserRole::Manager),
        OperationKind::FxRefresh,
        OperationTarget::Fx {},
        AuditSummary::Execution {},
        100,
        None,
        OperationLinks::default(),
    )
    .unwrap();
    let started = OperationStage::first(
        &root,
        OperationPhase::Started,
        OperationResult::Accepted,
        100,
        None,
    )
    .unwrap();
    assert_eq!(
        started
            .follow(OperationPhase::Unknown, OperationResult::Unknown, 101, None)
            .unwrap()
            .phase(),
        OperationPhase::Unknown
    );
    assert_eq!(
        started.follow(
            OperationPhase::Committed,
            OperationResult::Committed,
            101,
            None
        ),
        Err(OperationAuditError::InvalidTransition)
    );
    assert_eq!(
        OperationStage::first(
            &root,
            OperationPhase::Succeeded,
            OperationResult::Completed,
            100,
            None
        ),
        Err(OperationAuditError::InvalidTransition)
    );
    assert_eq!(
        OperationStage::first(
            &root,
            OperationPhase::Started,
            OperationResult::Completed,
            100,
            None
        ),
        Err(OperationAuditError::InvalidTransition)
    );
}

#[test]
fn operation_audit_stage_time_and_request_correlation_cannot_move_back_or_switch() {
    let root = provider_operation();
    assert_eq!(
        OperationStage::first(
            &root,
            OperationPhase::Committed,
            OperationResult::Committed,
            root.occurred_at() - 1,
            None
        ),
        Err(OperationAuditError::InvalidState)
    );
    let request =
        crate::request_evidence::RequestRecordId::parse("018fa7d8-6a00-7c9a-8f7e-111111111111")
            .unwrap();
    let other =
        crate::request_evidence::RequestRecordId::parse("018fa7d8-6a00-7c9a-8f7e-222222222222")
            .unwrap();
    let committed = OperationStage::first(
        &root,
        OperationPhase::Committed,
        OperationResult::Committed,
        root.occurred_at(),
        Some(request.clone()),
    )
    .unwrap();
    assert_eq!(
        committed.follow(
            OperationPhase::RuntimeSynchronized,
            OperationResult::Completed,
            root.occurred_at() - 1,
            None
        ),
        Err(OperationAuditError::InvalidState)
    );
    assert_eq!(
        committed.follow(
            OperationPhase::RuntimeSynchronized,
            OperationResult::Completed,
            root.occurred_at() + 1,
            Some(other)
        ),
        Err(OperationAuditError::InvalidLink)
    );
    assert_eq!(
        committed
            .follow(
                OperationPhase::RuntimeSynchronized,
                OperationResult::Completed,
                root.occurred_at() + 1,
                None
            )
            .unwrap()
            .request_id(),
        Some(&request)
    );
}

#[test]
fn operation_audit_correlation_revalidates_the_shared_unchecked_uuid_decoder() {
    let request: crate::request_evidence::RequestRecordId =
        serde_json::from_str(r#""https://secret.example/body""#).unwrap();
    let root = provider_operation();
    assert_eq!(
        AuditedOperation::new(
            root.id(),
            root.actor().clone(),
            root.kind(),
            root.target().clone(),
            root.summary().clone(),
            root.occurred_at(),
            None,
            OperationLinks {
                parent_operation_id: None,
                request_id: Some(request.clone())
            }
        ),
        Err(OperationAuditError::InvalidLink)
    );
    assert_eq!(
        OperationStage::first(
            &root,
            OperationPhase::Committed,
            OperationResult::Committed,
            root.occurred_at(),
            Some(request)
        ),
        Err(OperationAuditError::InvalidLink)
    );
}

#[test]
fn provider_current_summary_excludes_retired_balance_while_old_records_stay_readable() {
    let old = serde_json::json!({"kind":"PROVIDER","is_enabled":true,"channel":"OPENAI","credential_changed":false,"balance_config_changed":true});
    let parsed: AuditSummary = serde_json::from_value(old.clone()).unwrap();
    assert!(OperationKind::ProviderUpdate.accepts_summary(&parsed));
    assert_eq!(serde_json::to_value(&parsed).unwrap(), old);
    let current = AuditSummary::ProviderConfig {
        is_enabled: Some(true),
        channel: Some(crate::channel::ChannelType::Openai),
        credential_changed: false,
        name_changed: true,
        config_changed: false,
    };
    assert!(OperationKind::ProviderUpdate.accepts_summary(&current));
    assert!(!OperationKind::UserUpdate.accepts_summary(&current));
    let mut value = serde_json::to_value(current).unwrap();
    assert!(value.get("balance_config_changed").is_none());
    value["balance_config_changed"] = serde_json::json!(false);
    assert!(serde_json::from_value::<AuditSummary>(value).is_err());
    assert_eq!(
        OperationKind::ProviderUpdate.permission(),
        crate::user::UserOperation::ProviderManagement
    );
}

#[test]
fn user_owned_audit_targets_preserve_only_real_historical_ids() {
    for kind in ["USER_WALLET", "USER_PLAN"] {
        for (wire, historical) in [
            (serde_json::json!({"kind":kind,"user_id":8}), None),
            (
                serde_json::json!({"kind":kind,"user_id":8,"id":900}),
                Some(900),
            ),
        ] {
            let target: OperationTarget = serde_json::from_value(wire.clone()).unwrap();
            target.validate().unwrap();
            assert_eq!(target.user_id(), Some(8));
            assert_eq!(serde_json::to_value(&target).unwrap(), wire);
            match target {
                OperationTarget::UserWallet { id, .. } | OperationTarget::UserPlan { id, .. } => {
                    assert_eq!(id, historical)
                }
                _ => unreachable!(),
            }
        }
        for wire in [
            serde_json::json!({"kind":kind,"user_id":0}),
            serde_json::json!({"kind":kind,"user_id":8,"id":0}),
        ] {
            assert!(
                serde_json::from_value::<OperationTarget>(wire)
                    .unwrap()
                    .validate()
                    .is_err()
            );
        }
    }
    assert!(
        serde_json::from_value::<OperationTarget>(
            serde_json::json!({"kind":"USER_KEY","user_id":8})
        )
        .is_err()
    );
}
