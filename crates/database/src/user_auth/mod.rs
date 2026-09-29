//! Candidate User-owned login persistence. The production cutover is task 10.

mod credential;
mod recovery;
mod session;
mod totp;

#[cfg(feature = "test-support")]
pub use credential::CreateFailurePoint;
pub use credential::{
    BootstrapAdminInput, BootstrappedAdmin, ChangedPasswordSession, CreateAuthenticatedUserInput,
    CreatedAuthenticatedUser, NewUserSession, UserAuthRepository, UserAuthRepositoryError,
    UserCredentialSummary,
};
#[cfg(feature = "test-support")]
pub use recovery::RecoveryFailurePoint;
pub use recovery::{UserRecoveryRepository, UserRecoveryRepositoryError};
pub use session::{
    AuthRequestContext, RefreshRotation, UserAuthSession, UserSessionRepository,
    UserSessionRepositoryError,
};
pub use totp::{
    CompleteTotpSetupInput, DisableTotpInput, NewRecoveryCode, UserTotpRecord,
    UserTotpRecoveryCode, UserTotpRepository, UserTotpRepositoryError,
};
