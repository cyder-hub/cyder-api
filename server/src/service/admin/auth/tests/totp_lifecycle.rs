use super::*;

#[tokio::test]
async fn manager_totp_disabled_and_enabled_login_session_contracts_are_distinct() {
    let disabled_db =
        TestDatabase::new_sqlite_source16_default("manager-totp-disabled-login.sqlite").await;
    (async {
        let service = test_auth_service(&disabled_db).await;
        service
            .bootstrap(INITIAL_PASSWORD)
            .await
            .expect("bootstrap should succeed");
        let result = service
            .login_password(test_source(1), INITIAL_PASSWORD)
            .await
            .expect("disabled password login should authenticate");
        assert!(matches!(result, LoginPasswordResult::Authenticated(_)));
        assert_eq!(service.session_count(), Ok(2));
        assert_eq!(service.totp_status(), Ok(ManagerTotpPublicState::Disabled));
    })
    .await;

    let enabled_db =
        TestDatabase::new_sqlite_source16_default("manager-totp-enabled-login.sqlite").await;
    let now = Arc::new(AtomicI64::new(1_800_000_000));
    ({
        let now = Arc::clone(&now);
        async move {
            let service = test_totp_auth_service(&enabled_db, &now, test_secret_encryption()).await;
            let enrolled =
                enroll_manager(&service, test_source(2), now.load(Ordering::SeqCst)).await;
            assert_eq!(
                service.validate_access_context(&enrolled.initial_access),
                Err(AccessCredentialError::EpochMismatchOrUninitialized)
            );
            assert_eq!(service.session_count(), Ok(1));

            let first = match service
                .login_password(test_source(3), INITIAL_PASSWORD)
                .await
                .expect("enabled password stage should succeed")
            {
                LoginPasswordResult::TotpRequired(challenge) => challenge,
                LoginPasswordResult::Authenticated(_) => {
                    panic!("enabled password stage must not authenticate")
                }
            };
            assert_eq!(first.expires_in, LOGIN_TOTP_CHALLENGE_TTL_SEC as u64);
            assert_eq!(service.session_count(), Ok(1));

            let replacement = match service
                .login_password(test_source(3), INITIAL_PASSWORD)
                .await
                .expect("same-context password stage should replace its challenge")
            {
                LoginPasswordResult::TotpRequired(challenge) => challenge,
                LoginPasswordResult::Authenticated(_) => {
                    panic!("enabled password stage must not authenticate")
                }
            };
            assert_ne!(first.challenge, replacement.challenge);
            let protection_before_invalid_challenge = service.totp_protection_counts();
            assert!(matches!(
                service
                    .login_totp(test_source(3), first.challenge, "000000",)
                    .await,
                Err(ManagerTotpVerificationError::ChallengeInvalidOrExpired)
            ));
            assert_eq!(
                service.totp_protection_counts(),
                protection_before_invalid_challenge
            );

            now.fetch_add(30, Ordering::SeqCst);
            let current = now.load(Ordering::SeqCst);
            assert!(matches!(
                service
                    .login_totp(
                        test_source(4),
                        replacement.challenge,
                        &code_for(&enrolled.secret, current),
                    )
                    .await,
                Err(ManagerTotpVerificationError::ChallengeInvalidOrExpired)
            ));
            assert_eq!(
                service.totp_protection_counts(),
                protection_before_invalid_challenge
            );
            assert_eq!(
                service
                    .login_totp(
                        test_source(3),
                        replacement.challenge,
                        &code_for(&enrolled.secret, current),
                    )
                    .await
                    .map(|_| ()),
                Ok(())
            );
            assert_eq!(service.session_count(), Ok(2));
            assert!(matches!(
                service
                    .login_totp(
                        test_source(3),
                        replacement.challenge,
                        &code_for(&enrolled.secret, current),
                    )
                    .await,
                Err(ManagerTotpVerificationError::ChallengeInvalidOrExpired)
            ));
        }
    })
    .await;
}

