#![cfg(unix)]

#[path = "management_http/auth.rs"]
mod auth;
#[path = "management_http/boundary.rs"]
mod boundary;
#[path = "support/native_http.rs"]
mod native_http;
#[path = "support/process.rs"]
mod process;
#[path = "management_http/provider.rs"]
mod provider;
#[path = "management_http/totp.rs"]
mod totp;

#[path = "management_http/patch.rs"]
mod patch;

#[path = "management_http/operation_audit.rs"]
mod operation_audit;

#[path = "management_http/statistics.rs"]
mod statistics;

#[path = "management_http/observability.rs"]
mod observability;

#[cfg(feature = "test-support")]
#[path = "management_http/browser_fixture.rs"]
mod browser_fixture;

#[path = "contracts/management_accounts_contract.rs"]
mod management_accounts_contract;

#[path = "contracts/management_totp_contract.rs"]
mod management_totp_contract;

#[path = "contracts/management_audit_actor_contract.rs"]
mod management_audit_actor_contract;

#[path = "contracts/management_audit_identity_contract.rs"]
mod management_audit_identity_contract;

#[path = "contracts/management_audit_configuration_contract.rs"]
mod management_audit_configuration_contract;

#[path = "contracts/management_audit_batch_contract.rs"]
mod management_audit_batch_contract;

#[path = "contracts/management_audit_read_contract.rs"]
mod management_audit_read_contract;

#[path = "contracts/management_diagnostics_contract.rs"]
mod management_diagnostics_contract;

#[path = "contracts/management_saved_artifact_contract.rs"]
mod management_saved_artifact_contract;

#[path = "contracts/management_audit_failure_contract.rs"]
mod management_audit_failure_contract;

#[path = "contracts/management_statistics_contract.rs"]
mod management_statistics_contract;

#[path = "contracts/management_formal_evidence_contract.rs"]
mod management_formal_evidence_contract;

#[path = "contracts/operation_audit/mod.rs"]
mod operation_audit_fixture;
