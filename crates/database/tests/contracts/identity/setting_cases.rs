use crate::support as fixture;

use cyder_database::{
    TestDatabase,
    api_key::ApiKeyIssuance,
    system_setting::{SystemSettingRepository as Settings, SystemSettingRepositoryError},
    user::{CreateUserKeyInput, UserKeyRepository as Keys, UserRepositoryError},
    user_group::{GroupDraft, UserGroupRepository as Groups, UserGroupRepositoryError},
    user_key_policy::{UserKeyPolicyRepository as Limits, UserKeyPolicyRepositoryError},
};
use cyder_domain::{
    credit::{AccountCurrency, ManagerAmountMicros},
    system_setting::{DefaultGroupSetting, SystemSettingKey},
    user_group::GroupAction,
};
const NOW: i64 = 1_800_000_000_000;

fn draft(name: &str, enabled: bool) -> GroupDraft {
    GroupDraft {
        name: name.into(),
        description: None,
        default_action: GroupAction::Deny,
        is_enabled: enabled,
        rules: vec![],
    }
}
async fn create_user(db: &TestDatabase, name: &str) -> i64 {
    cyder_database::user_auth::UserAuthRepository::create_user(
        &db.runtime(),
        cyder_database::user_auth::CreateAuthenticatedUserInput {
            username: name.into(),
            nickname: name.into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            now_ms: NOW + 20,
            password_verifier: "$argon2id$synthetic-test-verifier".into(),
            credential_epoch: uuid::Uuid::new_v4().to_string(),
        },
    )
    .await
    .unwrap()
    .user
    .id()
}
async fn default(db: &TestDatabase) -> DefaultGroupSetting {
    DefaultGroupSetting::try_from(
        Settings::get(&db.runtime(), SystemSettingKey::UserDefaultGroupId)
            .await
            .unwrap(),
    )
    .unwrap()
}
fn members(db: &TestDatabase, user: i64) -> Vec<String> {
    fixture::rows(
        db,
        &format!(
            "SELECT CAST(group_id AS TEXT) AS value FROM user_group_member WHERE user_id={user} ORDER BY group_id"
        ),
    )
}
async fn issue(
    db: &TestDatabase,
    user: i64,
    index: i64,
) -> Result<cyder_database::user::UserKeySnapshot, UserRepositoryError> {
    let id = db.runtime().id_generator().generate_id();
    Keys::issue(
        &db.runtime(),
        CreateUserKeyInput {
            user_id: user,
            name: "same name".into(),
            description: None,
            is_enabled: false,
            expires_at: Some(NOW - 1),
            created_at: NOW + 20,
        },
        &ApiKeyIssuance::new(id, &format!("synthetic-capacity-{index}-{id}"), None),
    )
    .await
}

