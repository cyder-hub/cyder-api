#![cfg(unix)]

#[path = "personal_http/identity.rs"]
mod identity;
#[path = "support/native_http.rs"]
mod native_http;
#[path = "support/process.rs"]
mod process;

#[path = "personal_http/statistics.rs"]
mod statistics;

#[path = "contracts/personal_console_contract.rs"]
mod personal_console_contract;

#[path = "contracts/personal_credit_contract.rs"]
mod personal_credit_contract;
