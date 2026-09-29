use super::*;

fn draft(user: &UserRoot) -> UserUpdateDraft {
    let state = user.state();
    UserUpdateDraft {
        nickname: state.nickname,
        is_enabled: state.is_enabled,
        rate_limit_rpm: state.rate_limit_rpm,
        max_concurrent_requests: state.max_concurrent_requests,
    }
}

#[test]
fn username_is_exact_ascii_and_never_normalized() {
    for valid in ["chen", "zhaoyi", "a", "0", "a_b-9", &"a".repeat(64)] {
        assert_eq!(Username::parse(valid).unwrap().as_str(), valid);
    }
    for invalid in [
        "",
        "Chen",
        " chen",
        "chen ",
        "chen!",
        "zhào",
        "a.b",
        &"a".repeat(65),
    ] {
        assert_eq!(Username::parse(invalid), Err(UserError::InvalidUsername));
    }
    assert!(serde_json::from_str::<Username>("\"Chen\"").is_err());
}

#[test]
fn role_is_closed_and_independent_of_username() {
    assert_eq!(UserRole::from_str("admin"), Ok(UserRole::Admin));
    assert_eq!(UserRole::from_str("user"), Ok(UserRole::User));
    for invalid in ["Admin", "manager", "", "USER"] {
        assert_eq!(UserRole::from_str(invalid), Err(UserError::InvalidRole));
        assert!(serde_json::from_str::<UserRole>(&format!("\"{invalid}\"")).is_err());
    }
    assert_eq!(
        serde_json::to_string(&UserRole::Admin).unwrap(),
        "\"admin\""
    );
    assert_eq!(
        UserRoot::create(7, "admin", "Ordinary admin-named User", 100)
            .unwrap()
            .role(),
        UserRole::User
    );
    assert_eq!(
        UserRoot::create_admin_for_bootstrap(8, "Administrator", 100)
            .unwrap()
            .role(),
        UserRole::Admin
    );
}

#[test]
fn administrator_cannot_be_disabled_or_changed_to_another_role() {
    let admin = UserRoot::create_admin_for_bootstrap(8, "Administrator", 100).unwrap();
    assert_eq!(
        admin.plan_update(
            0,
            101,
            UserUpdateDraft {
                is_enabled: false,
                ..draft(&admin)
            }
        ),
        Err(UserError::AdminCannotBeDisabled)
    );
    let mut invalid = admin.state();
    invalid.is_enabled = false;
    assert_eq!(
        UserRoot::from_state(invalid),
        Err(UserError::AdminCannotBeDisabled)
    );
    let mut invalid_migration = admin.state();
    invalid_migration.username = "other".into();
    assert_eq!(
        UserRoot::from_migrated_admin_state(invalid_migration),
        Err(UserError::InvalidRole)
    );
    let plan = admin
        .plan_update(
            0,
            101,
            UserUpdateDraft {
                nickname: "Changed".into(),
                ..draft(&admin)
            },
        )
        .unwrap();
    let UserMutationPlan::Update {
        expected_revision,
        next,
        reenabled,
    } = plan
    else {
        panic!("nickname update must change revision");
    };
    let mut changed = next.state();
    changed.role = UserRole::User;
    let forged = UserMutationPlan::Update {
        expected_revision,
        next: UserRoot::from_state(changed).unwrap(),
        reenabled,
    };
    assert_eq!(admin.validate_plan(&forged), Err(UserError::RoleImmutable));
}

#[test]
fn user_defaults_and_nickname_updates_preserve_immutable_identity() {
    let user = UserRoot::create(7, "chen", " Chen ", 100).unwrap();
    assert_eq!(user.state().nickname, " Chen ");
    assert!(user.state().is_enabled);
    assert_eq!(user.governance().rate_limit_rpm(), None);
    assert_eq!(user.governance().max_concurrent_requests(), None);
    assert_eq!(user.identity().username().as_str(), "chen");
    assert_eq!(user.assert_identity(7, "chen"), Ok(()));
    assert_eq!(
        user.assert_identity(8, "chen"),
        Err(UserError::IdentityImmutable)
    );
    assert_eq!(
        user.assert_identity(7, "Chen"),
        Err(UserError::IdentityImmutable)
    );
    assert_eq!(
        UserRoot::create(7, "chen", " \t ", 100),
        Err(UserError::InvalidNickname)
    );

    let plan = user
        .plan_update(
            0,
            101,
            UserUpdateDraft {
                nickname: "Chen".into(),
                ..draft(&user)
            },
        )
        .unwrap();
    user.validate_plan(&plan).unwrap();
    let UserMutationPlan::Update {
        expected_revision,
        next,
        reenabled,
    } = plan
    else {
        panic!("nickname change needs a revision");
    };
    assert_eq!(expected_revision, 0);
    assert_eq!(next.state().revision, 1);
    assert_eq!(next.identity(), user.identity());
    assert!(!reenabled);
}

