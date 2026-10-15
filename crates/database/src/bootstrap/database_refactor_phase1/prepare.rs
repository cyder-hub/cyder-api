//! Deterministic mapping and reset boundaries. Never decrypts or calls services.
use super::{
    super::MigrationBootstrapResult,
    catalog::{self, SourceCatalog},
    convert::{self, ConversionSummary},
    preservation,
    source::SourceConnection,
    staging,
};
use std::collections::BTreeSet;
use thiserror::Error;

pub(crate) struct PreparedMigration {
    pub now_ms: i64,
    pub catalog: SourceCatalog,
    pub conversion: ConversionSummary,
}
/// Must be called in the bootstrap's outer transaction at the exact step 27 boundary.
pub(crate) fn prepare(
    source: &mut SourceConnection<'_>,
    now_ms: i64,
    new_id: &mut impl FnMut() -> i64,
    fault: FailurePoint,
) -> MigrationBootstrapResult<PreparedMigration> {
    let state = match source {
        SourceConnection::Sqlite(conn) => super::super::sqlite_migration_state(conn)?,
        SourceConnection::Postgres(conn) => super::super::postgres_migration_state(conn)?,
    };
    if state != super::super::MigrationState::FactsOnly27 {
        return Err(std::io::Error::other(
            "phase1 preparation requires the exact contiguous source27 registration",
        )
        .into());
    }
    let catalog = catalog::inspect(source)?;
    staging::validate_pointers(source)?;
    let conversion = convert::prepare(source, now_ms)?;
    staging::maps(source, now_ms, new_id)?;
    staging::snapshot_retained(source, now_ms)?;
    fault.check(FailurePoint::AfterPreparation)?;
    Ok(PreparedMigration {
        now_ms,
        catalog,
        conversion,
    })
}

impl PreparedMigration {
    pub(crate) fn assert_target(
        &self,
        source: &mut SourceConnection<'_>,
    ) -> MigrationBootstrapResult {
        preservation::verify_target(source)
    }
    pub(crate) fn discard_staging(
        &self,
        source: &mut SourceConnection<'_>,
    ) -> MigrationBootstrapResult {
        preservation::discard_staging(source)
    }
}

/// Tables are emptied, not removed. No implicit FK cascade expands this set.
pub(crate) const RESET_TABLES: &[&str] = &[
    "request_record",
    "request_record_detail",
    "request_channel_api_snapshot",
    "request_execution_component",
    "request_usage_fact",
    "request_usage_quantity",
    "request_diagnostic",
    "request_image_result",
    "request_image_spec",
    "request_artifact",
    "request_diagnostic_context",
    "request_transform_segment_projection",
    "request_transform_issue_projection",
    "request_sensitive_content_summary",
    "cost_fact",
    "cost_component",
    "cost_line",
    "cost_issue",
    "cost_component_schedule_ref",
    "cost_usd_fact",
    "cost_usd_component",
    "credit_transaction",
    "credit_settlement",
    "credit_settlement_component",
    "credit_adjustment_receipt",
    "pricing_adjustment",
    "credit_replenishment_cycle",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub(crate) enum PreparationError {
    #[error("phase1 source time is negative or overflows milliseconds")]
    TimeOverflow,
    #[error("phase1 source revision is negative or overflows")]
    RevisionOverflow,
    #[error("phase1 source credential mask segments are invalid")]
    InvalidMask,
    #[error("phase1 source has an unapproved reference into the reset set")]
    UnapprovedReference,
    #[error("phase1 reset graph has a dependency cycle")]
    ResetDependencyCycle,
    #[error("phase1 preparation fault injection")]
    InjectedFailure,
}

pub(crate) fn seconds_to_millis(seconds: i64) -> Result<i64, PreparationError> {
    if seconds < 0 {
        return Err(PreparationError::TimeOverflow);
    }
    seconds
        .checked_mul(1000)
        .ok_or(PreparationError::TimeOverflow)
}
pub(crate) fn optional_seconds_to_millis(
    seconds: Option<i64>,
) -> Result<Option<i64>, PreparationError> {
    seconds.map(seconds_to_millis).transpose()
}

/// Read explicit source columns; counters and User millisecond fields never enter here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SourceSessionTimes {
    pub created_at: i64,
    pub last_rotated_at: i64,
    pub idle_expires_at: i64,
    pub absolute_expires_at: i64,
    pub revoked_at: Option<i64>,
}
impl SourceSessionTimes {
    pub(crate) fn milliseconds(self) -> Result<Self, PreparationError> {
        Ok(Self {
            created_at: seconds_to_millis(self.created_at)?,
            last_rotated_at: seconds_to_millis(self.last_rotated_at)?,
            idle_expires_at: seconds_to_millis(self.idle_expires_at)?,
            absolute_expires_at: seconds_to_millis(self.absolute_expires_at)?,
            revoked_at: optional_seconds_to_millis(self.revoked_at)?,
        })
    }
}

