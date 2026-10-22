use super::*;

#[tokio::test]
async fn manager_auth_session_registry_tracks_mutations_and_restart_state() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("manager-auth-session-registry.sqlite").await;

    (async {
        let service = test_auth_service(&test_db_context).await;
        let bootstrapped = service
            .bootstrap(INITIAL_PASSWORD)
            .await
            .expect("bootstrap should create the first cached session");
        let bootstrap_access = decode_access_token(&bootstrapped.access_token)
            .expect("bootstrap access should decode");
        assert_eq!(service.session_count(), Ok(1));
        assert_eq!(
            service.validate_session(
                bootstrap_access.login_instance_id,
                bootstrap_access.manager_id,
                SESSION_MANAGER_SUBJECT,
                INITIAL_SESSION_VERSION,
                &bootstrap_access.access_jti,
            ),
            Ok(())
        );

        let login = service
            .login(test_source(1), INITIAL_PASSWORD)
            .await
            .expect("login should create a second cached session");
        let login_access =
            decode_access_token(&login.access_token).expect("login access should decode");
        assert_eq!(service.session_count(), Ok(2));

        test_db_context
            .execute_sqlite_batch(format!(
                "DELETE FROM manager_auth_instance WHERE id = {}",
                bootstrap_access.login_instance_id
            ))
            .await
            .expect("manual session delete should succeed");

        assert_eq!(
            service.validate_session(
                bootstrap_access.login_instance_id,
                bootstrap_access.manager_id,
                SESSION_MANAGER_SUBJECT,
                INITIAL_SESSION_VERSION,
                &bootstrap_access.access_jti,
            ),
            Ok(()),
            "manual database changes require restart before affecting memory"
        );
        let restarted = test_auth_service(&test_db_context).await;
        assert_eq!(restarted.session_count(), Ok(1));
        assert_eq!(
            restarted.validate_session(
                bootstrap_access.login_instance_id,
                bootstrap_access.manager_id,
                SESSION_MANAGER_SUBJECT,
                INITIAL_SESSION_VERSION,
                &bootstrap_access.access_jti,
            ),
            Err(super::SessionValidationError::Invalid)
        );
        assert_eq!(
            restarted.validate_session(
                login_access.login_instance_id,
                login_access.manager_id,
                SESSION_MANAGER_SUBJECT,
                INITIAL_SESSION_VERSION,
                &login_access.access_jti,
            ),
            Err(super::SessionValidationError::Invalid),
            "restart intentionally clears the access cache"
        );
        let rebuilt_access = restarted
            .access_for_session(
                login_access.login_instance_id,
                login_access.credential_epoch,
            )
            .await
            .expect("first access after restart should rebuild the cache");
        let rebuilt_access =
            decode_access_token(&rebuilt_access).expect("rebuilt access should decode");
        assert_eq!(restarted.validate_access_context(&rebuilt_access), Ok(()));

        let rotated = service
            .rotate_password(
                &bootstrap_access,
                test_source(1),
                None,
                INITIAL_PASSWORD,
                ROTATED_PASSWORD,
            )
            .await
            .expect("password rotation should replace cached sessions");
        let rotated_access =
            decode_access_token(&rotated.access_token).expect("rotated access should decode");
        assert_eq!(service.session_count(), Ok(1));
        assert_eq!(
            service.validate_session(
                rotated_access.login_instance_id,
                rotated_access.manager_id,
                SESSION_MANAGER_SUBJECT,
                INITIAL_SESSION_VERSION,
                &rotated_access.access_jti,
            ),
            Ok(())
        );
    })
    .await;
}