#[tokio::test]
async fn manager_totp_challenge_containers_enforce_binding_ttl_attempts_replacement_and_capacity() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("manager-totp-challenge-containers.sqlite").await;
    (async {
        let service = test_auth_service(&test_db_context).await;
        let now = 1_800_000_000;
        let epoch = uuid::Uuid::from_u128(1);
        let source = test_source(10);

        let first = service
            .create_login_totp_challenge(epoch, source, now)
            .expect("first login challenge should fit");
        assert_eq!(first.challenge.get_version_num(), 4);
        assert_eq!(
            service.validate_login_totp_challenge(
                first.challenge,
                uuid::Uuid::from_u128(2),
                source,
                now,
            ),
            Err(ManagerTotpVerificationError::ChallengeInvalidOrExpired)
        );
        assert_eq!(
            service.validate_login_totp_challenge(first.challenge, epoch, test_source(11), now,),
            Err(ManagerTotpVerificationError::ChallengeInvalidOrExpired)
        );

        let replacement = service
            .create_login_totp_challenge(epoch, source, now)
            .expect("same login context should replace its challenge");
        assert_ne!(first.challenge, replacement.challenge);
        assert_eq!(service.totp_challenge_counts(), (1, 0, 0));
        assert_eq!(
            service.validate_login_totp_challenge(first.challenge, epoch, source, now),
            Err(ManagerTotpVerificationError::ChallengeInvalidOrExpired)
        );
        for _ in 1..TOTP_CHALLENGE_ATTEMPT_LIMIT {
            assert_eq!(
                service.record_login_challenge_failure(replacement.challenge),
                Ok(())
            );
        }
        assert_eq!(
            service.record_login_challenge_failure(replacement.challenge),
            Err(ManagerTotpVerificationError::ChallengeAttemptsExhausted)
        );
        assert_eq!(service.totp_challenge_counts(), (0, 0, 0));

        let expiring = service
            .create_login_totp_challenge(epoch, source, now)
            .expect("expiring challenge should fit");
        assert_eq!(
            service.validate_login_totp_challenge(
                expiring.challenge,
                epoch,
                source,
                now + LOGIN_TOTP_CHALLENGE_TTL_SEC,
            ),
            Err(ManagerTotpVerificationError::ChallengeInvalidOrExpired)
        );
        assert_eq!(service.totp_challenge_counts(), (0, 0, 0));

        {
            let mut challenges = service
                .totp_challenges
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for index in 0..LOGIN_TOTP_CHALLENGE_CAPACITY {
                challenges.login.insert(
                    uuid::Uuid::new_v4(),
                    super::LoginTotpChallenge {
                        credential_epoch: uuid::Uuid::from_u128(index as u128 + 10),
                        source,
                        expires_at: now + 1_000,
                        attempts: 0,
                    },
                );
            }
        }
        assert!(matches!(
            service.create_login_totp_challenge(
                uuid::Uuid::from_u128(10_000),
                test_source(12),
                now,
            ),
            Err(LoginPasswordError::Busy)
        ));

        service.clear_all_totp_challenges();
        let setup_first = service
            .create_setup_totp_challenge(ManagerTotpSetupAction::Enroll, 41, epoch, source, now)
            .expect("first setup challenge should fit");
        let setup_replacement = service
            .create_setup_totp_challenge(ManagerTotpSetupAction::Replace, 41, epoch, source, now)
            .expect("same session should replace its setup challenge");
        assert_ne!(setup_first.challenge, setup_replacement.challenge);
        assert_eq!(setup_replacement.challenge.get_version_num(), 4);
        assert_eq!(service.totp_challenge_counts(), (0, 1, 0));
        {
            let challenges = service
                .totp_challenges
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let stored = challenges
                .setup
                .get(&setup_replacement.challenge)
                .expect("replacement setup challenge should remain");
            assert_eq!(stored.action, ManagerTotpSetupAction::Replace);
            assert_eq!(stored.login_instance_id, 41);
            assert_eq!(stored.credential_epoch, epoch);
            assert_eq!(stored.source, source);
            assert_eq!(stored.expires_at, now + SETUP_TOTP_CHALLENGE_TTL_SEC);
        }
        let protection_before_setup_mismatch = service.totp_protection_counts();
        assert!(matches!(
            service.verify_setup_totp_challenge(
                setup_replacement.challenge,
                ManagerTotpSetupAction::Enroll,
                41,
                epoch,
                source,
                "000000",
                None,
                now,
            ),
            Err(ManagerTotpVerificationError::ChallengeInvalidOrExpired)
        ));
        assert_eq!(
            service.totp_protection_counts(),
            protection_before_setup_mismatch
        );
        assert_eq!(service.totp_challenge_counts(), (0, 1, 0));
        for _ in 1..TOTP_CHALLENGE_ATTEMPT_LIMIT {
            assert!(matches!(
                service.verify_setup_totp_challenge(
                    setup_replacement.challenge,
                    ManagerTotpSetupAction::Replace,
                    41,
                    epoch,
                    source,
                    "abcdef",
                    None,
                    now,
                ),
                Err(ManagerTotpVerificationError::Invalid)
            ));
        }
        assert!(matches!(
            service.verify_setup_totp_challenge(
                setup_replacement.challenge,
                ManagerTotpSetupAction::Replace,
                41,
                epoch,
                source,
                "abcdef",
                None,
                now,
            ),
            Err(ManagerTotpVerificationError::ChallengeAttemptsExhausted)
        ));
        assert_eq!(service.totp_challenge_counts(), (0, 0, 0));
        assert_eq!(
            service.totp_protection_counts(),
            (1, protection_before_setup_mismatch.1)
        );
        service.clear_totp_failures(source);

        service.clear_all_totp_challenges();
        {
            let mut challenges = service
                .totp_challenges
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for index in 0..SETUP_TOTP_CHALLENGE_CAPACITY {
                challenges.setup.insert(
                    uuid::Uuid::new_v4(),
                    super::SetupTotpChallenge {
                        action: ManagerTotpSetupAction::Enroll,
                        login_instance_id: index as i64,
                        credential_epoch: epoch,
                        source,
                        expires_at: now + 1_000,
                        attempts: 0,
                        manual_secret: SensitiveSecret::new("A".repeat(32)),
                    },
                );
            }
        }
        assert!(matches!(
            service.create_setup_totp_challenge(
                ManagerTotpSetupAction::Enroll,
                10_000,
                epoch,
                source,
                now,
            ),
            Err(ManagerTotpVerificationError::Busy)
        ));

        service.clear_all_totp_challenges();
        {
            let mut challenges = service
                .totp_challenges
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for _ in 0..RECOVERY_TOTP_CHALLENGE_CAPACITY {
                challenges.recovery.insert(
                    uuid::Uuid::new_v4(),
                    super::RecoveryTotpChallenge {
                        credential_epoch: epoch,
                        source,
                        expires_at: now + 1_000,
                        attempts: 0,
                        manual_secret: SensitiveSecret::new("A".repeat(32)),
                    },
                );
            }
        }
        let provisioning =
            generate_manager_totp_provisioning().expect("provisioning should generate");
        let recovery = service
            .create_recovery_totp_challenge(epoch, source, now, &provisioning)
            .expect("new recovery start should replace prior challenges");
        assert_eq!(recovery.challenge.get_version_num(), 4);
        assert_eq!(service.totp_challenge_counts(), (0, 0, 1));
        let protection_before_recovery_mismatch = service.totp_protection_counts();
        assert!(matches!(
            service.verify_recovery_totp_challenge(
                recovery.challenge,
                epoch,
                test_source(13),
                "000000",
                0,
                now,
            ),
            Err(ManagerTotpVerificationError::ChallengeInvalidOrExpired)
        ));
        assert_eq!(
            service.totp_protection_counts(),
            protection_before_recovery_mismatch
        );
        {
            let mut challenges = service
                .totp_challenges
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            ManagerAuthService::prune_totp_challenges(
                &mut challenges,
                now + SETUP_TOTP_CHALLENGE_TTL_SEC,
            );
        }
        assert_eq!(service.totp_challenge_counts(), (0, 0, 0));
    })
    .await;
}

