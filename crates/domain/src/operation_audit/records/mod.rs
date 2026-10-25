//! One best-effort record of a completed management action. This contract owns
//! no authorization, transaction, execution phase, recovery or delivery state.
mod changes;
mod kind;
#[cfg(test)]
mod tests;
pub use changes::*;
pub use kind::*;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const DETAIL_SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct EntityId(i64);
impl EntityId {
    pub fn new(id: i64) -> Result<Self, RecordError> {
        if id > 0 {
            Ok(Self(id))
        } else {
            Err(RecordError::InvalidIdentity)
        }
    }
    pub const fn get(self) -> i64 {
        self.0
    }
}
impl TryFrom<String> for EntityId {
    type Error = RecordError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        let id = s.parse::<i64>().map_err(|_| RecordError::InvalidIdentity)?;
        if id.to_string() != s {
            return Err(RecordError::InvalidIdentity);
        }
        Self::new(id)
    }
}
impl From<EntityId> for String {
    fn from(id: EntityId) -> Self {
        id.0.to_string()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OperationResult {
    Success,
    Partial,
    Failed,
    Unknown,
}
impl OperationResult {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Success => "SUCCESS",
            Self::Partial => "PARTIAL",
            Self::Failed => "FAILED",
            Self::Unknown => "UNKNOWN",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FailureReason {
    Conflict,
    NotFound,
    BusinessRejected,
    DatabaseFailure,
    ExecutionFailed,
    CancelledBeforeExecution,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UnknownReason {
    CommitUnconfirmed,
    CompletionLost,
    ResultUnavailable,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PostCommitFailure {
    CacheSynchronizationFailed,
    ResultReadFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordTarget {
    pub kind: TargetKind,
    pub id: Option<EntityId>,
}
impl RecordTarget {
    pub fn matches(self, kind: TargetKind, id: Option<EntityId>) -> bool {
        self.kind == kind && id.is_none_or(|id| self.id == Some(id))
    }
    fn validate(self, known_success: bool) -> Result<(), RecordError> {
        if self.kind.is_global() && self.id.is_some()
            || known_success && !self.kind.is_global() && self.id.is_none()
        {
            Err(RecordError::InvalidTarget)
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "outcome",
    rename_all = "SCREAMING_SNAKE_CASE",
    deny_unknown_fields
)]
pub enum BatchItemOutcome {
    Applied {
        changes: Changes,
        #[serde(skip_serializing_if = "Option::is_none")]
        post_commit_failure: Option<PostCommitFailure>,
    },
    Noop,
    Failed {
        reason: FailureReason,
    },
    Unknown {
        reason: UnknownReason,
        #[serde(skip_serializing_if = "Option::is_none")]
        known_changes: Option<Changes>,
    },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatchItem {
    pub target: RecordTarget,
    /// A failed new-model import can have a known intended name but no entity ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unresolved_public_name: Option<String>,
    pub outcome: BatchItemOutcome,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct BatchCounts {
    pub modified: usize,
    pub noop: usize,
    pub failed: usize,
    pub unknown: usize,
}
impl BatchCounts {
    pub fn result(self) -> OperationResult {
        if self.unknown > 0 {
            OperationResult::Unknown
        } else if self.failed > 0 && self.modified + self.noop > 0 {
            OperationResult::Partial
        } else if self.failed > 0 {
            OperationResult::Failed
        } else {
            OperationResult::Success
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum RecordContent {
    Applied {
        changes: Changes,
        #[serde(skip_serializing_if = "Option::is_none")]
        post_commit_failure: Option<PostCommitFailure>,
    },
    Failed {
        reason: FailureReason,
    },
    Unknown {
        reason: UnknownReason,
        #[serde(skip_serializing_if = "Option::is_none")]
        known_changes: Option<Changes>,
    },
    /// The authorized application released the value; it does not prove human reading.
    SecretReleased,
    Batch {
        items: Vec<BatchItem>,
    },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordDetail {
    pub schema_version: u32,
    pub content: RecordContent,
}
impl RecordDetail {
    pub fn batch_counts(&self) -> Option<BatchCounts> {
        let RecordContent::Batch { items } = &self.content else {
            return None;
        };
        let mut counts = BatchCounts::default();
        for item in items {
            match item.outcome {
                BatchItemOutcome::Applied { .. } => counts.modified += 1,
                BatchItemOutcome::Noop => counts.noop += 1,
                BatchItemOutcome::Failed { .. } => counts.failed += 1,
                BatchItemOutcome::Unknown { .. } => counts.unknown += 1,
            }
        }
        Some(counts)
    }
    fn result(&self) -> OperationResult {
        match &self.content {
            RecordContent::Applied { .. } | RecordContent::SecretReleased => {
                OperationResult::Success
            }
            RecordContent::Failed { .. } => OperationResult::Failed,
            RecordContent::Unknown { .. } => OperationResult::Unknown,
            RecordContent::Batch { .. } => self.batch_counts().expect("batch content").result(),
        }
    }
    fn validate(&self, kind: OperationKind) -> Result<(), RecordError> {
        if self.schema_version != DETAIL_SCHEMA_VERSION {
            return Err(RecordError::UnsupportedFormat);
        }
        match &self.content {
            RecordContent::Applied { changes, .. } => {
                changes.validate(kind)?;
                if !changes.has_effect() {
                    return Err(RecordError::EmptyChange);
                }
            }
            RecordContent::Unknown { known_changes, .. } => {
                if let Some(changes) = known_changes {
                    changes.validate(kind)?;
                    if !changes.has_effect() {
                        return Err(RecordError::EmptyChange);
                    }
                }
            }
            RecordContent::SecretReleased => {
                if !kind.is_reveal() {
                    return Err(RecordError::ContentMismatch);
                }
            }
            RecordContent::Failed { .. } => {}
            RecordContent::Batch { items } => {
                if !kind.is_batch() || items.is_empty() {
                    return Err(RecordError::ContentMismatch);
                }
                for item in items {
                    if item.target.kind != TargetKind::PhysicalModel {
                        return Err(RecordError::InvalidTarget);
                    }
                    let success = matches!(
                        item.outcome,
                        BatchItemOutcome::Applied { .. } | BatchItemOutcome::Noop
                    );
                    item.target.validate(success)?;
                    if let Some(name) = &item.unresolved_public_name {
                        if kind != OperationKind::ModelImport
                            || item.target.id.is_some()
                            || name.is_empty()
                            || name.chars().any(char::is_control)
                        {
                            return Err(RecordError::InvalidTarget);
                        }
                    } else if item.target.id.is_none() && kind != OperationKind::ModelImport {
                        return Err(RecordError::InvalidTarget);
                    }
                    let changes = match &item.outcome {
                        BatchItemOutcome::Applied { changes, .. } => {
                            if !changes.has_effect() {
                                return Err(RecordError::EmptyChange);
                            }
                            Some(changes)
                        }
                        BatchItemOutcome::Unknown { known_changes, .. } => {
                            if known_changes.as_ref().is_some_and(|c| !c.has_effect()) {
                                return Err(RecordError::EmptyChange);
                            }
                            known_changes.as_ref()
                        }
                        _ => None,
                    };
                    if let Some(changes) = changes {
                        changes.validate(if kind == OperationKind::ModelImport {
                            OperationKind::ModelCreate
                        } else {
                            OperationKind::ModelUpdate
                        })?;
                    }
                }
            }
        }
        if kind.is_batch() && !matches!(self.content, RecordContent::Batch { .. }) {
            return Err(RecordError::ContentMismatch);
        }
        if kind.is_reveal()
            && matches!(
                self.content,
                RecordContent::Applied { .. }
                    | RecordContent::Unknown {
                        known_changes: Some(_),
                        ..
                    }
                    | RecordContent::Batch { .. }
            )
        {
            return Err(RecordError::ContentMismatch);
        }
        Ok(())
    }
    /// Closed decode for stored details; no phased legacy payload conversion.
    pub fn decode(bytes: &[u8]) -> Result<Self, RecordError> {
        let codec = crate::canonical::CanonicalJsonCodec::try_new(
            bytes.len().max(1),
            crate::canonical::MAX_CANONICAL_JSON_DEPTH,
        )
        .map_err(|_| RecordError::InvalidDetail)?;
        let value: serde_json::Value = codec
            .decode(bytes)
            .map_err(|_| RecordError::InvalidDetail)?;
        fn object_shapes(value: &serde_json::Value, field: Option<&str>) -> bool {
            match value {
                serde_json::Value::Array(items) => {
                    matches!(
                        field,
                        Some(
                            "fields"
                                | "sets"
                                | "versions"
                                | "lifecycle"
                                | "secrets"
                                | "financial"
                                | "items"
                                | "added"
                                | "removed"
                        )
                    ) && items.iter().all(|v| object_shapes(v, None))
                }
                serde_json::Value::Object(fields) => {
                    fields.iter().all(|(key, v)| object_shapes(v, Some(key)))
                }
                _ => true,
            }
        }
        if !value.is_object() || !object_shapes(&value, None) {
            return Err(RecordError::InvalidDetail);
        }
        let detail: Self = serde_json::from_value(value).map_err(|_| RecordError::InvalidDetail)?;
        if detail.schema_version != DETAIL_SCHEMA_VERSION {
            return Err(RecordError::UnsupportedFormat);
        }
        Ok(detail)
    }
}

/// The eight persisted columns. Actor identity is only its immutable User ID.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperationRecordInput {
    pub id: EntityId,
    pub occurred_at: i64,
    pub actor_user_id: EntityId,
    pub operation_kind: OperationKind,
    pub result: OperationResult,
    pub target_kind: TargetKind,
    pub target_id: Option<EntityId>,
    pub detail_json: RecordDetail,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct OperationRecord(OperationRecordInput);
impl OperationRecord {
    /// Called after actual business authorization, or when restoring saved history.
    /// No current actor role, enabled flag, session or root existence is consulted.
    pub fn try_new(input: OperationRecordInput) -> Result<Self, RecordError> {
        if input.occurred_at < 0 {
            return Err(RecordError::InvalidTime);
        }
        if input.target_kind != input.operation_kind.target_kind() {
            return Err(RecordError::InvalidTarget);
        }
        if input.operation_kind == OperationKind::ModelImport && input.target_id.is_none() {
            return Err(RecordError::InvalidTarget);
        }
        input.detail_json.validate(input.operation_kind)?;
        if input.result != input.detail_json.result() {
            return Err(RecordError::ResultMismatch);
        }
        RecordTarget {
            kind: input.target_kind,
            id: input.target_id,
        }
        .validate(input.result == OperationResult::Success)?;
        Ok(Self(input))
    }
    pub fn input(&self) -> &OperationRecordInput {
        &self.0
    }
    pub fn into_input(self) -> OperationRecordInput {
        self.0
    }
    pub fn matches_target(&self, kind: TargetKind, id: Option<EntityId>) -> bool {
        if (RecordTarget {
            kind: self.0.target_kind,
            id: self.0.target_id,
        })
        .matches(kind, id)
        {
            return true;
        }
        match &self.0.detail_json.content {
            RecordContent::Batch { items } => {
                items.iter().any(|item| item.target.matches(kind, id))
            }
            _ => false,
        }
    }
}

/// Captured by the application from its verified actor and actual business target.
pub struct RecordContext {
    pub id: EntityId,
    pub occurred_at: i64,
    pub actor_user_id: EntityId,
    pub operation_kind: OperationKind,
    pub target: RecordTarget,
}
pub enum SingleOutcome {
    Applied {
        changes: Changes,
        post_commit_failure: Option<PostCommitFailure>,
    },
    Noop,
    Failed(FailureReason),
    Unknown {
        reason: UnknownReason,
        known_changes: Option<Changes>,
    },
    SecretReleased,
}
impl RecordContext {
    pub fn finish(self, outcome: SingleOutcome) -> Result<Option<OperationRecord>, RecordError> {
        if self.operation_kind.is_batch() {
            return Err(RecordError::ContentMismatch);
        }
        let content = match outcome {
            SingleOutcome::Noop => {
                if self.operation_kind.is_reveal() {
                    return Err(RecordError::ContentMismatch);
                }
                return Ok(None);
            }
            SingleOutcome::Applied {
                changes,
                post_commit_failure,
            } => RecordContent::Applied {
                changes,
                post_commit_failure,
            },
            SingleOutcome::Failed(reason) => RecordContent::Failed { reason },
            SingleOutcome::Unknown {
                reason,
                known_changes,
            } => RecordContent::Unknown {
                reason,
                known_changes,
            },
            SingleOutcome::SecretReleased => RecordContent::SecretReleased,
        };
        self.build(content).map(Some)
    }
    pub fn finish_batch(self, items: Vec<BatchItem>) -> Result<OperationRecord, RecordError> {
        self.build(RecordContent::Batch { items })
    }
    fn build(self, content: RecordContent) -> Result<OperationRecord, RecordError> {
        let detail_json = RecordDetail {
            schema_version: DETAIL_SCHEMA_VERSION,
            content,
        };
        OperationRecord::try_new(OperationRecordInput {
            id: self.id,
            occurred_at: self.occurred_at,
            actor_user_id: self.actor_user_id,
            operation_kind: self.operation_kind,
            result: detail_json.result(),
            target_kind: self.target.kind,
            target_id: self.target.id,
            detail_json,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum RecordError {
    #[error("invalid operation record identity")]
    InvalidIdentity,
    #[error("invalid operation result time")]
    InvalidTime,
    #[error("invalid operation record target")]
    InvalidTarget,
    #[error("operation content does not match its closed contract")]
    ContentMismatch,
    #[error("operation record contains no actual change")]
    EmptyChange,
    #[error("invalid operation field or set change")]
    InvalidChange,
    #[error("operation result disagrees with business facts")]
    ResultMismatch,
    #[error("unsupported operation detail format")]
    UnsupportedFormat,
    #[error("invalid closed operation detail JSON")]
    InvalidDetail,
}
