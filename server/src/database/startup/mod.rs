mod connection;
mod secrets;

#[cfg(test)]
mod tests;

pub(crate) use connection::StartupDatabaseBackend;
pub use connection::StartupDatabaseConnection;
pub(crate) use secrets::{
    DownstreamSecretRotation, ManagerTotpSecretRotation, ProviderSecretRotation,
    StartupSecretTransactionError, StoredManagerTotpSecret, with_startup_secret_transaction,
};
