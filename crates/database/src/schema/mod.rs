pub(crate) mod db_enum;

// Production compiles only the registered User schema. Source fixtures compile
// only the frozen pre-User schema, keeping test dependency builds bounded.
#[cfg(not(any(test, feature = "test-support")))]
pub(crate) mod postgres;
#[cfg(any(test, feature = "test-support"))]
pub(crate) mod source_postgres;
#[cfg(any(test, feature = "test-support"))]
pub(crate) mod source_sqlite;
#[cfg(not(any(test, feature = "test-support")))]
pub(crate) mod sqlite;
