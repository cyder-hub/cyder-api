use super::*;

const KEY_A: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const KEY_B: &str = "101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f";

fn config_for_key(key: &str) -> SecretEncryptionConfig {
    serde_yaml::from_str(&format!(
        "downstream_mode: recoverable\nencryption_key: '{key}'\n"
    ))
    .expect("recoverable secret config should parse")
}

fn recoverable_config() -> SecretEncryptionConfig {
    config_for_key(KEY_A)
}

#[test]
fn encrypt_decrypt_round_trip_uses_random_nonce_and_domain_aad() {
    let service = SecretEncryptionService::from_config(&recoverable_config());
    let plaintext = SensitiveSecret::new("cyder-secret-value".to_string());

    let first = service
        .encrypt_current(SecretDomain::DownstreamApiKey(41), &plaintext)
        .expect("first encryption should succeed");
    let second = service
        .encrypt_current(SecretDomain::DownstreamApiKey(41), &plaintext)
        .expect("second encryption should succeed");

    assert_ne!(first.nonce(), second.nonce());
    assert_ne!(first.ciphertext(), second.ciphertext());
    let decrypted = service
        .decrypt_current(SecretDomain::DownstreamApiKey(41), &first)
        .expect("matching domain should decrypt");
    assert_eq!(decrypted.expose(), plaintext.expose());
    assert_eq!(first.key_fingerprint().as_str().len(), 64);
    assert_eq!(first.key_fingerprint().short().len(), 8);

    assert!(matches!(
        service.decrypt_current(SecretDomain::DownstreamApiKey(42), &first),
        Err(SecretEncryptionError::DecryptFailed)
    ));
}

#[test]
fn sensitive_content_aad_binds_user_revision_and_secret_domain() {
    let service = SecretEncryptionService::from_config(&recoverable_config());
    let domain = SecretDomain::UserSensitiveContentPolicy {
        user_id: 41,
        policy_revision: 2,
    };
    let plain = SensitiveSecret::new("synthetic-sensitive-policy-payload".into());
    let encrypted = service.encrypt_current(domain, &plain).unwrap();
    assert_eq!(
        service
            .decrypt_current(domain, &encrypted)
            .unwrap()
            .expose(),
        plain.expose()
    );
    for domain in [
        SecretDomain::UserSensitiveContentPolicy {
            user_id: 42,
            policy_revision: 2,
        },
        SecretDomain::UserSensitiveContentPolicy {
            user_id: 41,
            policy_revision: 3,
        },
        SecretDomain::ProviderApiKey(41),
    ] {
        assert_eq!(
            service.decrypt_current(domain, &encrypted).unwrap_err(),
            SecretEncryptionError::DecryptFailed
        );
    }
    for domain in [
        SecretDomain::UserSensitiveContentPolicy {
            user_id: 0,
            policy_revision: 2,
        },
        SecretDomain::UserSensitiveContentPolicy {
            user_id: 41,
            policy_revision: 0,
        },
    ] {
        assert_eq!(
            service.encrypt_current(domain, &plain).unwrap_err(),
            SecretEncryptionError::InvalidDomain
        );
    }
    assert!(!format!("{domain:?} {plain:?} {encrypted:?}").contains(plain.expose()));
}

#[test]
fn user_totp_aad_is_bound_to_positive_user_id_and_secret_domain() {
    let service = SecretEncryptionService::from_config(&recoverable_config());
    let secret = SensitiveSecret::new("JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP".into());
    let encrypted = service
        .encrypt_current(SecretDomain::UserTotp(41), &secret)
        .unwrap();
    assert_eq!(
        service
            .decrypt_current(SecretDomain::UserTotp(41), &encrypted)
            .unwrap()
            .expose(),
        secret.expose()
    );
    assert!(matches!(
        service.decrypt_current(SecretDomain::UserTotp(42), &encrypted),
        Err(SecretEncryptionError::DecryptFailed)
    ));
    assert!(matches!(
        service.decrypt_current(SecretDomain::ProviderApiKey(41), &encrypted),
        Err(SecretEncryptionError::DecryptFailed)
    ));
    assert_eq!(
        service.encrypt_current(SecretDomain::UserTotp(0), &secret),
        Err(SecretEncryptionError::InvalidDomain)
    );
}