#[tokio::test]
async fn manager_totp_protection_is_independent_bounded_and_dummy_verifier_is_valid() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("manager-totp-independent-protection.sqlite")
            .await;
    (async {
        let service = test_auth_service(&test_db_context).await;
        let now = 1_800_000_000;
        let locked_source = test_source(20);
        for _ in 0..TOTP_FAILURE_LIMIT {
            service.record_totp_failure(locked_source, now);
        }
        assert_eq!(
            service.precheck_totp_source(locked_source, now),
            Err(ManagerTotpVerificationError::SourceRateLimited { retry_after: 60 })
        );
        assert_eq!(service.login_protection_counts(), (0, 0));

        service.clear_totp_failures(locked_source);
        for index in 0..=TOTP_SOURCE_CAPACITY {
            service.record_totp_failure(
                IpAddr::V4(Ipv4Addr::from(0x0a00_0000_u32 + index as u32)),
                now,
            );
        }
        assert_eq!(service.totp_protection_counts().0, TOTP_SOURCE_CAPACITY);

        for _ in 0..GLOBAL_TOTP_VERIFICATION_LIMIT {
            assert_eq!(service.reserve_totp_global_verification(now), Ok(()));
        }
        assert_eq!(
            service.reserve_totp_global_verification(now),
            Err(ManagerTotpVerificationError::GlobalRateLimited { retry_after: 60 })
        );
        assert_eq!(service.login_protection_counts(), (0, 0));
        assert_eq!(service.reserve_totp_global_verification(now + 60), Ok(()));

        assert_eq!(
            PasswordEngine::new()
                .verify(
                    Zeroizing::new(DUMMY_RECOVERY_CODE.to_string()),
                    Zeroizing::new(DUMMY_RECOVERY_CODE_VERIFIER.to_string()),
                )
                .await,
            Err(PasswordOperationError::IncorrectPassword),
            "the fixed dummy PHC must be structurally valid and perform Argon2 verification"
        );
    })
    .await;
}

