//! Stable, database-independent contracts for Portable Config 1.0.
//!
//! The types in this module are deliberately not aliases for database rows or
//! manager DTOs.  They are the long-lived exchange contract.  Persistence and
//! current-domain adapters must translate to and from these types explicitly.

pub mod container;
pub mod preview;
pub mod v2;

pub use crate::payload::MAX_PORTABLE_RECEIPT_BYTES;
pub use container::{
    CONTAINER_VERSION, MAX_MANIFEST_COUNT, MAX_METADATA_BYTES, MAX_PACKAGE_BYTES,
    MAX_RESOURCE_BYTES, MODULE_COUNT, MODULE_ORDER, PortableModuleKind, canonical_json_bytes,
};
pub use preview::{
    ActivationState, ApplyOutcome, CompatibilityDisposition, CompatibilityDispositionKind,
    ConfigurationTargetEligibility, ImportKeyPlan, PortableConfigStatus, PreviewResponse,
    PreviewState, SafeDownstreamApiKeyPreview, SafeInsertSummary, SafeLastImport,
    SafeLogicalModelPreview, SafeModelRateCardBindingPreview, SafeModuleSummary,
    SafePatchVariantPreview, SafePhysicalModelPreview, SafePreviewDetails,
    SafePricingAdjustmentPreview, SafeProviderCredentialPreview, SafeProviderPreview,
    SafeRateCardPreview, SafeRateVersionPreview, SafeSourcePreview,
};
pub use v2::*;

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
