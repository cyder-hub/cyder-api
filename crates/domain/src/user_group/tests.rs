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

    for only_one in [members(&[1]), members(&[2])] {
        assert!(!evaluate_user_model_access(7, &only_one, &groups, target).is_allowed());
    }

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
fn identity_survives_rename_and_default_only_selects_active_group() {
    let mut granted = group(1, GroupAction::Allow, vec![]);
    let policy = UserModelAccessPolicy {
        default_group_id: Some(1),
        access_revision: 2,
        updated_at: 3,
    };
    assert_eq!(
        policy.effective_default_group_id(&[granted.clone()]),
        Some(1)
    );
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
    assert_eq!(policy.effective_default_group_id(&[granted]), None);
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
