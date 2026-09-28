//! Candidate User runtime owner. The existing Key governance path remains
//! active until the coordinated cutover replaces its call sites.

mod lease_guard;
mod memory_store;
mod redis_store;
mod service;
mod types;

pub use lease_guard::UserRequestLeaseGuard;
pub use memory_store::MemoryUserRuntimeStore;
pub use redis_store::RedisUserRuntimeStore;
pub use service::{UserGovernanceService, UserPolicyUpdateError};
pub use types::{UserRuntimePolicy, UserRuntimeSnapshot};

#[cfg(test)]
mod contract_tests;
#[cfg(test)]
mod redis_contract_tests;
#[cfg(test)]
mod service_contract_tests;