#[tokio::test]
async fn manager_totp_enroll_replace_and_disable_rotate_epoch_sessions_and_recovery_codes() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("manager-totp-service-lifecycle.sqlite").await;
    let now = Arc::new(AtomicI64::new(1_800_000_000));
    ({
        let now = Arc::clone(&now);
        async move {
            let service =
                test_totp_auth_service(&test_db_context, &now, test_secret_encryption()).await;
            let enrolled =
                enroll_manager(&service, test_source(30), now.load(Ordering::SeqCst)).await;
            assert_eq!(enrolled.recovery_codes.len(), 10);
            assert_eq!(
                ManagerTotpRecoveryCode::list(&test_db_context,)
                    .await
                    .expect("recovery rows should load")
                    .len(),
                10
            );
            assert_eq!(service.session_count(), Ok(1));

            now.fetch_add(30, Ordering::SeqCst);
            let replacement_started_at = now.load(Ordering::SeqCst);
            let old_recovery_rows = ManagerTotpRecoveryCode::list(&test_db_context)
                .await
                .expect("old recovery rows should load");
            let replacement = service
                .start_totp_replacement(
                    &enrolled.access,
                    test_source(30),
                    INITIAL_PASSWORD,
                    &code_for(&enrolled.secret, replacement_started_at),
                )
                .await
                .expect("replacement start should accept the old authenticator");
            assert_eq!(replacement.expires_in, SETUP_TOTP_CHALLENGE_TTL_SEC as u64);
            let replacement_secret = replacement.manual_secret.expose().to_string();
            assert_eq!(
                ManagerTotpRecoveryCode::list(&test_db_context,)
                    .await
                    .expect("old recovery rows should remain"),
                old_recovery_rows,
                "replacement start must preserve old recovery codes"
            );
            assert_eq!(
                service.session_count(),
                Ok(1),
                "replacement start must not rotate sessions"
            );

            assert!(matches!(
                service
                    .confirm_totp_replacement(
                        &enrolled.access,
                        test_source(30),
                        replacement.challenge,
                        &code_for(&replacement_secret, replacement_started_at),
                    )
                    .await,
                Err(ManagerTotpVerificationError::StepReplayed { .. })
            ));
            assert_eq!(service.totp_challenge_counts(), (0, 1, 0));
            {
                let challenges = service
                    .totp_challenges
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                assert_eq!(
                    challenges
                        .setup
                        .get(&replacement.challenge)
                        .expect("replayed setup challenge should remain")
                        .attempts,
                    1
                );
            }

            now.fetch_add(30, Ordering::SeqCst);
            let replaced_at = now.load(Ordering::SeqCst);
            let replaced = service
                .confirm_totp_replacement(
                    &enrolled.access,
                    test_source(30),
                    replacement.challenge,
                    &code_for(&replacement_secret, replaced_at),
                )
                .await
                .expect("replacement confirmation should accept the next step");
            let replaced_access = decode_access_token(&replaced.tokens.access_token)
                .expect("replacement access should decode");
            assert_eq!(
                service.validate_access_context(&enrolled.access),
                Err(AccessCredentialError::EpochMismatchOrUninitialized)
            );
            assert_eq!(service.validate_access_context(&replaced_access), Ok(()));
            assert_eq!(service.session_count(), Ok(1));
            assert_eq!(
                replaced
                    .recovery_codes
                    .as_ref()
                    .expect("replacement should return new recovery codes")
                    .expose()
                    .count(),
                10
            );
            let new_recovery_rows = ManagerTotpRecoveryCode::list(&test_db_context)
                .await
                .expect("new recovery rows should load");
            assert_eq!(new_recovery_rows.len(), 10);
            assert_ne!(
                new_recovery_rows, old_recovery_rows,
                "replacement must replace the complete recovery-code set"
            );
            for row in &new_recovery_rows {
                assert!(
                    !replaced
                        .recovery_codes
                        .as_ref()
                        .expect("replacement codes should remain in memory")
                        .expose()
                        .any(|code| row.code_verifier.contains(code)),
                    "persisted rows must contain only Argon2 verifiers"
                );
            }

            now.fetch_add(30, Ordering::SeqCst);
            let disabled = service
                .disable_totp(
                    &replaced_access,
                    test_source(30),
                    INITIAL_PASSWORD,
                    &code_for(&replacement_secret, now.load(Ordering::SeqCst)),
                )
                .await
                .expect("disable should accept password and current TOTP");
            let disabled_access = decode_access_token(&disabled.tokens.access_token)
                .expect("disabled access should decode");
            assert_eq!(disabled.state, ManagerTotpPublicState::Disabled);
            assert!(disabled.recovery_codes.is_none());
            assert_eq!(
                ManagerTotpRecoveryCode::list(&test_db_context,)
                    .await
                    .unwrap()
                    .len(),
                0
            );
            assert_eq!(service.session_count(), Ok(1));
            assert_eq!(
                service.validate_access_context(&replaced_access),
                Err(AccessCredentialError::EpochMismatchOrUninitialized)
            );
            assert_eq!(service.validate_access_context(&disabled_access), Ok(()));
            assert_eq!(service.totp_status(), Ok(ManagerTotpPublicState::Disabled));
            assert!(matches!(
                service
                    .login_password(test_source(31), INITIAL_PASSWORD)
                    .await,
                Ok(LoginPasswordResult::Authenticated(_))
            ));
        }
    })
    .await;
}