async fn strict_settings(db: TestDatabase) {
    let runtime = db.runtime();
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT setting_key AS value FROM system_setting ORDER BY setting_key"
        ),
        [
            "fx.automatic_enabled",
            "user.default_group_id",
            "user.max_keys_per_user"
        ]
    );
    assert!(db.execute_batch(
        "INSERT INTO system_setting(setting_key,value_json,revision,updated_at) VALUES('diagnostic.consumer_key_id','null',0,1)"
    ).await.is_err());
    let initial = Settings::get(&runtime, SystemSettingKey::UserMaxKeysPerUser)
        .await
        .unwrap();
    let policy = Limits::get(&runtime).await.unwrap();
    assert_eq!(policy.max_keys_per_user(), 5);
    Limits::update(&runtime, policy.revision(), 5, NOW + 1)
        .await
        .unwrap();
    assert_eq!(
        Settings::get(&runtime, SystemSettingKey::UserMaxKeysPerUser)
            .await
            .unwrap(),
        initial
    );
    let (one, two) = tokio::join!(
        Limits::update(&runtime, policy.revision(), 2, NOW + 2),
        Limits::update(&runtime, policy.revision(), 3, NOW + 2)
    );
    assert_eq!(usize::from(one.is_ok()) + usize::from(two.is_ok()), 1);
    assert!(matches!(
        one.as_ref().err().or(two.as_ref().err()),
        Some(LimitsError::RevisionConflict)
    ));
    let current = Limits::get(&runtime).await.unwrap();
    assert_eq!(current.revision(), policy.revision() + 1);
    for sql in [
        "UPDATE system_setting SET value_json='0' WHERE setting_key='user.max_keys_per_user'",
        "UPDATE system_setting SET value_json='5',revision=-1 WHERE setting_key='user.max_keys_per_user'",
    ] {
        assert!(db.execute_batch(sql).await.is_err());
        assert_eq!(Limits::get(&runtime).await.unwrap(), current);
    }
    db.execute_batch(format!(
        "UPDATE system_setting SET revision={} WHERE setting_key='user.max_keys_per_user'",
        i64::MAX
    ))
    .await
    .unwrap();
    let exhausted = Limits::get(&runtime).await.unwrap();
    assert_eq!(
        Limits::update(
            &runtime,
            i64::MAX,
            i64::from(exhausted.max_keys_per_user()),
            NOW + 3
        )
        .await
        .unwrap(),
        exhausted
    );
    let changed = if exhausted.max_keys_per_user() == 4 {
        5
    } else {
        4
    };
    assert!(matches!(
        Limits::update(&runtime, i64::MAX, changed, NOW + 3).await,
        Err(LimitsError::RevisionConflict)
    ));
    assert_eq!(Limits::get(&runtime).await.unwrap(), exhausted);
    db.execute_batch("DELETE FROM system_setting WHERE setting_key='user.max_keys_per_user'")
        .await
        .unwrap();
    assert!(matches!(
        Limits::get(&runtime).await,
        Err(LimitsError::Inconsistent)
    ));
    assert!(
        Limits::update(&runtime, current.revision(), 4, NOW + 3)
            .await
            .is_err()
    );
    assert!(matches!(
        Settings::get(&runtime, SystemSettingKey::UserMaxKeysPerUser).await,
        Err(SystemSettingRepositoryError::Inconsistent(_))
    ));
    let owner = create_user(&db, "missing_limit").await;
    assert!(matches!(
        issue(&db, owner, 99).await,
        Err(UserRepositoryError::Inconsistent)
    ));
    assert_eq!(
        fixture::rows(&db, "SELECT CAST(COUNT(*) AS TEXT) AS value FROM api_key"),
        ["0"]
    );
    let before = fixture::rows(&db, "SELECT CAST(COUNT(*) AS TEXT) AS value FROM users");
    assert!(
        db.execute_batch(
            "UPDATE system_setting SET value_json='false' WHERE setting_key='user.default_group_id'"
        )
        .await
        .is_err()
    );
    db.execute_batch("DELETE FROM system_setting WHERE setting_key='user.default_group_id'")
        .await
        .unwrap();
    let result = cyder_database::user_auth::UserAuthRepository::create_user(
        &runtime,
        cyder_database::user_auth::CreateAuthenticatedUserInput {
            username: "must_rollback".into(),
            nickname: "Rejected".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            now_ms: NOW + 10,
            password_verifier: "$argon2id$synthetic-test-verifier".into(),
            credential_epoch: uuid::Uuid::new_v4().to_string(),
        },
    )
    .await;
    assert!(matches!(
        result,
        Err(cyder_database::user_auth::UserAuthRepositoryError::Inconsistent)
    ));
    assert_eq!(
        fixture::rows(&db, "SELECT CAST(COUNT(*) AS TEXT) AS value FROM users"),
        before
    );
    db.execute_batch("DELETE FROM system_setting WHERE setting_key='user.default_group_id'")
        .await
        .unwrap();
    assert!(
        Settings::get(&runtime, SystemSettingKey::UserDefaultGroupId)
            .await
            .is_err()
    );
    db.runtime().close_and_drain().await;
}
use UserKeyPolicyRepositoryError as LimitsError;

