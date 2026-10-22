mod memory_store;
mod redis_store;
mod service;
mod types;

pub use memory_store::MemoryCreditRuntimeStore;
pub use redis_store::RedisCreditRuntimeStore;
pub(crate) use service::run_supervised_credit_runtime_reconciliation_worker;
pub use service::{
    CREDIT_RUNTIME_RECONCILIATION_INTERVAL_SECONDS, CreditAdmissionError, CreditRuntimeLease,
    CreditRuntimeMutationError, CreditRuntimeReconciliationHealth,
    CreditRuntimeReconciliationResult, CreditRuntimeService, CreditRuntimeSnapshotSource,
    CreditRuntimeWalletMutation, run_credit_runtime_reconciliation_worker,
};
pub use types::{
    CREDIT_RUNTIME_KEY_TTL_MS, CREDIT_RUNTIME_KEY_TTL_SECONDS, CREDIT_RUNTIME_LEASE_TTL_MS,
    CREDIT_RUNTIME_MUTATION_TTL_MS, CREDIT_RUNTIME_NAMESPACE, CREDIT_RUNTIME_PAGE_LIMIT,
    CREDIT_RUNTIME_TRUST_WINDOW_MS, CreditRuntimeAdmissionOutcome, CreditRuntimeFacts,
    CreditRuntimeMutationOutcome, CreditRuntimeReplaceOutcome, CreditRuntimeRevision,
    CreditRuntimeSnapshot, CreditRuntimeStore, CreditRuntimeStoreError,
};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod store_tests;