#[tokio::test]
async fn manager_auth_session_registry_failure_degrades_only_manager_auth() {
    let test_db_context = TestDatabase::new_sqlite_source16_default(
        "manager-auth-session-registry-unavailable.sqlite",
    )
    .await;

    (async {
        let service = test_auth_service(&test_db_context).await;
        let bootstrapped = service
            .bootstrap(INITIAL_PASSWORD)
            .await
            .expect("bootstrap should create a valid credential and session");
        let access = decode_access_token(&bootstrapped.access_token)
            .expect("bootstrap access should decode");
        test_db_context
            .execute_sqlite_batch("DROP TABLE manager_auth_instance")
            .await
            .expect("session table should drop");

        let app_state =
            crate::service::app_state::create_test_app_state_for_historical_manager_auth(
                test_db_context.clone(),
            )
            .await;
        assert_eq!(
            app_state.admin().auth.session_count(),
            Err(super::SessionValidationError::Unavailable)
        );
        assert!(matches!(
            app_state
                .admin()
                .auth
                .login(test_source(1), INITIAL_PASSWORD)
                .await,
            Err(LoginError::Unavailable)
        ));
        assert_eq!(
            app_state.admin().auth.validate_access_context(&access),
            Err(AccessCredentialError::SessionUnavailable)
        );
        assert!(
            app_state.max_body_size() > 0,
            "proxy app state must remain available"
        );
    })
    .await;
}

#[tokio::test]
async fn manager_auth_session_registry_startup_cleans_expired_rows() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("manager-auth-session-registry-cleanup.sqlite")
            .await;

    (async {
        let expired = ManagerAuthInstance::create_instance(
            &test_db_context,
            "expired".to_string(),
            super::manager_jwt_key_id().to_string(),
            uuid::Uuid::new_v4().to_string(),
            1,
            10,
            20,
        )
        .await
        .expect("expired fixture should create");
        let service =
            ManagerAuthService::new_for_test(test_db_context.runtime(), Arc::new(|| 11)).await;
        assert_eq!(service.session_count(), Ok(0));
        assert!(
            ManagerAuthInstance::get_instance(&test_db_context, expired.id)
                .await
                .expect("expired lookup should query")
                .is_none(),
            "startup cleanup should physically delete expired sessions"
        );
    })
    .await;
}

#[tokio::test]
async fn manager_access_context_rejects_wrong_version_and_revoked_session() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("manager-auth-access-session-validation.sqlite")
            .await;

    (async {
        let service = test_auth_service(&test_db_context).await;
        let bootstrapped = service
            .bootstrap(INITIAL_PASSWORD)
            .await
            .expect("bootstrap should succeed");
        let access = decode_access_token(&bootstrapped.access_token)
            .expect("bootstrap access should decode");
        assert_eq!(service.validate_access_context(&access), Ok(()));

        let mut wrong_version = access.clone();
        *wrong_version.historical_session_version.as_mut().unwrap() += 1;
        assert_eq!(
            service.validate_access_context(&wrong_version),
            Err(AccessCredentialError::SessionInvalid)
        );

        service
            .logout_session(access.login_instance_id, access.credential_epoch)
            .await
            .expect("logout should revoke the current session");
        assert_eq!(
            service.validate_access_context(&access),
            Err(AccessCredentialError::SessionInvalid)
        );
    })
    .await;
}

#[tokio::test]
async fn r97_manager_access_context_rejects_wrong_epoch_and_expired_session() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("r97-manager-auth-access-expiry.sqlite").await;
    let now = Arc::new(AtomicI64::new(1_800_000_000));

    ({
        let now = Arc::clone(&now);
        async move {
            let service_now = Arc::clone(&now);
            let service = ManagerAuthService::new_for_test(
                test_db_context.runtime(),
                Arc::new(move || service_now.load(Ordering::SeqCst)),
            )
            .await;
            let initial = service
                .bootstrap(INITIAL_PASSWORD)
                .await
                .expect("bootstrap should succeed");
            let access =
                decode_access_token(&initial.access_token).expect("initial access should decode");

            let mut wrong_epoch = access.clone();
            wrong_epoch.credential_epoch = uuid::Uuid::new_v4();
            assert_eq!(
                service.validate_access_context(&wrong_epoch),
                Err(AccessCredentialError::EpochMismatchOrUninitialized)
            );
            assert_eq!(service.validate_access_context(&access), Ok(()));

            now.fetch_add(REFRESH_FAMILY_IDLE_SEC + 1, Ordering::SeqCst);
            assert_eq!(
                service.validate_access_context(&access),
                Err(AccessCredentialError::SessionInvalid)
            );
            assert_eq!(service.session_count(), Ok(0));
        }
    })
    .await;
}

