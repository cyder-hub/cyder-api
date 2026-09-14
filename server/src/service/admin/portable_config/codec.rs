use std::{convert::TryFrom, fmt::Write as _};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use cyder_domain::portable_config::{
    CONTAINER_VERSION, MAX_MANIFEST_COUNT, MAX_METADATA_BYTES, MAX_PACKAGE_BYTES,
    MAX_RESOURCE_BYTES, MODULE_ORDER, PortableModuleKind, canonical_json_bytes,
    v2::{
        MODULE_SCHEMA_VERSION, RESOURCE_SCHEMA_VERSION as V2_RESOURCE_SCHEMA_VERSION, V2Manifest,
        ValidatedV2Manifest,
    },
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

pub const MAGIC: &[u8; 8] = b"CYDERPC1";
const DIGEST_LEN: usize = 32;
const AEAD_TAG_LEN: usize = 16;
const MIN_OUTER_LEN: usize = MAGIC.len() + 4 + AEAD_TAG_LEN + DIGEST_LEN;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableConfigKdfMetadata {
    pub algorithm: String,
    pub version: u32,
    pub memory_kib: u32,
    pub iterations: u32,
    pub parallelism: u32,
    pub output_len: u32,
    pub salt_b64url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableConfigAeadMetadata {
    pub algorithm: String,
    pub nonce_b64url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "module", rename_all = "SCREAMING_SNAKE_CASE")]
#[serde(deny_unknown_fields)]
pub enum PortableConfigModuleMetadata {
    ProviderConnectivity {
        schema_version: u16,
        providers: u64,
        sources: u64,
        provider_credentials: u64,
    },
    PhysicalModel {
        schema_version: u16,
        physical_models: u64,
        source_bindings: u64,
    },
    LogicalModel {
        schema_version: u16,
        logical_models: u64,
    },
    RequestPatch {
        schema_version: u16,
        patch_variants: u64,
        patch_rules: u64,
    },
    CostConfiguration {
        schema_version: u16,
        rate_cards: u64,
        rate_versions: u64,
        price_bands: u64,
        price_items: u64,
        time_windows: u64,
        model_rate_card_bindings: u64,
        pricing_adjustments: u64,
    },
    DownstreamApiKey {
        schema_version: u16,
        api_keys: u64,
    },
}

impl PortableConfigModuleMetadata {
    pub fn kind(&self) -> PortableModuleKind {
        match self {
            Self::ProviderConnectivity { .. } => PortableModuleKind::ProviderConnectivity,
            Self::PhysicalModel { .. } => PortableModuleKind::PhysicalModel,
            Self::LogicalModel { .. } => PortableModuleKind::LogicalModel,
            Self::RequestPatch { .. } => PortableModuleKind::RequestPatch,
            Self::CostConfiguration { .. } => PortableModuleKind::CostConfiguration,
            Self::DownstreamApiKey { .. } => PortableModuleKind::DownstreamApiKey,
        }
    }

    pub fn schema_version(&self) -> u16 {
        match self {
            Self::ProviderConnectivity { schema_version, .. }
            | Self::PhysicalModel { schema_version, .. }
            | Self::LogicalModel { schema_version, .. }
            | Self::RequestPatch { schema_version, .. }
            | Self::CostConfiguration { schema_version, .. }
            | Self::DownstreamApiKey { schema_version, .. } => *schema_version,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableConfigMetadata {
    pub container_version: u16,
    pub resource_schema_version: u16,
    pub exported_at: i64,
    pub modules: Vec<PortableConfigModuleMetadata>,
    pub kdf: PortableConfigKdfMetadata,
    pub aead: PortableConfigAeadMetadata,
    pub ciphertext_len: u64,
}

#[derive(Deserialize)]
struct PortableConfigVersionProbe {
    container_version: u16,
    resource_schema_version: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigOuter<'a> {
    pub metadata: PortableConfigMetadata,
    pub metadata_bytes: &'a [u8],
    pub ciphertext: &'a [u8],
    pub transport_digest: [u8; DIGEST_LEN],
    pub package_bytes: &'a [u8],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UntrustedMetadata {
    pub structure: String,
    pub container_version: u16,
    pub resource_schema_version: u16,
    pub exported_at: i64,
    pub modules: Vec<PortableConfigModuleMetadata>,
    pub file_size: u64,
    pub ciphertext_len: u64,
    pub package_digest: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CodecError {
    #[error("portable config package is too large")]
    TooLarge,
    #[error("portable config magic is invalid")]
    InvalidMagic,
    #[error("portable config metadata is invalid")]
    InvalidMetadata,
    #[error("portable config version is unsupported")]
    UnsupportedVersion,
    #[error("portable config crypto parameters are unsupported")]
    UnsupportedCryptoParameters,
    #[error("portable config length is invalid")]
    InvalidLength,
    #[error("portable config transport digest does not match")]
    DigestMismatch,
    #[error("portable config manifest is invalid")]
    ManifestInvalid,
}

pub fn parse_outer(bytes: &[u8]) -> Result<PortableConfigOuter<'_>, CodecError> {
    if bytes.len() > MAX_PACKAGE_BYTES {
        return Err(CodecError::TooLarge);
    }
    if bytes.len() < MIN_OUTER_LEN {
        return Err(CodecError::InvalidLength);
    }
    if bytes.get(..MAGIC.len()) != Some(MAGIC.as_slice()) {
        return Err(CodecError::InvalidMagic);
    }

    let metadata_len = u32::from_be_bytes(
        bytes
            .get(MAGIC.len()..MAGIC.len() + 4)
            .ok_or(CodecError::InvalidLength)?
            .try_into()
            .map_err(|_| CodecError::InvalidLength)?,
    );
    let metadata_len = usize::try_from(metadata_len).map_err(|_| CodecError::InvalidLength)?;
    if metadata_len == 0 || metadata_len > MAX_METADATA_BYTES {
        return Err(if metadata_len > MAX_METADATA_BYTES {
            CodecError::TooLarge
        } else {
            CodecError::InvalidMetadata
        });
    }
    let metadata_start = MAGIC.len() + 4;
    let metadata_end = metadata_start
        .checked_add(metadata_len)
        .ok_or(CodecError::InvalidLength)?;
    let metadata_bytes = bytes
        .get(metadata_start..metadata_end)
        .ok_or(CodecError::InvalidLength)?;
    let version: PortableConfigVersionProbe =
        serde_json::from_slice(metadata_bytes).map_err(|_| CodecError::InvalidMetadata)?;
    if version.container_version != CONTAINER_VERSION
        || version.resource_schema_version != V2_RESOURCE_SCHEMA_VERSION
    {
        return Err(CodecError::UnsupportedVersion);
    }
    let metadata: PortableConfigMetadata =
        serde_json::from_slice(metadata_bytes).map_err(|_| CodecError::InvalidMetadata)?;
    let canonical_metadata =
        canonical_json_bytes(&metadata).map_err(|_| CodecError::InvalidMetadata)?;
    if canonical_metadata.as_slice() != metadata_bytes {
        return Err(CodecError::InvalidMetadata);
    }
    validate_metadata(&metadata)?;

    let ciphertext_len =
        usize::try_from(metadata.ciphertext_len).map_err(|_| CodecError::InvalidLength)?;
    if ciphertext_len < AEAD_TAG_LEN {
        return Err(CodecError::InvalidLength);
    }
    if ciphertext_len - AEAD_TAG_LEN > MAX_RESOURCE_BYTES {
        return Err(CodecError::TooLarge);
    }
    let ciphertext_end = metadata_end
        .checked_add(ciphertext_len)
        .ok_or(CodecError::InvalidLength)?;
    let digest_start = ciphertext_end;
    let expected_total = digest_start
        .checked_add(DIGEST_LEN)
        .ok_or(CodecError::InvalidLength)?;
    if expected_total != bytes.len() {
        return Err(CodecError::InvalidLength);
    }
    let expected_digest: [u8; DIGEST_LEN] = bytes[digest_start..]
        .try_into()
        .map_err(|_| CodecError::InvalidLength)?;
    let actual_digest: [u8; DIGEST_LEN] = Sha256::digest(&bytes[..digest_start]).into();
    if actual_digest.ct_eq(&expected_digest).unwrap_u8() != 1 {
        return Err(CodecError::DigestMismatch);
    }

    Ok(PortableConfigOuter {
        metadata,
        metadata_bytes,
        ciphertext: &bytes[metadata_end..ciphertext_end],
        transport_digest: expected_digest,
        package_bytes: bytes,
    })
}

pub fn inspect_outer(bytes: &[u8]) -> Result<UntrustedMetadata, CodecError> {
    let outer = parse_outer(bytes)?;
    Ok(UntrustedMetadata {
        structure: "UNTRUSTED_METADATA".to_string(),
        container_version: outer.metadata.container_version,
        resource_schema_version: outer.metadata.resource_schema_version,
        exported_at: outer.metadata.exported_at,
        modules: outer.metadata.modules.clone(),
        file_size: u64::try_from(bytes.len()).map_err(|_| CodecError::InvalidLength)?,
        ciphertext_len: outer.metadata.ciphertext_len,
        package_digest: format_package_digest(bytes),
    })
}

pub fn encode_metadata_for_v2_manifest(
    manifest: &V2Manifest,
    salt: &[u8; 16],
    nonce: &[u8; 24],
    ciphertext_len: usize,
) -> Result<Vec<u8>, CodecError> {
    ValidatedV2Manifest::try_new(manifest.clone()).map_err(|_| CodecError::ManifestInvalid)?;
    let metadata = PortableConfigMetadata {
        container_version: CONTAINER_VERSION,
        resource_schema_version: V2_RESOURCE_SCHEMA_VERSION,
        exported_at: manifest.exported_at,
        modules: module_metadata_v2(manifest)?,
        kdf: PortableConfigKdfMetadata {
            algorithm: "ARGON2ID".to_string(),
            version: 19,
            memory_kib: 65_536,
            iterations: 3,
            parallelism: 4,
            output_len: 32,
            salt_b64url: URL_SAFE_NO_PAD.encode(salt),
        },
        aead: PortableConfigAeadMetadata {
            algorithm: "XCHACHA20_POLY1305".to_string(),
            nonce_b64url: URL_SAFE_NO_PAD.encode(nonce),
        },
        ciphertext_len: u64::try_from(ciphertext_len).map_err(|_| CodecError::InvalidLength)?,
    };
    let bytes = canonical_json_bytes(&metadata).map_err(|_| CodecError::InvalidMetadata)?;
    if bytes.len() > MAX_METADATA_BYTES {
        Err(CodecError::TooLarge)
    } else {
        Ok(bytes)
    }
}

pub fn format_package_digest(bytes: &[u8]) -> String {
    let Some(digest) = bytes.get(bytes.len().saturating_sub(DIGEST_LEN)..) else {
        return String::new();
    };
    let mut formatted = String::with_capacity(DIGEST_LEN * 2);
    for byte in digest {
        let _ = write!(formatted, "{byte:02x}");
    }
    formatted
}

pub fn validate_metadata(metadata: &PortableConfigMetadata) -> Result<(), CodecError> {
    if metadata.container_version != CONTAINER_VERSION
        || metadata.resource_schema_version != V2_RESOURCE_SCHEMA_VERSION
    {
        return Err(CodecError::UnsupportedVersion);
    }
    if metadata.exported_at < 0
        || chrono::DateTime::<chrono::Utc>::from_timestamp_millis(metadata.exported_at).is_none()
    {
        return Err(CodecError::InvalidMetadata);
    }
    if metadata.modules.len() != MODULE_ORDER.len() {
        return Err(CodecError::InvalidMetadata);
    }
    for (expected, actual) in MODULE_ORDER.iter().zip(&metadata.modules) {
        if actual.kind() != *expected {
            return Err(CodecError::InvalidMetadata);
        }
        if actual.schema_version() != MODULE_SCHEMA_VERSION {
            return Err(CodecError::UnsupportedVersion);
        }
        validate_module_counts(actual)?;
    }
    if metadata.kdf.algorithm != "ARGON2ID"
        || metadata.kdf.version != 19
        || metadata.kdf.memory_kib != 65_536
        || metadata.kdf.iterations != 3
        || metadata.kdf.parallelism != 4
        || metadata.kdf.output_len != 32
        || decode_exact(&metadata.kdf.salt_b64url, 16).is_err()
    {
        return Err(CodecError::UnsupportedCryptoParameters);
    }
    if metadata.aead.algorithm != "XCHACHA20_POLY1305"
        || decode_exact(&metadata.aead.nonce_b64url, 24).is_err()
    {
        return Err(CodecError::UnsupportedCryptoParameters);
    }
    Ok(())
}

fn decode_exact(value: &str, len: usize) -> Result<Vec<u8>, CodecError> {
    let decoded = URL_SAFE_NO_PAD
        .decode(value)
        .map_err(|_| CodecError::UnsupportedCryptoParameters)?;
    if decoded.len() == len {
        Ok(decoded)
    } else {
        Err(CodecError::UnsupportedCryptoParameters)
    }
}

fn validate_module_counts(module: &PortableConfigModuleMetadata) -> Result<(), CodecError> {
    let values: Vec<u64> = match module {
        PortableConfigModuleMetadata::ProviderConnectivity {
            providers,
            sources,
            provider_credentials,
            ..
        } => vec![*providers, *sources, *provider_credentials],
        PortableConfigModuleMetadata::PhysicalModel {
            physical_models,
            source_bindings,
            ..
        } => vec![*physical_models, *source_bindings],
        PortableConfigModuleMetadata::LogicalModel { logical_models, .. } => vec![*logical_models],
        PortableConfigModuleMetadata::RequestPatch {
            patch_variants,
            patch_rules,
            ..
        } => vec![*patch_variants, *patch_rules],
        PortableConfigModuleMetadata::CostConfiguration {
            rate_cards,
            rate_versions,
            price_bands,
            price_items,
            time_windows,
            model_rate_card_bindings,
            pricing_adjustments,
            ..
        } => vec![
            *rate_cards,
            *rate_versions,
            *price_bands,
            *price_items,
            *time_windows,
            *model_rate_card_bindings,
            *pricing_adjustments,
        ],
        PortableConfigModuleMetadata::DownstreamApiKey { api_keys, .. } => vec![*api_keys],
    };
    if values
        .iter()
        .any(|value| *value > MAX_MANIFEST_COUNT as u64)
    {
        Err(CodecError::InvalidMetadata)
    } else {
        Ok(())
    }
}

pub(crate) fn validate_metadata_against_v2_manifest(
    metadata: &PortableConfigMetadata,
    manifest: &V2Manifest,
) -> Result<(), CodecError> {
    let expected_modules = module_metadata_v2(manifest)?;
    if metadata.container_version != manifest.container_version
        || metadata.resource_schema_version != manifest.resource_schema_version
        || metadata.exported_at != manifest.exported_at
        || metadata.modules != expected_modules
    {
        return Err(CodecError::ManifestInvalid);
    }
    Ok(())
}

fn module_metadata_v2(
    manifest: &V2Manifest,
) -> Result<Vec<PortableConfigModuleMetadata>, CodecError> {
    let providers = &manifest.modules.provider_connectivity.providers;
    let physical_models = &manifest.modules.physical_model.physical_models;
    let logical_models = &manifest.modules.logical_model.logical_models;
    let patch_variants = &manifest.modules.request_patch.variants;
    let rate_cards = &manifest.modules.cost_configuration.rate_cards;
    let adjustments = &manifest.modules.cost_configuration.pricing_adjustments;
    let api_keys = &manifest.modules.downstream_api_key.api_keys;
    let sources = providers.iter().try_fold(0_u64, |count, provider| {
        checked_add_len(count, provider.sources.len())
    })?;
    let credentials = providers.iter().try_fold(0_u64, |count, provider| {
        checked_add_len(count, provider.credentials.len())
    })?;
    let bindings = physical_models.iter().try_fold(0_u64, |count, model| {
        checked_add_len(count, model.source_bindings.len())
    })?;
    let model_rate_card_bindings = physical_models
        .iter()
        .filter(|model| model.current_rate_card_ref.is_some())
        .count();
    let patch_rules = patch_variants.iter().try_fold(0_u64, |count, variant| {
        checked_add_len(count, variant.rules.len())
    })?;
    let mut rate_versions = 0_u64;
    let mut price_bands = 0_u64;
    let mut price_items = 0_u64;
    let mut time_windows = 0_u64;
    for card in rate_cards {
        rate_versions = checked_add_len(rate_versions, card.versions.len())?;
        for version in &card.versions {
            let profiles =
                version
                    .pricing
                    .standard
                    .iter()
                    .chain(version.pricing.scheduled.iter().flat_map(|scheduled| {
                        [&scheduled.default_profile, &scheduled.alternate_profile]
                    }));
            for profile in profiles {
                price_bands = checked_add_len(price_bands, 1 + profile.tiers.len())?;
                price_items = checked_add_len(price_items, profile.base.items.len())?;
                for tier in &profile.tiers {
                    price_items = checked_add_len(price_items, tier.items.len())?;
                }
            }
            if let Some(scheduled) = &version.pricing.scheduled {
                time_windows = checked_add_len(time_windows, scheduled.windows.len())?;
            }
        }
    }
    Ok(vec![
        PortableConfigModuleMetadata::ProviderConnectivity {
            schema_version: MODULE_SCHEMA_VERSION,
            providers: u64::try_from(providers.len()).map_err(|_| CodecError::InvalidLength)?,
            sources,
            provider_credentials: credentials,
        },
        PortableConfigModuleMetadata::PhysicalModel {
            schema_version: MODULE_SCHEMA_VERSION,
            physical_models: u64::try_from(physical_models.len())
                .map_err(|_| CodecError::InvalidLength)?,
            source_bindings: bindings,
        },
        PortableConfigModuleMetadata::LogicalModel {
            schema_version: MODULE_SCHEMA_VERSION,
            logical_models: u64::try_from(logical_models.len())
                .map_err(|_| CodecError::InvalidLength)?,
        },
        PortableConfigModuleMetadata::RequestPatch {
            schema_version: MODULE_SCHEMA_VERSION,
            patch_variants: u64::try_from(patch_variants.len())
                .map_err(|_| CodecError::InvalidLength)?,
            patch_rules,
        },
        PortableConfigModuleMetadata::CostConfiguration {
            schema_version: MODULE_SCHEMA_VERSION,
            rate_cards: u64::try_from(rate_cards.len()).map_err(|_| CodecError::InvalidLength)?,
            rate_versions,
            price_bands,
            price_items,
            time_windows,
            model_rate_card_bindings: u64::try_from(model_rate_card_bindings)
                .map_err(|_| CodecError::InvalidLength)?,
            pricing_adjustments: u64::try_from(adjustments.len())
                .map_err(|_| CodecError::InvalidLength)?,
        },
        PortableConfigModuleMetadata::DownstreamApiKey {
            schema_version: MODULE_SCHEMA_VERSION,
            api_keys: u64::try_from(api_keys.len()).map_err(|_| CodecError::InvalidLength)?,
        },
    ])
}

fn checked_add_len(current: u64, value: usize) -> Result<u64, CodecError> {
    current
        .checked_add(u64::try_from(value).map_err(|_| CodecError::InvalidLength)?)
        .ok_or(CodecError::InvalidLength)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn golden_v2_package() -> Vec<u8> {
        let encoded = include_str!("fixtures/r9_9_v2_package.hex").trim();
        encoded
            .as_bytes()
            .chunks_exact(2)
            .map(|pair| {
                u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16)
                    .expect("golden package must be valid lowercase hex")
            })
            .collect()
    }

    #[test]
    fn golden_outer_parser_checks_fixed_module_order_and_transport_digest() {
        let package = golden_v2_package();
        let outer = parse_outer(&package).unwrap();
        assert_eq!(outer.metadata.modules.len(), MODULE_ORDER.len());
        assert_eq!(
            outer
                .metadata
                .modules
                .iter()
                .map(PortableConfigModuleMetadata::kind)
                .collect::<Vec<_>>(),
            MODULE_ORDER
        );
        assert_eq!(
            format_package_digest(&package),
            hex_digest(&outer.transport_digest)
        );
        let inspected = inspect_outer(&package).unwrap();
        assert_eq!(
            inspected.package_digest,
            hex_digest(&outer.transport_digest)
        );
    }

    #[test]
    fn r99_portable_recovery_metadata_rejects_unknown_versions_fields_and_parameters() {
        let package = golden_v2_package();
        let outer = parse_outer(&package).unwrap();
        let mut value: serde_json::Value = serde_json::from_slice(outer.metadata_bytes).unwrap();
        value
            .as_object_mut()
            .unwrap()
            .insert("future_field".to_string(), serde_json::Value::Null);
        assert!(serde_json::from_value::<PortableConfigMetadata>(value).is_err());

        let mut invalid = outer.metadata.clone();
        invalid.kdf.iterations = 4;
        assert_eq!(
            validate_metadata(&invalid),
            Err(CodecError::UnsupportedCryptoParameters)
        );
        invalid = outer.metadata.clone();
        invalid.modules.swap(0, 1);
        assert_eq!(
            validate_metadata(&invalid),
            Err(CodecError::InvalidMetadata)
        );
        invalid = outer.metadata.clone();
        invalid.container_version = 2;
        assert_eq!(
            validate_metadata(&invalid),
            Err(CodecError::UnsupportedVersion)
        );
        let encoded = canonical_json_bytes(&invalid).unwrap();
        assert_eq!(
            rebuild_package(&package, &encoded),
            Err(CodecError::UnsupportedVersion)
        );
        invalid = outer.metadata.clone();
        invalid.resource_schema_version = 3;
        assert_eq!(
            validate_metadata(&invalid),
            Err(CodecError::UnsupportedVersion)
        );
        let encoded = canonical_json_bytes(&invalid).unwrap();
        assert_eq!(
            rebuild_package(&package, &encoded),
            Err(CodecError::UnsupportedVersion)
        );
        invalid = outer.metadata.clone();
        invalid.exported_at = i64::MAX;
        assert_eq!(
            validate_metadata(&invalid),
            Err(CodecError::InvalidMetadata)
        );
    }

    #[test]
    fn parser_rejects_duplicate_and_noncanonical_metadata_json() {
        let package = golden_v2_package();
        let outer = parse_outer(&package).unwrap();
        let duplicate_field = b"\"container_version\":1,";
        let position = outer
            .metadata_bytes
            .windows(duplicate_field.len())
            .position(|window| window == b"\"container_version\":1,")
            .expect("golden metadata should contain container_version");
        let mut duplicate = outer.metadata_bytes.to_vec();
        duplicate.splice(position..position, duplicate_field.iter().copied());
        assert_eq!(
            rebuild_package(&package, &duplicate),
            Err(CodecError::InvalidMetadata)
        );

        let mut noncanonical = outer.metadata_bytes.to_vec();
        noncanonical.insert(0, b' ');
        assert_eq!(
            rebuild_package(&package, &noncanonical),
            Err(CodecError::InvalidMetadata)
        );
    }

    #[test]
    fn metadata_counts_must_match_the_decrypted_manifest() {
        let package = golden_v2_package();
        let outer = parse_outer(&package).unwrap();
        let manifest: V2Manifest = serde_json::from_slice(include_bytes!(
            "../../../../../crates/domain/src/portable_config/v2/fixtures/r9_9_v2_manifest.json"
        ))
        .unwrap();
        let mut metadata = outer.metadata;
        if let PortableConfigModuleMetadata::ProviderConnectivity { providers, .. } =
            &mut metadata.modules[0]
        {
            *providers += 1;
        } else {
            panic!("first metadata module must be provider connectivity");
        }
        assert_eq!(
            validate_metadata_against_v2_manifest(&metadata, &manifest),
            Err(CodecError::ManifestInvalid)
        );
    }

    #[test]
    fn resource_v1_package_is_rejected_by_the_version_probe() {
        let encoded = include_str!("fixtures/r9_4_v1_package.hex").trim();
        let package = encoded
            .as_bytes()
            .chunks_exact(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(parse_outer(&package), Err(CodecError::UnsupportedVersion));
        assert_eq!(inspect_outer(&package), Err(CodecError::UnsupportedVersion));
    }

    #[test]
    fn parser_checks_size_before_allocating_or_interpreting_untrusted_bytes() {
        let too_large = vec![0_u8; MAX_PACKAGE_BYTES + 1];
        assert_eq!(parse_outer(&too_large), Err(CodecError::TooLarge));
        assert_eq!(parse_outer(&[]), Err(CodecError::InvalidLength));
        assert_eq!(parse_outer(b"CYDERPC0"), Err(CodecError::InvalidLength));
    }

    #[test]
    fn r97_parser_rejects_length_count_and_crypto_parameter_boundaries() {
        let package = golden_v2_package();
        for (metadata_len, expected) in [
            (0_u32, CodecError::InvalidMetadata),
            (
                u32::try_from(MAX_METADATA_BYTES + 1).unwrap(),
                CodecError::TooLarge,
            ),
            (u32::MAX, CodecError::TooLarge),
        ] {
            let mut malformed = package.clone();
            malformed[MAGIC.len()..MAGIC.len() + 4].copy_from_slice(&metadata_len.to_be_bytes());
            assert_eq!(parse_outer(&malformed), Err(expected));
        }

        let outer = parse_outer(&package).unwrap();
        let mut invalid_length = outer.metadata.clone();
        invalid_length.ciphertext_len = u64::MAX;
        assert_eq!(
            rebuild_package(&package, &canonical_json_bytes(&invalid_length).unwrap()),
            Err(CodecError::TooLarge)
        );

        let mut invalid_count = outer.metadata.clone();
        let PortableConfigModuleMetadata::ProviderConnectivity { providers, .. } =
            &mut invalid_count.modules[0]
        else {
            panic!("first metadata module must be provider connectivity");
        };
        *providers = u64::MAX;
        assert_eq!(
            validate_metadata(&invalid_count),
            Err(CodecError::InvalidMetadata)
        );

        let invalid_crypto = [
            {
                let mut value = outer.metadata.clone();
                value.kdf.algorithm = "ARGON2I".to_string();
                value
            },
            {
                let mut value = outer.metadata.clone();
                value.kdf.version = 20;
                value
            },
            {
                let mut value = outer.metadata.clone();
                value.kdf.memory_kib = 65_535;
                value
            },
            {
                let mut value = outer.metadata.clone();
                value.kdf.iterations = 4;
                value
            },
            {
                let mut value = outer.metadata.clone();
                value.kdf.parallelism = 3;
                value
            },
            {
                let mut value = outer.metadata.clone();
                value.kdf.output_len = 31;
                value
            },
            {
                let mut value = outer.metadata.clone();
                value.kdf.salt_b64url = "AA".to_string();
                value
            },
            {
                let mut value = outer.metadata.clone();
                value.aead.algorithm = "AES_256_GCM".to_string();
                value
            },
            {
                let mut value = outer.metadata.clone();
                value.aead.nonce_b64url = "AA".to_string();
                value
            },
        ];
        for invalid in invalid_crypto {
            assert_eq!(
                validate_metadata(&invalid),
                Err(CodecError::UnsupportedCryptoParameters)
            );
        }
    }

    fn rebuild_package(original: &[u8], metadata: &[u8]) -> Result<(), CodecError> {
        let outer = parse_outer(original)?;
        let metadata_len = u32::try_from(metadata.len()).map_err(|_| CodecError::InvalidLength)?;
        let mut package = Vec::with_capacity(
            MAGIC.len() + 4 + metadata.len() + outer.ciphertext.len() + DIGEST_LEN,
        );
        package.extend_from_slice(MAGIC);
        package.extend_from_slice(&metadata_len.to_be_bytes());
        package.extend_from_slice(metadata);
        package.extend_from_slice(outer.ciphertext);
        package.extend_from_slice(&Sha256::digest(&package));
        parse_outer(&package).map(|_| ())
    }

    fn hex_digest(digest: &[u8; DIGEST_LEN]) -> String {
        digest.iter().map(|byte| format!("{byte:02x}")).collect()
    }
}
