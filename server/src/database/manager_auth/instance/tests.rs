use super::{INITIAL_REFRESH_GENERATION, INITIAL_SESSION_VERSION, ManagerAuthInstance};
use crate::database::TestDatabase;

#[tokio::test]
async fn manager_auth_instance_repository_covers_rotation_revoke_and_cleanup() {
    let database =
        TestDatabase::new_sqlite_default("manager-auth-instance-repository.sqlite").await;
    let runtime = database.runtime();
    let key_id = "a".repeat(64);
    let other_key_id = "b".repeat(64);
    let epoch = "018fa7d8-6a00-7c9a-8f7e-111111111111";
    let first = ManagerAuthInstance::create_instance(
        runtime.as_ref(),
        "jti-first".to_string(),
        key_id.clone(),
        epoch.to_string(),
        1_000,
        2_000,
        4_000,
    )
    .await
    .expect("first instance should create");
    let second = ManagerAuthInstance::create_instance(
        runtime.as_ref(),
        "jti-second".to_string(),
        key_id.clone(),
        epoch.to_string(),
        1_010,
        3_000,
        5_000,
    )
    .await
    .expect("second instance should create");
    let previous_key = ManagerAuthInstance::create_instance(
        runtime.as_ref(),
        "jti-previous-key".to_string(),
        other_key_id,
        epoch.to_string(),
        1_015,
        4_000,
        5_000,
    )
    .await
    .expect("previous-key instance should create");

    assert_ne!(first.id, second.id);
    assert_eq!(first.current_refresh_jti, "jti-first");
    assert_eq!(first.refresh_generation, INITIAL_REFRESH_GENERATION);
    assert_eq!(first.session_version, INITIAL_SESSION_VERSION);
    assert_eq!(second.current_refresh_jti, "jti-second");

    let rotated = ManagerAuthInstance::rotate_refresh_jti(
        runtime.as_ref(),
        first.id,
        "jti-first",
        INITIAL_REFRESH_GENERATION,
        epoch,
        "jti-first-rotated".to_string(),
        1_020,
        2_020,
    )
    .await
    .expect("rotation should query")
    .expect("matching current jti should rotate");
    assert_eq!(rotated.current_refresh_jti, "jti-first-rotated");
    assert_eq!(rotated.refresh_generation, 2);
    assert_eq!(rotated.session_version, INITIAL_SESSION_VERSION);
    assert_eq!(rotated.last_rotated_at, 1_020);
    assert_eq!(rotated.idle_expires_at, 2_020);
    assert_eq!(rotated.absolute_expires_at, 4_000);

    let stale_rotation = ManagerAuthInstance::rotate_refresh_jti(
        runtime.as_ref(),
        first.id,
        "jti-first",
        INITIAL_REFRESH_GENERATION,
        epoch,
        "stale-rotation".to_string(),
        1_030,
        2_030,
    )
    .await
    .expect("stale rotation should query");
    assert!(stale_rotation.is_none());

    let stale_generation_rotation = ManagerAuthInstance::rotate_refresh_jti(
        runtime.as_ref(),
        first.id,
        "jti-first-rotated",
        INITIAL_REFRESH_GENERATION,
        epoch,
        "stale-generation".to_string(),
        1_030,
        2_030,
    )
    .await
    .expect("stale generation rotation should query");
    assert!(stale_generation_rotation.is_none());

    let active = ManagerAuthInstance::list_active_instances(runtime.as_ref(), 1_035)
        .await
        .expect("active instances should load");
    assert_eq!(active.len(), 3);

    let key_revoked =
        ManagerAuthInstance::revoke_signing_key_mismatches(runtime.as_ref(), &key_id, 1_036)
            .await
            .expect("previous signing keys should revoke");
    assert_eq!(key_revoked, 1);
    assert_eq!(
        ManagerAuthInstance::get_instance(runtime.as_ref(), previous_key.id)
            .await
            .expect("previous-key lookup should query")
            .expect("previous-key instance should remain for evidence")
            .revoked_reason
            .as_deref(),
        Some("signing_key_changed")
    );

    let revoked = ManagerAuthInstance::revoke_instance(runtime.as_ref(), first.id, 1_040, "logout")
        .await
        .expect("revoke should query")
        .expect("active instance should revoke");
    assert_eq!(revoked.revoked_at, Some(1_040));
    assert_eq!(revoked.revoked_reason.as_deref(), Some("logout"));

    let second_after_revoke = ManagerAuthInstance::get_instance(runtime.as_ref(), second.id)
        .await
        .expect("second lookup should query")
        .expect("second instance should still exist");
    assert_eq!(second_after_revoke.current_refresh_jti, "jti-second");
    assert_eq!(second_after_revoke.revoked_at, None);

    let revoked_all = ManagerAuthInstance::revoke_all_active(runtime.as_ref(), 1_050, "logout_all")
        .await
        .expect("all active instances should revoke");
    assert_eq!(revoked_all, 1);
    assert!(
        ManagerAuthInstance::list_active_instances(runtime.as_ref(), 1_051)
            .await
            .expect("active instances should load after revoke all")
            .is_empty()
    );

    let cleanup_count = ManagerAuthInstance::cleanup_expired_instances(runtime.as_ref(), 2_025)
        .await
        .expect("cleanup should succeed");
    assert_eq!(cleanup_count, 1);
    assert!(
        ManagerAuthInstance::get_instance(runtime.as_ref(), first.id)
            .await
            .expect("first lookup should query")
            .is_none()
    );
    assert!(
        ManagerAuthInstance::get_instance(runtime.as_ref(), second.id)
            .await
            .expect("second lookup should query")
            .is_some()
    );
}
