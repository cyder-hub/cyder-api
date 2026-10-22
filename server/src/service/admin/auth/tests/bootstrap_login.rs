use super::*;

#[tokio::test]
async fn cancelled_bootstrap_still_publishes_the_committed_auth_state() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("manager-auth-cancelled-bootstrap.sqlite").await;
    let service = Arc::new(test_auth_service(&test_db_context).await);
    let gate = service.pause_before_publication_for_test();
    let bootstrapping_service = Arc::clone(&service);
    let caller =
        tokio::spawn(async move { bootstrapping_service.bootstrap(INITIAL_PASSWORD).await });

    tokio::time::timeout(
        std::time::Duration::from_secs(30),
        gate.wait_until_reached(),
    )
    .await
    .expect("bootstrap should commit before publication is released");
    assert!(
        ManagerCredential::load(&test_db_context)
            .await
            .expect("committed credential should load")
            .is_some()
    );
    assert_eq!(
        service.bootstrap_status().expect("snapshot should load"),
        BootstrapStatus::Uninitialized,
        "the test gate should expose the post-commit publication window"
    );

    caller.abort();
    let _ = caller.await;
    gate.resume();
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        gate.wait_until_completed(),
    )
    .await
    .expect("detached bootstrap owner should publish auth state");

    assert_eq!(
        service.bootstrap_status().expect("snapshot should load"),
        BootstrapStatus::Ready
    );
    assert_eq!(service.session_count(), Ok(1));
    assert!(matches!(
        service.bootstrap(INITIAL_PASSWORD).await,
        Err(BootstrapError::AlreadyInitialized)
    ));
}

#[tokio::test]
async fn r97_cancelled_password_rotation_still_publishes_committed_epoch_and_revocation() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("r97-manager-auth-cancelled-rotation.sqlite")
            .await;
    let service = Arc::new(test_auth_service(&test_db_context).await);
    let initial = service
        .bootstrap(INITIAL_PASSWORD)
        .await
        .expect("bootstrap should succeed");
    let initial_access =
        decode_access_token(&initial.access_token).expect("initial access should decode");
    let gate = service.pause_before_publication_for_test();
    let rotating_service = Arc::clone(&service);
    let rotating_access = initial_access.clone();
    let caller = tokio::spawn(async move {
        rotating_service
            .rotate_password(
                &rotating_access,
                test_source(61),
                None,
                INITIAL_PASSWORD,
                ROTATED_PASSWORD,
            )
            .await
    });

    tokio::time::timeout(
        std::time::Duration::from_secs(30),
        gate.wait_until_reached(),
    )
    .await
    .expect("password rotation should commit before publication is released");
    let committed = ManagerCredential::load(&test_db_context)
        .await
        .expect("committed credential should load")
        .expect("committed credential should exist");
    assert_ne!(
        committed.credential_epoch,
        initial_access.credential_epoch.to_string()
    );
    let active = ManagerAuthInstance::list_active_instances(
        &test_db_context,
        chrono::Utc::now().timestamp(),
    )
    .await
    .expect("committed replacement session should load");
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].credential_epoch, committed.credential_epoch);
    assert_eq!(
        service.validate_access_context(&initial_access),
        Ok(()),
        "the test gate should expose the post-commit publication window"
    );

    caller.abort();
    let _ = caller.await;
    gate.resume();
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        gate.wait_until_completed(),
    )
    .await
    .expect("detached rotation owner should publish auth state");

    assert_eq!(
        service.validate_access_context(&initial_access),
        Err(AccessCredentialError::EpochMismatchOrUninitialized)
    );
    assert_eq!(service.session_count(), Ok(1));
    service
        .login(test_source(62), ROTATED_PASSWORD)
        .await
        .expect("published rotated credential should authenticate");
    assert!(matches!(
        service.login(test_source(62), INITIAL_PASSWORD).await,
        Err(LoginError::InvalidPassword)
    ));
}