#[test]
fn tampering_ciphertext_nonce_or_fingerprint_is_rejected() {
    let service = SecretEncryptionService::from_config(&recoverable_config());
    let plaintext = SensitiveSecret::new("cyder-secret-value".to_string());
    let encrypted = service
        .encrypt_current(SecretDomain::DownstreamApiKey(7), &plaintext)
        .expect("encryption should succeed");

    let mut ciphertext = encrypted.clone();
    ciphertext.ciphertext[0] ^= 1;
    assert!(matches!(
        service.decrypt_current(SecretDomain::DownstreamApiKey(7), &ciphertext),
        Err(SecretEncryptionError::DecryptFailed)
    ));

    let mut nonce = encrypted.clone();
    nonce.nonce[0] ^= 1;
    assert!(matches!(
        service.decrypt_current(SecretDomain::DownstreamApiKey(7), &nonce),
        Err(SecretEncryptionError::DecryptFailed)
    ));

    let mut fingerprint = encrypted;
    let replacement = if fingerprint.key_fingerprint.0.starts_with('0') {
        "f"
    } else {
        "0"
    };
    fingerprint
        .key_fingerprint
        .0
        .replace_range(0..1, replacement);
    assert!(matches!(
        service.decrypt_current(SecretDomain::DownstreamApiKey(7), &fingerprint),
        Err(SecretEncryptionError::KeyMismatch)
    ));
}

#[test]
fn storage_conversion_round_trips_and_crypto_rejects_corrupt_envelopes() {
    let service = SecretEncryptionService::from_config(&recoverable_config());
    let encrypted = service
        .encrypt_current(
            SecretDomain::DownstreamApiKey(71),
            &SensitiveSecret::new("stored-round-trip".to_string()),
        )
        .expect("fixture should encrypt");
    assert_eq!(
        EncryptedSecret::from_stored_envelope(encrypted.to_stored_envelope())
            .expect("valid storage envelope should convert"),
        encrypted
    );

    for (stored, expected) in [
        (
            StoredSecretEnvelope::new(vec![1], vec![2; SECRET_NONCE_LEN - 1], "a".repeat(64)),
            SecretEncryptionError::InvalidNonce,
        ),
        (
            StoredSecretEnvelope::new(vec![1], vec![2; SECRET_NONCE_LEN], "invalid".to_string()),
            SecretEncryptionError::InvalidFingerprint,
        ),
    ] {
        assert_eq!(EncryptedSecret::from_stored_envelope(stored), Err(expected));
    }
}

#[test]
fn provider_domain_uses_fixed_aad_and_cannot_cross_decrypt() {
    assert_eq!(
        SecretDomain::ProviderApiKey(41)
            .aad()
            .expect("provider domain should be valid")
            .as_slice(),
        b"cyder-secret:provider-api-key:41"
    );

    let service = SecretEncryptionService::from_config(&recoverable_config());
    let plaintext = SensitiveSecret::new("provider-secret-value".to_string());
    let encrypted = service
        .encrypt_current(SecretDomain::ProviderApiKey(41), &plaintext)
        .expect("provider secret should encrypt");

    assert_eq!(
        service
            .decrypt_current(SecretDomain::ProviderApiKey(41), &encrypted)
            .expect("matching provider domain should decrypt")
            .expose(),
        plaintext.expose()
    );
    assert!(matches!(
        service.decrypt_current(SecretDomain::ProviderApiKey(42), &encrypted),
        Err(SecretEncryptionError::DecryptFailed)
    ));
    assert!(matches!(
        service.decrypt_current(SecretDomain::DownstreamApiKey(41), &encrypted),
        Err(SecretEncryptionError::DecryptFailed)
    ));
}

