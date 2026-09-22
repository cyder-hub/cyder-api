//! Persistence owned by formal administrator model diagnostics.

mod context;
mod settings;

pub use context::{
    PreparedRequestDiagnosticContextV1, RequestDiagnosticContextRepository,
    RequestDiagnosticContextRepositoryError,
};
pub use settings::{
    DiagnosticSettings, DiagnosticSettingsRepository, DiagnosticSettingsRepositoryError,
};