#[tokio::test]
async fn manager_totp_unavailable_keeps_sessions_operational_and_recovery_rebinds() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("manager-totp-unavailable-recovery.sqlite").await;
    let now = Arc::new(AtomicI64::new(1_800_000_000));
    ({
        let now = Arc::clone(&now);
        async move {
            let secret_encryption = test_secret_encryption();
            let service =
                test_totp_auth_service(&test_db_context, &now, Arc::clone(&secret_encryption))
                    .await;
            let enrolled =
                enroll_manager(&service, test_source(40), now.load(Ordering::SeqCst)).await;
            let stored_before = ManagerCredential::load(&test_db_context)
                .await
                .expect("credential should load")
                .expect("credential should exist");
            let stored_step = stored_before
                .totp_last_accepted_step
                .expect("enrolled credential should have a step");

            let pending = match service
                .login_password(test_source(41), INITIAL_PASSWORD)
                .await
                .expect("enabled password stage should create a challenge")
            {
                LoginPasswordResult::TotpRequired(challenge) => challenge,
                LoginPasswordResult::Authenticated(_) => {
                    panic!("enabled password stage must not create a session")
                }
            };
            let protection_before_invalid_code = service.totp_protection_counts();
            assert!(matches!(
                service
                    .login_totp(test_source(41), pending.challenge, "abcdef")
                    .await,
                Err(ManagerTotpVerificationError::Invalid)
            ));
            assert_eq!(service.totp_challenge_counts(), (1, 0, 0));
            assert_eq!(
                service.totp_protection_counts(),
                (1, protection_before_invalid_code.1),
                "format errors count toward the source and challenge, not global crypto"
            );

            ManagerCredential::corrupt_totp_ciphertext_for_test(&test_db_context)
                .await
                .expect("ciphertext corruption should succeed");

            let restarted =
                test_totp_auth_service(&test_db_context, &now, Arc::clone(&secret_encryption))
                    .await;
            assert_eq!(
                restarted.totp_challenge_counts(),
                (0, 0, 0),
                "restart must clear in-memory challenges"
            );
            assert_eq!(
                restarted.totp_protection_counts(),
                (0, 0),
                "restart must clear in-memory TOTP protection"
            );
            assert_eq!(
                ManagerCredential::load(&test_db_context,)
                    .await
                    .unwrap()
                    .unwrap()
                    .totp_last_accepted_step,
                Some(stored_step),
                "restart must preserve the persisted replay watermark"
            );
            assert_eq!(restarted.session_count(), Ok(1));

            let rebuilt_access = restarted
                .access_for_session(
                    enrolled.access.login_instance_id,
                    enrolled.access.credential_epoch,
                )
                .await
                .expect("existing session should recover an access token");
            let rebuilt_access =
                decode_access_token(&rebuilt_access).expect("recovered access should decode");
            assert_eq!(restarted.validate_access_context(&rebuilt_access), Ok(()));
            assert_eq!(
                restarted.totp_status(),
                Ok(ManagerTotpPublicState::Unavailable {
                    enabled_at: Some(1_800_000_000)
                })
            );
            assert!(matches!(
                restarted
                    .login_password(test_source(42), INITIAL_PASSWORD)
                    .await,
                Err(LoginPasswordError::ManagerTotpUnavailable)
            ));
            assert_eq!(restarted.session_count(), Ok(1));
            assert_eq!(
                restarted
                    .verify_sensitive_totp(&rebuilt_access, test_source(42), Some("000000"),)
                    .await,
                Err(ManagerTotpVerificationError::Unavailable)
            );

            let existing_ids = ManagerTotpRecoveryCode::list(&test_db_context)
                .await
                .expect("recovery rows should load")
                .into_iter()
                .map(|row| row.code_id)
                .collect::<Vec<_>>();
            let missing_id = (0..10_000)
                .map(|value| format!("{value:04}"))
                .find(|candidate| !existing_ids.contains(candidate))
                .expect("ten rows cannot exhaust four decimal characters");
            let missing_recovery_code = format!("{missing_id}{}", "0".repeat(16));
            assert!(matches!(
                restarted
                    .start_totp_recovery(test_source(43), INITIAL_PASSWORD, &missing_recovery_code,)
                    .await,
                Err(ManagerTotpVerificationError::RecoveryCredentialsInvalid)
            ));
            assert_eq!(restarted.session_count(), Ok(1));
            assert_eq!(
                ManagerTotpRecoveryCode::list(&test_db_context,)
                    .await
                    .unwrap()
                    .len(),
                10
            );

            let recovery = restarted
                .start_totp_recovery(
                    test_source(43),
                    INITIAL_PASSWORD,
                    &enrolled.recovery_codes[0],
                )
                .await
                .expect("a recovery code must recover an unavailable TOTP secret");
            assert_eq!(restarted.session_count(), Ok(0));
            assert_eq!(
                ManagerTotpRecoveryCode::list(&test_db_context,)
                    .await
                    .unwrap()
                    .len(),
                9
            );
            let normalized_consumed = enrolled.recovery_codes[0].replace('-', "");
            assert!(
                ManagerTotpRecoveryCode::load_by_code_id(
                    &test_db_context,
                    &normalized_consumed[..4]
                )
                .await
                .unwrap()
                .is_none(),
                "recovery start must consume exactly the submitted row"
            );
            let during_recovery = ManagerCredential::load(&test_db_context)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                during_recovery.credential_epoch,
                stored_before.credential_epoch
            );
            assert_eq!(during_recovery.totp_last_accepted_step, Some(stored_step));
            assert_eq!(during_recovery.totp_secret_ciphertext, Some(vec![1_u8]));

            now.fetch_add(30, Ordering::SeqCst);
            let recovery_secret = recovery.manual_secret.expose().to_string();
            let recovered = restarted
                .confirm_totp_recovery(
                    test_source(43),
                    recovery.challenge,
                    &code_for(&recovery_secret, now.load(Ordering::SeqCst)),
                )
                .await
                .expect("recovery confirmation should install a new TOTP tuple");
            let recovered_access = decode_access_token(&recovered.tokens.access_token)
                .expect("recovery access should decode");
            assert_eq!(restarted.session_count(), Ok(1));
            assert_eq!(restarted.validate_access_context(&recovered_access), Ok(()));
            assert_eq!(
                ManagerTotpRecoveryCode::list(&test_db_context,)
                    .await
                    .unwrap()
                    .len(),
                10
            );
            assert!(matches!(
                restarted.totp_status(),
                Ok(ManagerTotpPublicState::Enabled { .. })
            ));
            let stored_after = ManagerCredential::load(&test_db_context)
                .await
                .unwrap()
                .unwrap();
            assert_ne!(
                stored_after.credential_epoch,
                stored_before.credential_epoch
            );
            assert_ne!(stored_after.totp_secret_ciphertext, Some(vec![1_u8]));
            assert!(
                stored_after.totp_last_accepted_step.unwrap() > stored_step,
                "recovery confirmation must install a strictly newer step"
            );

            let final_restart =
                test_totp_auth_service(&test_db_context, &now, Arc::clone(&secret_encryption))
                    .await;
            assert_eq!(final_restart.totp_challenge_counts(), (0, 0, 0));
            assert_eq!(final_restart.totp_protection_counts(), (0, 0));
            assert!(matches!(
                final_restart.totp_status(),
                Ok(ManagerTotpPublicState::Enabled { .. })
            ));
            assert_eq!(
                ManagerTotpRecoveryCode::list(&test_db_context,)
                    .await
                    .unwrap()
                    .len(),
                10
            );
        }
    })
    .await;
}