#[tokio::test]
async fn manager_auth_service_bootstrap_login_rotate_and_epoch_invalidation() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("manager-auth-service-lifecycle.sqlite").await;

    (async {
        let service = test_auth_service(&test_db_context).await;
        assert_eq!(
            service.bootstrap_status().expect("status should load"),
            BootstrapStatus::Uninitialized
        );

        let bootstrapped = service
            .bootstrap(INITIAL_PASSWORD)
            .await
            .expect("bootstrap should succeed");
        assert_eq!(
            service.bootstrap_status().expect("status should load"),
            BootstrapStatus::Ready
        );
        let initial_access = decode_access_token(&bootstrapped.access_token)
            .expect("bootstrap access should decode");
        let initial_refresh = decode_refresh_token(&bootstrapped.refresh_token)
            .expect("bootstrap refresh should decode");
        assert_eq!(
            initial_access.credential_epoch,
            initial_refresh.credential_epoch
        );

        let login_tokens = service
            .login(test_source(1), INITIAL_PASSWORD)
            .await
            .expect("initialized password should login");
        let rotated = service
            .rotate_password(
                &initial_access,
                test_source(1),
                None,
                INITIAL_PASSWORD,
                ROTATED_PASSWORD,
            )
            .await
            .expect("rotation should succeed");
        let rotated_access =
            decode_access_token(&rotated.access_token).expect("rotated access should decode");
        assert_ne!(
            initial_access.credential_epoch,
            rotated_access.credential_epoch
        );
        assert_eq!(
            service.validate_access_context(&initial_access),
            Err(AccessCredentialError::EpochMismatchOrUninitialized)
        );
        assert!(matches!(
            service.refresh(&bootstrapped.refresh_token).await,
            Err(RefreshError::EpochMismatch)
        ));
        assert!(matches!(
            service.refresh(&login_tokens.refresh_token).await,
            Err(RefreshError::EpochMismatch)
        ));
        assert!(matches!(
            service.login(test_source(1), INITIAL_PASSWORD).await,
            Err(LoginError::InvalidPassword)
        ));
        service
            .login(test_source(1), ROTATED_PASSWORD)
            .await
            .expect("rotated password should login");
        assert!(matches!(
            service
                .rotate_password(
                    &rotated_access,
                    test_source(1),
                    None,
                    ROTATED_PASSWORD,
                    ROTATED_PASSWORD,
                )
                .await,
            Err(RotatePasswordError::SamePassword)
        ));
        assert!(matches!(
            service
                .rotate_password(
                    &rotated_access,
                    test_source(1),
                    None,
                    "wrong horse battery staple",
                    "another sufficiently long manager password",
                )
                .await,
            Err(RotatePasswordError::InvalidCurrentPassword)
        ));
        assert!(matches!(
            service
                .rotate_password(
                    &rotated_access,
                    test_source(1),
                    None,
                    ROTATED_PASSWORD,
                    "too short",
                )
                .await,
            Err(RotatePasswordError::PasswordPolicy(_))
        ));
        service
            .logout_session(
                rotated_access.login_instance_id,
                rotated_access.credential_epoch,
            )
            .await
            .expect("logout should revoke the current session");
        assert!(matches!(
            service.refresh(&rotated.refresh_token).await,
            Err(RefreshError::Invalid)
        ));
        service
            .logout_session(
                initial_access.login_instance_id,
                initial_access.credential_epoch,
            )
            .await
            .expect("stale current-session logout should be idempotent");
    })
    .await;
}

#[tokio::test]
async fn concurrent_bootstrap_has_exactly_one_winner_without_timing_assumptions() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("manager-auth-bootstrap-race.sqlite").await;

    (async {
        let service = Arc::new(test_auth_service(&test_db_context).await);
        let barrier = Arc::new(Barrier::new(3));
        let first = {
            let service = Arc::clone(&service);
            let barrier = Arc::clone(&barrier);
            tokio::spawn(async move {
                barrier.wait().await;
                service.bootstrap(INITIAL_PASSWORD).await
            })
        };
        let second = {
            let service = Arc::clone(&service);
            let barrier = Arc::clone(&barrier);
            tokio::spawn(async move {
                barrier.wait().await;
                service
                    .bootstrap("a distinct and sufficiently long bootstrap password")
                    .await
            })
        };

        barrier.wait().await;
        let results = [
            first.await.expect("first bootstrap task should join"),
            second.await.expect("second bootstrap task should join"),
        ];
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert!(
            results
                .iter()
                .filter_map(|result| result.as_ref().err())
                .all(|error| matches!(
                    error,
                    BootstrapError::Busy | BootstrapError::AlreadyInitialized
                ))
        );
        assert_eq!(
            service.bootstrap_status().expect("status should load"),
            BootstrapStatus::Ready
        );
    })
    .await;
}

