use hmac::{Hmac, Mac};
use jsonwebtoken::{
    Algorithm, DecodingKey, EncodingKey, Header, Validation, decode, decode_header, encode,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;

const ISSUER: &str = "cyder-api";
const ACCESS_AUDIENCE: &str = "cyder-user-api";
const REFRESH_AUDIENCE: &str = "cyder-user-refresh";
const MEDIATOR_AUDIENCE: &str = "cyder-user-mediator";
const ACCESS_LABEL: &[u8] = b"cyder-user-access";
const REFRESH_LABEL: &[u8] = b"cyder-user-refresh";
const MEDIATOR_LABEL: &[u8] = b"cyder-user-mediator";

pub(super) const ACCESS_LIFETIME_SEC: i64 = 10 * 60;
pub(super) const REFRESH_ABSOLUTE_SEC: i64 = 30 * 24 * 3600;
pub(super) const REFRESH_IDLE_SEC: i64 = 7 * 24 * 3600;

#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub(super) enum TokenError {
    #[error("invalid or expired User login token")]
    Invalid,
    #[error("User login token could not be issued")]
    Issue,
}

struct TokenKeys {
    encoding: EncodingKey,
    decoding: DecodingKey,
}

impl TokenKeys {
    fn new(root: &[u8], label: &[u8]) -> Self {
        let mut mac = HmacSha256::new_from_slice(root).expect("HMAC accepts root secret");
        mac.update(label);
        let derived = mac.finalize().into_bytes();
        Self {
            encoding: EncodingKey::from_secret(&derived),
            decoding: DecodingKey::from_secret(&derived),
        }
    }
}

