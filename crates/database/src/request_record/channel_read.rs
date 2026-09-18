//! Bounded, closed read models for immutable current selected-API evidence.
//! These DTOs are history only: they never reconstruct live channel plans.

use std::collections::BTreeSet;

use cyder_domain::{
    canonical::{CanonicalJsonCodec, ContentDigest, MAX_CANONICAL_JSON_DEPTH},
    channel::{
        ApiRequestContractId, ChannelApiId, ChannelApiIdentity, ChannelCredentialForm,
        ChannelRulesVersion, ChannelType, FrozenChannelApiIdentity, FrozenChannelApiIdentityInput,
    },
    request_evidence::{
        ChannelApiSelectionReason, FrozenGenerationApiPolicy, FrozenGenerationSelection,
    },
    request_patch::{
        RequestPatchApplicability, RequestPatchExplainStatus, validate_request_patch_suffix,
    },
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::{DbResult, mapping::*, terminal::RequestChannelApiSnapshotRow};
use crate::error::PersistenceError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestPatchVariantHistory {
    pub variant_id: i64,
    pub version_id: i64,
    pub enabled: bool,
    pub applicability: RequestPatchApplicability,
    pub status: RequestPatchExplainStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestPatchHistory {
    pub provider_id: i64,
    pub model_id: i64,
    pub request_contract: ApiRequestContractId,
    pub suffix: Option<String>,
    pub provider_base: Option<RequestPatchVariantHistory>,
    pub model_base: Option<RequestPatchVariantHistory>,
    pub provider_suffix: Option<RequestPatchVariantHistory>,
    pub model_suffix: Option<RequestPatchVariantHistory>,
    pub executable: bool,
    pub has_conflicts: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RequestChannelApiHistory {
    pub identity: FrozenChannelApiIdentity,
    pub selection_reason: ChannelApiSelectionReason,
    pub provider_credential: Option<super::read::RequestProviderCredentialHistory>,
    pub request_patch: Option<RequestPatchHistory>,
    pub generation_api_policy: Option<FrozenGenerationApiPolicy>,
    pub generation_selection: Option<FrozenGenerationSelection>,
    pub actual_upstream_method: Option<String>,
    pub actual_upstream_url: Option<String>,
    pub actual_upstream_url_truncated: Option<bool>,
    pub actual_upstream_url_original_bytes: Option<i64>,
}

fn invalid() -> PersistenceError {
    PersistenceError::DatabaseFatal(Some(
        "immutable channel API snapshot is inconsistent".into(),
    ))
}

fn decode_name<T: DeserializeOwned>(value: &str) -> DbResult<T> {
    serde_json::from_value(serde_json::Value::String(value.to_string())).map_err(|_| invalid())
}

fn decode_generation_snapshot<T: DeserializeOwned + Serialize>(
    schema: Option<i32>,
    payload: Option<String>,
    digest: Option<Vec<u8>>,
    domain: &str,
) -> DbResult<Option<T>> {
    match (schema, payload, digest) {
        (None, None, None) => Ok(None),
        (Some(schema), Some(payload), Some(digest))
            if u32::try_from(schema) == Ok(GENERATION_SNAPSHOT_SCHEMA_VERSION) =>
        {
            let codec = CanonicalJsonCodec::try_new(
                GENERATION_SNAPSHOT_MAX_BYTES,
                MAX_CANONICAL_JSON_DEPTH,
            )
            .map_err(|_| invalid())?;
            let canonical = codec
                .canonicalize(payload.as_bytes())
                .map_err(|_| invalid())?;
            let expected =
                ContentDigest::compute(domain, GENERATION_SNAPSHOT_SCHEMA_VERSION, &canonical)
                    .map_err(|_| invalid())?;
            if canonical.as_slice() != payload.as_bytes()
                || expected.as_bytes().as_slice() != digest.as_slice()
            {
                return Err(invalid());
            }
            let value: T = codec.decode(payload.as_bytes()).map_err(|_| invalid())?;
            if codec.encode(&value).map_err(|_| invalid())?.as_slice() != canonical.as_slice() {
                return Err(invalid());
            }
            Ok(Some(value))
        }
        _ => Err(invalid()),
    }
}

pub(crate) fn decode_channel_snapshot(
    row: RequestChannelApiSnapshotRow,
) -> DbResult<RequestChannelApiHistory> {
    if row.request_record_id <= 0 {
        return Err(invalid());
    }
    let identity = FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
        provider_id: row.provider_id,
        provider_version_id: row.provider_version_id,
        model_id: row.model_id,
        model_version_id: row.model_version_id,
        api: ChannelApiIdentity {
            channel_type: decode_name::<ChannelType>(&row.channel_type)?,
            api_id: decode_name::<ChannelApiId>(&row.api_id)?,
        },
        request_contract: decode_name::<ApiRequestContractId>(&row.request_contract)?,
        rules_version: ChannelRulesVersion(
            u32::try_from(row.rules_version).map_err(|_| invalid())?,
        ),
    })
    .map_err(|_| invalid())?;
    let rules = identity.rules_definition().map_err(|_| invalid())?;
    let selection_reason = decode_name::<ChannelApiSelectionReason>(&row.selection_reason)?;
    if identity.rules_version() == cyder_domain::channel::HISTORICAL_CHANNEL_RULES_V1
        && !matches!(
            selection_reason,
            ChannelApiSelectionReason::OnlyLegalApi
                | ChannelApiSelectionReason::LowestLoss
                | ChannelApiSelectionReason::ProtocolMatch
                | ChannelApiSelectionReason::ChannelDefault
        )
    {
        return Err(invalid());
    }
    if selection_reason == ChannelApiSelectionReason::ChannelDefault
        && identity.api().api_id != rules.initial_default_api()
    {
        return Err(invalid());
    }
    let generation_api_policy: Option<FrozenGenerationApiPolicy> = decode_generation_snapshot(
        row.generation_api_policy_schema_version,
        row.generation_api_policy_payload,
        row.generation_api_policy_sha256,
        GENERATION_POLICY_DIGEST_DOMAIN,
    )?;
    let generation_selection: Option<FrozenGenerationSelection> = decode_generation_snapshot(
        row.generation_selection_schema_version,
        row.generation_selection_payload,
        row.generation_selection_sha256,
        GENERATION_SELECTION_DIGEST_DOMAIN,
    )?;
    if identity.rules_version() == cyder_domain::channel::HISTORICAL_CHANNEL_RULES_V1 {
        if generation_api_policy.is_some() || generation_selection.is_some() {
            return Err(invalid());
        }
    } else {
        let policy = generation_api_policy.as_ref().ok_or_else(invalid)?;
        policy.validate_target(identity).map_err(|_| invalid())?;
        if identity.request_contract().operation()
            == cyder_domain::enums::RequestOperation::Generation
        {
            let proof = generation_selection.as_ref().ok_or_else(invalid)?;
            if proof.policy() != policy {
                return Err(invalid());
            }
            proof
                .validate_target(
                    identity,
                    proof.downstream_protocol(),
                    selection_reason.try_into().map_err(|_| invalid())?,
                )
                .map_err(|_| invalid())?;
        } else if generation_selection.is_some()
            || selection_reason != ChannelApiSelectionReason::OnlyLegalApi
        {
            return Err(invalid());
        }
    }
    let provider_credential = match (
        row.provider_credential_id,
        row.credential_form,
        row.credential_key_prefix,
        row.credential_key_last4,
    ) {
        (None, None, None, None) => None,
        (Some(id), Some(form), Some(key_prefix), Some(key_last4)) => {
            let form = decode_name::<ChannelCredentialForm>(&form)?;
            if rules.credential_form() != form {
                return Err(invalid());
            }
            if id <= 0
                || !(1..=16).contains(&key_prefix.chars().count())
                || !(1..=4).contains(&key_last4.chars().count())
                || key_prefix
                    .chars()
                    .chain(key_last4.chars())
                    .any(char::is_control)
            {
                return Err(invalid());
            }
            Some(super::read::RequestProviderCredentialHistory {
                id,
                credential_form: form,
                key_prefix,
                key_last4,
            })
        }
        _ => return Err(invalid()),
    };
    let request_patch = match (
        row.patch_snapshot_schema_version,
        row.patch_snapshot_payload,
        row.patch_snapshot_sha256,
    ) {
        (None, None, None) => None,
        (Some(schema), Some(payload), Some(digest))
            if u32::try_from(schema) == Ok(PATCH_SNAPSHOT_SCHEMA_VERSION) =>
        {
            let codec =
                CanonicalJsonCodec::try_new(PATCH_SNAPSHOT_MAX_BYTES, MAX_CANONICAL_JSON_DEPTH)
                    .map_err(|_| invalid())?;
            let canonical = codec
                .canonicalize(payload.as_bytes())
                .map_err(|_| invalid())?;
            let expected = ContentDigest::compute(
                PATCH_SNAPSHOT_DIGEST_DOMAIN,
                PATCH_SNAPSHOT_SCHEMA_VERSION,
                &canonical,
            )
            .map_err(|_| invalid())?;
            if canonical.as_slice() != payload.as_bytes()
                || expected.as_bytes().as_slice() != digest.as_slice()
            {
                return Err(invalid());
            }
            let patch = codec
                .decode::<RequestPatchHistory>(payload.as_bytes())
                .map_err(|_| invalid())?;
            if codec.encode(&patch).map_err(|_| invalid())?.as_slice() != canonical.as_slice() {
                return Err(invalid());
            }
            validate_patch(&patch, identity)?;
            Some(patch)
        }
        _ => return Err(invalid()),
    };
    if row.actual_upstream_method.as_ref().is_some_and(|method| {
        method.is_empty()
            || !method.bytes().all(|b| {
                b.is_ascii_alphanumeric()
                    || matches!(
                        b,
                        b'!' | b'#'
                            | b'$'
                            | b'%'
                            | b'&'
                            | b'\''
                            | b'*'
                            | b'+'
                            | b'-'
                            | b'.'
                            | b'^'
                            | b'_'
                            | b'`'
                            | b'|'
                            | b'~'
                    )
            })
    }) {
        return Err(invalid());
    }
    match (
        &row.actual_upstream_url,
        row.actual_upstream_url_truncated,
        row.actual_upstream_url_original_bytes,
    ) {
        (None, None, None) => {}
        (Some(url), Some(_), Some(bytes))
            if url.len() <= 4096
                && bytes >= url.len() as i64
                && (url.starts_with("https://") || url.starts_with("http://")) => {}
        _ => return Err(invalid()),
    }
    Ok(RequestChannelApiHistory {
        identity,
        selection_reason,
        provider_credential,
        request_patch,
        generation_api_policy,
        generation_selection,
        actual_upstream_method: row.actual_upstream_method,
        actual_upstream_url: row.actual_upstream_url,
        actual_upstream_url_truncated: row.actual_upstream_url_truncated,
        actual_upstream_url_original_bytes: row.actual_upstream_url_original_bytes,
    })
}

fn validate_patch(patch: &RequestPatchHistory, identity: FrozenChannelApiIdentity) -> DbResult<()> {
    if !identity.request_contract().accepts_patch()
        || patch.provider_id != identity.provider_id()
        || patch.model_id != identity.model_id()
        || patch.request_contract != identity.request_contract()
        || patch
            .suffix
            .as_deref()
            .is_some_and(|suffix| validate_request_patch_suffix(suffix).is_err())
        || patch.suffix.is_none()
            && (patch.provider_suffix.is_some() || patch.model_suffix.is_some())
        || patch.executable && patch.has_conflicts
    {
        return Err(invalid());
    }
    let mut ids = BTreeSet::new();
    for layer in [
        &patch.provider_base,
        &patch.model_base,
        &patch.provider_suffix,
        &patch.model_suffix,
    ]
    .into_iter()
    .flatten()
    {
        if layer.variant_id <= 0 || layer.version_id <= 0 || !ids.insert(layer.variant_id) {
            return Err(invalid());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::request_record::{
        NewTerminalRequestRecordAggregate, fixtures::terminal_envelope_fixture,
        success_record_fixture,
    };

    fn snapshot() -> RequestChannelApiSnapshotRow {
        let received_at = 1_788_206_400_000;
        let record = success_record_fixture("00000000-0000-4000-8000-000000000081", received_at);
        let envelope = terminal_envelope_fixture(record).unwrap();
        NewTerminalRequestRecordAggregate::try_from_envelope(81, received_at + 51, &envelope)
            .unwrap()
            .channel_api
            .unwrap()
    }

    fn reseal_patch(row: &mut RequestChannelApiSnapshotRow, payload: serde_json::Value) {
        let codec = CanonicalJsonCodec::try_new(PATCH_SNAPSHOT_MAX_BYTES, MAX_CANONICAL_JSON_DEPTH)
            .unwrap();
        let canonical = codec.encode(&payload).unwrap();
        row.patch_snapshot_sha256 = Some(
            ContentDigest::compute(
                PATCH_SNAPSHOT_DIGEST_DOMAIN,
                PATCH_SNAPSHOT_SCHEMA_VERSION,
                &canonical,
            )
            .unwrap()
            .as_bytes()
            .to_vec(),
        );
        row.patch_snapshot_payload = Some(String::from_utf8(canonical.into_vec()).unwrap());
    }

    #[test]
    fn immutable_channel_snapshot_round_trips_the_frozen_api_and_redacted_credential() {
        let row = snapshot();
        let api = decode_channel_snapshot(row).unwrap();
        assert_eq!(api.identity.provider_version_id(), 202);
        assert_eq!(api.identity.model_version_id(), 302);
        assert_eq!(
            api.identity.request_contract(),
            ApiRequestContractId::ChatCompletions
        );
        assert_eq!(
            api.selection_reason,
            ChannelApiSelectionReason::ProtocolMatch
        );
        let credential = api.provider_credential.unwrap();
        assert_eq!(credential.id, 501);
        assert_eq!(credential.credential_form, ChannelCredentialForm::ApiKey);
        assert_eq!(credential.key_prefix, "sk-test");
        assert_eq!(credential.key_last4, "test");
        let patch = api.request_patch.unwrap();
        assert!(patch.executable);
        assert!(!patch.has_conflicts);
        assert!(patch.provider_base.is_none() && patch.model_base.is_none());
        let url = api.actual_upstream_url.unwrap();
        assert!(url.starts_with("https://upstream.example/v1/chat/completions?"));
        assert!(!url.contains("secret"));
    }

    #[test]
    fn immutable_snapshot_rejects_unknown_identity_partial_credential_and_digest_tampering() {
        for case in 0..11 {
            let mut row = snapshot();
            match case {
                0 => row.channel_type = "OPENAI_LEGACY".into(),
                1 => row.api_id = "messages".into(),
                2 => row.request_contract = "RESPONSES".into(),
                3 => row.rules_version = 3,
                4 => row.provider_version_id = 0,
                5 => row.credential_form = Some("VERTEX_SERVICE_ACCOUNT".into()),
                6 => row.credential_key_last4 = None,
                7 => row.credential_key_prefix = Some("x".repeat(17)),
                8 => row.patch_snapshot_sha256 = Some(vec![0; 32]),
                9 => row.patch_snapshot_schema_version = Some(2),
                _ => row.actual_upstream_url_original_bytes = Some(1),
            }
            assert!(decode_channel_snapshot(row).is_err(), "case {case}");
        }
    }

    #[test]
    fn valid_digest_does_not_admit_foreign_scope_duplicate_layers_or_retired_payload_fields() {
        for case in 0..7 {
            let mut row = snapshot();
            let mut patch: serde_json::Value =
                serde_json::from_str(row.patch_snapshot_payload.as_ref().unwrap()).unwrap();
            match case {
                0 => patch["provider_id"] = 999.into(),
                1 => patch["model_id"] = 999.into(),
                2 => patch["has_conflicts"] = true.into(),
                3 => patch["source_id"] = 401.into(),
                4 => patch["rules"] = serde_json::json!([{"value_json":"never-admit-body"}]),
                5 => {
                    let layer = serde_json::json!({"variant_id":10,"version_id":11,"enabled":false,"applicability":"APPLICABLE","status":"Dormant"});
                    patch["provider_base"] = layer.clone();
                    patch["model_base"] = layer;
                }
                _ => {
                    patch.as_object_mut().unwrap().remove("provider_suffix");
                }
            }
            reseal_patch(&mut row, patch);
            assert!(decode_channel_snapshot(row).is_err(), "case {case}");
        }
    }

    #[test]
    fn snapshot_payload_must_be_bounded_canonical_and_closed_even_when_it_is_json() {
        let mut row = snapshot();
        row.patch_snapshot_payload =
            Some(format!(" {}", row.patch_snapshot_payload.as_ref().unwrap()));
        assert!(decode_channel_snapshot(row).is_err());
        let mut row = snapshot();
        row.patch_snapshot_payload = Some(format!(
            "{{\"extra\":\"{}\"}}",
            "x".repeat(PATCH_SNAPSHOT_MAX_BYTES)
        ));
        assert!(decode_channel_snapshot(row).is_err());
        let mut row = snapshot();
        row.actual_upstream_method = Some("custom42".into());
        assert_eq!(
            decode_channel_snapshot(row)
                .unwrap()
                .actual_upstream_method
                .as_deref(),
            Some("custom42")
        );
    }

    #[test]
    fn cursor_fingerprint_binds_both_the_channel_and_api_snapshot_filters() {
        use crate::request_record::{
            RequestRecordListFilters,
            query::{
                CursorCodecError, KeysetCursor, decode_cursor, encode_cursor, filters_fingerprint,
            },
        };
        let filters = RequestRecordListFilters {
            channel_type: Some(ChannelType::Openai),
            api_id: Some(ChannelApiId::ChatCompletions),
            ..Default::default()
        };
        let fingerprint = filters_fingerprint(&filters).unwrap();
        let cursor = KeysetCursor {
            received_at: 1000,
            record_id: 81,
        };
        let encoded = encode_cursor(cursor, &fingerprint).unwrap();
        assert_eq!(decode_cursor(&encoded, &fingerprint).unwrap(), cursor);
        for changed in [
            RequestRecordListFilters {
                channel_type: Some(ChannelType::OpenaiCompatible),
                ..filters.clone()
            },
            RequestRecordListFilters {
                api_id: Some(ChannelApiId::Responses),
                ..filters.clone()
            },
        ] {
            assert_eq!(
                decode_cursor(&encoded, &filters_fingerprint(&changed).unwrap()),
                Err(CursorCodecError::FilterMismatch)
            );
        }
    }
}