#[tokio::test]
async fn manager_auth_refresh_rotation_has_one_winner_and_detects_replay() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("manager-auth-refresh-replay.sqlite").await;

    (async {
        let service = Arc::new(test_auth_service(&test_db_context).await);
        let initial = service
            .bootstrap(INITIAL_PASSWORD)
            .await
            .expect("bootstrap should succeed");
        let initial_access =
            decode_access_token(&initial.access_token).expect("initial access should decode");
        let barrier = Arc::new(Barrier::new(3));
        let first = {
            let service = Arc::clone(&service);
            let barrier = Arc::clone(&barrier);
            let refresh_token = initial.refresh_token.clone();
            tokio::spawn(async move {
                barrier.wait().await;
                service.refresh(&refresh_token).await
            })
        };
        let second = {
            let service = Arc::clone(&service);
            let barrier = Arc::clone(&barrier);
            let refresh_token = initial.refresh_token.clone();
            tokio::spawn(async move {
                barrier.wait().await;
                service.refresh(&refresh_token).await
            })
        };

        barrier.wait().await;
        let results = [
            first.await.expect("first refresh task should join"),
            second.await.expect("second refresh task should join"),
        ];
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert_eq!(
            results
                .iter()
                .filter(|result| matches!(result, Err(RefreshError::Replay)))
                .count(),
            1
        );
        let winner = results
            .iter()
            .find_map(|result| result.as_ref().ok())
            .expect("one refresh should win");
        let winner_access =
            decode_access_token(&winner.access_token).expect("winner access should decode");
        assert_eq!(
            winner_access.historical_session_version,
            Some(INITIAL_SESSION_VERSION)
        );
        assert_eq!(
            service.validate_access_context(&winner_access),
            Err(AccessCredentialError::SessionInvalid),
            "a valid stale internal refresh is an integrity fault and revokes the family"
        );
        assert_eq!(
            service.validate_access_context(&initial_access),
            Err(AccessCredentialError::SessionInvalid)
        );
        assert_eq!(service.session_count(), Ok(0));
        assert!(matches!(
            service.refresh(&initial.refresh_token).await,
            Err(RefreshError::Invalid)
        ));
    })
    .await;
}

#[tokio::test]
async fn manager_auth_access_singleflight_returns_one_rotated_access_to_all_waiters() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("manager-auth-access-singleflight.sqlite").await;
    let now = Arc::new(AtomicI64::new(crate::utils::auth::get_current_timestamp()));

    ({
        let now = Arc::clone(&now);
        async move {
            let service_now = Arc::clone(&now);
            let service = Arc::new(
                ManagerAuthService::new_for_test(
                    test_db_context.runtime(),
                    Arc::new(move || service_now.load(Ordering::SeqCst)),
                )
                .await,
            );
            let initial = service
                .bootstrap(INITIAL_PASSWORD)
                .await
                .expect("bootstrap should succeed");
            let initial_access =
                decode_access_token(&initial.access_token).expect("initial access should decode");
            assert_eq!(
                service
                    .access_for_session(
                        initial_access.login_instance_id,
                        initial_access.credential_epoch,
                    )
                    .await
                    .expect("fresh cache should return"),
                initial.access_token,
                "fresh access must be returned without rotation"
            );

            now.fetch_add(ACCESS_TOKEN_ISSUE_SEC - 30, Ordering::SeqCst);
            let barrier = Arc::new(Barrier::new(3));
            let mut handles = Vec::new();
            let login_instance_id = initial_access.login_instance_id;
            let credential_epoch = initial_access.credential_epoch;
            for _ in 0..2 {
                let service = Arc::clone(&service);
                let barrier = Arc::clone(&barrier);
                handles.push(tokio::spawn(async move {
                    barrier.wait().await;
                    service
                        .access_for_session(login_instance_id, credential_epoch)
                        .await
                }));
            }
            barrier.wait().await;
            let first = handles
                .remove(0)
                .await
                .expect("first access task should join")
                .expect("first access should succeed");
            let second = handles
                .remove(0)
                .await
                .expect("second access task should join")
                .expect("second access should succeed");
            assert_eq!(first, second, "all waiters must receive one cached access");
            assert_ne!(first, initial.access_token);

            let persisted = ManagerAuthInstance::get_instance(
                &test_db_context,
                initial_access.login_instance_id,
            )
            .await
            .expect("session lookup should succeed")
            .expect("session should remain active");
            assert_eq!(persisted.refresh_generation, 2);
            assert_eq!(persisted.session_version, INITIAL_SESSION_VERSION);
            let rotated_access = decode_access_token(&first).expect("rotated access should decode");
            assert_eq!(service.validate_access_context(&rotated_access), Ok(()));
            assert_eq!(
                service.validate_access_context(&initial_access),
                Err(AccessCredentialError::SessionInvalid)
            );
        }
    })
    .await;
}

