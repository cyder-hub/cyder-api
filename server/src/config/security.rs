use axum::http::Uri;
use ipnet::IpNet;
use serde::{Deserialize, Deserializer, Serialize, Serializer, ser::SerializeStruct};
use std::{
    collections::HashSet,
    fmt,
    net::IpAddr,
    sync::{Arc, Mutex},
};
use zeroize::Zeroizing;

const JWT_SECRET_MIN_BYTES: usize = 32;
const JWT_SECRET_TYPE_ERROR: &str = "jwt_secret must be a string";

#[derive(Clone, PartialEq, Eq)]
pub struct JwtSecret(Arc<Zeroizing<String>>);

impl JwtSecret {
    pub(crate) fn expose(&self) -> &str {
        self.0.as_str()
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.expose().len() < JWT_SECRET_MIN_BYTES {
            return Err("jwt_secret must contain at least 32 bytes".to_string());
        }
        Ok(())
    }
}

impl fmt::Debug for JwtSecret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("JwtSecret(<redacted>)")
    }
}

impl Serialize for JwtSecret {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_none()
    }
}

impl<'de> Deserialize<'de> for JwtSecret {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = serde_yaml::Value::deserialize(deserializer)
            .map_err(|_| serde::de::Error::custom(JWT_SECRET_TYPE_ERROR))?;
        let serde_yaml::Value::String(value) = value else {
            return Err(serde::de::Error::custom(JWT_SECRET_TYPE_ERROR));
        };
        Ok(Self(Arc::new(Zeroizing::new(value))))
    }
}

// --- START SECRET ENCRYPTION CONFIG ---

const SECRET_ENCRYPTION_KEY_BYTES: usize = 32;
const SECRET_ENCRYPTION_KEY_HEX_LEN: usize = SECRET_ENCRYPTION_KEY_BYTES * 2;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DownstreamSecretMode {
    OneTime,
    Recoverable,
}

impl Default for DownstreamSecretMode {
    fn default() -> Self {
        Self::OneTime
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct SecretEncryptionKey(Arc<Zeroizing<[u8; SECRET_ENCRYPTION_KEY_BYTES]>>);

impl SecretEncryptionKey {
    fn parse(field: &'static str, value: &str) -> Result<Self, String> {
        if value.len() != SECRET_ENCRYPTION_KEY_HEX_LEN
            || !value.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(format!(
                "secret_encryption.{field} must contain exactly 64 hexadecimal characters"
            ));
        }

        let mut bytes = [0_u8; SECRET_ENCRYPTION_KEY_BYTES];
        for (index, slot) in bytes.iter_mut().enumerate() {
            let offset = index * 2;
            *slot = u8::from_str_radix(&value[offset..offset + 2], 16).map_err(|_| {
                format!("secret_encryption.{field} must contain exactly 64 hexadecimal characters")
            })?;
        }
        Ok(Self(Arc::new(Zeroizing::new(bytes))))
    }

    pub(crate) fn as_bytes(&self) -> &[u8; SECRET_ENCRYPTION_KEY_BYTES] {
        self.0.as_ref()
    }
}

#[derive(Clone)]
pub struct SecretEncryptionConfig {
    pub downstream_mode: DownstreamSecretMode,
    encryption_key: Option<SecretEncryptionKey>,
    previous_encryption_key: Arc<Mutex<Option<SecretEncryptionKey>>>,
}

impl Default for SecretEncryptionConfig {
    fn default() -> Self {
        Self {
            downstream_mode: DownstreamSecretMode::OneTime,
            encryption_key: None,
            previous_encryption_key: Arc::new(Mutex::new(None)),
        }
    }
}

impl fmt::Debug for SecretEncryptionConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SecretEncryptionConfig")
            .field("downstream_mode", &self.downstream_mode)
            .field(
                "encryption_key",
                &self.encryption_key.as_ref().map(|_| "<configured>"),
            )
            .field(
                "previous_encryption_key",
                &self.has_previous_encryption_key().then_some("<configured>"),
            )
            .finish()
    }
}

