use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvidenceConflictKind {
    ConflictingTerminal,
    RecordWithoutDetail,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PersistOutcome {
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
pub enum EvidencePersistenceError {
    Transient { category: EvidenceErrorCategory },
    Permanent { category: EvidenceErrorCategory },
}

impl EvidencePersistenceError {
    pub const fn category(self) -> EvidenceErrorCategory {
        match self {
            Self::Transient { category } | Self::Permanent { category } => category,
        }
    }

    pub const fn is_transient(self) -> bool {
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
    UnsupportedSchemaVersion,
    InvalidGenerationPolicySource,
}

impl From<diesel::result::Error> for EvidenceTransactionError {
    fn from(error: diesel::result::Error) -> Self {
        Self::Diesel(error)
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
        EvidenceTransactionError::InvalidGenerationPolicySource => {
            EvidencePersistenceError::Permanent {
                category: EvidenceErrorCategory::Validation,
            }
        }
        EvidenceTransactionError::UnsupportedSchemaVersion => EvidencePersistenceError::Permanent {
            category: EvidenceErrorCategory::Encoding,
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

#[cfg(any(test, feature = "test-support"))]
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