async fn default_cas_and_lifecycle(db: TestDatabase) {
    let runtime = db.runtime();
    let before = create_user(&db, "before_default").await;
    let group = Groups::create(&runtime, draft("Default", true), NOW)
        .await
        .unwrap();
    let initial = default(&db).await;
    let selected = Groups::set_default(&runtime, initial.revision, Some(group.state.id), NOW + 1)
        .await
        .unwrap();
    assert_eq!(selected.revision, initial.revision + 1);
    assert_eq!(
        Groups::set_default(&runtime, selected.revision, Some(group.state.id), NOW + 2)
            .await
            .unwrap(),
        selected
    );
    assert_eq!(
        Groups::get(&runtime, group.state.id)
            .await
            .unwrap()
            .state
            .revision,
        0
    );
    assert!(matches!(
        Groups::set_default(&runtime, initial.revision, Some(group.state.id), NOW + 2).await,
        Err(UserGroupRepositoryError::DefaultRevisionConflict)
    ));
    let after = create_user(&db, "after_default").await;
    assert!(members(&db, before).is_empty());
    assert_eq!(members(&db, after), [group.state.id.to_string()]);
    Groups::update(
        &runtime,
        group.state.id,
        0,
        draft("Default", false),
        NOW + 3,
    )
    .await
    .unwrap();
    let cleared = default(&db).await;
    assert_eq!(cleared.default_group_id, None);
    assert_eq!(cleared.revision, selected.revision + 1);
    assert_eq!(members(&db, after), [group.state.id.to_string()]);
    assert!(
        Groups::set_default(&runtime, cleared.revision, Some(group.state.id), NOW + 4)
            .await
            .is_err()
    );
    Groups::update(&runtime, group.state.id, 1, draft("Default", true), NOW + 5)
        .await
        .unwrap();
    Groups::set_default(&runtime, cleared.revision, Some(group.state.id), NOW + 6)
        .await
        .unwrap();
    Groups::delete(&runtime, group.state.id, 2, NOW + 7)
        .await
        .unwrap();
    assert_eq!(default(&db).await.default_group_id, None);
    assert_eq!(members(&db, after), [group.state.id.to_string()]);
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM user_group"
        ),
        ["1"]
    );
    db.runtime().close_and_drain().await;
}

async fn default_concurrent_creation_and_disable(db: TestDatabase) {
    let runtime = db.runtime();
    let first = Groups::create(&runtime, draft("First", true), NOW)
        .await
        .unwrap();
    let second = Groups::create(&runtime, draft("Second", true), NOW)
        .await
        .unwrap();
    let selected = Groups::set_default(
        &runtime,
        default(&db).await.revision,
        Some(first.state.id),
        NOW + 1,
    )
    .await
    .unwrap();
    let (user, switched) = tokio::join!(
        create_user(&db, "racing_default"),
        Groups::set_default(&runtime, selected.revision, Some(second.state.id), NOW + 2)
    );
    switched.unwrap();
    let joined = members(&db, user);
    assert!(joined == [first.state.id.to_string()] || joined == [second.state.id.to_string()]);
    let current = default(&db).await;
    let (selected, disabled) = tokio::join!(
        Groups::set_default(&runtime, current.revision, Some(first.state.id), NOW + 3),
        Groups::update(&runtime, first.state.id, 0, draft("First", false), NOW + 3)
    );
    disabled.unwrap();
    match selected {
        Ok(_) => assert_eq!(default(&db).await.default_group_id, None),
        Err(UserGroupRepositoryError::InvalidDefaultGroup) => {
            assert_eq!(default(&db).await.default_group_id, Some(second.state.id))
        }
        Err(error) => panic!("unexpected default race: {error}"),
    }
    assert_eq!(members(&db, user), joined);
    let (user, deleted) = tokio::join!(
        create_user(&db, "racing_delete"),
        Groups::delete(&runtime, second.state.id, 0, NOW + 4)
    );
    deleted.unwrap();
    let joined = members(&db, user);
    assert!(joined.is_empty() || joined == [second.state.id.to_string()]);
    assert_eq!(default(&db).await.default_group_id, None);
    db.runtime().close_and_drain().await;
}

