use std::sync::Arc;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac};
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use thiserror::Error;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use cyder_domain::{
    channel::ChannelApiIdentity,
    model_diagnostics::{DiagnosticCaseId, DiagnosticEntryKind},
};

type HmacSha256 = Hmac<Sha256>;

const CREDENTIAL_LIFETIME_SECONDS: i64 = 15 * 60;
const DIAGNOSTIC_CONCURRENCY: usize = 3;
const SIGNATURE_DOMAIN: &[u8] = b"cyder-model-diagnostic-execution\0";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DiagnosticExecutionCredential {
    pub(crate) manager_id: i64,
    pub(crate) issued_at: i64,
    pub(crate) expires_at: i64,
    pub(crate) entry_kind: DiagnosticEntryKind,
    pub(crate) case_id: DiagnosticCaseId,
    pub(crate) provider_id: i64,
    pub(crate) provider_version_id: i64,
    pub(crate) model_id: i64,
    pub(crate) model_version_id: i64,
    pub(crate) hosted_tool_model_id: Option<i64>,
    pub(crate) hosted_tool_model_version_id: Option<i64>,
    pub(crate) credential_id: i64,
    pub(crate) credential_updated_at: i64,
    pub(crate) consumer_api_key_id: i64,
    pub(crate) consumer_api_key_revision: i64,
    pub(crate) api: ChannelApiIdentity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub(crate) enum DiagnosticCredentialError {
    #[error("diagnostic execution credential is malformed")]
    Malformed,
    #[error("diagnostic execution credential signature is invalid")]
    InvalidSignature,
    #[error("diagnostic execution credential belongs to another Manager")]
    ManagerMismatch,
    #[error("diagnostic execution credential has expired")]
    Expired,
}

pub(crate) struct DiagnosticExecutionAuthority {
    signing_key: [u8; 32],
    permits: Arc<Semaphore>,
}

impl DiagnosticExecutionAuthority {
    pub(crate) fn new() -> Self {
        Self {
            signing_key: rand::rng().random(),
            permits: Arc::new(Semaphore::new(DIAGNOSTIC_CONCURRENCY)),
        }
    }

    pub(crate) fn issue(
        &self,
        mut credential: DiagnosticExecutionCredential,
    ) -> Result<String, DiagnosticCredentialError> {
        credential.expires_at = credential
            .issued_at
            .checked_add(CREDENTIAL_LIFETIME_SECONDS)
            .ok_or(DiagnosticCredentialError::Malformed)?;
        let payload =
            serde_json::to_vec(&credential).map_err(|_| DiagnosticCredentialError::Malformed)?;
        let signature = self.sign(&payload);
        Ok(format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(payload),
            URL_SAFE_NO_PAD.encode(signature)
        ))
    }

    pub(crate) fn verify(
        &self,
        token: &str,
        manager_id: i64,
        now_seconds: i64,
    ) -> Result<DiagnosticExecutionCredential, DiagnosticCredentialError> {
        if token.len() > 8_192 {
            return Err(DiagnosticCredentialError::Malformed);
        }
        let (payload, signature) = token
            .split_once('.')
            .ok_or(DiagnosticCredentialError::Malformed)?;
        let payload = URL_SAFE_NO_PAD
            .decode(payload)
            .map_err(|_| DiagnosticCredentialError::Malformed)?;
        let signature = URL_SAFE_NO_PAD
            .decode(signature)
            .map_err(|_| DiagnosticCredentialError::Malformed)?;
        let mut mac = HmacSha256::new_from_slice(&self.signing_key)
            .expect("HMAC accepts diagnostic signing keys");
        mac.update(SIGNATURE_DOMAIN);
        mac.update(&payload);
        mac.verify_slice(&signature)
            .map_err(|_| DiagnosticCredentialError::InvalidSignature)?;
        let credential: DiagnosticExecutionCredential =
            serde_json::from_slice(&payload).map_err(|_| DiagnosticCredentialError::Malformed)?;
        if credential.manager_id != manager_id {
            return Err(DiagnosticCredentialError::ManagerMismatch);
        }
        if now_seconds < credential.issued_at || now_seconds >= credential.expires_at {
            return Err(DiagnosticCredentialError::Expired);
        }
        Ok(credential)
    }

    pub(crate) fn try_acquire(&self) -> Option<OwnedSemaphorePermit> {
        Arc::clone(&self.permits).try_acquire_owned().ok()
    }

    fn sign(&self, payload: &[u8]) -> Vec<u8> {
        let mut mac = HmacSha256::new_from_slice(&self.signing_key)
            .expect("HMAC accepts diagnostic signing keys");
        mac.update(SIGNATURE_DOMAIN);
        mac.update(payload);
        mac.finalize().into_bytes().to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::channel::{ChannelApiId, ChannelType};

    fn credential() -> DiagnosticExecutionCredential {
        DiagnosticExecutionCredential {
            manager_id: 1,
            issued_at: 100,
            expires_at: 0,
            entry_kind: DiagnosticEntryKind::ModelQuick,
            case_id: DiagnosticCaseId::ConversationTextNonStreaming,
            provider_id: 2,
            provider_version_id: 3,
            model_id: 4,
            model_version_id: 5,
            hosted_tool_model_id: None,
            hosted_tool_model_version_id: None,
            credential_id: 6,
            credential_updated_at: 60,
            consumer_api_key_id: 7,
            consumer_api_key_revision: 8,
            api: ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::ChatCompletions,
            },
        }
    }

    #[test]
    fn credential_binds_manager_versions_and_rejects_tampering_or_expiry() {
        let authority = DiagnosticExecutionAuthority::new();
        let token = authority.issue(credential()).unwrap();
        let decoded = authority.verify(&token, 1, 101).unwrap();
        assert_eq!(decoded.model_version_id, 5);
        assert_eq!(decoded.consumer_api_key_id, 7);
        assert_eq!(
            authority.verify(&token, 2, 101),
            Err(DiagnosticCredentialError::ManagerMismatch)
        );
        assert_eq!(
            authority.verify(&token, 1, 1_000),
            Err(DiagnosticCredentialError::Expired)
        );
        let mut tampered = token.into_bytes();
        tampered[4] = if tampered[4] == b'A' { b'B' } else { b'A' };
        assert!(matches!(
            authority.verify(std::str::from_utf8(&tampered).unwrap(), 1, 101),
            Err(DiagnosticCredentialError::InvalidSignature)
                | Err(DiagnosticCredentialError::Malformed)
        ));
    }

    #[test]
    fn credentials_keep_all_current_sources_cases_and_repeatable_lifetime() {
        let authority = DiagnosticExecutionAuthority::new();
        assert_eq!(ChannelType::ALL.len(), 18);
        assert_eq!(DiagnosticCaseId::ALL.len(), 14);
        for channel_type in ChannelType::ALL {
            for api in channel_type.definition().apis {
                for case_id in DiagnosticCaseId::ALL {
                    let mut input = credential();
                    input.api = ChannelApiIdentity {
                        channel_type,
                        api_id: api.id,
                    };
                    input.case_id = case_id;
                    let token = authority.issue(input).unwrap();
                    assert_eq!(authority.verify(&token, 1, 100).unwrap().case_id, case_id);
                    assert_eq!(
                        authority
                            .verify(&token, 1, 999)
                            .unwrap()
                            .api
                            .definition()
                            .unwrap()
                            .id,
                        api.id
                    );
                    assert_eq!(
                        authority.verify(&token, 1, 99),
                        Err(DiagnosticCredentialError::Expired)
                    );
                    assert_eq!(
                        authority.verify(&token, 1, 1000),
                        Err(DiagnosticCredentialError::Expired)
                    );
                }
            }
        }
    }

    #[test]
    fn fourth_case_is_rejected_without_queueing() {
        let authority = DiagnosticExecutionAuthority::new();
        let _one = authority.try_acquire().unwrap();
        let _two = authority.try_acquire().unwrap();
        let _three = authority.try_acquire().unwrap();
        assert!(authority.try_acquire().is_none());
    }

    #[test]
    fn credentials_have_sixteen_keys_and_reject_unknown_fields_after_signature_check() {
        let authority = DiagnosticExecutionAuthority::new();
        let token = authority.issue(credential()).unwrap();
        let (payload, _) = token.split_once('.').unwrap();
        let bytes = URL_SAFE_NO_PAD.decode(payload).unwrap();
        let mut value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            value
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<std::collections::BTreeSet<_>>(),
            std::collections::BTreeSet::from([
                "manager_id",
                "issued_at",
                "expires_at",
                "entry_kind",
                "case_id",
                "provider_id",
                "provider_version_id",
                "model_id",
                "model_version_id",
                "hosted_tool_model_id",
                "hosted_tool_model_version_id",
                "credential_id",
                "credential_updated_at",
                "consumer_api_key_id",
                "consumer_api_key_revision",
                "api"
            ])
        );
        assert_eq!(value["hosted_tool_model_id"], serde_json::Value::Null);
        assert_eq!(
            value["hosted_tool_model_version_id"],
            serde_json::Value::Null
        );
        assert_eq!(value["expires_at"], 100 + 15 * 60);
        assert_eq!(SIGNATURE_DOMAIN, b"cyder-model-diagnostic-execution\0");
        for field in [
            "unexpected_schema_field",
            "unexpected_template_field",
            "future_field",
        ] {
            value[field] = serde_json::json!(1);
            let bytes = serde_json::to_vec(&value).unwrap();
            let signed = format!(
                "{}.{}",
                URL_SAFE_NO_PAD.encode(&bytes),
                URL_SAFE_NO_PAD.encode(authority.sign(&bytes))
            );
            assert_eq!(
                authority.verify(&signed, 1, 101),
                Err(DiagnosticCredentialError::Malformed)
            );
            let invalid_signature = format!(
                "{}.{}",
                URL_SAFE_NO_PAD.encode(&bytes),
                URL_SAFE_NO_PAD.encode([0; 32])
            );
            assert_eq!(
                authority.verify(&invalid_signature, 1, 101),
                Err(DiagnosticCredentialError::InvalidSignature)
            );
            value.as_object_mut().unwrap().remove(field);
        }
        // Optional hosted-tool bindings retain the existing missing-to-None rule.
        value
            .as_object_mut()
            .unwrap()
            .remove("hosted_tool_model_id");
        value
            .as_object_mut()
            .unwrap()
            .remove("hosted_tool_model_version_id");
        let bytes = serde_json::to_vec(&value).unwrap();
        let signed = format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(&bytes),
            URL_SAFE_NO_PAD.encode(authority.sign(&bytes))
        );
        assert!(
            authority
                .verify(&signed, 1, 101)
                .unwrap()
                .hosted_tool_model_id
                .is_none()
        );
        assert_eq!(
            DiagnosticExecutionAuthority::new().verify(&token, 1, 101),
            Err(DiagnosticCredentialError::InvalidSignature)
        );
        assert_eq!(
            authority.verify(&"a".repeat(8193), 1, 101),
            Err(DiagnosticCredentialError::Malformed)
        );
        let mut overflow = credential();
        overflow.issued_at = i64::MAX;
        assert_eq!(
            authority.issue(overflow),
            Err(DiagnosticCredentialError::Malformed)
        );
    }
}
