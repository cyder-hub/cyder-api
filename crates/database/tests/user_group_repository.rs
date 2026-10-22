#[path = "fixtures/user_login_baseline/mod.rs"]
mod fixture;

use std::time::Duration;

use cyder_database::{
    CandidateFailure, TestDatabase,
    startup::StartupDatabaseConnection,
    user_auth::{
        BootstrapAdminInput, CreateAuthenticatedUserInput, CreateFailurePoint, NewUserSession,
        UserAuthRepository,
    },
    user_group::{GroupDraft, UserGroupRepository, UserGroupRepositoryError},
};
use cyder_domain::{
    credit::{AccountCurrency, ManagerAmountMicros},
    user_group::{GroupAction, GroupModelRule, GroupRuleTarget},
};

use fixture::foundation::accounting::snapshot::rows;

const NOW: i64 = 1_800_000_000_000;
const VERIFIER: &str = "$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00";
const EPOCH: &str = "018fa7d8-6a00-7c9a-8f7e-111111111111";

fn input(username: &str) -> CreateAuthenticatedUserInput {
    CreateAuthenticatedUserInput {
        username: username.into(),
        nickname: username.into(),
        currency: AccountCurrency::Usd,
        opening_balance: ManagerAmountMicros::try_new(1).unwrap(),
        password_verifier: VERIFIER.into(),
        credential_epoch: EPOCH.into(),
        now_ms: NOW,
    }
}

fn draft(name: &str, rules: Vec<GroupModelRule>) -> GroupDraft {
    GroupDraft {
        name: name.into(),
        description: None,
        default_action: GroupAction::Deny,
        is_enabled: true,
        rules,
    }
}

async fn install(database: &TestDatabase) {
    fixture::install_current_upgrade_source(database, fixture::Case::retained()).await;
    assert!(
        database
            .apply_candidate_user_login(AccountCurrency::Usd, NOW, CandidateFailure::None)
            .unwrap()
    );
    drop(
        StartupDatabaseConnection::establish_with_id_generator_and_currency(
            database.database_url(),
            Duration::from_secs(5),
            database.runtime().id_generator().as_ref(),
            AccountCurrency::Usd,
        )
        .unwrap(),
    );
}

async fn default_policy(
    database: &cyder_database::runtime::DatabaseRuntime,
) -> cyder_domain::system_setting::DefaultGroupSetting {
    cyder_domain::system_setting::DefaultGroupSetting::try_from(
        cyder_database::system_setting::SystemSettingRepository::get(
            database,
            cyder_domain::system_setting::SystemSettingKey::UserDefaultGroupId,
        )
        .await
        .unwrap(),
    )
    .unwrap()
}

