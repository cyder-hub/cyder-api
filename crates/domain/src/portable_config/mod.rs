//! Stable, database-independent contracts for Portable Config 1.0.
//!
//! The types in this module are deliberately not aliases for database rows or
//! manager DTOs.  They are the long-lived exchange contract.  Persistence and
//! current-domain adapters must translate to and from these types explicitly.

pub mod compatibility;
pub mod preview;
pub mod v1;
pub mod v2;

pub use crate::payload::MAX_PORTABLE_RECEIPT_BYTES;
pub use compatibility::{
    CompatibilityDisposition, CompatibilityDispositionKind, CurrentVersionTranslation,
    CurrentVersionTranslator,
};
pub use preview::{
    ActivationState, ApplyOutcome, ConfigurationTargetEligibility, ImportKeyPlan,
    PortableConfigStatus, PreviewResponse, PreviewState, SafeDownstreamApiKeyPreview,
    SafeInsertSummary, SafeLastImport, SafeLogicalModelPreview, SafeModelRateCardBindingPreview,
    SafeModuleSummary, SafePatchVariantPreview, SafePhysicalModelPreview, SafePreviewDetails,
    SafePricingAdjustmentPreview, SafeProviderCredentialPreview, SafeProviderPreview,
    SafeRateCardPreview, SafeRateVersionPreview, SafeSourcePreview,
};
pub use v1::{
    CONTAINER_VERSION, MAX_MANIFEST_COUNT, MAX_METADATA_BYTES, MAX_PACKAGE_BYTES,
    MAX_RESOURCE_BYTES, RESOURCE_SCHEMA_VERSION, V1Manifest, V1ManifestModules, V1ModuleKind,
    V1Secret, V1SecretCredential, V1VerifierCredential, canonical_json_bytes, validate_manifest,
};
pub use v2::*;

/// The exact number and order of modules is part of the V1 wire contract.
pub const MODULE_COUNT: usize = 6;

/// The fixed module order used by both metadata and the encrypted manifest.
pub const MODULE_ORDER: [V1ModuleKind; MODULE_COUNT] = [
    V1ModuleKind::ProviderConnectivity,
    V1ModuleKind::PhysicalModel,
    V1ModuleKind::LogicalModel,
    V1ModuleKind::RequestPatch,
    V1ModuleKind::CostConfiguration,
    V1ModuleKind::DownstreamApiKey,
];

/// Export/import errors that are safe to expose at the domain boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PortableConfigContractError {
    #[error("portable config manifest is invalid")]
    ManifestInvalid,
    #[error("portable config dependency graph is invalid")]
    DependencyInvalid,
    #[error("portable config domain values are invalid")]
    DomainInvalid,
    #[error("portable config semantic mapping is unsupported")]
    SemanticUnsupported,
}