#[tokio::test]
async fn manager_totp_same_step_login_and_sensitive_verification_have_one_winner() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("manager-totp-cross-scenario-cas.sqlite").await;
    let now = Arc::new(AtomicI64::new(1_800_000_000));
    ({
        let now = Arc::clone(&now);
        async move {
            let service = Arc::new(
                test_totp_auth_service(&test_db_context, &now, test_secret_encryption()).await,
            );
            let enrolled =
                enroll_manager(&service, test_source(50), now.load(Ordering::SeqCst)).await;
            now.fetch_add(30, Ordering::SeqCst);
            let current = now.load(Ordering::SeqCst);
            let challenge = match service
                .login_password(test_source(51), INITIAL_PASSWORD)
                .await
                .expect("password stage should create a challenge")
            {
                LoginPasswordResult::TotpRequired(challenge) => challenge,
                LoginPasswordResult::Authenticated(_) => {
                    panic!("enabled password stage must not authenticate")
                }
            };
            let code = code_for(&enrolled.secret, current);
            let barrier = Arc::new(Barrier::new(3));
            let login = {
                let service = Arc::clone(&service);
                let barrier = Arc::clone(&barrier);
                let code = code.clone();
                tokio::spawn(async move {
                    barrier.wait().await;
                    service
                        .login_totp(test_source(51), challenge.challenge, &code)
                        .await
                        .map(|_| ManagerTotpSensitiveVerification::Verified)
                })
            };
            let sensitive = {
                let service = Arc::clone(&service);
                let barrier = Arc::clone(&barrier);
                let access = enrolled.access.clone();
                tokio::spawn(async move {
                    barrier.wait().await;
                    service
                        .verify_sensitive_totp(&access, test_source(52), Some(&code))
                        .await
                })
            };

            barrier.wait().await;
            let results = [
                login.await.expect("login task should join"),
                sensitive.await.expect("sensitive task should join"),
            ];
            assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
            assert_eq!(
                results
                    .iter()
                    .filter(|result| {
                        matches!(
                            result,
                            Err(ManagerTotpVerificationError::StepReplayed { .. })
                                | Err(ManagerTotpVerificationError::StepStale { .. })
                        )
                    })
                    .count(),
                1
            );
            let stored = ManagerCredential::load(&test_db_context)
                .await
                .unwrap()
                .unwrap();
            assert!(
                stored.totp_last_accepted_step.unwrap()
                    > 1_800_000_000 / super::MANAGER_TOTP_PERIOD_SEC
            );
        }
    })
    .await;
}

#[tokio::test]
async fn manager_secret_governance_password_reauth_is_fixed_non_sliding_and_session_bound() {
    let test_db_context = TestDatabase::new_sqlite_source16_default(
        "manager-secret-governance-password-reauth.sqlite",
    )
    .await;
    let now = Arc::new(AtomicI64::new(1_800_000_000));
    ({
        let now = Arc::clone(&now);
        async move {
            let service =
                test_totp_auth_service(&test_db_context, &now, test_secret_encryption()).await;
            let bootstrapped = service
                .bootstrap(INITIAL_PASSWORD)
                .await
                .expect("bootstrap should establish the first session");
            let access = decode_access_token(&bootstrapped.access_token)
                .expect("bootstrap access should decode");
            let initial = bootstrapped
                .reauth
                .expect("bootstrap should seed password reauthentication");
            assert_eq!(initial.evidence, ManagerReauthEvidence::Password);
            assert_eq!(
                initial.verified_until,
                now.load(Ordering::SeqCst) + SECRET_GOVERNANCE_REAUTH_TTL_SEC
            );
            assert_eq!(service.authorize_secret_governance(&access), Ok(initial));

            now.fetch_add(SECRET_GOVERNANCE_REAUTH_TTL_SEC - 1, Ordering::SeqCst);
            assert_eq!(
                service.authorize_secret_governance(&access),
                Ok(initial),
                "authorization checks must not slide the expiry"
            );
            now.fetch_add(1, Ordering::SeqCst);
            assert_eq!(
                service.authorize_secret_governance(&access),
                Err(ManagerTotpVerificationError::ReauthRequired)
            );
            assert_eq!(
                service
                    .reauthenticate_secret_governance(
                        &access,
                        test_source(57),
                        ManagerReauthCredential::Totp("000000"),
                    )
                    .await,
                Err(ManagerTotpVerificationError::ReauthMethodChanged)
            );

            let renewed = service
                .reauthenticate_secret_governance(
                    &access,
                    test_source(57),
                    ManagerReauthCredential::Password(INITIAL_PASSWORD),
                )
                .await
                .expect("disabled TOTP should require the current password");
            assert_eq!(renewed.evidence, ManagerReauthEvidence::Password);
            assert_eq!(service.authorize_secret_governance(&access), Ok(renewed));
        }
    })
    .await;
}

