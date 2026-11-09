//! One independent insert after the business result. No caller connection,
//! authorization, execution stage, retry or business transaction is accepted.
use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute},
};
use cyder_domain::operation_audit::records::OperationRecord;
use diesel::sql_types::{BigInt, Nullable, Text};
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum OperationRecordWriteError {
    #[error("operation record serialization failed")]
    Serialization,
    #[error("operation record storage failed")]
    Storage,
}
impl OperationRecordWriteError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Serialization => "SERIALIZATION",
            Self::Storage => "STORAGE",
        }
    }
}
impl From<PersistenceError> for OperationRecordWriteError {
    fn from(_: PersistenceError) -> Self {
        Self::Storage
    }
}

pub struct OperationRecordRepository;
impl OperationRecordRepository {
    pub async fn insert(
        database: &DatabaseRuntime,
        record: OperationRecord,
    ) -> Result<(), OperationRecordWriteError> {
        let record = record.into_input();
        let detail = serde_json::to_string(&record.detail_json)
            .map_err(|_| OperationRecordWriteError::Serialization)?;
        let label = |value| match value {
            serde_json::Value::String(value) => Ok(value),
            _ => Err(OperationRecordWriteError::Serialization),
        };
        let kind = label(
            serde_json::to_value(record.operation_kind)
                .map_err(|_| OperationRecordWriteError::Serialization)?,
        )?;
        let target = label(
            serde_json::to_value(record.target_kind)
                .map_err(|_| OperationRecordWriteError::Serialization)?,
        )?;
        database.run_write_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            db_execute!(connection as conn, no_models, {
                diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("INSERT INTO operation_audit(id,occurred_at,actor_user_id,operation_kind,result,target_kind,target_id,detail_json) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
                        .bind::<BigInt,_>(record.id.get())
                        .bind::<BigInt,_>(record.occurred_at)
                        .bind::<BigInt,_>(record.actor_user_id.get())
                        .bind::<Text,_>(kind)
                        .bind::<Text,_>(record.result.as_str())
                        .bind::<Text,_>(target)
                        .bind::<Nullable<BigInt>,_>(record.target_id.map(|id|id.get()))
                        .bind::<Text,_>(detail),
                    &mut **conn,
                ).await.map(|_|()).map_err(|_|OperationRecordWriteError::Storage)
            })
        })).await
    }

    /// Exercises the same service error branch as a serializer failure before
    /// admission. This closed typed payload otherwise has no fallible values.
    #[cfg(any(test, feature = "test-support"))]
    pub async fn insert_with_test_fault(
        database: &DatabaseRuntime,
        record: OperationRecord,
        fault: OperationRecordWriteFault,
    ) -> Result<(), OperationRecordWriteError> {
        if fault == OperationRecordWriteFault::Serialization {
            return Err(OperationRecordWriteError::Serialization);
        }
        Self::insert(database, record).await
    }
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OperationRecordWriteFault {
    #[default]
    None,
    Serialization,
}