async fn key_capacity_and_lowering_race(db: TestDatabase) {
    let runtime = db.runtime();
    let user = create_user(&db, "key_capacity").await;
    let initial = Limits::get(&runtime).await.unwrap();
    let limit = Limits::update(&runtime, initial.revision(), 1, NOW + 1)
        .await
        .unwrap();
    let (one, two) = tokio::join!(issue(&db, user, 1), issue(&db, user, 2));
    assert_eq!(usize::from(one.is_ok()) + usize::from(two.is_ok()), 1);
    assert!(matches!(
        one.as_ref().err().or(two.as_ref().err()),
        Some(UserRepositoryError::KeyLimitExceeded {
            active_key_roots: 1,
            max_keys_per_user: 1
        })
    ));
    let key = one.ok().or(two.ok()).unwrap();
    assert!(!key.is_enabled && key.expires_at == Some(NOW - 1));
    let id = db.runtime().id_generator().generate_id();
    let rotated = Keys::rotate_credential_for_user(
        &runtime,
        user,
        key.id,
        0,
        &ApiKeyIssuance::new(id, "synthetic-at-capacity", None),
        NOW + 21,
    )
    .await
    .unwrap();
    assert_eq!(rotated.id, key.id);
    Limits::update(&runtime, limit.revision(), 2, NOW + 2)
        .await
        .unwrap();
    issue(&db, user, 3).await.unwrap();
    let current = Limits::get(&runtime).await.unwrap();
    let id = db.runtime().id_generator().generate_id();
    let issuance = ApiKeyIssuance::new(id, "synthetic-lowering-race", None);
    let (lowered, rotation) = tokio::join!(
        Limits::update(&runtime, current.revision(), 1, NOW + 3),
        Keys::rotate_credential_for_user(&runtime, user, key.id, 1, &issuance, NOW + 22)
    );
    lowered.unwrap();
    if let Err(error) = rotation {
        assert!(matches!(
            error,
            UserRepositoryError::KeyLimitExceeded {
                active_key_roots: 2,
                max_keys_per_user: 1
            }
        ));
    }
    assert_eq!(
        fixture::rows(
            &db,
            &format!(
                "SELECT CAST(COUNT(*) AS TEXT) AS value FROM api_key WHERE user_id={user} AND revoked_at IS NULL"
            )
        ),
        ["2"]
    );
    assert!(matches!(
        issue(&db, user, 4).await,
        Err(UserRepositoryError::KeyLimitExceeded { .. })
    ));
    let key = Keys::get_for_user(&runtime, user, key.id).await.unwrap();
    Keys::revoke(&runtime, key.id, key.revision, NOW + 23)
        .await
        .unwrap();
    assert!(issue(&db, user, 5).await.is_err()); // one remaining root still occupies the one-slot limit
    assert_eq!(
        Settings::get(&runtime, SystemSettingKey::UserMaxKeysPerUser)
            .await
            .unwrap()
            .revision(),
        current.revision() + 1
    );
    db.runtime().close_and_drain().await;
}

macro_rules! paired {
    ($s:ident,$p:ident,$run:ident) => {
        #[tokio::test]
        async fn $s() {
            let mut resource = crate::bootstrap::Fixture::new(false);
            $run(resource.repository().await).await;
        }
        #[tokio::test]
        #[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
        async fn $p() {
            let mut resource = crate::bootstrap::Fixture::new(true);
            $run(resource.repository().await).await;
        }
    };
}
paired!(
    sqlite_strict_settings,
    postgres_strict_settings,
    strict_settings
);
paired!(
    sqlite_default_cas_lifecycle,
    postgres_default_cas_lifecycle,
    default_cas_and_lifecycle
);
paired!(
    sqlite_default_races,
    postgres_default_races,
    default_concurrent_creation_and_disable
);
paired!(
    sqlite_key_capacity_race,
    postgres_key_capacity_race,
    key_capacity_and_lowering_race
);