impl Serialize for SecretEncryptionConfig {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut state = serializer.serialize_struct("SecretEncryptionConfig", 3)?;
        state.serialize_field("downstream_mode", &self.downstream_mode)?;
        state.serialize_field("encryption_key", &Option::<String>::None)?;
        state.serialize_field("previous_encryption_key", &Option::<String>::None)?;
        state.end()
    }
}

impl<'de> Deserialize<'de> for SecretEncryptionConfig {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct RawSecretEncryptionConfig {
            #[serde(default)]
            downstream_mode: DownstreamSecretMode,
            #[serde(default)]
            encryption_key: Option<String>,
            #[serde(default)]
            previous_encryption_key: Option<String>,
        }

        let raw = RawSecretEncryptionConfig::deserialize(deserializer)?;
        let encryption_key = raw
            .encryption_key
            .as_deref()
            .map(|value| SecretEncryptionKey::parse("encryption_key", value))
            .transpose()
            .map_err(serde::de::Error::custom)?;
        let previous_encryption_key = raw
            .previous_encryption_key
            .as_deref()
            .map(|value| SecretEncryptionKey::parse("previous_encryption_key", value))
            .transpose()
            .map_err(serde::de::Error::custom)?;

        if previous_encryption_key.is_some() && encryption_key.is_none() {
            return Err(serde::de::Error::custom(
                "secret_encryption.previous_encryption_key requires encryption_key",
            ));
        }
        if encryption_key.is_some() && encryption_key == previous_encryption_key {
            return Err(serde::de::Error::custom(
                "secret_encryption.previous_encryption_key must differ from encryption_key",
            ));
        }
        Ok(Self {
            downstream_mode: raw.downstream_mode,
            encryption_key,
            previous_encryption_key: Arc::new(Mutex::new(previous_encryption_key)),
        })
    }
}

impl SecretEncryptionConfig {
    /// Safe key identifiers accepted by the one-shot R10.2 authentication
    /// transfer. Key material is never returned.
    pub fn maintenance_key_fingerprints(&self) -> Vec<String> {
        let mut values = Vec::with_capacity(2);
        if let Some(key) = self.encryption_key.as_ref() {
            values.push(
                crate::service::secret_encryption::key_fingerprint(key)
                    .as_str()
                    .to_owned(),
            );
        }
        if let Some(key) = self.previous_encryption_key() {
            values.push(
                crate::service::secret_encryption::key_fingerprint(&key)
                    .as_str()
                    .to_owned(),
            );
        }
        values.sort();
        values.dedup();
        values
    }

    pub(crate) fn validate_for_runtime(&self) -> Result<(), String> {
        if self.encryption_key.is_none() {
            return Err(
                "secret_encryption.encryption_key is required for all downstream modes".to_string(),
            );
        }
        Ok(())
    }

    pub(crate) fn encryption_key(&self) -> Option<&SecretEncryptionKey> {
        self.encryption_key.as_ref()
    }

    pub(crate) fn has_previous_encryption_key(&self) -> bool {
        self.previous_encryption_key
            .lock()
            .map(|key| key.is_some())
            .unwrap_or(true)
    }

