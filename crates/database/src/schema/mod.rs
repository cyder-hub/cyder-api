pub(crate) mod db_enum;

// Current30 is compiled for product and test builds alike.
pub(crate) mod postgres;
pub(crate) mod sqlite;

// Frozen historical16 DSL is used only by the explicit legacy fixture models.
#[cfg(any(test, feature = "test-support"))]
pub(crate) mod source_postgres;
#[cfg(any(test, feature = "test-support"))]
pub(crate) mod source_sqlite;

// Frozen Source28 files are read as historical fixture text, never compiled as product DSL.