async fn assert_group_commands(database: &TestDatabase) {
    install(database).await;
    let runtime = database.runtime();
    let repo = runtime.as_ref();
    let initial = UserGroupRepository::load_snapshot(repo).await.unwrap();
    assert_eq!(default_policy(repo).await.default_group_id, None);
    assert_eq!(default_policy(repo).await.revision, 0);
    assert!(initial.groups.is_empty() && initial.members.is_empty());

    let provider_id = rows(database, "SELECT CAST(id AS TEXT) AS value FROM provider WHERE deleted_at IS NULL ORDER BY id LIMIT 1")[0].parse().unwrap();
    let rule = GroupModelRule::try_new(GroupAction::Allow, GroupRuleTarget::Provider(provider_id))
        .unwrap();
    let group = UserGroupRepository::create(repo, draft("default", vec![rule.clone()]), NOW)
        .await
        .unwrap();
    assert_eq!(group.state.revision, 0);
    assert!(matches!(
        UserGroupRepository::create(
            repo,
            draft("duplicate rules", vec![rule.clone(), rule]),
            NOW
        )
        .await,
        Err(UserGroupRepositoryError::InvalidGroup(_))
    ));
    assert_eq!(
        UserGroupRepository::list(repo, 10, 0).await.unwrap().total,
        1
    );
    assert!(matches!(
        UserGroupRepository::create(repo, draft("default", vec![]), NOW).await,
        Err(UserGroupRepositoryError::NameConflict)
    ));
    assert!(matches!(
        UserGroupRepository::create(
            repo,
            draft(
                "missing target",
                vec![
                    GroupModelRule::try_new(GroupAction::Allow, GroupRuleTarget::Model(i64::MAX))
                        .unwrap()
                ]
            ),
            NOW
        )
        .await,
        Err(UserGroupRepositoryError::TargetNotFound(_))
    ));
    let reloaded = UserGroupRepository::get(repo, group.state.id)
        .await
        .unwrap();
    assert_eq!(reloaded, group);
    let after_create = UserGroupRepository::load_snapshot(repo).await.unwrap();
    assert_eq!(after_create.groups, [group.clone()]);
    assert_eq!(default_policy(repo).await.revision, 0);

    let selected = UserGroupRepository::set_default(repo, 0, Some(group.state.id), NOW + 1)
        .await
        .unwrap();
    assert_eq!(selected.default_group_id, Some(group.state.id));
    let admin_id = rows(
        database,
        "SELECT CAST(id AS TEXT) AS value FROM users WHERE role='admin'",
    )[0]
    .parse()
    .unwrap();
    assert!(
        UserGroupRepository::membership(repo, admin_id)
            .await
            .unwrap()
            .group_ids
            .is_empty(),
        "a default assignment must not backfill the administrator"
    );
    let existing_id = rows(
        database,
        "SELECT CAST(id AS TEXT) AS value FROM users WHERE username='chen'",
    )[0]
    .parse()
    .unwrap();
    assert!(
        UserGroupRepository::membership(repo, existing_id)
            .await
            .unwrap()
            .group_ids
            .is_empty(),
        "a default assignment must not backfill an existing User"
    );
    assert!(matches!(
        UserGroupRepository::set_default(repo, 0, None, NOW + 2).await,
        Err(UserGroupRepositoryError::DefaultRevisionConflict)
    ));

    let created = UserAuthRepository::create_user(repo, input("grouped_user"))
        .await
        .unwrap();
    let member = UserGroupRepository::membership(repo, created.user_id)
        .await
        .unwrap();
    assert_eq!(member.group_ids, vec![group.state.id]);
    assert_eq!(
        cyder_database::system_setting::SystemSettingRepository::get(
            repo,
            cyder_domain::system_setting::SystemSettingKey::UserDefaultGroupId
        )
        .await
        .unwrap()
        .revision(),
        selected.revision
    );
    let before = fixture::source_graph(database);
    assert!(
        UserAuthRepository::create_user_with_failure(
            repo,
            input("rolled_back_user"),
            CreateFailurePoint::AfterDefaultMembership
        )
        .await
        .is_err()
    );
    assert_eq!(fixture::source_graph(database), before);
    let no_default = UserGroupRepository::set_default(repo, selected.revision, None, NOW + 2)
        .await
        .unwrap();
    let ungrouped = UserAuthRepository::create_user(repo, input("ungrouped_user"))
        .await
        .unwrap();
    assert!(
        UserGroupRepository::membership(repo, ungrouped.user_id)
            .await
            .unwrap()
            .group_ids
            .is_empty()
    );
    assert_eq!(
        UserGroupRepository::membership(repo, created.user_id)
            .await
            .unwrap()
            .group_ids,
        vec![group.state.id]
    );

    let joined = UserGroupRepository::patch_members(
        repo,
        ungrouped.user_id,
        cyder_domain::user_group::MembershipDelta {
            add_group_ids: vec![group.state.id, group.state.id],
            remove_group_ids: vec![],
        },
        NOW + 3,
    )
    .await
    .unwrap();
    assert_eq!(joined.group_ids, vec![group.state.id]);
    assert_eq!(
        UserGroupRepository::patch_members(
            repo,
            ungrouped.user_id,
            cyder_domain::user_group::MembershipDelta {
                add_group_ids: vec![group.state.id],
                remove_group_ids: vec![]
            },
            NOW + 4
        )
        .await
        .unwrap(),
        joined
    );

    let disabled = UserGroupRepository::update(
        repo,
        group.state.id,
        0,
        GroupDraft {
            is_enabled: false,
            ..draft("default", vec![])
        },
        NOW + 4,
    )
    .await
    .unwrap();
    assert!(!disabled.state.is_enabled);
    assert!(matches!(
        UserGroupRepository::update(repo, group.state.id, 0, draft("stale", vec![]), NOW + 5).await,
        Err(UserGroupRepositoryError::GroupRevisionConflict)
    ));
    assert_eq!(
        UserGroupRepository::membership(repo, created.user_id)
            .await
            .unwrap()
            .group_ids,
        vec![group.state.id]
    );
    assert!(matches!(
        UserGroupRepository::set_default(repo, no_default.revision, Some(group.state.id), NOW + 5)
            .await,
        Err(UserGroupRepositoryError::InvalidDefaultGroup)
    ));
    let enabled =
        UserGroupRepository::update(repo, group.state.id, 1, draft("renamed", vec![]), NOW + 6)
            .await
            .unwrap();
    assert!(enabled.state.is_enabled);
    let policy = default_policy(repo).await;
    UserGroupRepository::set_default(repo, policy.revision, Some(group.state.id), NOW + 7)
        .await
        .unwrap();
    let deleted =
        UserGroupRepository::delete(repo, group.state.id, enabled.state.revision, NOW + 8)
            .await
            .unwrap();
    assert!(deleted.deleted_at.is_some());
    let final_snapshot = UserGroupRepository::load_snapshot(repo).await.unwrap();
    assert_eq!(default_policy(repo).await.default_group_id, None);
    assert!(final_snapshot.groups.is_empty());
    assert_eq!(
        UserGroupRepository::membership(repo, created.user_id)
            .await
            .unwrap()
            .group_ids,
        vec![group.state.id]
    );
    assert_eq!(
        UserGroupRepository::list(repo, 10, 0).await.unwrap().total,
        0
    );
    let second = UserGroupRepository::create(repo, draft("second default", vec![]), NOW + 9)
        .await
        .unwrap();
    let policy = default_policy(repo).await;
    UserGroupRepository::set_default(repo, policy.revision, Some(second.state.id), NOW + 10)
        .await
        .unwrap();
    let disabled_default = UserGroupRepository::update(
        repo,
        second.state.id,
        0,
        GroupDraft {
            is_enabled: false,
            ..draft("second default", vec![])
        },
        NOW + 11,
    )
    .await
    .unwrap();
    assert_eq!(default_policy(repo).await.default_group_id, None);
    UserGroupRepository::update(
        repo,
        second.state.id,
        disabled_default.state.revision,
        draft("second default", vec![]),
        NOW + 12,
    )
    .await
    .unwrap();
    assert_eq!(
        default_policy(repo).await.default_group_id,
        None,
        "re-enabling a group must not restore its former default identity"
    );
    database.runtime().close_and_drain().await;
}