#[tokio::test]
async fn concurrent_rotation_has_one_new_epoch_and_rejects_the_loser() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("manager-auth-rotation-race.sqlite").await;

    (async {
        let service = Arc::new(test_auth_service(&test_db_context).await);
        let bootstrapped = service
            .bootstrap(INITIAL_PASSWORD)
            .await
            .expect("bootstrap should succeed");
        let access = decode_access_token(&bootstrapped.access_token)
            .expect("bootstrap access should decode");
        let barrier = Arc::new(Barrier::new(3));
        let first = {
            let service = Arc::clone(&service);
            let barrier = Arc::clone(&barrier);
            let access = access.clone();
            tokio::spawn(async move {
                barrier.wait().await;
                service
                    .rotate_password(
                        &access,
                        test_source(1),
                        None,
                        INITIAL_PASSWORD,
                        ROTATED_PASSWORD,
                    )
                    .await
            })
        };
        let second = {
            let service = Arc::clone(&service);
            let barrier = Arc::clone(&barrier);
            let access = access.clone();
            tokio::spawn(async move {
                barrier.wait().await;
                service
                    .rotate_password(
                        &access,
                        test_source(2),
                        None,
                        INITIAL_PASSWORD,
                        "a second sufficiently long rotated manager password",
                    )
                    .await
            })
        };

        barrier.wait().await;
        let results = [
            first.await.expect("first rotation task should join"),
            second.await.expect("second rotation task should join"),
        ];
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert!(
            results
                .iter()
                .filter_map(|result| result.as_ref().err())
                .all(|error| matches!(
                    error,
                    RotatePasswordError::Busy | RotatePasswordError::EpochConflict
                ))
        );
        assert_eq!(
            service.validate_access_context(&access),
            Err(AccessCredentialError::EpochMismatchOrUninitialized)
        );
    })
    .await;
}

#[tokio::test]
async fn manager_auth_service_rate_limits_only_invalid_password_attempts() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("manager-auth-service-rate-limit.sqlite").await;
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
            service
                .bootstrap(INITIAL_PASSWORD)
                .await
                .expect("bootstrap should succeed");

            for _ in 0..5 {
                assert!(matches!(
                    service
                        .login(test_source(1), "wrong horse battery staple")
                        .await,
                    Err(LoginError::InvalidPassword)
                ));
            }
            assert_eq!(
                service.login(test_source(1), INITIAL_PASSWORD).await.err(),
                Some(LoginError::SourceRateLimited { retry_after: 60 })
            );
            service
                .login(test_source(2), INITIAL_PASSWORD)
                .await
                .expect("a different source must remain independent");
            now.fetch_add(61, Ordering::SeqCst);
            service
                .login(test_source(1), INITIAL_PASSWORD)
                .await
                .expect("login should recover after lock window");
        }
    })
    .await;
}

#[tokio::test]
async fn manager_auth_login_success_clears_only_its_source_and_format_errors_do_not_count() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("manager-auth-source-clear.sqlite").await;

    (async {
        let service = test_auth_service(&test_db_context).await;
        service
            .bootstrap(INITIAL_PASSWORD)
            .await
            .expect("bootstrap should succeed");

        for _ in 0..5 {
            assert!(matches!(
                service.login(test_source(3), "short").await,
                Err(LoginError::InvalidPassword)
            ));
        }
        service
            .login(test_source(3), INITIAL_PASSWORD)
            .await
            .expect("format errors must not lock a source");

        for _ in 0..2 {
            assert!(matches!(
                service
                    .login(test_source(4), "wrong horse battery staple")
                    .await,
                Err(LoginError::InvalidPassword)
            ));
        }
        assert_eq!(service.login_protection_counts().0, 1);
        service
            .login(test_source(4), INITIAL_PASSWORD)
            .await
            .expect("successful login should clear its source failures");
        assert_eq!(service.login_protection_counts().0, 0);
    })
    .await;
}

