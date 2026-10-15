use super::*;

fn group(id: i64, default_action: GroupAction, rules: Vec<GroupModelRule>) -> UserGroup {
    UserGroup::try_new(
        UserGroupState {
            id,
            name: format!("group-{id}"),
            description: None,
            default_action,
            is_enabled: true,
            revision: 0,
            created_at: 1,
            updated_at: 1,
            deleted_at: None,
        },
        rules,
    )
    .unwrap()
}

fn rule(effect: GroupAction, target: GroupRuleTarget) -> GroupModelRule {
    GroupModelRule::try_new(effect, target).unwrap()
}

fn members(ids: &[i64]) -> Vec<UserGroupMember> {
    ids.iter()
        .map(|id| UserGroupMember::try_new(7, *id).unwrap())
        .collect()
}

fn physical() -> PhysicalModelIdentity {
    PhysicalModelIdentity::try_new(11, 22).unwrap()
}

#[test]
fn logical_passthrough_truth_table_preserves_direct_and_explicit_deny_boundaries() {
    use LayerDecision::{DefaultAllow, Deny, ExplicitAllow, ExplicitDeny};
    for physical in [ExplicitDeny, ExplicitAllow, DefaultAllow, Deny] {
        assert_eq!(
            ModelAccessDecision {
                physical,
                logical: None
            }
            .is_allowed(),
            matches!(physical, ExplicitAllow | DefaultAllow),
        );
        for logical in [ExplicitDeny, ExplicitAllow, DefaultAllow, Deny] {
            assert_eq!(
                ModelAccessDecision {
                    physical,
                    logical: Some(logical)
                }
                .is_allowed(),
                physical != ExplicitDeny && matches!(logical, ExplicitAllow | DefaultAllow),
                "physical={physical:?}, logical={logical:?}",
            );
        }
    }
}

#[test]
fn logical_only_grant_cannot_authorize_direct_other_alias_or_independent_tool() {
    let groups = [group(
        1,
        GroupAction::Deny,
        vec![rule(GroupAction::Allow, GroupRuleTarget::LogicalModel(33))],
    )];
    let evaluate = |target| evaluate_user_model_access(7, &members(&[1]), &groups, target);
    assert!(evaluate(ModelAccessTarget::logical(33, physical()).unwrap()).is_allowed());
    for target in [
        ModelAccessTarget::Direct(physical()),
        ModelAccessTarget::logical(34, physical()).unwrap(),
        ModelAccessTarget::Direct(PhysicalModelIdentity::try_new(11, 23).unwrap()),
    ] {
        assert!(!evaluate(target).is_allowed());
    }
    for target in [
        ModelAccessTarget::Direct(physical()),
        ModelAccessTarget::logical(33, physical()).unwrap(),
    ] {
        assert!(!evaluate_user_model_access(7, &[], &groups, target).is_allowed());
        let mut disabled = groups.clone();
        disabled[0].state.is_enabled = false;
        assert!(!evaluate_user_model_access(7, &members(&[1]), &disabled, target).is_allowed());
    }
    for target in [
        GroupRuleTarget::Provider(11),
        GroupRuleTarget::Model(22),
        GroupRuleTarget::LogicalModel(33),
    ] {
        let mut denied = groups.to_vec();
        denied.push(group(
            2,
            GroupAction::Allow,
            vec![rule(GroupAction::Deny, target)],
        ));
        assert!(
            !evaluate_user_model_access(
                7,
                &members(&[1, 2]),
                &denied,
                ModelAccessTarget::logical(33, physical()).unwrap()
            )
            .is_allowed()
        );
    }
}

#[test]
fn explicit_deny_beats_allow_and_default_across_groups_and_targets() {
    let allow = group(
        1,
        GroupAction::Allow,
        vec![rule(GroupAction::Allow, GroupRuleTarget::Model(22))],
    );
    let deny = group(
        2,
        GroupAction::Deny,
        vec![rule(GroupAction::Deny, GroupRuleTarget::Provider(11))],
    );
    let groups = [allow, deny];
    let decision = evaluate_user_model_access(
        7,
        &members(&[1, 2]),
        &groups,
        ModelAccessTarget::Direct(physical()),
    );
    assert_eq!(decision.physical, LayerDecision::ExplicitDeny);
    assert!(!decision.is_allowed());

    let reverse = evaluate_user_model_access(
        7,
        &members(&[2, 1]),
        &groups.iter().rev().cloned().collect::<Vec<_>>(),
        ModelAccessTarget::Direct(physical()),
    );
    assert_eq!(decision, reverse);
}

#[test]
fn explicit_allow_beats_other_groups_default_deny() {
    let groups = [
        group(1, GroupAction::Deny, vec![]),
        group(
            2,
            GroupAction::Deny,
            vec![rule(GroupAction::Allow, GroupRuleTarget::Model(22))],
        ),
    ];
    let decision = evaluate_user_model_access(
        7,
        &members(&[1, 2]),
        &groups,
        ModelAccessTarget::Direct(physical()),
    );
    assert_eq!(decision.physical, LayerDecision::ExplicitAllow);
    assert!(decision.is_allowed());
}

