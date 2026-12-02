use std::{fmt, sync::Arc};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use zeroize::Zeroizing;

const PROMETHEUS_SECRET_MIN_BYTES: usize = 32;
const PROMETHEUS_SECRET_MAX_BYTES: usize = 256;
const PROMETHEUS_MAPPING_ERROR: &str = "prometheus must be a mapping";
const PROMETHEUS_ENABLED_TYPE_ERROR: &str = "prometheus.enabled must be a boolean";
const PROMETHEUS_SECRET_TYPE_ERROR: &str = "prometheus.secret must be a string or null";
const PROMETHEUS_MALFORMED_ERROR: &str = "prometheus contains malformed configuration data";

#[derive(Clone, PartialEq, Eq)]
pub struct PrometheusSecret(Arc<Zeroizing<String>>);

impl PrometheusSecret {
    pub(crate) fn expose(&self) -> &str {
        self.0.as_str()
    }

    fn validate(&self) -> Result<(), String> {
        let value = self.expose();
        if !(PROMETHEUS_SECRET_MIN_BYTES..=PROMETHEUS_SECRET_MAX_BYTES).contains(&value.len())
            || !value.bytes().all(|byte| byte.is_ascii_graphic())
        {
            return Err(
                "prometheus.secret must contain 32..=256 bytes of non-whitespace printable ASCII"
                    .to_string(),
            );
        }
        Ok(())
    }
}

impl fmt::Debug for PrometheusSecret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("PrometheusSecret(<redacted>)")
    }
}

impl Serialize for PrometheusSecret {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_none()
    }
}

impl<'de> Deserialize<'de> for PrometheusSecret {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        String::deserialize(deserializer)
            .map(|value| Self(Arc::new(Zeroizing::new(value))))
            .map_err(|_| de::Error::custom(PROMETHEUS_SECRET_TYPE_ERROR))
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
pub struct PrometheusConfig {
    pub enabled: bool,
    pub secret: Option<PrometheusSecret>,
}

impl<'de> Deserialize<'de> for PrometheusConfig {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        // Deserialize into an untyped value first so Serde never formats a malformed
        // field value into its type error. In particular, the `config` crate includes
        // those errors in the startup panic, where a misplaced bearer secret would
        // otherwise be disclosed on stderr.
        let value = serde_yaml::Value::deserialize(deserializer)
            .map_err(|_| de::Error::custom(PROMETHEUS_MALFORMED_ERROR))?;
        let serde_yaml::Value::Mapping(mut fields) = value else {
            return Err(de::Error::custom(PROMETHEUS_MAPPING_ERROR));
        };

        let enabled = match fields.remove(serde_yaml::Value::String("enabled".to_string())) {
            None => false,
            Some(serde_yaml::Value::Bool(enabled)) => enabled,
            Some(_) => return Err(de::Error::custom(PROMETHEUS_ENABLED_TYPE_ERROR)),
        };
        let secret = match fields.remove(serde_yaml::Value::String("secret".to_string())) {
            None | Some(serde_yaml::Value::Null) => None,
            Some(serde_yaml::Value::String(secret)) => {
                Some(PrometheusSecret(Arc::new(Zeroizing::new(secret))))
            }
            Some(_) => return Err(de::Error::custom(PROMETHEUS_SECRET_TYPE_ERROR)),
        };

        Ok(Self { enabled, secret })
    }
}

impl PrometheusConfig {
    pub fn validate(&self) -> Result<(), String> {
        if let Some(secret) = &self.secret {
            secret.validate()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET_MARKER: &str = "prometheus-secret-marker-1234567890";

    #[test]
    fn secret_is_available_but_debug_and_serialization_are_redacted() {
        let config: PrometheusConfig =
            serde_yaml::from_str(&format!("enabled: true\nsecret: '{SECRET_MARKER}'\n"))
                .expect("Prometheus config should deserialize");

        assert_eq!(
            config.secret.as_ref().map(PrometheusSecret::expose),
            Some(SECRET_MARKER)
        );
        assert!(config.validate().is_ok());

        let debug = format!("{config:?}");
        let serialized = serde_yaml::to_string(&config).expect("config should serialize safely");
        for output in [debug, serialized] {
            assert!(!output.contains(SECRET_MARKER));
        }
        assert!(format!("{config:?}").contains("<redacted>"));
        assert!(
            serde_yaml::to_string(&config)
                .unwrap()
                .contains("secret: null")
        );
    }

    #[test]
    fn malformed_values_produce_field_only_errors() {
        let cases = [
            (format!("'{SECRET_MARKER}'\n"), PROMETHEUS_MAPPING_ERROR),
            (
                format!("enabled: '{SECRET_MARKER}'\n"),
                PROMETHEUS_ENABLED_TYPE_ERROR,
            ),
            (
                format!("secret:\n  nested: '{SECRET_MARKER}'\n"),
                PROMETHEUS_SECRET_TYPE_ERROR,
            ),
        ];

        for (yaml, expected_error) in cases {
            let error = serde_yaml::from_str::<PrometheusConfig>(&yaml)
                .expect_err("malformed Prometheus configuration should be rejected")
                .to_string();
            assert!(
                error.contains(expected_error),
                "unexpected sanitized error: {error}"
            );
            assert!(!error.contains(SECRET_MARKER));
        }

        let direct_secret_error =
            serde_yaml::from_str::<PrometheusSecret>(&format!("nested: '{SECRET_MARKER}'\n"))
                .expect_err("a malformed direct secret value should be rejected")
                .to_string();
        assert!(direct_secret_error.contains(PROMETHEUS_SECRET_TYPE_ERROR));
        assert!(!direct_secret_error.contains(SECRET_MARKER));
    }
}