#[tokio::test]
async fn manager_auth_access_cache_degrades_only_until_cached_access_expires() {
    let test_db_context = TestDatabase::new_sqlite_source16_default(
        "manager-auth-access-cache-storage-failure.sqlite",
    )
    .await;
    let now = Arc::new(AtomicI64::new(crate::utils::auth::get_current_timestamp()));

    ({
        let now = Arc::clone(&now);
        async move {
            let service_now = Arc::clone(&now);
            let service = ManagerAuthService::new_for_test(
                test_db_context.runtime(),
                Arc::new(move || service_now.load(Ordering::SeqCst)),
            )
            .await;
            let initial = service
                .bootstrap(INITIAL_PASSWORD)
                .await
                .expect("bootstrap should succeed");
            let access =
                decode_access_token(&initial.access_token).expect("initial access should decode");

            test_db_context
                .execute_sqlite_batch("DROP TABLE manager_auth_instance")
                .await
                .expect("session table should drop");

            assert_eq!(
                service
                    .access_for_session(access.login_instance_id, access.credential_epoch)
                    .await
                    .expect("fresh cache must not need storage"),
                initial.access_token
            );
            now.fetch_add(ACCESS_TOKEN_ISSUE_SEC - 30, Ordering::SeqCst);
            assert_eq!(
                service
                    .access_for_session(access.login_instance_id, access.credential_epoch)
                    .await
                    .expect("unexpired fallback should survive storage failure"),
                initial.access_token
            );
            now.fetch_add(31, Ordering::SeqCst);
            assert_eq!(
                service
                    .access_for_session(access.login_instance_id, access.credential_epoch)
                    .await,
                Err(AccessTokenError::Storage)
            );
        }
    })
    .await;
}

#[tokio::test]
async fn manager_auth_logout_all_revokes_every_active_session_and_clears_registry() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("manager-auth-logout-all.sqlite").await;

    (async {
        let service = test_auth_service(&test_db_context).await;
        let first = service
            .bootstrap(INITIAL_PASSWORD)
            .await
            .expect("bootstrap should succeed");
        let second = service
            .login(test_source(1), INITIAL_PASSWORD)
            .await
            .expect("login should create another session");
        let first_access =
            decode_access_token(&first.access_token).expect("first access should decode");
        let second_access =
            decode_access_token(&second.access_token).expect("second access should decode");

        assert_eq!(
            service
                .logout_all(&second_access, test_source(94), INITIAL_PASSWORD, None)
                .await,
            Ok(2)
        );
        assert_eq!(service.session_count(), Ok(0));
        assert_eq!(
            service.validate_access_context(&first_access),
            Err(AccessCredentialError::SessionInvalid)
        );
        assert_eq!(
            service.validate_access_context(&second_access),
            Err(AccessCredentialError::SessionInvalid)
        );

        for session_id in [
            first_access.login_instance_id,
            second_access.login_instance_id,
        ] {
            let session = ManagerAuthInstance::get_instance(&test_db_context, session_id)
                .await
                .expect("revoked session lookup should query")
                .expect("revoked session should remain until expiry");
            assert!(session.revoked_at.is_some());
            assert_eq!(session.revoked_reason.as_deref(), Some("logout_all"));
        }
        assert!(matches!(
            service.refresh(&first.refresh_token).await,
            Err(RefreshError::Invalid)
        ));
    })
    .await;
}
