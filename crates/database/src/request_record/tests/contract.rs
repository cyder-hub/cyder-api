use super::*;

pub(super) fn assert_insert_and_idempotent(outcomes: &[PersistOutcome], expected_id: i64) {
    assert_eq!(outcomes.len(), 2);
    assert!(outcomes.contains(&PersistOutcome::Inserted {
        request_record_id: expected_id,
        credit_account: None,
    }));
    assert!(outcomes.contains(&PersistOutcome::AlreadyPersisted {
        request_record_id: expected_id,
    }));
}

#[test]
fn persistence_classifier_is_narrow_and_never_exposes_database_text() {
    use diesel::result::{DatabaseErrorKind, Error};

    let busy = classify_diesel_error(
        Error::DatabaseError(
            DatabaseErrorKind::Unknown,
            Box::new("database is locked".to_string()),
        ),
        DatabaseBackendKind::Sqlite,
    );
    assert_eq!(
        busy,
        EvidencePersistenceError::Transient {
            category: EvidenceErrorCategory::SqliteBusy,
        }
    );
    let lookalike = classify_diesel_error(
        Error::DatabaseError(
            DatabaseErrorKind::Unknown,
            Box::new("secret=never-log; arbitrary locked row".to_string()),
        ),
        DatabaseBackendKind::Sqlite,
    );
    assert_eq!(
        lookalike,
        EvidencePersistenceError::Permanent {
            category: EvidenceErrorCategory::UnknownSafe,
        }
    );
    assert_eq!(lookalike.category().as_str(), "unknown_safe");
    assert!(!lookalike.is_transient());

    let postgres_disconnect = classify_diesel_error(
        Error::DatabaseError(
            DatabaseErrorKind::ClosedConnection,
            Box::new("secret=never-log; connection closed".to_string()),
        ),
        DatabaseBackendKind::Postgres,
    );
    assert_eq!(
        postgres_disconnect,
        EvidencePersistenceError::Transient {
            category: EvidenceErrorCategory::Connection,
        }
    );
    let postgres_serialization = classify_diesel_error(
        Error::DatabaseError(
            DatabaseErrorKind::SerializationFailure,
            Box::new("secret=never-log; serialization".to_string()),
        ),
        DatabaseBackendKind::Postgres,
    );
    assert_eq!(
        postgres_serialization,
        EvidencePersistenceError::Transient {
            category: EvidenceErrorCategory::SerializationFailure,
        }
    );
    assert_eq!(postgres_disconnect.category().as_str(), "connection");
    assert_eq!(
        postgres_serialization.category().as_str(),
        "serialization_failure"
    );

    assert_eq!(
        EvidencePersistenceError::from(PersistenceError::ShuttingDown),
        EvidencePersistenceError::Permanent {
            category: EvidenceErrorCategory::Shutdown,
        }
    );
    assert_eq!(
        EvidencePersistenceError::from(PersistenceError::NestedOperation),
        EvidencePersistenceError::Permanent {
            category: EvidenceErrorCategory::Invariant,
        }
    );
}

#[test]
fn unsupported_detail_schema_is_a_permanent_encoding_error() {
    assert_eq!(
        classify_transaction_error(
            EvidenceTransactionError::UnsupportedSchemaVersion,
            DatabaseBackendKind::Sqlite,
        ),
        EvidencePersistenceError::Permanent {
            category: EvidenceErrorCategory::Encoding,
        }
    );
}
