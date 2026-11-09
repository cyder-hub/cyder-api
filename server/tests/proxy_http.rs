#![cfg(unix)]

#[path = "support/native_http.rs"]
mod native_http;
#[path = "support/process.rs"]
mod process;
#[path = "proxy_http/source_directory.rs"]
mod source_directory;

#[path = "proxy_http/evidence.rs"]
mod evidence;

#[path = "contracts/proxy_sensitive_contract.rs"]
mod proxy_sensitive_contract;