/// The original mask segments are the authoritative migration inputs, not a Secret.
/// Short Provider credentials can legitimately have either or both segments empty.
pub(crate) fn migrated_key_mask(prefix: &str, last4: &str) -> Result<String, PreparationError> {
    if prefix.chars().count() > 64 || last4.chars().count() > 4 {
        return Err(PreparationError::InvalidMask);
    }
    let mask = format!("{prefix}****{last4}");
    if mask.len() > 128 {
        return Err(PreparationError::InvalidMask);
    }
    Ok(mask)
}

/// A no-op must also validate the stored revision, and must not increment it.
pub(crate) fn reset_revision(revision: i64, changed: bool) -> Result<i64, PreparationError> {
    if revision < 0 {
        return Err(PreparationError::RevisionOverflow);
    }
    if changed {
        revision
            .checked_add(1)
            .ok_or(PreparationError::RevisionOverflow)
    } else {
        Ok(revision)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ForeignKeyEdge {
    pub child: String,
    pub parent: String,
}

pub(crate) fn cleanup_order(
    edges: &[ForeignKeyEdge],
) -> Result<Vec<&'static str>, PreparationError> {
    let reset = RESET_TABLES.iter().copied().collect::<BTreeSet<_>>();
    if edges
        .iter()
        .any(|e| reset.contains(e.parent.as_str()) && !reset.contains(e.child.as_str()))
    {
        return Err(PreparationError::UnapprovedReference);
    }
    let mut pending = reset;
    let mut order = Vec::with_capacity(RESET_TABLES.len());
    while !pending.is_empty() {
        let ready = pending
            .iter()
            .copied()
            .filter(|parent| {
                !edges
                    .iter()
                    .any(|e| e.parent == *parent && pending.contains(e.child.as_str()))
            })
            .collect::<Vec<_>>();
        if ready.is_empty() {
            return Err(PreparationError::ResetDependencyCycle);
        }
        for table in ready {
            pending.remove(table);
            order.push(table);
        }
    }
    Ok(order)
}

/// Faults have no environment/config/API entry. Only isolated test runners pass them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailurePoint {
    None,
    AfterPreparation,
    AfterHistoryClear,
    AfterConfigCopy,
    BeforeConstraintsRestore,
    BeforeRegistration,
}
impl FailurePoint {
    pub(crate) fn check(self, at: Self) -> Result<(), PreparationError> {
        if self != Self::None && self == at {
            Err(PreparationError::InjectedFailure)
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod phase1_preparation {
    use super::*;
    #[test]
    fn time_conversion_is_checked_explicit_and_preserves_null() {
        assert_eq!(seconds_to_millis(1_700_000_000).unwrap(), 1_700_000_000_000);
        assert_eq!(seconds_to_millis(0).unwrap(), 0);
        assert_eq!(optional_seconds_to_millis(None).unwrap(), None);
        assert_eq!(seconds_to_millis(-1), Err(PreparationError::TimeOverflow));
        assert_eq!(
            seconds_to_millis(i64::MAX / 1000 + 1),
            Err(PreparationError::TimeOverflow)
        );
        let source = SourceSessionTimes {
            created_at: 100,
            last_rotated_at: 200,
            idle_expires_at: 300,
            absolute_expires_at: 400,
            revoked_at: Some(250),
        };
        assert_eq!(
            source.milliseconds().unwrap(),
            SourceSessionTimes {
                created_at: 100000,
                last_rotated_at: 200000,
                idle_expires_at: 300000,
                absolute_expires_at: 400000,
                revoked_at: Some(250000)
            }
        );
    }
    #[test]
    fn legacy_mask_uses_segments_and_never_decrypts_or_parses_a_secret() {
        assert_eq!(migrated_key_mask("cyde", "a062").unwrap(), "cyde****a062");
        assert_eq!(migrated_key_mask("a", "a").unwrap(), "a****a");
        assert_eq!(migrated_key_mask("", "").unwrap(), "****");
        assert_eq!(migrated_key_mask("", "last").unwrap(), "****last");
        assert_eq!(migrated_key_mask("x", "").unwrap(), "x****");
        assert_eq!(migrated_key_mask("秘", "").unwrap(), "秘****");
        assert!(migrated_key_mask("prefix", "12345").is_err());
        assert!(migrated_key_mask(&"a".repeat(65), "last").is_err());
        assert!(migrated_key_mask(&"秘".repeat(64), "last").is_err());
    }
    #[test]
    fn resets_preserve_noop_revision_and_reject_changed_overflow() {
        assert_eq!(reset_revision(3, false).unwrap(), 3);
        assert_eq!(reset_revision(3, true).unwrap(), 4);
        assert_eq!(reset_revision(i64::MAX, false).unwrap(), i64::MAX);
        assert_eq!(
            reset_revision(i64::MAX, true),
            Err(PreparationError::RevisionOverflow)
        );
        assert!(reset_revision(-1, false).is_err());
    }
    #[test]
    fn reset_whitelist_is_exact_and_excludes_configuration_and_retained_history() {
        let manifest: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/database_refactor_phase1/target-manifest.json"
        ))
        .unwrap();
        let expected = manifest["reset_tables"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect::<BTreeSet<_>>();
        assert_eq!(
            RESET_TABLES.iter().copied().collect::<BTreeSet<_>>(),
            expected
        );
        assert_eq!(expected.len(), 27);
        for n in [
            "credit_account",
            "credit_balance_projection",
            "credit_replenishment_plan",
            "credit_replenishment_plan_version",
            "operation_audit",
            "operations_event",
            "fx_rate_fact",
        ] {
            assert!(!expected.contains(n));
        }
    }
    #[test]
    fn cleanup_orders_children_before_parents_and_refuses_external_references() {
        let edges = vec![
            ForeignKeyEdge {
                child: "cost_line".into(),
                parent: "cost_component".into(),
            },
            ForeignKeyEdge {
                child: "cost_component".into(),
                parent: "cost_fact".into(),
            },
            ForeignKeyEdge {
                child: "cost_fact".into(),
                parent: "request_record".into(),
            },
        ];
        let order = cleanup_order(&edges).unwrap();
        let position = |name: &str| order.iter().position(|n| *n == name).unwrap();
        for e in &edges {
            assert!(position(&e.child) < position(&e.parent));
        }
        assert_eq!(order.len(), 27);
        let mut external = edges.clone();
        external.push(ForeignKeyEdge {
            child: "operation_audit".into(),
            parent: "request_record".into(),
        });
        assert_eq!(
            cleanup_order(&external),
            Err(PreparationError::UnapprovedReference)
        );
        let mut cycle = edges;
        cycle.push(ForeignKeyEdge {
            child: "request_record".into(),
            parent: "cost_fact".into(),
        });
        assert_eq!(
            cleanup_order(&cycle),
            Err(PreparationError::ResetDependencyCycle)
        );
        assert_eq!(
            cleanup_order(&[ForeignKeyEdge {
                child: "request_record".into(),
                parent: "request_record".into()
            }]),
            Err(PreparationError::ResetDependencyCycle)
        );
    }
    #[test]
    fn five_fault_boundaries_are_explicit_and_disabled_in_normal_execution() {
        let points = [
            FailurePoint::AfterPreparation,
            FailurePoint::AfterHistoryClear,
            FailurePoint::AfterConfigCopy,
            FailurePoint::BeforeConstraintsRestore,
            FailurePoint::BeforeRegistration,
        ];
        for point in points {
            assert!(FailurePoint::None.check(point).is_ok());
            assert_eq!(point.check(point), Err(PreparationError::InjectedFailure));
        }
    }
}
