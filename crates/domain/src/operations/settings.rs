use std::{collections::HashSet, fmt};

use serde::{Deserialize, Serialize};

use super::{
    MAX_RECIPIENTS, NotificationDestination, OperationsError, RuleConfig, SettingsRevision,
};

/// No display names, groups, lists or header syntax. SMTP transport performs
/// its own parser check too; this type accepts a bounded ASCII addr-spec subset.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct OperationsMailbox(String);

impl OperationsMailbox {
    pub fn parse(value: &str) -> Result<Self, OperationsError> {
        let (local, domain) = value
            .split_once('@')
            .ok_or(OperationsError::InvalidDestination)?;
        let local_valid = !local.is_empty()
            && local.len() <= 64
            && !local.starts_with('.')
            && !local.ends_with('.')
            && !local.contains("..")
            && local
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".!#$%&'*+-/=?^_`{|}~".contains(&b));
        let domain_valid = !domain.is_empty()
            && domain.len() <= 253
            && domain.split('.').all(|label| {
                !label.is_empty()
                    && label.len() <= 63
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            });
        if value.len() > 254 || !local_valid || !domain_valid {
            return Err(OperationsError::InvalidDestination);
        }
        // Domain names are case insensitive; local parts retain their identity.
        Ok(Self(format!("{local}@{}", domain.to_ascii_lowercase())))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl<'de> Deserialize<'de> for OperationsMailbox {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        Self::parse(&String::deserialize(d)?).map_err(D::Error::custom)
    }
}

/// A secret-bearing value: no serde output and always redacted in Debug.
/// Persistence encrypts this explicitly; public settings expose presence only.
#[derive(Clone, PartialEq, Eq)]
pub struct WebhookEndpoint(String);
impl WebhookEndpoint {
    pub fn parse(value: &str) -> Result<Self, OperationsError> {
        let parsed = url::Url::parse(value).map_err(|_| OperationsError::InvalidDestination)?;
        if value.len() > 4096
            || value
                .bytes()
                .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
            || parsed.scheme() != "https"
            || parsed.host_str().is_none()
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.fragment().is_some()
        {
            return Err(OperationsError::InvalidDestination);
        }
        Ok(Self(value.into()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl fmt::Debug for WebhookEndpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("WebhookEndpoint([REDACTED])")
    }
}
impl Drop for WebhookEndpoint {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.0.zeroize();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SmtpSecurity {
    Smtps,
    RequiredStarttls,
}

/// Secret presence is supplied from the encrypted, domain-bound stored fields.
/// It is never a credential, and cannot itself authorize sending.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebhookSettings {
    pub enabled: bool,
    pub endpoint_configured: bool,
    pub signing_key_configured: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SmtpSettings {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub security: SmtpSecurity,
    pub username_configured: bool,
    pub password_configured: bool,
    pub sender: OperationsMailbox,
    pub recipients: Vec<OperationsMailbox>,
}
impl SmtpSettings {
    pub fn validate(&self) -> Result<(), OperationsError> {
        let host = url::Host::parse(&self.host).map_err(|_| OperationsError::InvalidDestination)?;
        if self.host.is_empty()
            || self.host.len() > 253
            || self
                .host
                .bytes()
                .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
            || matches!(host, url::Host::Domain(d) if d.contains(['/', '@', ':']))
            || self.port == 0
            || self.recipients.len() > MAX_RECIPIENTS
            || self.recipients.iter().collect::<HashSet<_>>().len() != self.recipients.len()
        {
            return Err(OperationsError::InvalidDestination);
        }
        if self.enabled
            && (!self.username_configured
                || !self.password_configured
                || self.recipients.is_empty())
        {
            return Err(OperationsError::IncompleteSettings);
        }
        Ok(())
    }
}

/// Only one configuration per channel. No User IDs or caller-chosen headers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotificationSettings {
    pub revision: SettingsRevision,
    pub webhook: WebhookSettings,
    pub smtp: Option<SmtpSettings>,
    pub rules: Vec<RuleConfig>,
}
impl Default for NotificationSettings {
    fn default() -> Self {
        Self {
            revision: SettingsRevision(1),
            webhook: WebhookSettings::default(),
            smtp: None,
            rules: Vec::new(),
        }
    }
}
impl NotificationSettings {
    pub fn apply_update(
        &mut self,
        expected: SettingsRevision,
        mut candidate: Self,
    ) -> Result<(), OperationsError> {
        if self.revision != expected || candidate.revision != expected {
            return Err(OperationsError::RevisionConflict);
        }
        candidate.validate()?;
        candidate.revision = self.revision.next()?;
        *self = candidate;
        Ok(())
    }
    /// Each mailbox consumes its own outbox row and sender permit.
    pub fn destinations(&self) -> Result<Vec<NotificationDestination>, OperationsError> {
        self.validate()?;
        let mut result = Vec::new();
        if self.webhook.enabled {
            result.push(NotificationDestination::Webhook {});
        }
        if let Some(smtp) = &self.smtp {
            if smtp.enabled {
                result.extend(
                    smtp.recipients
                        .iter()
                        .cloned()
                        .map(|recipient| NotificationDestination::Smtp { recipient }),
                );
            }
        }
        Ok(result)
    }
    pub fn validate(&self) -> Result<(), OperationsError> {
        if self.webhook.enabled
            && (!self.webhook.endpoint_configured || !self.webhook.signing_key_configured)
        {
            return Err(OperationsError::IncompleteSettings);
        }
        if let Some(smtp) = &self.smtp {
            smtp.validate()?;
        }
        // Fixed rule kinds may have scope-specific entries, bounded globally.
        if self.rules.len() > 500 {
            return Err(OperationsError::InvalidParameters);
        }
        let mut keys = HashSet::new();
        for rule in &self.rules {
            rule.validate()?;
            if !keys.insert(rule.key()) {
                return Err(OperationsError::InvalidScope);
            }
        }
        Ok(())
    }
}
