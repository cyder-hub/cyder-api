use super::*;
fn profile() -> VersionedModelAccountingProfile {
    VersionedModelAccountingProfile {
        root: ModelAccountingProfileRoot {
            id: 10,
            model_id: 20,
            scene: BillingScene::Conversation,
            current_version_id: 9000,
            revision: 2,
            created_at: 1,
            updated_at: 2,
        },
        current: ModelAccountingProfileVersion {
            id: 9000,
            profile_id: 10,
            model_id: 20,
            accounting_mode: AccountingMode::CostOnly,
            rate_card_id: None,
            created_at: 2,
        },
    }
}
#[test]
fn six_column_wire_is_closed_and_new_default_is_cost_only() {
    assert_eq!(
        ModelAccountingProfileDraft::default().accounting_mode,
        AccountingMode::CostOnly
    );
    let value = serde_json::to_value(profile().current).unwrap();
    assert_eq!(value.as_object().unwrap().len(), 6);
    for field in ["version_no", "billing_mode", "mode"] {
        let mut invalid = value.clone();
        invalid[field] = serde_json::json!(1);
        assert!(serde_json::from_value::<ModelAccountingProfileVersion>(invalid).is_err());
    }
    for retired in ["FREE", "METERED", "UNKNOWN"] {
        assert!(
            serde_json::from_value::<ModelAccountingProfileDraft>(
                serde_json::json!({"accounting_mode":retired})
            )
            .is_err()
        );
    }
}
#[test]
fn all_four_modes_require_wallet_binding_and_scene_ownership() {
    for mode in AccountingMode::ALL {
        for id in [None, Some(40)] {
            let draft = ModelAccountingProfileDraft {
                accounting_mode: mode,
                rate_card_id: id,
            };
            assert_eq!(
                draft.validate_admin_binding().is_ok(),
                !mode.requires_wallet() || id.is_some()
            );
            for target in [
                None,
                Some(AccountingRateCardBinding {
                    id: 40,
                    scene: BillingScene::Conversation,
                }),
                Some(AccountingRateCardBinding {
                    id: 41,
                    scene: BillingScene::Conversation,
                }),
                Some(AccountingRateCardBinding {
                    id: 40,
                    scene: BillingScene::ImageGeneration,
                }),
            ] {
                let owns_target = match (id, target) {
                    (None, None) => true,
                    (Some(id), Some(card)) => {
                        id == card.id && card.scene == BillingScene::Conversation
                    }
                    _ => false,
                };
                assert_eq!(
                    draft
                        .validate_binding(BillingScene::Conversation, target)
                        .is_ok(),
                    (!mode.requires_wallet() || id.is_some()) && owns_target
                );
            }
        }
    }
    assert!(
        ModelAccountingProfileDraft {
            accounting_mode: AccountingMode::CostOnly,
            rate_card_id: Some(0)
        }
        .validate_admin_binding()
        .is_err()
    );
}
#[test]
fn real_noop_has_identity_and_cas_without_allocating_a_version() {
    let current = profile();
    let plan = current
        .plan_update(2, 0, 3, ModelAccountingProfileDraft::default())
        .unwrap();
    assert_eq!(
        plan,
        ModelAccountingProfileMutationPlan::Noop {
            profile_id: 10,
            model_id: 20,
            expected_revision: 2,
            current_version_id: 9000
        }
    );
    current.validate_plan(&plan, 3).unwrap();
    let mut changed = current.clone();
    changed.root.revision = 3;
    assert_eq!(
        changed.validate_plan(&plan, 3),
        Err(CapabilityContractError::RevisionConflict)
    );
    if let ModelAccountingProfileMutationPlan::Noop { profile_id, .. } = plan {
        assert_eq!(profile_id, 10);
    }
    assert_eq!(current.root.current_version_id, 9000);
}
#[test]
fn change_uses_actual_id_and_checked_root_revision() {
    let mut current = profile();
    current.root.revision = i64::MAX - 1;
    let plan = current
        .plan_update(
            i64::MAX - 1,
            100,
            3,
            ModelAccountingProfileDraft {
                accounting_mode: AccountingMode::ValuationOnly,
                rate_card_id: None,
            },
        )
        .unwrap();
    current.validate_plan(&plan, 3).unwrap();
    let ModelAccountingProfileMutationPlan::AppendVersion {
        new_revision,
        version,
        ..
    } = plan
    else {
        panic!("append")
    };
    assert_eq!(new_revision, i64::MAX);
    assert_eq!(version.id, 100);
    assert_eq!(current.current.id, 9000);
    current.root.revision = i64::MAX;
    assert_eq!(
        current.plan_update(
            i64::MAX,
            101,
            3,
            ModelAccountingProfileDraft {
                accounting_mode: AccountingMode::ValuationOnly,
                rate_card_id: None
            }
        ),
        Err(CapabilityContractError::Overflow)
    );
    assert!(
        current
            .plan_update(i64::MAX, 0, 3, ModelAccountingProfileDraft::default())
            .is_ok()
    );
}
#[test]
fn ownership_time_and_forged_plans_fail_closed() {
    let current = profile();
    let draft = ModelAccountingProfileDraft {
        accounting_mode: AccountingMode::ValuationOnly,
        rate_card_id: None,
    };
    for id in [0, -1, 9000] {
        assert!(current.plan_update(2, id, 3, draft.clone()).is_err());
    }
    assert!(current.plan_update(1, 100, 3, draft.clone()).is_err());
    assert!(current.plan_update(2, 100, 1, draft.clone()).is_err());
    let mut plan = current.plan_update(2, 100, 3, draft).unwrap();
    if let ModelAccountingProfileMutationPlan::AppendVersion { version, .. } = &mut plan {
        version.model_id = 99;
    }
    assert!(current.validate_plan(&plan, 3).is_err());
    let mut bad = current.clone();
    bad.current.accounting_mode = AccountingMode::WalletOnly;
    assert_eq!(
        bad.validate(),
        Err(CapabilityContractError::WalletRequiresRateCard)
    );
}