#[test]
fn provider_secret_fingerprint_is_keyed_stable_and_domain_scoped() {
    let service_a = SecretEncryptionService::from_config(&config_for_key(KEY_A));
    let service_b = SecretEncryptionService::from_config(&config_for_key(KEY_B));
    let exact = SensitiveSecret::new(" provider-secret ".to_string());
    let trimmed = SensitiveSecret::new("provider-secret".to_string());

    let first = service_a
        .provider_secret_fingerprint(7, &exact)
        .expect("provider fingerprint should derive");
    let repeated = service_a
        .provider_secret_fingerprint(7, &exact)
        .expect("provider fingerprint should be stable");
    let different_provider = service_a
        .provider_secret_fingerprint(8, &exact)
        .expect("provider id should scope fingerprint");
    let different_bytes = service_a
        .provider_secret_fingerprint(7, &trimmed)
        .expect("exact UTF-8 bytes should be preserved");
    let different_key = service_b
        .provider_secret_fingerprint(7, &exact)
        .expect("master key should scope fingerprint");

    assert_eq!(first, repeated);
    assert_eq!(first.as_str().len(), 64);
    assert!(
        first
            .as_str()
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    );
    assert_ne!(first, different_provider);
    assert_ne!(first, different_bytes);
    assert_ne!(first, different_key);
    assert!(!format!("{first:?}").contains(exact.expose()));
    assert!(!format!("{first:?}").contains(first.as_str()));
}

#[test]
fn debug_output_redacts_keys_plaintext_and_encrypted_material() {
    let config = recoverable_config();
    let service = SecretEncryptionService::from_config(&config);
    let plaintext = SensitiveSecret::new("cyder-never-log-this".to_string());
    let encrypted = service
        .encrypt_current(SecretDomain::DownstreamApiKey(9), &plaintext)
        .expect("encryption should succeed");
    let config_debug = format!("{config:?}");
    let service_debug = format!("{service:?}");
    let plaintext_debug = format!("{plaintext:?}");
    let encrypted_debug = format!("{encrypted:?}");

    for output in [
        config_debug,
        service_debug,
        plaintext_debug,
        encrypted_debug,
    ] {
        assert!(!output.contains(KEY_A));
        assert!(!output.contains("cyder-never-log-this"));
        assert!(!output.contains(encrypted.key_fingerprint().as_str()));
    }
}

#[test]
fn one_time_without_key_cannot_encrypt() {
    let service = SecretEncryptionService::from_config(&SecretEncryptionConfig::default());
    assert_eq!(service.downstream_mode(), DownstreamSecretMode::OneTime);
    assert!(!service.has_current_key());
    assert_eq!(
        service.encrypt_current(
            SecretDomain::DownstreamApiKey(1),
            &SensitiveSecret::new("secret".to_string())
        ),
        Err(SecretEncryptionError::KeyUnavailable)
    );
}

#[test]
fn aad_bytes_bind_exact_native_owners_without_format_or_terminator() {
    for (domain, expected) in [
        (
            SecretDomain::DownstreamApiKey(41),
            "cyder-secret:downstream-api-key:41",
        ),
        (
            SecretDomain::ProviderApiKey(42),
            "cyder-secret:provider-api-key:42",
        ),
        (SecretDomain::UserTotp(43), "cyder-secret:user-totp:43"),
        (
            SecretDomain::UserSensitiveContentPolicy {
                user_id: 44,
                policy_revision: 7,
            },
            "cyder-secret:user-sensitive-content-policy:44:7",
        ),
    ] {
        assert_eq!(domain.aad().unwrap().as_slice(), expected.as_bytes());
    }
}

#[test]
fn provider_hmac_matches_independent_signed_big_endian_known_answer() {
    let service = SecretEncryptionService::from_config(&config_for_key(KEY_A));
    assert_eq!(
        service
            .provider_secret_fingerprint(7, &SensitiveSecret::new(" provider-secret ".into()))
            .unwrap()
            .as_str(),
        "2efa76cb1ddf9ddb64e168c225d31a6fb2d3cd658b5e723f0f57dc037d5b089f"
    );
}

#[test]
fn authenticated_non_utf8_plaintext_is_rejected() {
    let config = recoverable_config();
    let key = config.encryption_key().unwrap();
    let domain = SecretDomain::DownstreamApiKey(7);
    let nonce = [1; SECRET_NONCE_LEN];
    let cipher = XChaCha20Poly1305::new_from_slice(key.as_bytes()).unwrap();
    let ciphertext = cipher
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: &[0xff, 0xfe],
                aad: &domain.aad().unwrap(),
            },
        )
        .unwrap();
    let encrypted = EncryptedSecret::from_parts(
        ciphertext,
        nonce.to_vec(),
        key_fingerprint(key).as_str().into(),
    )
    .unwrap();
    assert_eq!(
        decrypt_with_key(key, domain, &encrypted).unwrap_err(),
        SecretEncryptionError::InvalidPlaintext
    );
}