#[test]
fn limits_are_independently_nullable_and_strictly_positive() {
    assert_eq!(
        UserGovernancePolicy::try_new(7, None, None)
            .unwrap()
            .rate_limit_rpm(),
        None
    );
    assert_eq!(
        UserGovernancePolicy::try_new(7, Some(12), None)
            .unwrap()
            .max_concurrent_requests(),
        None
    );
    assert_eq!(
        UserGovernancePolicy::try_new(7, None, Some(3))
            .unwrap()
            .rate_limit_rpm(),
        None
    );
    for invalid in [0, -1] {
        assert_eq!(
            UserGovernancePolicy::try_new(7, Some(invalid), None),
            Err(UserError::InvalidRpm)
        );
        assert_eq!(
            UserGovernancePolicy::try_new(7, None, Some(invalid)),
            Err(UserError::InvalidConcurrency)
        );
    }
    assert!(
        serde_json::from_str::<UserGovernancePolicy>(
            r#"{"user_id":7,"rate_limit_rpm":0,"max_concurrent_requests":null}"#
        )
        .is_err()
    );
    assert_eq!(
        UserGovernancePolicy::try_new(0, None, None),
        Err(UserError::InvalidId)
    );
}

#[test]
fn cas_and_reenable_event_only_follow_real_state_change() {
    let user = UserRoot::create(7, "chen", "Chen", 100).unwrap();
    assert_eq!(
        user.plan_update(0, 101, draft(&user)),
        Ok(UserMutationPlan::Noop)
    );
    assert_eq!(
        user.plan_update(1, 101, draft(&user)),
        Err(UserError::RevisionConflict)
    );
    let disabled = match user
        .plan_update(
            0,
            101,
            UserUpdateDraft {
                is_enabled: false,
                ..draft(&user)
            },
        )
        .unwrap()
    {
        UserMutationPlan::Update {
            next, reenabled, ..
        } => {
            assert!(!reenabled);
            next
        }
        UserMutationPlan::Noop => panic!("disable must update"),
    };
    let enabled = disabled
        .plan_update(
            1,
            102,
            UserUpdateDraft {
                is_enabled: true,
                ..draft(&disabled)
            },
        )
        .unwrap();
    assert!(matches!(
        enabled,
        UserMutationPlan::Update {
            reenabled: true,
            ..
        }
    ));
    let UserMutationPlan::Update { next, .. } = enabled else {
        unreachable!()
    };
    assert_eq!(
        next.plan_update(2, 103, draft(&next)),
        Ok(UserMutationPlan::Noop)
    );
}

#[test]
fn key_ownership_cannot_be_transferred_and_identity_decode_is_checked() {
    let ownership = UserKeyOwnership::try_new(7, 50).unwrap();
    assert_eq!((ownership.user_id(), ownership.api_key_id()), (7, 50));
    assert_eq!(ownership.assert_owner(7), Ok(()));
    assert_eq!(ownership.assert_owner(8), Err(UserError::OwnerMismatch));
    assert_eq!(UserKeyOwnership::try_new(0, 50), Err(UserError::InvalidId));
    assert!(serde_json::from_str::<UserIdentity>(r#"{"user_id":0,"username":"chen"}"#).is_err());
    assert!(serde_json::from_str::<UserIdentity>(r#"{"user_id":7,"username":"Chen"}"#).is_err());
    assert_eq!(UserIdentity::try_new(7, "chen").unwrap().user_id(), 7);
}

#[test]
fn invalid_revisions_plans_and_leases_are_rejected() {
    let user = UserRoot::create(7, "chen", "Chen", 100).unwrap();
    assert_eq!(
        UserRoot::create(0, "chen", "Chen", 100),
        Err(UserError::InvalidId)
    );
    assert_eq!(
        UserRoot::create(7, "chen", "Chen", -1),
        Err(UserError::InvalidState)
    );
    let mut bad_state = user.state();
    bad_state.revision = -1;
    assert_eq!(
        UserRoot::from_state(bad_state),
        Err(UserError::InvalidState)
    );
    assert_eq!(
        user.plan_update(0, 99, draft(&user)),
        Err(UserError::InvalidState)
    );
    assert_eq!(
        user.plan_update(
            0,
            101,
            UserUpdateDraft {
                rate_limit_rpm: Some(0),
                ..draft(&user)
            }
        ),
        Err(UserError::InvalidRpm)
    );
    let plan = user
        .plan_update(
            0,
            101,
            UserUpdateDraft {
                nickname: "New".into(),
                ..draft(&user)
            },
        )
        .unwrap();
    let UserMutationPlan::Update {
        expected_revision,
        next,
        reenabled,
    } = plan
    else {
        unreachable!()
    };
    let mut state = next.state();
    state.username = "other".into();
    let forged = UserMutationPlan::Update {
        expected_revision,
        next: UserRoot::from_state(state).unwrap(),
        reenabled,
    };
    assert_eq!(
        user.validate_plan(&forged),
        Err(UserError::IdentityImmutable)
    );
    assert_eq!(
        UserRequestLease::try_new(0, "lease"),
        Err(UserError::InvalidId)
    );
    assert_eq!(
        UserRequestLease::try_new(7, ""),
        Err(UserError::InvalidState)
    );
    assert_eq!(UserRequestLease::try_new(7, "lease").unwrap().user_id(), 7);
    assert_eq!(
        UserGovernanceAdmissionError::RateLimited {
            limit: 2,
            current: 2,
            retry_after: Duration::from_secs(3),
        }
        .retry_after(),
        Some(Duration::from_secs(3))
    );
}