#[test]
fn logical_and_physical_layers_can_be_granted_by_different_groups() {
    let groups = [
        group(
            1,
            GroupAction::Deny,
            vec![rule(GroupAction::Allow, GroupRuleTarget::LogicalModel(33))],
        ),
        group(
            2,
            GroupAction::Deny,
            vec![rule(GroupAction::Allow, GroupRuleTarget::Provider(11))],
        ),
    ];
    let target = ModelAccessTarget::logical(33, physical()).unwrap();
    let both = evaluate_user_model_access(7, &members(&[1, 2]), &groups, target);
    assert_eq!(both.logical, Some(LayerDecision::ExplicitAllow));
    assert_eq!(both.physical, LayerDecision::ExplicitAllow);
    assert!(both.is_allowed());

    let logical_only = evaluate_user_model_access(7, &members(&[1]), &groups, target);
    assert_eq!(logical_only.physical, LayerDecision::Deny);
    assert!(logical_only.is_allowed());
    assert!(!evaluate_user_model_access(7, &members(&[2]), &groups, target).is_allowed());

    let mut blocked = groups.to_vec();
    blocked.push(group(
        3,
        GroupAction::Allow,
        vec![rule(GroupAction::Deny, GroupRuleTarget::Model(22))],
    ));
    assert!(!evaluate_user_model_access(7, &members(&[1, 2, 3]), &blocked, target).is_allowed());
}

#[test]
fn duplicate_rules_and_reordering_do_not_change_outcome() {
    let mut first = group(
        1,
        GroupAction::Allow,
        vec![
            rule(GroupAction::Allow, GroupRuleTarget::Provider(11)),
            rule(GroupAction::Deny, GroupRuleTarget::Model(22)),
        ],
    );
    let expected = evaluate_user_model_access(
        7,
        &members(&[1, 1]),
        &[first.clone()],
        ModelAccessTarget::Direct(physical()),
    );
    first.rules.reverse();
    first.rules.extend(first.rules.clone());
    let actual = evaluate_user_model_access(
        7,
        &members(&[1]),
        &[first],
        ModelAccessTarget::Direct(physical()),
    );
    assert_eq!(actual, expected);
    assert_eq!(actual.physical, LayerDecision::ExplicitDeny);
}

#[test]
fn inactive_groups_and_nonmembers_contribute_nothing() {
    let granted = group(1, GroupAction::Allow, vec![]);
    let mut disabled = granted.clone();
    disabled.state.is_enabled = false;
    let mut deleted = granted.clone();
    deleted.state.deleted_at = Some(2);
    let target = ModelAccessTarget::Direct(physical());
    for inactive in [disabled, deleted] {
        let result = evaluate_user_model_access(7, &members(&[1]), &[inactive], target);
        assert_eq!(result.physical, LayerDecision::Deny);
    }
    assert_eq!(
        evaluate_user_model_access(7, &[], &[granted.clone()], target).physical,
        LayerDecision::Deny
    );
    assert_eq!(
        evaluate_user_model_access(8, &members(&[1]), &[granted], target).physical,
        LayerDecision::Deny
    );
}

#[test]
fn identity_survives_rename_and_disabled_group_never_grants() {
    let mut granted = group(1, GroupAction::Allow, vec![]);
    let before = evaluate_user_model_access(
        7,
        &members(&[1]),
        &[granted.clone()],
        ModelAccessTarget::Direct(physical()),
    );
    granted.state.name = "renamed".into();
    let after = evaluate_user_model_access(
        7,
        &members(&[1]),
        &[granted.clone()],
        ModelAccessTarget::Direct(physical()),
    );
    assert_eq!(before, after);
    granted.state.is_enabled = false;
    assert_eq!(
        evaluate_user_model_access(
            7,
            &members(&[1]),
            &[granted],
            ModelAccessTarget::Direct(physical())
        )
        .physical,
        LayerDecision::Deny
    );
}

#[test]
fn invalid_stable_ids_and_group_state_are_rejected() {
    assert_eq!(
        UserGroupMember::try_new(0, 1),
        Err(UserGroupError::InvalidId)
    );
    assert_eq!(
        GroupModelRule::try_new(GroupAction::Allow, GroupRuleTarget::Model(0)),
        Err(UserGroupError::InvalidId)
    );
    assert_eq!(
        ModelAccessTarget::logical(0, physical()),
        Err(UserGroupError::InvalidId)
    );
    let mut state = group(1, GroupAction::Deny, vec![]).state;
    state.name = " ".into();
    assert_eq!(state.validate(), Err(UserGroupError::InvalidName));
}

#[test]
fn phase1_membership_delta_is_positive_disjoint_deduplicated_and_idempotent() {
    let delta = super::MembershipDelta {
        add_group_ids: vec![2, 2, 3],
        remove_group_ids: vec![1, 1, 9],
    };
    assert_eq!(delta.apply_to(&[1, 2, 4]).unwrap(), [2, 3, 4]);
    assert_eq!(delta.apply_to(&[2, 3, 4]).unwrap(), [2, 3, 4]);
    assert!(
        super::MembershipDelta {
            add_group_ids: vec![0],
            remove_group_ids: vec![]
        }
        .validate()
        .is_err()
    );
    assert!(
        super::MembershipDelta {
            add_group_ids: vec![1],
            remove_group_ids: vec![1]
        }
        .validate()
        .is_err()
    );
}
