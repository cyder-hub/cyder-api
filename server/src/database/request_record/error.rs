use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EvidenceConflictKind {
    ConflictingTerminal,
    RecordWithoutReceipt,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PersistOutcome {
    Inserted {
        request_record_id: i64,
        credit_account: Option<CreditAccountSnapshot>,
    },
    AlreadyPersisted {
        request_record_id: i64,
    },
    Conflict {
        existing_request_record_id: i64,
        conflict_kind: EvidenceConflictKind,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EvidencePersistenceError {
    Transient { category: EvidenceErrorCategory },
    Permanent { category: EvidenceErrorCategory },
}

impl EvidencePersistenceError {
    pub(crate) const fn category(self) -> EvidenceErrorCategory {
        match self {
            Self::Transient { category } | Self::Permanent { category } => category,
        }
    }

    pub(crate) const fn is_transient(self) -> bool {
        matches!(self, Self::Transient { .. })
    }

    pub(super) const fn may_have_committed(self) -> bool {
        matches!(
            self,
            Self::Transient {
                category: EvidenceErrorCategory::OperationDeadline
                    | EvidenceErrorCategory::ResultChannelClosed
                    | EvidenceErrorCategory::Connection
                    | EvidenceErrorCategory::Execution
            }
        )
    }
}

impl From<PersistenceError> for EvidencePersistenceError {
    fn from(error: PersistenceError) -> Self {
        match error {
            PersistenceError::QueueFull { .. } => Self::Transient {
                category: EvidenceErrorCategory::RuntimeQueueFull,
            },
            PersistenceError::AcquireTimeout { .. } => Self::Transient {
                category: EvidenceErrorCategory::AcquireTimeout,
            },
            PersistenceError::PoolAcquire { .. } => Self::Transient {
                category: EvidenceErrorCategory::PoolAcquire,
            },
            PersistenceError::OperationDeadlineExceeded { .. } => Self::Transient {
                category: EvidenceErrorCategory::OperationDeadline,
            },
            PersistenceError::ResultChannelClosed => Self::Transient {
                category: EvidenceErrorCategory::ResultChannelClosed,
            },
            PersistenceError::Execution { .. } | PersistenceError::ReadinessUnavailable { .. } => {
                Self::Transient {
                    category: EvidenceErrorCategory::Execution,
                }
            }
            PersistenceError::ShuttingDown => Self::Permanent {
                category: EvidenceErrorCategory::Shutdown,
            },
            PersistenceError::NestedOperation => Self::Permanent {
                category: EvidenceErrorCategory::Invariant,
            },
            PersistenceError::ParamInvalid(_)
            | PersistenceError::DatabaseFatal(_)
            | PersistenceError::DatabaseDup(_)
            | PersistenceError::NotFound(_)
            | PersistenceError::ApiKeySecretUnavailable
            | PersistenceError::InternalServerError(_) => Self::Permanent {
                category: EvidenceErrorCategory::Invariant,
            },
        }
    }
}

#[derive(Debug)]
pub(super) enum EvidenceTransactionError {
    Diesel(diesel::result::Error),
    Injected,
}

impl From<diesel::result::Error> for EvidenceTransactionError {
    fn from(error: diesel::result::Error) -> Self {
        Self::Diesel(error)
    }
}

pub(super) fn outcome_for_receipt(
    receipt: &RequestEvidenceEnvelopeReceiptRow,
    expected_schema_version: i32,
    expected_content_sha256: &str,
    expected_diagnostic_event_count: i32,
    expected_artifact_count: i32,
    expected_usage_fact_present: bool,
    expected_cost_fact_present: bool,
    expected_credit_settlement_present: bool,
    expected_credit_transaction_count: i32,
) -> PersistOutcome {
    if receipt.schema_version == expected_schema_version
        && receipt.content_sha256 == expected_content_sha256
        && receipt.diagnostic_event_count == expected_diagnostic_event_count
        && receipt.artifact_count == expected_artifact_count
        && receipt.usage_fact_present == expected_usage_fact_present
        && receipt.cost_fact_present == expected_cost_fact_present
        && receipt.credit_settlement_present == expected_credit_settlement_present
        && receipt.credit_transaction_count == expected_credit_transaction_count
    {
        PersistOutcome::AlreadyPersisted {
            request_record_id: receipt.request_record_id,
        }
    } else {
        PersistOutcome::Conflict {
            existing_request_record_id: receipt.request_record_id,
            conflict_kind: EvidenceConflictKind::ConflictingTerminal,
        }
    }
}

pub(super) fn is_unique_violation(error: &EvidenceTransactionError) -> bool {
    matches!(
        error,
        EvidenceTransactionError::Diesel(diesel::result::Error::DatabaseError(
            diesel::result::DatabaseErrorKind::UniqueViolation,
            _,
        ))
    )
}

pub(super) fn classify_transaction_error(
    error: EvidenceTransactionError,
    backend: DatabaseBackendKind,
) -> EvidencePersistenceError {
    match error {
        EvidenceTransactionError::Diesel(error) => classify_diesel_error(error, backend),
        EvidenceTransactionError::Injected => EvidencePersistenceError::Permanent {
            category: EvidenceErrorCategory::Invariant,
        },
    }
}

pub(super) fn classify_diesel_error(
    error: diesel::result::Error,
    backend: DatabaseBackendKind,
) -> EvidencePersistenceError {
    use diesel::result::{DatabaseErrorKind, Error};

    match error {
        Error::DatabaseError(DatabaseErrorKind::SerializationFailure, _) => {
            EvidencePersistenceError::Transient {
                category: EvidenceErrorCategory::SerializationFailure,
            }
        }
        Error::DatabaseError(
            DatabaseErrorKind::ClosedConnection | DatabaseErrorKind::UnableToSendCommand,
            _,
        )
        | Error::BrokenTransactionManager
        | Error::RollbackErrorOnCommit { .. } => EvidencePersistenceError::Transient {
            category: EvidenceErrorCategory::Connection,
        },
        Error::DatabaseError(DatabaseErrorKind::Unknown, information)
            if backend == DatabaseBackendKind::Sqlite
                && is_sqlite_busy_or_locked(information.message()) =>
        {
            EvidencePersistenceError::Transient {
                category: EvidenceErrorCategory::SqliteBusy,
            }
        }
        Error::DatabaseError(DatabaseErrorKind::ReadOnlyTransaction, _) => {
            EvidencePersistenceError::Permanent {
                category: EvidenceErrorCategory::ReadOnly,
            }
        }
        Error::DatabaseError(
            DatabaseErrorKind::UniqueViolation
            | DatabaseErrorKind::ForeignKeyViolation
            | DatabaseErrorKind::RestrictViolation
            | DatabaseErrorKind::NotNullViolation
            | DatabaseErrorKind::CheckViolation
            | DatabaseErrorKind::ExclusionViolation,
            _,
        ) => EvidencePersistenceError::Permanent {
            category: EvidenceErrorCategory::Constraint,
        },
        Error::InvalidCString(_) => EvidencePersistenceError::Permanent {
            category: EvidenceErrorCategory::Validation,
        },
        Error::SerializationError(_) | Error::DeserializationError(_) => {
            EvidencePersistenceError::Permanent {
                category: EvidenceErrorCategory::Encoding,
            }
        }
        Error::QueryBuilderError(_) => EvidencePersistenceError::Permanent {
            category: EvidenceErrorCategory::Query,
        },
        Error::NotFound
        | Error::RollbackTransaction
        | Error::AlreadyInTransaction
        | Error::NotInTransaction => EvidencePersistenceError::Permanent {
            category: EvidenceErrorCategory::Invariant,
        },
        Error::DatabaseError(_, _) => EvidencePersistenceError::Permanent {
            category: EvidenceErrorCategory::UnknownSafe,
        },
        _ => EvidencePersistenceError::Permanent {
            category: EvidenceErrorCategory::UnknownSafe,
        },
    }
}

fn is_sqlite_busy_or_locked(message: &str) -> bool {
    let message = message.trim().to_ascii_lowercase();
    message == "database is locked"
        || message.starts_with("database is locked:")
        || message == "database table is locked"
        || message.starts_with("database table is locked:")
        || message == "database is busy"
        || message.starts_with("database is busy:")
}

#[cfg(test)]
pub(super) fn map_insert_error(error: diesel::result::Error) -> PersistenceError {
    match error {
        diesel::result::Error::DatabaseError(
            diesel::result::DatabaseErrorKind::UniqueViolation,
            _,
        ) => PersistenceError::DatabaseDup(Some(
            "request_id already has an immutable RequestRecord".to_string(),
        )),
        other => PersistenceError::DatabaseFatal(Some(format!(
            "Failed to insert request record: {other}"
        ))),
    }
}