#[tokio::test]
async fn manager_secret_governance_totp_reauth_consumes_once_and_is_lost_on_restart() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("manager-secret-governance-totp-reauth.sqlite")
            .await;
    let now = Arc::new(AtomicI64::new(1_800_000_000));
    ({
        let now = Arc::clone(&now);
        async move {
            let secret_encryption = test_secret_encryption();
            let service =
                test_totp_auth_service(&test_db_context, &now, Arc::clone(&secret_encryption))
                    .await;
            let enrolled =
                enroll_manager(&service, test_source(58), now.load(Ordering::SeqCst)).await;
            now.fetch_add(SECRET_GOVERNANCE_REAUTH_TTL_SEC, Ordering::SeqCst);
            assert_eq!(
                service.authorize_secret_governance(&enrolled.access),
                Err(ManagerTotpVerificationError::ReauthRequired)
            );
            assert_eq!(
                service
                    .reauthenticate_secret_governance(
                        &enrolled.access,
                        test_source(58),
                        ManagerReauthCredential::Password(INITIAL_PASSWORD),
                    )
                    .await,
                Err(ManagerTotpVerificationError::ReauthMethodChanged)
            );

            let code = code_for(&enrolled.secret, now.load(Ordering::SeqCst));
            let grant = service
                .reauthenticate_secret_governance(
                    &enrolled.access,
                    test_source(58),
                    ManagerReauthCredential::Totp(&code),
                )
                .await
                .expect("enabled TOTP should establish the governance window");
            assert_eq!(grant.evidence, ManagerReauthEvidence::Totp);
            assert_eq!(
                service.authorize_secret_governance(&enrolled.access),
                Ok(grant)
            );
            assert_eq!(
                service.authorize_secret_governance(&enrolled.access),
                Ok(grant),
                "multiple commands in one TOTP step must share the window"
            );
            assert!(matches!(
                service
                    .reauthenticate_secret_governance(
                        &enrolled.access,
                        test_source(58),
                        ManagerReauthCredential::Totp(&code),
                    )
                    .await,
                Err(ManagerTotpVerificationError::StepReplayed { .. })
            ));

            let restarted =
                test_totp_auth_service(&test_db_context, &now, Arc::clone(&secret_encryption))
                    .await;
            let rebuilt_access = restarted
                .access_for_session(
                    enrolled.access.login_instance_id,
                    enrolled.access.credential_epoch,
                )
                .await
                .expect("the persisted session should survive restart");
            let rebuilt_access =
                decode_access_token(&rebuilt_access).expect("rebuilt access should decode");
            assert_eq!(
                restarted.authorize_secret_governance(&rebuilt_access),
                Err(ManagerTotpVerificationError::ReauthRequired),
                "the in-memory governance grant must not survive restart"
            );
        }
    })
    .await;
}

#[tokio::test]
async fn manager_totp_stale_cas_result_cannot_replace_rotated_epoch_snapshot() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("manager-totp-stale-cas-install.sqlite").await;
    let now = Arc::new(AtomicI64::new(1_800_000_000));
    ({
        let now = Arc::clone(&now);
        async move {
            let service =
                test_totp_auth_service(&test_db_context, &now, test_secret_encryption()).await;
            let enrolled =
                enroll_manager(&service, test_source(54), now.load(Ordering::SeqCst)).await;

            now.fetch_add(30, Ordering::SeqCst);
            let stale_step = now.load(Ordering::SeqCst) / super::MANAGER_TOTP_PERIOD_SEC;
            let stale_credential = ManagerCredential::advance_totp_step_if_newer(
                &test_db_context,
                &enrolled.access.credential_epoch.to_string(),
                stale_step,
                now.load(Ordering::SeqCst),
            )
            .await
            .expect("the simulated sensitive CAS should advance the old epoch");

            now.fetch_add(30, Ordering::SeqCst);
            let rotated = service
                .rotate_password(
                    &enrolled.access,
                    test_source(54),
                    Some(&code_for(&enrolled.secret, now.load(Ordering::SeqCst))),
                    INITIAL_PASSWORD,
                    ROTATED_PASSWORD,
                )
                .await
                .expect("password rotation should install a newer epoch");
            let rotated_access =
                decode_access_token(&rotated.access_token).expect("rotated access should decode");

            assert_eq!(
                service.install_totp_step_snapshot_if_current(
                    stale_credential,
                    enrolled.access.credential_epoch,
                    stale_step,
                ),
                Err(ManagerTotpVerificationError::StateConflict),
                "a late sensitive verification result must not replace the rotated snapshot"
            );
            assert_eq!(
                service.validate_access_context(&rotated_access),
                Ok(()),
                "the new session must remain valid after the stale install attempt"
            );
            assert!(matches!(
                service
                    .login_password(test_source(55), INITIAL_PASSWORD)
                    .await,
                Err(LoginPasswordError::InvalidPassword)
            ));
            assert!(matches!(
                service
                    .login_password(test_source(56), ROTATED_PASSWORD)
                    .await,
                Ok(LoginPasswordResult::TotpRequired(_))
            ));
        }
    })
    .await;
}

