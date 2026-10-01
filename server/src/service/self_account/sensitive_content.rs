//! Personal policy projection; the live subject is the only ownership input.
use std::{collections::BTreeMap, sync::Arc};

use cyder_domain::sensitive_content::{
    CATALOG_VERSION, DigestLength, PolicyDraft, PolicyWarning, SensitivePolicy, SensitiveText,
    limits::*, preset_catalog, presets::PresetDescriptor,
};
use serde::Serialize;
use thiserror::Error;

use super::{SelfAccountError, SelfAccountService, SelfSubject, catalog::SelfProviderOption};
use crate::service::sensitive_content::{PolicySnapshot, SensitiveContentError, SensitivePreview};

#[derive(Debug, Error)]
pub(crate) enum SelfSensitiveContentError {
    #[error(transparent)]
    Scope(#[from] SelfAccountError),
    #[error(transparent)]
    Sensitive(#[from] SensitiveContentError),
}

#[derive(Debug, Serialize)]
pub(crate) struct SensitiveLimits {
    exact_rules: usize,
    exact_text_bytes: usize,
    target_bytes: usize,
    affix_bytes: usize,
    candidates: usize,
    mappings: usize,
    mapping_bytes: usize,
    preview_input_bytes: usize,
    preview_output_bytes: usize,
    policy_http_body_bytes: usize,
    preview_http_body_bytes: usize,
    digest_lengths: [usize; 5],
    exact_default_prefix: &'static str,
    default_suffix: &'static str,
    default_digest_length: usize,
}
impl Default for SensitiveLimits {
    fn default() -> Self {
        Self {
            exact_rules: MAX_EXACT_RULES,
            exact_text_bytes: MAX_EXACT_TEXT_BYTES,
            target_bytes: MAX_TARGET_BYTES,
            affix_bytes: MAX_AFFIX_BYTES,
            candidates: MAX_CANDIDATES,
            mappings: MAX_MAPPINGS,
            mapping_bytes: MAX_MAPPING_BYTES,
            preview_input_bytes: MAX_PREVIEW_INPUT_BYTES,
            preview_output_bytes: MAX_PREVIEW_OUTPUT_BYTES,
            policy_http_body_bytes: POLICY_HTTP_BODY_BYTES,
            preview_http_body_bytes: PREVIEW_HTTP_BODY_BYTES,
            digest_lengths: DigestLength::ALL.map(|length| length.bytes()),
            exact_default_prefix: cyder_domain::sensitive_content::presets::EXACT_DEFAULT_PREFIX,
            default_suffix: cyder_domain::sensitive_content::presets::DEFAULT_SUFFIX,
            default_digest_length: DigestLength::default().bytes(),
        }
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct SelfSensitiveContentView {
    pub(crate) revision: i64,
    policy: SensitivePolicy,
    catalog_version: u32,
    catalog: &'static [PresetDescriptor; 7],
    providers: Vec<SelfProviderOption>,
    limits: SensitiveLimits,
    warnings: Vec<PolicyWarning>,
}
impl SelfAccountService {
    async fn sensitive_view(
        &self,
        subject: &SelfSubject,
        snapshot: Arc<PolicySnapshot>,
        warnings: Vec<PolicyWarning>,
    ) -> Result<SelfSensitiveContentView, SelfSensitiveContentError> {
        let (rows, _) = self.visible_model_rows(subject).await?;
        let mut providers = BTreeMap::new();
        for row in rows {
            providers
                .entry(row.provider_id)
                .or_insert(SelfProviderOption {
                    id: row.provider_id,
                    key: row.provider_key,
                    name: row.provider_name,
                });
        }
        Ok(SelfSensitiveContentView {
            revision: snapshot.revision,
            policy: snapshot.compiled.policy().clone(),
            catalog_version: CATALOG_VERSION,
            catalog: preset_catalog(),
            providers: providers.into_values().collect(),
            limits: SensitiveLimits::default(),
            warnings,
        })
    }
    pub(crate) async fn sensitive_content(
        &self,
        subject: &SelfSubject,
    ) -> Result<SelfSensitiveContentView, SelfSensitiveContentError> {
        let snapshot = self
            .sensitive_content
            .get_snapshot(subject.user_id())
            .await?;
        let warnings = snapshot.warnings.clone();
        self.sensitive_view(subject, snapshot, warnings).await
    }
    pub(crate) async fn save_sensitive_content(
        &self,
        subject: &SelfSubject,
        expected_revision: i64,
        draft: PolicyDraft,
    ) -> Result<SelfSensitiveContentView, SelfSensitiveContentError> {
        let saved = self
            .sensitive_content
            .save(subject.user_id(), expected_revision, draft)
            .await?;
        self.sensitive_view(subject, saved.snapshot, saved.warnings)
            .await
    }
    pub(crate) async fn preview_sensitive_content(
        &self,
        _subject: &SelfSubject,
        text: SensitiveText,
        draft: PolicyDraft,
        provider_id: Option<i64>,
    ) -> Result<SensitivePreview, SelfSensitiveContentError> {
        Ok(self
            .sensitive_content
            .preview(text, draft, provider_id)
            .await?)
    }
}
