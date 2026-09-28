// Source records remain available only while exercising the frozen sixteen-step
// schema. Production Diesel models describe the registered User schema.
#[cfg(any(test, feature = "test-support"))]
include!("credit_source.rs");
#[cfg(not(any(test, feature = "test-support")))]
include!("credit_current.rs");
