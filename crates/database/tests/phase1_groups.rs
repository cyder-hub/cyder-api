#[path = "fixtures/database_refactor_phase1/mod.rs"]
mod fixture;
use cyder_database::{
    TestDatabase,
    user::UserRepository,
    user_group::{GroupDraft, UserGroupRepository as Groups, UserGroupRepositoryError},
};
use cyder_domain::{
    credit::{AccountCurrency, ManagerAmountMicros},
    user_group::{GroupAction, GroupModelRule, GroupRuleTarget, MembershipDelta},
};
const NOW: i64 = 1_800_000_000_000;
fn delta(add: Vec<i64>, remove: Vec<i64>) -> MembershipDelta {
    MembershipDelta {
        add_group_ids: add,
        remove_group_ids: remove,
    }
}
fn draft(name: &str, enabled: bool, rules: Vec<GroupModelRule>) -> GroupDraft {
    GroupDraft {
        name: name.into(),
        description: None,
        default_action: GroupAction::Deny,
        is_enabled: enabled,
        rules,
    }
}
async fn user(db: &TestDatabase) -> i64 {
    cyder_database::user_auth::UserAuthRepository::create_user(
        &db.runtime(),
        cyder_database::user_auth::CreateAuthenticatedUserInput {
            username:"group_owner".into(), nickname:"Group Owner".into(),currency:AccountCurrency::Usd,
            opening_balance:ManagerAmountMicros::try_new(0).unwrap(),
            password_verifier:"$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00".into(),
            credential_epoch:uuid::Uuid::new_v4().to_string(),now_ms:NOW,
        },
    ).await.unwrap().user_id
}
async fn concurrent_deltas(db: TestDatabase) {
    let runtime = db.runtime();
    let owner = user(&db).await;
    let a = Groups::create(&runtime, draft("A", true, vec![]), NOW)
        .await
        .unwrap()
        .state
        .id;
    let b = Groups::create(&runtime, draft("B", false, vec![]), NOW)
        .await
        .unwrap()
        .state
        .id;
    let before = fixture::rows(
        &db,
        "SELECT CAST(revision AS TEXT)||':'||CAST(updated_at AS TEXT) AS value FROM system_setting ORDER BY setting_key",
    );
    let (one, two) = tokio::join!(
        Groups::patch_members(&runtime, owner, delta(vec![a, a], vec![]), NOW + 1),
        Groups::patch_members(&runtime, owner, delta(vec![b], vec![]), NOW + 1)
    );
    one.unwrap();
    two.unwrap();
    let current = Groups::membership(&runtime, owner).await.unwrap();
    let mut expected = vec![a, b];
    expected.sort();
    assert_eq!(current.group_ids, expected);
    assert_eq!(
        Groups::patch_members(&runtime, owner, delta(vec![a, b], vec![9]), NOW + 2)
            .await
            .unwrap(),
        current
    );
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT CAST(revision AS TEXT)||':'||CAST(updated_at AS TEXT) AS value FROM system_setting ORDER BY setting_key"
        ),
        before
    );
    assert_eq!(
        UserRepository::get_root(&runtime, owner)
            .await
            .unwrap()
            .revision(),
        0
    );
    assert_eq!(
        serde_json::to_value(&current)
            .unwrap()
            .as_object()
            .unwrap()
            .len(),
        2
    );
    runtime.close_and_drain().await;
}
async fn invalid_batch_and_inverse_operations(db: TestDatabase) {
    let runtime = db.runtime();
    let owner = user(&db).await;
    let a = Groups::create(&runtime, draft("A", true, vec![]), NOW)
        .await
        .unwrap()
        .state
        .id;
    let b = Groups::create(&runtime, draft("B", true, vec![]), NOW)
        .await
        .unwrap()
        .state
        .id;
    Groups::patch_members(&runtime, owner, delta(vec![a], vec![]), NOW + 1)
        .await
        .unwrap();
    for command in [
        delta(vec![b, 9], vec![a]),
        delta(vec![b], vec![b]),
        delta(vec![0], vec![a]),
    ] {
        assert!(
            Groups::patch_members(&runtime, owner, command, NOW + 2)
                .await
                .is_err()
        );
        assert_eq!(
            Groups::membership(&runtime, owner).await.unwrap().group_ids,
            [a]
        );
    }
    Groups::patch_members(&runtime, owner, delta(vec![], vec![a]), NOW + 3)
        .await
        .unwrap();
    let (added, removed) = tokio::join!(
        Groups::patch_members(&runtime, owner, delta(vec![a], vec![]), NOW + 4),
        Groups::patch_members(&runtime, owner, delta(vec![], vec![a]), NOW + 4)
    );
    assert_eq!(added.unwrap().group_ids, [a]);
    assert!(removed.unwrap().group_ids.is_empty());
    let final_ids = Groups::membership(&runtime, owner).await.unwrap().group_ids;
    assert!(final_ids.is_empty() || final_ids == [a]);
    Groups::patch_members(&runtime, owner, delta(vec![b], vec![]), NOW + 5)
        .await
        .unwrap();
    Groups::delete(&runtime, b, 0, NOW + 6).await.unwrap();
    assert!(
        Groups::membership(&runtime, owner)
            .await
            .unwrap()
            .group_ids
            .contains(&b)
    );
    assert!(
        matches!(Groups::patch_members(&runtime,owner,delta(vec![b],vec![]),NOW+7).await,Err(UserGroupRepositoryError::GroupNotFound(id)) if id==b)
    );
    Groups::patch_members(&runtime, owner, delta(vec![], vec![b]), NOW + 8)
        .await
        .unwrap();
    assert!(
        !Groups::membership(&runtime, owner)
            .await
            .unwrap()
            .group_ids
            .contains(&b)
    );
    runtime.close_and_drain().await;
}
async fn rules_cas_constraints_and_history(db: TestDatabase) {
    let runtime = db.runtime();
    db.execute_batch("BEGIN; INSERT INTO provider(id,current_version_id,provider_key,name,revision,created_at,updated_at) VALUES(100,101,'synthetic','Synthetic',0,1,1); INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) VALUES(101,100,TRUE,'QUEUE',1,'OPENAI_COMPATIBLE',1,'{}'); COMMIT;").await.unwrap();
    let rule = GroupModelRule::try_new(GroupAction::Allow, GroupRuleTarget::Provider(100)).unwrap();
    let group = Groups::create(&runtime, draft("Rules", true, vec![rule.clone()]), NOW)
        .await
        .unwrap();
    let id = group.state.id;
    assert!(matches!(
        Groups::create(&runtime, draft("Rules", true, vec![]), NOW).await,
        Err(UserGroupRepositoryError::NameConflict)
    ));
    let (one, two) = tokio::join!(
        Groups::update(&runtime, id, 0, draft("Rules", true, vec![]), NOW + 1),
        Groups::update(
            &runtime,
            id,
            0,
            draft(
                "Rules",
                true,
                vec![
                    GroupModelRule::try_new(GroupAction::Deny, GroupRuleTarget::Provider(100))
                        .unwrap()
                ]
            ),
            NOW + 1
        )
    );
    assert_eq!(usize::from(one.is_ok()) + usize::from(two.is_ok()), 1);
    assert!(matches!(
        one.as_ref().err().or(two.as_ref().err()),
        Some(UserGroupRepositoryError::GroupRevisionConflict)
    ));
    let current = Groups::get(&runtime, id).await.unwrap();
    assert!(
        Groups::update(
            &runtime,
            id,
            1,
            draft(
                "Rules",
                true,
                vec![
                    GroupModelRule::try_new(GroupAction::Allow, GroupRuleTarget::Provider(9))
                        .unwrap()
                ]
            ),
            NOW + 2
        )
        .await
        .is_err()
    );
    assert_eq!(Groups::get(&runtime, id).await.unwrap(), current);
    for (n, kind, provider, model, group) in [
        (1, "MODEL", "100", "NULL", id),
        (2, "PROVIDER", "100", "10", id),
        (3, "PROVIDER", "9", "NULL", id),
        (4, "PROVIDER", "100", "NULL", 9),
    ] {
        assert!(db.execute_batch(format!("INSERT INTO user_group_model_rule(id,group_id,effect,target_kind,provider_id,model_id) VALUES({}, {},'ALLOW','{}',{},{});",900+n,group,kind,provider,model)).await.is_err());
    }
    let before = fixture::rows(
        &db,
        &format!(
            "SELECT CAST(id AS TEXT) AS value FROM user_group_model_rule WHERE group_id={id} ORDER BY id"
        ),
    );
    Groups::delete(&runtime, id, 1, NOW + 3).await.unwrap();
    assert_eq!(
        fixture::rows(
            &db,
            &format!(
                "SELECT CAST(id AS TEXT) AS value FROM user_group_model_rule WHERE group_id={id} ORDER BY id"
            )
        ),
        before
    );
    assert!(
        Groups::get(&runtime, id)
            .await
            .unwrap()
            .state
            .deleted_at
            .is_some()
    );
    Groups::create(&runtime, draft("Rules", true, vec![rule]), NOW + 4)
        .await
        .unwrap();
    runtime.close_and_drain().await;
}
async fn selector_is_six_fields(db: TestDatabase) {
    let runtime = db.runtime();
    let owner = user(&db).await;
    let group = Groups::create(&runtime, draft("Selector", true, vec![]), NOW)
        .await
        .unwrap();
    Groups::patch_members(
        &runtime,
        owner,
        delta(vec![group.state.id], vec![]),
        NOW + 1,
    )
    .await
    .unwrap();
    let option = Groups::member_options(&runtime, 20, 0)
        .await
        .unwrap()
        .items
        .remove(0);
    let serialized = serde_json::to_value(option).unwrap();
    let mut names = serialized
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect::<Vec<_>>();
    names.sort();
    assert_eq!(
        names,
        [
            "group_ids",
            "is_enabled",
            "nickname",
            "role",
            "user_id",
            "username"
        ]
    );
    assert_eq!(serialized["group_ids"], serde_json::json!([group.state.id]));
    runtime.close_and_drain().await;
}
macro_rules! paired {
    ($s:ident,$p:ident,$f:ident) => {
        #[tokio::test]
        async fn $s() {
            $f(TestDatabase::new_sqlite_default(concat!(stringify!($s), ".sqlite")).await).await;
        }
        #[tokio::test]
        #[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase1_test"]
        async fn $p() {
            let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
            TestDatabase::reset_dedicated_postgres17_schema(
                &url,
                "cyder_database_refactor_phase1_test",
                "postgres",
            );
            $f(TestDatabase::new_postgres(&url).await).await;
        }
    };
}
paired!(
    sqlite_concurrent_deltas,
    postgres17_concurrent_deltas,
    concurrent_deltas
);
paired!(
    sqlite_invalid_and_inverse,
    postgres17_invalid_and_inverse,
    invalid_batch_and_inverse_operations
);
paired!(
    sqlite_rules_constraints,
    postgres17_rules_constraints,
    rules_cas_constraints_and_history
);
paired!(sqlite_selector, postgres17_selector, selector_is_six_fields);

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase1_test"]
async fn postgres17_rules_and_members_do_not_use_the_default_setting_as_a_global_lock() {
    use diesel::{Connection, connection::SimpleConnection};
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        "cyder_database_refactor_phase1_test",
        "postgres",
    );
    let db = TestDatabase::new_postgres(&url).await;
    let runtime = db.runtime();
    let owner = user(&db).await;
    let group = Groups::create(&runtime, draft("Independent", true, vec![]), NOW)
        .await
        .unwrap();
    let mut locked = diesel::PgConnection::establish(&url).unwrap();
    locked.batch_execute("BEGIN; UPDATE system_setting SET revision=revision WHERE setting_key='user.default_group_id';").unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        Groups::update(
            &runtime,
            group.state.id,
            0,
            draft("Renamed", true, vec![]),
            NOW + 1,
        )
        .await
        .unwrap();
        Groups::patch_members(
            &runtime,
            owner,
            delta(vec![group.state.id], vec![]),
            NOW + 2,
        )
        .await
        .unwrap();
    })
    .await
    .expect("unrelated rule/member commands must not wait on the default-setting row");
    locked.batch_execute("ROLLBACK").unwrap();
    assert_eq!(
        Groups::membership(&runtime, owner).await.unwrap().group_ids,
        [group.state.id]
    );
    runtime.close_and_drain().await;
}