    pub(crate) fn previous_encryption_key(&self) -> Option<SecretEncryptionKey> {
        self.previous_encryption_key
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub(crate) fn consume_previous_encryption_key(&self) {
        self.previous_encryption_key
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
    }
}

// --- END SECRET ENCRYPTION CONFIG ---

// --- START MANAGER AUTH CONFIG ---

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ManagerAuthConfig {
    #[serde(default)]
    pub browser_origin: Option<String>,
}

impl ManagerAuthConfig {
    pub(super) fn validate(&self) -> Result<(), String> {
        let Some(origin) = self.browser_origin.as_deref() else {
            return Ok(());
        };

        if origin.trim() != origin || origin.is_empty() {
            return Err(
                "manager_auth.browser_origin must be one exact scheme://host[:port] origin"
                    .to_string(),
            );
        }
        let uri = origin.parse::<Uri>().map_err(|_| {
            "manager_auth.browser_origin must be one exact scheme://host[:port] origin".to_string()
        })?;
        let scheme = uri.scheme_str().ok_or_else(|| {
            "manager_auth.browser_origin must include http or https scheme".to_string()
        })?;
        if !matches!(scheme, "http" | "https") {
            return Err("manager_auth.browser_origin scheme must be http or https".to_string());
        }
        let authority = uri
            .authority()
            .ok_or_else(|| "manager_auth.browser_origin must include a host".to_string())?;
        if authority.as_str().contains('@') || authority.as_str().contains('*') {
            return Err(
                "manager_auth.browser_origin must not include userinfo or wildcards".to_string(),
            );
        }
        if origin != format!("{scheme}://{authority}") {
            return Err(
                "manager_auth.browser_origin must not include path, query, or fragment".to_string(),
            );
        }
        if origin.contains('#') || origin.contains(',') {
            return Err(
                "manager_auth.browser_origin must not include fragment or multiple origins"
                    .to_string(),
            );
        }

        let host = authority.host().trim_matches(['[', ']']);
        let loopback = host.eq_ignore_ascii_case("localhost")
            || host
                .parse::<IpAddr>()
                .map(|address| address.is_loopback())
                .unwrap_or(false);
        if scheme != "https" && !loopback {
            return Err(
                "manager_auth.browser_origin must use https unless the host is loopback"
                    .to_string(),
            );
        }
        Ok(())
    }
}

// --- END MANAGER AUTH CONFIG ---

fn default_max_forwarded_hops() -> usize {
    8
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ClientIdentityConfig {
    pub trusted_proxy_cidrs: Vec<IpNet>,
    pub max_forwarded_hops: usize,
}

impl Default for ClientIdentityConfig {
    fn default() -> Self {
        Self {
            trusted_proxy_cidrs: Vec::new(),
            max_forwarded_hops: default_max_forwarded_hops(),
        }
    }
}

impl<'de> Deserialize<'de> for ClientIdentityConfig {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct RawClientIdentityConfig {
            #[serde(default)]
            trusted_proxy_cidrs: Vec<String>,
            #[serde(default = "default_max_forwarded_hops")]
            max_forwarded_hops: usize,
        }

        let raw = RawClientIdentityConfig::deserialize(deserializer)?;
        if !(1..=32).contains(&raw.max_forwarded_hops) {
            return Err(serde::de::Error::custom(
                "client_identity.max_forwarded_hops must be in 1..=32",
            ));
        }

        let mut trusted_proxy_cidrs = Vec::with_capacity(raw.trusted_proxy_cidrs.len());
        let mut seen = HashSet::with_capacity(raw.trusted_proxy_cidrs.len());
        for raw_cidr in raw.trusted_proxy_cidrs {
            if !raw_cidr.contains('/') {
                return Err(serde::de::Error::custom(
                    "client_identity.trusted_proxy_cidrs entries must be explicit CIDRs",
                ));
            }
            let cidr = raw_cidr.parse::<IpNet>().map_err(|_| {
                serde::de::Error::custom(
                    "client_identity.trusted_proxy_cidrs contains an invalid CIDR",
                )
            })?;
            if cidr.addr() != cidr.network() {
                return Err(serde::de::Error::custom(
                    "client_identity.trusted_proxy_cidrs entries must use canonical network addresses",
                ));
            }
            if !seen.insert(cidr) {
                return Err(serde::de::Error::custom(
                    "client_identity.trusted_proxy_cidrs contains a duplicate CIDR",
                ));
            }
            trusted_proxy_cidrs.push(cidr);
        }

        Ok(Self {
            trusted_proxy_cidrs,
            max_forwarded_hops: raw.max_forwarded_hops,
        })
    }
}

// --- END CLIENT IDENTITY CONFIG ---
