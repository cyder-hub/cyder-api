//! Persistent consumer selection; historical contexts are test fixtures only.

#[cfg(any(test, feature = "test-support"))]
mod context;
mod settings;

#[cfg(any(test, feature = "test-support"))]
pub use context::{
    PreparedRequestDiagnosticContextV1, RequestDiagnosticContextRepository,
    RequestDiagnosticContextRepositoryError,
};
pub use settings::{
    DiagnosticSettings, DiagnosticSettingsRepository, DiagnosticSettingsRepositoryError,
};