#[tokio::test]
async fn manager_totp_future_step_requires_waiting_past_persisted_watermark() {
    let test_db_context =
        TestDatabase::new_sqlite_source16_default("manager-totp-future-step.sqlite").await;
    let now = Arc::new(AtomicI64::new(1_800_000_000));
    ({
        let now = Arc::clone(&now);
        async move {
            let service =
                test_totp_auth_service(&test_db_context, &now, test_secret_encryption()).await;
            let enrolled =
                enroll_manager(&service, test_source(53), now.load(Ordering::SeqCst)).await;

            now.fetch_add(30, Ordering::SeqCst);
            let current = now.load(Ordering::SeqCst);
            let future = current + super::MANAGER_TOTP_PERIOD_SEC;
            assert_eq!(
                service
                    .verify_sensitive_totp(
                        &enrolled.access,
                        test_source(53),
                        Some(&code_for(&enrolled.secret, future)),
                    )
                    .await,
                Ok(ManagerTotpSensitiveVerification::Verified),
                "the +1 drift window may accept the future step"
            );
            let future_step = future / super::MANAGER_TOTP_PERIOD_SEC;
            assert_eq!(
                ManagerCredential::load(&test_db_context,)
                    .await
                    .unwrap()
                    .unwrap()
                    .totp_last_accepted_step,
                Some(future_step)
            );

            assert_eq!(
                service
                    .verify_sensitive_totp(
                        &enrolled.access,
                        test_source(53),
                        Some(&code_for(&enrolled.secret, current)),
                    )
                    .await,
                Err(ManagerTotpVerificationError::StepStale { retry_after: 30 })
            );
            now.fetch_add(30, Ordering::SeqCst);
            assert_eq!(
                service
                    .verify_sensitive_totp(
                        &enrolled.access,
                        test_source(53),
                        Some(&code_for(&enrolled.secret, now.load(Ordering::SeqCst),)),
                    )
                    .await,
                Err(ManagerTotpVerificationError::StepReplayed { retry_after: 30 }),
                "reaching the accepted future step is still a replay"
            );

            now.fetch_add(30, Ordering::SeqCst);
            assert_eq!(
                service
                    .verify_sensitive_totp(
                        &enrolled.access,
                        test_source(53),
                        Some(&code_for(&enrolled.secret, now.load(Ordering::SeqCst),)),
                    )
                    .await,
                Ok(ManagerTotpSensitiveVerification::Verified),
                "verification resumes only after the persisted watermark"
            );
            assert_eq!(
                ManagerCredential::load(&test_db_context,)
                    .await
                    .unwrap()
                    .unwrap()
                    .totp_last_accepted_step,
                Some(future_step + 1)
            );
        }
    })
    .await;
}

#[test]
fn manager_totp_debug_contract_redacts_challenges_secrets_uris_and_recovery_codes() {
    let challenge = uuid::Uuid::parse_str("018fa7d8-6a00-7c9a-8f7e-123456789abc")
        .expect("sentinel challenge should parse");
    let login = ManagerLoginTotpChallenge {
        challenge,
        expires_in: 300,
    };
    let setup = super::ManagerTotpSetup {
        challenge,
        manual_secret: SensitiveSecret::new("SENTINELTOTPSECRET23456789012345".to_string()),
        otpauth_uri: SensitiveSecret::new(
            "otpauth://totp/Cyder:sentinel?secret=SENTINEL".to_string(),
        ),
        expires_in: 600,
    };
    let recovery = super::ManagerTotpRecoveryCodes(vec![SensitiveSecret::new(
        "ABCD-SENTINELRECOVERY".to_string(),
    )]);
    let debug_output = format!("{login:?} {setup:?} {recovery:?}");

    for forbidden in [
        challenge.to_string(),
        "SENTINELTOTPSECRET23456789012345".to_string(),
        "otpauth://totp/Cyder:sentinel?secret=SENTINEL".to_string(),
        "ABCD-SENTINELRECOVERY".to_string(),
    ] {
        assert!(
            !debug_output.contains(&forbidden),
            "sensitive Debug output must not contain {forbidden}"
        );
    }
    assert_eq!(
        debug_output,
        "ManagerLoginTotpChallenge(<redacted>) \
         ManagerTotpSetup(<redacted>) ManagerTotpRecoveryCodes(<redacted>)"
    );
}