pub(super) struct UserJwtCodec {
    key_id: String,
    access: TokenKeys,
    refresh: TokenKeys,
    mediator: TokenKeys,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AccessClaims {
    pub user_id: i64,
    pub session_id: i64,

    pub credential_epoch: String,
    pub expires_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RefreshClaims {
    pub user_id: i64,
    pub session_id: i64,
    pub refresh_jti: String,
    pub refresh_generation: i64,
    pub credential_epoch: String,
    pub expires_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MediatorClaims {
    pub user_id: i64,
    pub session_id: i64,
    pub credential_epoch: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct Claims {
    aud: String,
    exp: i64,
    iat: i64,
    iss: String,
    sub: String,
    token_use: String,
    user_id: i64,
    session_id: i64,
    credential_epoch: String,
    #[serde(default)]
    jti: Option<String>,
    #[serde(default)]
    refresh_generation: Option<i64>,
}

impl Claims {
    fn new(
        audience: &str,
        token_use: &str,
        user_id: i64,
        session_id: i64,
        credential_epoch: &str,
        issued_at: i64,
        expires_at: i64,
    ) -> Self {
        Self {
            aud: audience.into(),
            exp: expires_at,
            iat: issued_at,
            iss: ISSUER.into(),
            sub: user_id.to_string(),
            token_use: token_use.into(),
            user_id,
            session_id,
            credential_epoch: credential_epoch.into(),
            jti: None,
            refresh_generation: None,
        }
    }

    fn valid_identity(&self) -> bool {
        self.user_id > 0
            && self.session_id > 0
            && self.sub == self.user_id.to_string()
            && Uuid::parse_str(&self.credential_epoch)
                .is_ok_and(|value| value.hyphenated().to_string() == self.credential_epoch)
    }
}

impl UserJwtCodec {
    pub(super) fn new(root_secret: &[u8]) -> Self {
        assert!(root_secret.len() >= 32, "validated JWT secret required");
        let digest = Sha256::digest(root_secret);
        let key_id = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        Self {
            key_id,
            access: TokenKeys::new(root_secret, ACCESS_LABEL),
            refresh: TokenKeys::new(root_secret, REFRESH_LABEL),
            mediator: TokenKeys::new(root_secret, MEDIATOR_LABEL),
        }
    }

    pub(super) fn key_id(&self) -> &str {
        &self.key_id
    }

    fn issue(&self, keys: &TokenKeys, claims: &Claims) -> Result<String, TokenError> {
        if !claims.valid_identity() || claims.iat < 0 || claims.exp <= claims.iat {
            return Err(TokenError::Issue);
        }
        let mut header = Header::new(Algorithm::HS256);
        header.kid = Some(self.key_id.clone());
        encode(&header, claims, &keys.encoding).map_err(|_| TokenError::Issue)
    }

    fn decode(
        &self,
        keys: &TokenKeys,
        token: &str,
        audience: &str,
        now: i64,
    ) -> Result<Claims, TokenError> {
        let header = decode_header(token).map_err(|_| TokenError::Invalid)?;
        if header.alg != Algorithm::HS256 || header.kid.as_deref() != Some(self.key_id.as_str()) {
            return Err(TokenError::Invalid);
        }
        let mut validation = Validation::new(Algorithm::HS256);
        validation.validate_exp = false; // The service's injected clock owns expiry.
        validation.leeway = 0;
        validation.set_audience(&[audience]);
        validation.set_issuer(&[ISSUER]);
        validation.set_required_spec_claims(&["aud", "exp", "iat", "iss", "sub"]);
        let claims = decode::<Claims>(token, &keys.decoding, &validation)
            .map_err(|_| TokenError::Invalid)?
            .claims;
        if claims.exp <= now || claims.iat > now || claims.iat < 0 || !claims.valid_identity() {
            return Err(TokenError::Invalid);
        }
        Ok(claims)
    }

    pub(super) fn issue_access(
        &self,
        user_id: i64,
        session_id: i64,
        epoch: &str,
        now: i64,
    ) -> Result<String, TokenError> {
        let expires_at = now
            .checked_add(ACCESS_LIFETIME_SEC)
            .ok_or(TokenError::Issue)?;
        let mut claims = Claims::new(
            ACCESS_AUDIENCE,
            "access",
            user_id,
            session_id,
            epoch,
            now,
            expires_at,
        );
        claims.jti = Some(Uuid::new_v4().to_string());
        self.issue(&self.access, &claims)
    }

    pub(super) fn decode_access(&self, token: &str, now: i64) -> Result<AccessClaims, TokenError> {
        let claims = self.decode(&self.access, token, ACCESS_AUDIENCE, now)?;
        if claims.token_use != "access"
            || claims.jti.as_deref().is_none_or(str::is_empty)
            || claims.refresh_generation.is_some()
        {
            return Err(TokenError::Invalid);
        }
        Ok(AccessClaims {
            user_id: claims.user_id,
            session_id: claims.session_id,
            credential_epoch: claims.credential_epoch,
            expires_at: claims.exp,
        })
    }

    pub(super) fn issue_refresh(
        &self,
        user_id: i64,
        session_id: i64,
        jti: &str,
        generation: i64,
        epoch: &str,
        now: i64,
        expires_at: i64,
    ) -> Result<String, TokenError> {
        if jti.is_empty() || generation < 1 {
            return Err(TokenError::Issue);
        }
        let mut claims = Claims::new(
            REFRESH_AUDIENCE,
            "refresh",
            user_id,
            session_id,
            epoch,
            now,
            expires_at,
        );
        claims.jti = Some(jti.into());
        claims.refresh_generation = Some(generation);
        self.issue(&self.refresh, &claims)
    }

    pub(super) fn decode_refresh(
        &self,
        token: &str,
        now: i64,
    ) -> Result<RefreshClaims, TokenError> {
        let claims = self.decode(&self.refresh, token, REFRESH_AUDIENCE, now)?;
        if claims.token_use != "refresh" {
            return Err(TokenError::Invalid);
        }
        let jti = claims
            .jti
            .filter(|value| !value.is_empty())
            .ok_or(TokenError::Invalid)?;
        let generation = claims
            .refresh_generation
            .filter(|value| *value >= 1)
            .ok_or(TokenError::Invalid)?;
        Ok(RefreshClaims {
            user_id: claims.user_id,
            session_id: claims.session_id,
            refresh_jti: jti,
            refresh_generation: generation,
            credential_epoch: claims.credential_epoch,
            expires_at: claims.exp,
        })
    }

    pub(super) fn issue_mediator(
        &self,
        user_id: i64,
        session_id: i64,
        epoch: &str,
        now: i64,
        expires_at: i64,
    ) -> Result<String, TokenError> {
        self.issue(
            &self.mediator,
            &Claims::new(
                MEDIATOR_AUDIENCE,
                "mediator_session",
                user_id,
                session_id,
                epoch,
                now,
                expires_at,
            ),
        )
    }

    pub(super) fn decode_mediator(
        &self,
        token: &str,
        now: i64,
    ) -> Result<MediatorClaims, TokenError> {
        let claims = self.decode(&self.mediator, token, MEDIATOR_AUDIENCE, now)?;
        if claims.token_use != "mediator_session"
            || claims.jti.is_some()
            || claims.refresh_generation.is_some()
        {
            return Err(TokenError::Invalid);
        }
        Ok(MediatorClaims {
            user_id: claims.user_id,
            session_id: claims.session_id,
            credential_epoch: claims.credential_epoch,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &[u8] = b"candidate-user-jwt-root-secret-must-be-at-least-32-bytes";
    const EPOCH: &str = "018fa7d8-6a00-7c9a-8f7e-111111111111";
    #[test]
    fn access_tokens_accept_unknown_claims_without_affecting_identity() {
        let codec = UserJwtCodec::new(ROOT);
        let issued = codec.issue_access(7, 9, EPOCH, NOW).unwrap();
        let claims = codec
            .decode(&codec.access, &issued, ACCESS_AUDIENCE, NOW)
            .unwrap();
        let mut value = serde_json::to_value(&claims).unwrap();
        assert!(value.get("session_version").is_none());
        value["unknown_metadata"] = serde_json::json!(7);
        let mut header = Header::new(Algorithm::HS256);
        header.kid = Some(codec.key_id().to_owned());
        let extended = encode(&header, &value, &codec.access.encoding).unwrap();
        let decoded = codec.decode_access(&extended, NOW).unwrap();
        assert_eq!(decoded.user_id, 7);
        assert_eq!(decoded.session_id, 9);
        assert_eq!(decoded.credential_epoch, EPOCH);
        assert!(
            codec
                .decode_access(&extended, NOW + ACCESS_LIFETIME_SEC)
                .is_err()
        );
        value["token_use"] = serde_json::json!("refresh");
        let wrong_use = encode(&header, &value, &codec.access.encoding).unwrap();
        assert!(codec.decode_access(&wrong_use, NOW).is_err());
    }
    const NOW: i64 = 1_800_000_000;

    #[test]
    fn user_domains_reject_cross_use_old_manager_and_key_cutover() {
        let codec = UserJwtCodec::new(ROOT);
        let access = codec.issue_access(7, 9, EPOCH, NOW).unwrap();
        let refresh = codec
            .issue_refresh(
                7,
                9,
                "refresh-jti",
                1,
                EPOCH,
                NOW,
                NOW + REFRESH_ABSOLUTE_SEC,
            )
            .unwrap();
        let mediator = codec
            .issue_mediator(7, 9, EPOCH, NOW, NOW + REFRESH_ABSOLUTE_SEC)
            .unwrap();
        assert_eq!(codec.decode_access(&access, NOW).unwrap().user_id, 7);
        assert_eq!(codec.decode_refresh(&refresh, NOW).unwrap().session_id, 9);
        assert_eq!(codec.decode_mediator(&mediator, NOW).unwrap().session_id, 9);
        assert_eq!(
            codec.decode_access(&access, NOW + ACCESS_LIFETIME_SEC),
            Err(TokenError::Invalid)
        );
        assert_eq!(
            codec.decode_refresh(&refresh, NOW + REFRESH_ABSOLUTE_SEC),
            Err(TokenError::Invalid)
        );
        assert_eq!(
            codec.decode_mediator(&mediator, NOW + REFRESH_ABSOLUTE_SEC),
            Err(TokenError::Invalid)
        );
        assert_eq!(codec.decode_access(&refresh, NOW), Err(TokenError::Invalid));
        assert_eq!(
            codec.decode_refresh(&mediator, NOW),
            Err(TokenError::Invalid)
        );
        assert_eq!(
            codec.decode_mediator(&access, NOW),
            Err(TokenError::Invalid)
        );
        assert_eq!(
            UserJwtCodec::new(b"a different candidate-user-jwt-root-secret-of-48-bytes")
                .decode_access(&access, NOW),
            Err(TokenError::Invalid)
        );

        // Same root and key ID as the legacy Manager token, different domain key.
        let manager_keys = TokenKeys::new(ROOT, b"cyder-manager-access-v1");
        let mut manager = Claims::new("cyder-manager-api", "access", 7, 9, EPOCH, NOW, NOW + 600);
        manager.sub = "manager".into();
        let mut header = Header::new(Algorithm::HS256);
        header.kid = Some(codec.key_id().into());
        let old_token = encode(&header, &manager, &manager_keys.encoding).unwrap();
        assert_eq!(
            codec.decode_access(&old_token, NOW),
            Err(TokenError::Invalid)
        );
    }
    #[test]
    fn native_token_claims_have_exact_keys_audiences_and_nullable_purpose_fields() {
        let codec = UserJwtCodec::new(ROOT);
        let tokens = [
            (
                codec.issue_access(7, 9, EPOCH, NOW).unwrap(),
                "cyder-user-api",
                "access",
            ),
            (
                codec
                    .issue_refresh(7, 9, "db-jti", 2, EPOCH, NOW, NOW + REFRESH_ABSOLUTE_SEC)
                    .unwrap(),
                "cyder-user-refresh",
                "refresh",
            ),
            (
                codec
                    .issue_mediator(7, 9, EPOCH, NOW, NOW + REFRESH_ABSOLUTE_SEC)
                    .unwrap(),
                "cyder-user-mediator",
                "mediator_session",
            ),
        ];
        use base64::Engine as _;
        let expected_keys = std::collections::BTreeSet::from([
            "aud",
            "exp",
            "iat",
            "iss",
            "sub",
            "token_use",
            "user_id",
            "session_id",
            "credential_epoch",
            "jti",
            "refresh_generation",
        ]);
        for (token, audience, token_use) in tokens {
            let header = decode_header(&token).unwrap();
            assert_eq!(header.alg, Algorithm::HS256);
            assert_eq!(header.typ.as_deref(), Some("JWT"));
            assert_eq!(header.kid.as_deref(), Some(codec.key_id()));
            let body: serde_json::Value = serde_json::from_slice(
                &base64::engine::general_purpose::URL_SAFE_NO_PAD
                    .decode(token.split('.').nth(1).unwrap())
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(
                body.as_object()
                    .unwrap()
                    .keys()
                    .map(String::as_str)
                    .collect::<std::collections::BTreeSet<_>>(),
                expected_keys
            );
            assert_eq!(body["aud"], audience);
            assert_eq!(body["iss"], "cyder-api");
            assert_eq!(body["token_use"], token_use);
            assert_eq!(body["sub"], "7");
            assert_eq!(body["credential_epoch"], EPOCH);
            match token_use {
                "access" => {
                    assert!(Uuid::parse_str(body["jti"].as_str().unwrap()).is_ok());
                    assert!(body["refresh_generation"].is_null());
                    assert_eq!(body["exp"], NOW + 600);
                }
                "refresh" => {
                    assert_eq!(body["jti"], "db-jti");
                    assert_eq!(body["refresh_generation"], 2);
                }
                _ => {
                    assert!(body["jti"].is_null());
                    assert!(body["refresh_generation"].is_null());
                }
            }
        }
        assert_eq!(REFRESH_IDLE_SEC, 7 * 24 * 3600);
        assert_eq!(REFRESH_ABSOLUTE_SEC, 30 * 24 * 3600);
    }

    #[test]
    fn old_user_purpose_keys_and_audiences_fail_even_with_the_same_root_and_kid() {
        let codec = UserJwtCodec::new(ROOT);
        for (old_label, old_audience, current_audience, token_use) in [
            (
                b"cyder-user-access-v1".as_slice(),
                "cyder-user-api-v1",
                "cyder-user-api",
                "access",
            ),
            (
                b"cyder-user-refresh-v1".as_slice(),
                "cyder-user-refresh-v1",
                "cyder-user-refresh",
                "refresh",
            ),
            (
                b"cyder-user-mediator-v1".as_slice(),
                "cyder-user-mediator-v1",
                "cyder-user-mediator",
                "mediator_session",
            ),
        ] {
            let old_keys = TokenKeys::new(ROOT, old_label);
            let mut claims = Claims::new(old_audience, token_use, 7, 9, EPOCH, NOW, NOW + 600);
            if token_use != "mediator_session" {
                claims.jti = Some("old-jti".into());
            }
            if token_use == "refresh" {
                claims.refresh_generation = Some(1);
            }
            let mut header = Header::new(Algorithm::HS256);
            header.kid = Some(codec.key_id().into());
            let current_keys = match token_use {
                "access" => &codec.access,
                "refresh" => &codec.refresh,
                _ => &codec.mediator,
            };
            for current_aud in [false, true] {
                if current_aud {
                    claims.aud = current_audience.into();
                }
                let old_token = encode(&header, &claims, &old_keys.encoding).unwrap();
                assert!(
                    codec
                        .decode(current_keys, &old_token, current_audience, NOW)
                        .is_err()
                );
            }
            claims.aud = old_audience.into();
            let wrong_audience = encode(&header, &claims, &current_keys.encoding).unwrap();
            assert!(
                codec
                    .decode(current_keys, &wrong_audience, current_audience, NOW)
                    .is_err()
            );
        }
    }

    #[test]
    fn missing_nullable_mediator_claims_and_unknown_fields_keep_current_decode_behavior() {
        let codec = UserJwtCodec::new(ROOT);
        let mut value = serde_json::to_value(Claims::new(
            "cyder-user-mediator",
            "mediator_session",
            7,
            9,
            EPOCH,
            NOW,
            NOW + 600,
        ))
        .unwrap();
        value.as_object_mut().unwrap().remove("jti");
        value.as_object_mut().unwrap().remove("refresh_generation");
        value["additional"] = serde_json::json!({"ignored": true});
        let mut header = Header::new(Algorithm::HS256);
        header.kid = Some(codec.key_id().into());
        let token = encode(&header, &value, &codec.mediator.encoding).unwrap();
        assert_eq!(codec.decode_mediator(&token, NOW).unwrap().user_id, 7);
        assert!(codec.decode_mediator(&token, NOW + 600).is_err());
    }
    #[test]
    fn signed_bad_identity_time_purpose_headers_and_required_claims_are_rejected() {
        let codec = UserJwtCodec::new(ROOT);
        let mut base = Claims::new(ACCESS_AUDIENCE, "access", 7, 9, EPOCH, NOW, NOW + 600);
        base.jti = Some(Uuid::new_v4().to_string());
        for case in 0..13 {
            let mut claims = base.clone();
            let mut header = Header::new(Algorithm::HS256);
            header.kid = Some(codec.key_id().into());
            match case {
                0 => claims.user_id = 0,
                1 => claims.session_id = 0,
                2 => claims.sub = "manager".into(),
                3 => claims.credential_epoch = EPOCH.to_uppercase(),
                4 => claims.exp = NOW,
                5 => claims.iat = NOW + 1,
                6 => claims.token_use = "refresh".into(),
                7 => claims.jti = None,
                8 => claims.refresh_generation = Some(1),
                9 => claims.iss = "other".into(),
                10 => header.kid = Some("other".into()),
                11 => header.alg = Algorithm::HS512,
                _ => claims.iat = -1,
            }
            let token = encode(&header, &claims, &codec.access.encoding).unwrap();
            assert_eq!(
                codec.decode_access(&token, NOW),
                Err(TokenError::Invalid),
                "case {case}"
            );
        }
        let mut header = Header::new(Algorithm::HS256);
        header.kid = Some(codec.key_id().into());
        for key in [
            "aud",
            "exp",
            "iat",
            "iss",
            "sub",
            "user_id",
            "session_id",
            "credential_epoch",
            "token_use",
        ] {
            let mut value = serde_json::to_value(&base).unwrap();
            value.as_object_mut().unwrap().remove(key);
            let token = encode(&header, &value, &codec.access.encoding).unwrap();
            assert!(codec.decode_access(&token, NOW).is_err(), "missing {key}");
        }
        for generation in [None, Some(0), Some(-1)] {
            let mut claims = Claims::new(REFRESH_AUDIENCE, "refresh", 7, 9, EPOCH, NOW, NOW + 600);
            claims.jti = Some("db-jti".into());
            claims.refresh_generation = generation;
            let token = encode(&header, &claims, &codec.refresh.encoding).unwrap();
            assert!(codec.decode_refresh(&token, NOW).is_err());
        }
    }
}