#[tokio::test]
async fn manager_auth_global_login_protection_is_bounded_and_recovers_by_window() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("manager-auth-global-protection.sqlite").await;

    (async {
        let now = Arc::new(AtomicI64::new(10_000));
        let service_now = Arc::clone(&now);
        let service = ManagerAuthService::new_for_test(
            test_db_context.runtime(),
            Arc::new(move || service_now.load(Ordering::SeqCst)),
        )
        .await;

        for _ in 0..GLOBAL_LOGIN_VERIFICATION_LIMIT {
            service
                .reserve_global_verification(now.load(Ordering::SeqCst))
                .expect("the configured global verification budget should be available");
        }
        assert_eq!(service.login_protection_counts(), (0, 30));
        assert_eq!(
            service
                .reserve_global_verification(now.load(Ordering::SeqCst))
                .err(),
            Some(LoginError::GlobalRateLimited { retry_after: 60 })
        );

        let source = test_source(5);
        for _ in 0..LOGIN_FAILURE_LIMIT {
            service.record_login_failure(source, now.load(Ordering::SeqCst));
        }
        assert_eq!(service.source_retry_after(source, 10_000), Some(60));
        assert_eq!(
            service.login_protection_counts().1,
            30,
            "source lock checks do not consume the global budget"
        );
        for index in 0..=LOGIN_SOURCE_CAPACITY {
            service.record_login_failure(
                IpAddr::V4(Ipv4Addr::from(0xac10_0000_u32 + index as u32)),
                now.load(Ordering::SeqCst),
            );
        }
        assert_eq!(
            service.login_protection_counts().0,
            LOGIN_SOURCE_CAPACITY,
            "password source protection must stay bounded"
        );

        now.fetch_add(61, Ordering::SeqCst);
        assert_eq!(service.source_retry_after(source, 10_061), None);
        service
            .reserve_global_verification(10_061)
            .expect("global protection should recover after its window");
        assert_eq!(service.login_protection_counts(), (0, 1));
    })
    .await;
}

#[tokio::test]
async fn manager_auth_service_reloads_manual_delete_only_after_restart() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("manager-auth-service-recovery.sqlite").await;

    (async {
        let service = test_auth_service(&test_db_context).await;
        service
            .bootstrap(INITIAL_PASSWORD)
            .await
            .expect("bootstrap should succeed");

        test_db_context
            .execute_sqlite_batch("DELETE FROM manager_credential")
            .await
            .expect("manual recovery delete should succeed");

        assert_eq!(
            service
                .bootstrap_status()
                .expect("memory status should remain"),
            BootstrapStatus::Ready
        );
        let restarted = test_auth_service(&test_db_context).await;
        assert_eq!(
            restarted.bootstrap_status().expect("restart should reload"),
            BootstrapStatus::Uninitialized
        );
    })
    .await;
}

#[tokio::test]
async fn app_state_builds_when_manager_credential_is_uninitialized_or_corrupt() {
    let uninitialized_db =
        TestDatabase::new_sqlite_source16_default("app-state-auth-uninitialized.sqlite").await;
    (async {
        let app_state =
            crate::service::app_state::create_test_app_state_for_historical_manager_auth(
                uninitialized_db.clone(),
            )
            .await;
        assert_eq!(
            app_state
                .admin()
                .auth
                .bootstrap_status()
                .expect("missing credential should be bootstrap state"),
            BootstrapStatus::Uninitialized
        );
    })
    .await;

    let corrupt_db =
        TestDatabase::new_sqlite_source16_default("app-state-auth-corrupt.sqlite").await;
    (async {
        ManagerCredential::insert_unchecked_for_test(
            &corrupt_db,
            NewManagerCredential {
                password_verifier: "not-a-phc-but-long-enough".to_string(),
                credential_epoch: uuid::Uuid::new_v4().to_string(),
                now: 1,
            },
        )
        .await
        .expect("corrupt fixture should persist");
        let app_state =
            crate::service::app_state::create_test_app_state_for_historical_manager_auth(
                corrupt_db.clone(),
            )
            .await;
        assert_eq!(
            app_state.admin().auth.bootstrap_status(),
            Err(super::BootstrapStatusError::Unavailable)
        );
        assert!(
            app_state.max_body_size() > 0,
            "proxy app state should still build"
        );
    })
    .await;

    let corrupt_epoch_db =
        TestDatabase::new_sqlite_source16_default("app-state-auth-corrupt-epoch.sqlite").await;
    (async {
        test_auth_service(&corrupt_epoch_db)
            .await
            .bootstrap(INITIAL_PASSWORD)
            .await
            .expect("valid credential fixture should bootstrap");
        let rejected = corrupt_epoch_db
            .execute_sqlite_batch("UPDATE manager_credential SET credential_epoch = 'not-a-uuid'")
            .await
            .expect_err("terminal schema should reject a corrupt credential epoch");
        assert!(format!("{rejected:?}").contains("credential_epoch"));
        let app_state =
            crate::service::app_state::create_test_app_state_for_historical_manager_auth(
                corrupt_epoch_db.clone(),
            )
            .await;
        assert_eq!(
            app_state.admin().auth.bootstrap_status(),
            Ok(BootstrapStatus::Ready)
        );
        assert!(
            app_state.max_body_size() > 0,
            "proxy app state should still build"
        );
    })
    .await;
}
