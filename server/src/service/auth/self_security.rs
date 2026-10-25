use super::{AuthService, PasswordAuthenticatedUser, UserSessionError};

impl AuthService {
    /// Repeat current credential admission after both password and the single-use
    /// recovery code have verified; the consuming transaction repeats epoch,
    /// enabled User, code ownership and TOTP-state checks under the User lock.
    pub(super) async fn revalidate_recovery_credential(
        &self,
        verified: &PasswordAuthenticatedUser,
    ) -> Result<(), UserSessionError> {
        let credential =
            cyder_database::user_auth::UserAuthRepository::load(&self.database, verified.user_id)
                .await
                .map_err(|_| UserSessionError::Unavailable)?;
        if !credential.can_authenticate()
            || credential.role() != verified.role
            || credential.credential_epoch() != verified.credential_epoch
        {
            return Err(UserSessionError::Invalid);
        }
        Ok(())
    }
}
