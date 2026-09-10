//! Portable Config 1.0 application boundary.
//!
//! The codec is intentionally kept below the admin service boundary.  It has
//! no database or HTTP knowledge, which lets Inspect remain a cheap,
//! decrypt-free operation and lets Preview/Apply share exactly the same outer
//! parser.

mod apply;
mod apply_plan;
pub mod codec;
pub mod crypto;
mod export;
pub mod planner;
mod preview;
#[cfg(test)]
mod recovery_tests;

pub use apply::{
    PortableConfigApplyExpected, PortableConfigApplyResponse, PortableConfigApplyService,
    PortableConfigApplyServiceError,
};
pub use codec::{
    MAGIC, PortableConfigAeadMetadata, PortableConfigKdfMetadata, PortableConfigMetadata,
    PortableConfigModuleMetadata, PortableConfigOuter, UntrustedMetadata,
    encode_metadata_for_manifest, encode_metadata_for_v2_manifest, inspect_outer, parse_outer,
};
pub use crypto::{
    CryptoError, PortableConfigCrypto, PortableConfigDecoded, PortableConfigManifest,
    decrypt_manifest, encrypt_manifest, normalize_passphrase,
};
pub use export::{PortableConfigExport, PortableConfigExportError, PortableConfigExportService};
pub use planner::{
    PortableConfigDeepParseError, PortableConfigPlan, PortableConfigPlanFingerprintInput,
    PortableConfigPlanner, PortableConfigPlannerError, PortableConfigSafeProjection,
    plan_fingerprint,
};
pub use preview::{
    PortableConfigPreviewError, PortableConfigPreviewService, PortableConfigTargetNonEmptySummary,
};
