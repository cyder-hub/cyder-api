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
fn receipt_v11_identity_includes_fact_diagnostic_and_artifact_counts() {
    let receipt = RequestEvidenceEnvelopeReceiptRow {
        request_id: "001cc9e5-12f7-45eb-a020-71a0b742fef0".to_string(),
        request_record_id: 7,
        schema_version: 9,
        content_sha256: "digest".to_string(),
        diagnostic_event_count: 128,
        artifact_count: 4,
        usage_fact_present: false,
        cost_fact_present: true,
        credit_settlement_present: false,
        credit_transaction_count: 0,
        persisted_at: 1,
    };
    assert!(receipt.cost_fact_present);
    assert!(!receipt.credit_settlement_present);
    assert_eq!(receipt.credit_transaction_count, 0);
    assert_eq!(
        outcome_for_receipt(&receipt, 9, "digest", 128, 4, false, true, false, 0),
        PersistOutcome::AlreadyPersisted {
            request_record_id: 7,
        }
    );
    assert_eq!(
        outcome_for_receipt(&receipt, 9, "digest", 128, 3, false, true, false, 0),
        PersistOutcome::Conflict {
            existing_request_record_id: 7,
            conflict_kind: EvidenceConflictKind::ConflictingTerminal,
        }
    );
    assert_eq!(
        outcome_for_receipt(&receipt, 9, "digest", 128, 4, true, true, false, 0),
        PersistOutcome::Conflict {
            existing_request_record_id: 7,
            conflict_kind: EvidenceConflictKind::ConflictingTerminal,
        }
    );
}
