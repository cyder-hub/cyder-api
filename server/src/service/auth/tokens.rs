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
const ACCESS_AUDIENCE: &str = "cyder-user-api-v1";
const REFRESH_AUDIENCE: &str = "cyder-user-refresh-v1";
const MEDIATOR_AUDIENCE: &str = "cyder-user-mediator-v1";
const ACCESS_LABEL: &[u8] = b"cyder-user-access-v1";
const REFRESH_LABEL: &[u8] = b"cyder-user-refresh-v1";
const MEDIATOR_LABEL: &[u8] = b"cyder-user-mediator-v1";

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
    fn access_tokens_omit_session_version_and_accept_signed_legacy_extra_claim() {
        let codec = UserJwtCodec::new(ROOT);
        let issued = codec.issue_access(7, 9, EPOCH, NOW).unwrap();
        let claims = codec
            .decode(&codec.access, &issued, ACCESS_AUDIENCE, NOW)
            .unwrap();
        let mut value = serde_json::to_value(&claims).unwrap();
        assert!(value.get("session_version").is_none());
        value["session_version"] = serde_json::json!(7);
        let mut header = Header::new(Algorithm::HS256);
        header.kid = Some(codec.key_id().to_owned());
        let legacy = encode(&header, &value, &codec.access.encoding).unwrap();
        let decoded = codec.decode_access(&legacy, NOW).unwrap();
        assert_eq!(decoded.user_id, 7);
        assert_eq!(decoded.session_id, 9);
        assert_eq!(decoded.credential_epoch, EPOCH);
        assert!(
            codec
                .decode_access(&legacy, NOW + ACCESS_LIFETIME_SEC)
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
}