async fn assert_create_default_race(database: &TestDatabase) {
    install(database).await;
    let runtime = database.runtime();
    let repo = runtime.as_ref();
    let first = UserGroupRepository::create(repo, draft("first", vec![]), NOW)
        .await
        .unwrap();
    let second = UserGroupRepository::create(repo, draft("second", vec![]), NOW)
        .await
        .unwrap();
    let access = cyder_database::system_setting::SystemSettingRepository::get(
        repo,
        cyder_domain::system_setting::SystemSettingKey::UserDefaultGroupId,
    )
    .await
    .unwrap()
    .revision();
    let selected = UserGroupRepository::set_default(repo, access, Some(first.state.id), NOW)
        .await
        .unwrap();
    let (created, switched) = tokio::join!(
        UserAuthRepository::create_user(repo, input("racing_user")),
        UserGroupRepository::set_default(repo, selected.revision, Some(second.state.id), NOW + 1),
    );
    let created = created.unwrap();
    let membership = UserGroupRepository::membership(repo, created.user_id)
        .await
        .unwrap();
    match switched {
        Ok(switched) => {
            assert_eq!(switched.default_group_id, Some(second.state.id));
            assert!(
                membership.group_ids == [first.state.id]
                    || membership.group_ids == [second.state.id]
            );
            assert_eq!(
                cyder_database::system_setting::SystemSettingRepository::get(
                    repo,
                    cyder_domain::system_setting::SystemSettingKey::UserDefaultGroupId
                )
                .await
                .unwrap()
                .revision(),
                selected.revision + 1
            );
        }
        Err(UserGroupRepositoryError::DefaultRevisionConflict) => {
            assert_eq!(membership.group_ids, [first.state.id]);
            assert_eq!(
                cyder_database::system_setting::SystemSettingRepository::get(
                    repo,
                    cyder_domain::system_setting::SystemSettingKey::UserDefaultGroupId
                )
                .await
                .unwrap()
                .revision(),
                selected.revision
            );
        }
        Err(error) => panic!("unexpected default switch error: {error}"),
    }
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_account WHERE user_id=(SELECT id FROM users WHERE username='racing_user')"
        ),
        ["1"]
    );
    database.runtime().close_and_drain().await;
}