async fn member_insert_fault(db: &TestDatabase, table: &str, enabled: bool) {
    assert!(matches!(table, "operation_audit" | "user_group_member"));
    let name = format!("phase3_fail_{table}");
    let sql = match (db.backend(), enabled) {
        (cyder_database::runtime::DatabaseBackendKind::Sqlite, true) => format!(
            "CREATE TRIGGER {name} BEFORE INSERT ON {table} BEGIN SELECT RAISE(ABORT, 'synthetic insert failure'); END;"
        ),
        (cyder_database::runtime::DatabaseBackendKind::Sqlite, false) => {
            format!("DROP TRIGGER {name};")
        }
        (cyder_database::runtime::DatabaseBackendKind::Postgres, true) => format!(
            "CREATE FUNCTION {name}() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic insert failure'; END $$; CREATE TRIGGER {name} BEFORE INSERT ON {table} FOR EACH ROW EXECUTE FUNCTION {name}();"
        ),
        (cyder_database::runtime::DatabaseBackendKind::Postgres, false) => {
            format!("DROP TRIGGER {name} ON {table}; DROP FUNCTION {name}();")
        }
    };
    db.execute_batch(sql).await.unwrap();
}
async fn member_log_failure_and_business_rollback(db: TestDatabase) {
    let runtime = db.runtime();
    let owner = user(&db).await;
    let a = Groups::create(&runtime, draft("A", true, vec![]), NOW)
        .await
        .unwrap()
        .state
        .id;
    let b = Groups::create(&runtime, draft("B", true, vec![]), NOW)
        .await
        .unwrap()
        .state
        .id;
    let revisions = fixture::rows(
        &db,
        "SELECT setting_key||':'||CAST(revision AS TEXT) AS value FROM system_setting ORDER BY setting_key",
    );
    member_insert_fault(&db, "operation_audit", true).await;
    Groups::patch_members(&runtime, owner, delta(vec![a], vec![]), NOW + 1)
        .await
        .unwrap();
    assert_eq!(
        Groups::membership(&runtime, owner).await.unwrap().group_ids,
        [a]
    );
    member_insert_fault(&db, "user_group_member", true).await;
    assert!(
        Groups::patch_members(&runtime, owner, delta(vec![b], vec![a]), NOW + 2)
            .await
            .is_err()
    );
    assert_eq!(
        Groups::membership(&runtime, owner).await.unwrap().group_ids,
        [a]
    );
    member_insert_fault(&db, "user_group_member", false).await;
    Groups::patch_members(&runtime, owner, delta(vec![b], vec![a]), NOW + 3)
        .await
        .unwrap();
    assert_eq!(
        Groups::membership(&runtime, owner).await.unwrap().group_ids,
        [b]
    );
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT setting_key||':'||CAST(revision AS TEXT) AS value FROM system_setting ORDER BY setting_key"
        ),
        revisions
    );
    assert_eq!(
        UserRepository::get_root(&runtime, owner)
            .await
            .unwrap()
            .revision(),
        0
    );
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit"
        ),
        ["0"]
    );
    runtime.close_and_drain().await;
}
paired!(
    sqlite_member_log_failure_business_rollback,
    postgres17_member_log_failure_business_rollback,
    member_log_failure_and_business_rollback
);

