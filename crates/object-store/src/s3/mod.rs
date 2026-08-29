mod error;
#[cfg(test)]
mod minio_conformance;
mod startup;
mod store;

pub(crate) use store::{S3ObjectReader, S3StoreBackend};