async fn assert_bootstrap_admin_is_default_member(database: &TestDatabase) {
    drop(
        StartupDatabaseConnection::establish_with_id_generator_and_currency(
            database.database_url(),
            Duration::from_secs(5),
            database.runtime().id_generator().as_ref(),
            AccountCurrency::Usd,
        )
        .unwrap(),
    );
    let runtime = database.runtime();
    let repo = runtime.as_ref();
    let group = UserGroupRepository::create(repo, draft("new user default", vec![]), NOW)
        .await
        .unwrap();
    let revision = cyder_database::system_setting::SystemSettingRepository::get(
        repo,
        cyder_domain::system_setting::SystemSettingKey::UserDefaultGroupId,
    )
    .await
    .unwrap()
    .revision();
    UserGroupRepository::set_default(repo, revision, Some(group.state.id), NOW)
        .await
        .unwrap();
    let admin = UserAuthRepository::bootstrap_admin(
        repo,
        BootstrapAdminInput {
            nickname: "Administrator".into(),
            currency: AccountCurrency::Usd,
            password_verifier: VERIFIER.into(),
            credential_epoch: EPOCH.into(),
            now_ms: NOW,

            session: NewUserSession {
                refresh_jti: "bootstrap-session".into(),
                signing_key_id: "bootstrap-key".into(),
                idle_expires_at: NOW + 100_000,
                absolute_expires_at: NOW + 1_000_000,
            },
        },
    )
    .await
    .unwrap();
    assert_eq!(
        UserGroupRepository::membership(repo, admin.user_id)
            .await
            .unwrap()
            .group_ids,
        [group.state.id],
        "the phase1 contract includes the first admin in atomic default membership"
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_group_repository_cas_default_membership_and_rollback() {
    let database = TestDatabase::new_sqlite_source16_default("user-group-repository.sqlite").await;
    assert_group_commands(&database).await;
}

#[tokio::test]
async fn sqlite_user_creation_and_default_switch_have_one_commit_order() {
    let database =
        TestDatabase::new_sqlite_source16_default("user-group-default-race.sqlite").await;
    assert_create_default_race(&database).await;
}

#[tokio::test]
async fn sqlite_bootstrap_admin_inherits_default_group_atomically() {
    let database =
        TestDatabase::new_sqlite_source16_default("user-group-admin-bootstrap.sqlite").await;
    assert_bootstrap_admin_is_default_member(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_database_refactor_phase2_test"]
async fn postgres17_group_repository_cas_default_membership_and_rollback() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_group_commands(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_database_refactor_phase2_test"]
async fn postgres17_user_creation_and_default_switch_have_one_commit_order() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_create_default_race(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_database_refactor_phase2_test"]
async fn postgres17_bootstrap_admin_inherits_default_group_atomically() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_bootstrap_admin_is_default_member(&database).await;
}

async fn assert_member_options_are_narrow_paginated_and_read_only(database: &TestDatabase) {
    install(database).await;
    let user = UserAuthRepository::create_user(database, input("selector_manager"))
        .await
        .unwrap();
    UserAuthRepository::change_user_role(
        database,
        cyder_database::user_auth::UserSecurityMutationInput {
            user_id: user.user_id,
            expected: cyder_domain::user::ExpectedUserRevisions {
                revision: 0,
                credential_revision: 1,
            },
            new_epoch: uuid::Uuid::new_v4().to_string(),
            now_ms: NOW + 1000,
        },
        cyder_domain::user::UserRole::Manager,
    )
    .await
    .unwrap();
    let group = UserGroupRepository::create(database, draft("selector group", vec![]), NOW + 1000)
        .await
        .unwrap();
    UserGroupRepository::patch_members(
        database,
        user.user_id,
        cyder_domain::user_group::MembershipDelta {
            add_group_ids: vec![group.state.id],
            remove_group_ids: vec![],
        },
        NOW + 1000,
    )
    .await
    .unwrap();
    let before = fixture::source_graph(database);
    let all = UserGroupRepository::member_options(database, 100, 0)
        .await
        .unwrap();
    let manager = all
        .items
        .iter()
        .find(|option| option.user_id == user.user_id)
        .unwrap();
    assert_eq!(manager.role, cyder_domain::user::UserRole::Manager);
    assert_eq!(manager.group_ids, [group.state.id]);
    for row in &all.items {
        let value = serde_json::to_value(row).unwrap();
        let names = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            names,
            [
                "user_id",
                "username",
                "nickname",
                "is_enabled",
                "role",
                "group_ids"
            ]
            .into_iter()
            .collect()
        );
    }
    let first = UserGroupRepository::member_options(database, 2, 0)
        .await
        .unwrap();
    let second = UserGroupRepository::member_options(database, 2, 2)
        .await
        .unwrap();
    assert_eq!(first.total, all.total);
    assert_eq!(second.total, all.total);
    assert_eq!(first.items, all.items[..2]);
    assert_eq!(second.items, all.items[2..4]);
    assert!(
        UserGroupRepository::member_options(database, 100, all.total)
            .await
            .unwrap()
            .items
            .is_empty()
    );
    for (limit, offset) in [(0, 0), (101, 0), (20, -1)] {
        assert!(
            UserGroupRepository::member_options(database, limit, offset)
                .await
                .is_err()
        );
    }
    assert_eq!(
        fixture::source_graph(database),
        before,
        "the selector is strictly read-only"
    );
    database.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_group_member_options_are_narrow_paginated_and_read_only() {
    let database = TestDatabase::new_sqlite_source16_default("group-selector.sqlite").await;
    assert_member_options_are_narrow_paginated_and_read_only(&database).await;
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_database_refactor_phase2_test"]
async fn postgres17_group_member_options_are_narrow_paginated_and_read_only() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_member_options_are_narrow_paginated_and_read_only(&database).await;
}