async fn selected_commit_values_and_setting_cascades(db: TestDatabase) {
    let runtime = db.runtime();
    let owner = user(&db).await;
    let first = Groups::create(&runtime, draft("Selected", true, vec![]), NOW)
        .await
        .unwrap();
    let initial = cyder_database::system_setting::SystemSettingRepository::get(
        &runtime,
        cyder_domain::system_setting::SystemSettingKey::UserDefaultGroupId,
    )
    .await
    .unwrap();
    let default =
        Groups::set_default_committed(&runtime, initial.revision(), Some(first.state.id), NOW + 1)
            .await
            .unwrap();
    assert_eq!(default.before.default_group_id, None);
    assert_eq!(default.after.default_group_id, Some(first.state.id));
    let noop = Groups::set_default_committed(
        &runtime,
        default.after.revision,
        Some(first.state.id),
        NOW + 2,
    )
    .await
    .unwrap();
    assert_eq!(noop.before, noop.after);
    let member = Groups::patch_members_committed(
        &runtime,
        owner,
        delta(vec![first.state.id], vec![]),
        NOW + 3,
    )
    .await
    .unwrap();
    assert!(member.before.group_ids.is_empty());
    assert_eq!(member.after.group_ids, [first.state.id]);
    let no_member = Groups::patch_members_committed(
        &runtime,
        owner,
        delta(vec![first.state.id], vec![]),
        NOW + 4,
    )
    .await
    .unwrap();
    assert_eq!(no_member.before, no_member.after);
    let disabled = Groups::update_committed(
        &runtime,
        first.state.id,
        0,
        draft("Disabled", false, vec![]),
        NOW + 5,
    )
    .await
    .unwrap();
    assert_eq!(disabled.before.as_ref(), Some(&first));
    assert_eq!(disabled.after.state.name, "Disabled");
    assert!(disabled.default_cleared);
    let enabled = Groups::update_committed(
        &runtime,
        first.state.id,
        disabled.after.state.revision,
        draft("Enabled", true, vec![]),
        NOW + 6,
    )
    .await
    .unwrap();
    assert_eq!(enabled.before.as_ref(), Some(&disabled.after));
    assert!(!enabled.default_cleared);
    let selected = Groups::set_default_committed(
        &runtime,
        default.after.revision + 1,
        Some(first.state.id),
        NOW + 7,
    )
    .await
    .unwrap();
    assert_eq!(selected.before.default_group_id, None);
    let deleted = Groups::delete_committed(
        &runtime,
        first.state.id,
        enabled.after.state.revision,
        NOW + 8,
    )
    .await
    .unwrap();
    assert!(deleted.state.deleted_at.is_some());
    assert!(deleted.default_cleared);
    // Later state changes do not overwrite the command's adopted before/after values.
    assert_eq!(default.after.default_group_id, Some(first.state.id));
    assert_eq!(disabled.before.as_ref().unwrap().state.name, "Selected");
    assert_eq!(disabled.after.state.name, "Disabled");
    let removed = Groups::patch_members_committed(
        &runtime,
        owner,
        delta(vec![], vec![first.state.id]),
        NOW + 9,
    )
    .await
    .unwrap();
    assert_eq!(removed.before.group_ids, [first.state.id]);
    assert!(removed.after.group_ids.is_empty());
    runtime.close_and_drain().await;
}
paired!(
    sqlite_selected_commit_values,
    postgres17_selected_commit_values,
    selected_commit_values_and_setting_cascades
);
