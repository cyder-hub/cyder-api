use std::sync::{Arc, OnceLock};

use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{BigInt, Integer, Text},
};
use tempfile::TempDir;

use crate::DatabaseIoConfig;
use crate::request_diagnostic::{
    RequestDiagnosticRow, RequestTransformIssueProjectionRow, RequestTransformSegmentProjectionRow,
};
use cyder_domain::{
    enums::{DownstreamProtocol, ExecutionStage, RequestPatchOperation, RequestPatchPlacement},
    request_evidence::{DiagnosticDetailV5, DiagnosticTimelineError, DiagnosticTimelineV3},
};

use super::{
    runtime::{DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, RuntimeConnection},
    startup::{StartupDatabaseBackend, StartupDatabaseConnection},
};

const DEFAULT_TEST_DATABASE_POOL_SIZE: u32 = 5;

macro_rules! diagnostic_test_view {
    ($view:ident, $stored:ty, { $($field:ident: $field_type:ty),+ $(,)? }) => {
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub struct $view {
            $(pub $field: $field_type),+
        }

        impl From<$stored> for $view {
            fn from(stored: $stored) -> Self {
                Self {
                    $($field: stored.$field),+
                }
            }
        }
    };
}

diagnostic_test_view!(TestRequestDiagnostic, RequestDiagnosticRow, {
    request_record_id: i64,
    payload_schema_version: i32,
    timeline_payload: String,
});
diagnostic_test_view!(
    TestRequestTransformSegmentProjection,
    RequestTransformSegmentProjectionRow,
    {
        request_record_id: i64,
        segment: String,
        highest_outcome: String,
    }
);
diagnostic_test_view!(
    TestRequestTransformIssueProjection,
    RequestTransformIssueProjectionRow,
    {
        request_record_id: i64,
        segment: String,
        issue_ordinal: i32,
        outcome: String,
        action: String,
        reason_code: String,
        failure_origin: Option<String>,
        occurrence_count: i64,
    }
);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestRequestDiagnosticEvent {
    pub event_id: i64,
    pub request_id: String,
    pub request_record_id: i64,
    pub sequence: i32,
    pub scope: String,
    pub stage: ExecutionStage,
    pub kind: String,
    pub event_schema_version: i32,
    pub occurred_after_ms: i64,
    pub summary: String,
    pub summary_truncated: bool,
    pub summary_original_bytes: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestRequestDiagnosticChannelApi {
    pub event_id: i64,
    pub selected: bool,
    pub provider_id: i64,
    pub channel_type: cyder_domain::channel::ChannelType,
    pub identity: Option<cyder_domain::channel::FrozenChannelApiIdentity>,
    pub operation: cyder_domain::enums::RequestOperation,
    pub downstream_protocol: DownstreamProtocol,
    pub selection_reason: Option<cyder_domain::request_evidence::ChannelApiSelectionReason>,
    pub selection_failure: Option<cyder_domain::request_evidence::ChannelApiPlanningFailureV2>,
    pub total_count: i64,
    pub eligible_count: i64,
    pub protocol_match_count: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestRequestDiagnosticAcl {
    pub event_id: i64,
    pub allowed: bool,
    pub decision_origin: String,
    pub effect: String,
    pub rule_id: Option<i64>,
    pub rule_scope: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestRequestDiagnosticGovernance {
    pub event_id: i64,
    pub decision: String,
    pub dimension: Option<String>,
    pub limit_value: Option<i64>,
    pub observed_value: Option<i64>,
    pub retry_after_ms: Option<i64>,
    pub failure_kind: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestRequestDiagnosticUsage {
    pub event_id: i64,
    pub reason: String,
    pub affected_fields: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestRequestDiagnosticBilling {
    pub event_id: i64,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestRequestDiagnosticProviderKey {
    pub event_id: i64,
    pub selected: bool,
    pub strategy: String,
    pub eligible_count: i64,
    pub provider_key_id: Option<i64>,
    pub failure_kind: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestRequestDiagnosticPatchEvaluation {
    pub event_id: i64,
    pub provider_id: i64,
    pub request_contract: cyder_domain::channel::ApiRequestContractId,
    pub model_id: Option<i64>,
    pub suffix: Option<String>,
    pub suffix_truncated: Option<bool>,
    pub suffix_original_bytes: Option<i64>,
    pub executable: bool,
    pub relevant_layer_count: i64,
    pub applied_count: i64,
    pub overridden_count: i64,
    pub conflict_count: i64,
    pub failure_kind: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestRequestDiagnosticPatchLayer {
    pub event_id: i64,
    pub variant_id: i64,
    pub version_id: i64,
    pub origin: String,
    pub status: String,
    pub rule_count: i64,
    pub enabled: bool,
    pub tombstone: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestRequestDiagnosticPatchRule {
    pub event_id: i64,
    pub disposition: String,
    pub variant_id: i64,
    pub version_id: i64,
    pub rule_ordinal: u16,
    pub origin: String,
    pub placement: RequestPatchPlacement,
    pub target: String,
    pub target_truncated: bool,
    pub target_original_bytes: i64,
    pub action: RequestPatchOperation,
    pub application_order: Option<i64>,
    pub effective_variant_id: Option<i64>,
    pub effective_version_id: Option<i64>,
    pub effective_rule_ordinal: Option<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestRequestDiagnosticPatchConflict {
    pub event_id: i64,
    pub lower_variant_id: i64,
    pub lower_version_id: i64,
    pub lower_rule_ordinal: u16,
    pub lower_origin: String,
    pub higher_variant_id: i64,
    pub higher_version_id: i64,
    pub higher_rule_ordinal: u16,
    pub higher_origin: String,
    pub placement: RequestPatchPlacement,
    pub lower_target: String,
    pub lower_target_truncated: bool,
    pub lower_target_original_bytes: i64,
    pub higher_target: String,
    pub higher_target_truncated: bool,
    pub higher_target_original_bytes: i64,
    pub target_relation: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestRequestDiagnosticTransformSegment {
    pub event_id: i64,
    pub segment: String,
    pub total_fact_count: i64,
    pub internal_retained_count: i64,
    pub internal_dropped_count: i64,
    pub issue_group_retained_count: i64,
    pub omitted_fatal_issue_fact_count: i64,
    pub omitted_reject_issue_fact_count: i64,
    pub omitted_major_loss_issue_fact_count: i64,
    pub omitted_observation_degraded_issue_fact_count: i64,
    pub omitted_minor_loss_issue_fact_count: i64,
    pub passthrough_count: i64,
    pub lossless_count: i64,
    pub controlled_loss_minor_count: i64,
    pub controlled_loss_major_count: i64,
    pub explicit_reject_count: i64,
    pub fatal_error_count: i64,
    pub observation_degraded_count: i64,
    pub highest_outcome: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestRequestDiagnosticTransformIssue {
    pub event_id: i64,
    pub segment: String,
    pub phase: String,
    pub semantic_unit: String,
    pub outcome: String,
    pub action: String,
    pub reason_code: String,
    pub occurrence_count: i64,
    pub first_internal_sequence: i64,
    pub failure_origin: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestRequestDiagnosticTruncation {
    pub event_id: i64,
    pub event_limit: i64,
    pub observed: i64,
    pub recorded: i64,
    pub omitted: i64,
    pub omitted_applied: i64,
    pub omitted_overridden: i64,
    pub omitted_conflict: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestRequestDiagnosticRows {
    pub diagnostic: TestRequestDiagnostic,
    pub events: Vec<TestRequestDiagnosticEvent>,
    pub channel_apis: Vec<TestRequestDiagnosticChannelApi>,
    pub acls: Vec<TestRequestDiagnosticAcl>,
    pub governance: Vec<TestRequestDiagnosticGovernance>,
    pub usage: Vec<TestRequestDiagnosticUsage>,
    pub billing: Vec<TestRequestDiagnosticBilling>,
    pub provider_keys: Vec<TestRequestDiagnosticProviderKey>,
    pub patch_evaluations: Vec<TestRequestDiagnosticPatchEvaluation>,
    pub patch_layers: Vec<TestRequestDiagnosticPatchLayer>,
    pub patch_rules: Vec<TestRequestDiagnosticPatchRule>,
    pub patch_conflicts: Vec<TestRequestDiagnosticPatchConflict>,
    pub transform_segments: Vec<TestRequestDiagnosticTransformSegment>,
    pub transform_issues: Vec<TestRequestDiagnosticTransformIssue>,
    pub truncations: Vec<TestRequestDiagnosticTruncation>,
}

impl TestRequestDiagnosticRows {
    pub(crate) fn try_from_terminal_store(
        diagnostic: TestRequestDiagnostic,
    ) -> Result<Self, DiagnosticTimelineError> {
        let timeline = DiagnosticTimelineV3::decode(
            u32::try_from(diagnostic.payload_schema_version)
                .map_err(|_| DiagnosticTimelineError::UnsupportedSchemaVersion)?,
            &diagnostic.timeline_payload,
        )?;
        let mut rows = Self {
            diagnostic,
            events: Vec::new(),
            channel_apis: Vec::new(),
            acls: Vec::new(),
            governance: Vec::new(),
            usage: Vec::new(),
            billing: Vec::new(),
            provider_keys: Vec::new(),
            patch_evaluations: Vec::new(),
            patch_layers: Vec::new(),
            patch_rules: Vec::new(),
            patch_conflicts: Vec::new(),
            transform_segments: Vec::new(),
            transform_issues: Vec::new(),
            truncations: Vec::new(),
        };

        for event in timeline.events() {
            let event_id = i64::from(event.sequence());
            rows.events.push(TestRequestDiagnosticEvent {
                event_id,
                request_id: event.request_id().as_str().to_string(),
                request_record_id: rows.diagnostic.request_record_id,
                sequence: i32::from(event.sequence()),
                scope: event.scope().as_str().to_string(),
                stage: event.stage(),
                kind: event.kind().as_str().to_string(),
                event_schema_version: i32::from(event.event_schema_version()),
                occurred_after_ms: event.occurred_after_ms(),
                summary: event.summary().value().to_string(),
                summary_truncated: event.summary().truncated(),
                summary_original_bytes: count_i64(event.summary().original_bytes())?,
            });
            rows.push_detail(event_id, event.detail())?;
        }
        Ok(rows)
    }

    fn push_detail(
        &mut self,
        event_id: i64,
        detail: &DiagnosticDetailV5,
    ) -> Result<(), DiagnosticTimelineError> {
        match detail {
            DiagnosticDetailV5::ChannelApiSelected(detail) => {
                self.channel_apis.push(TestRequestDiagnosticChannelApi {
                    event_id,
                    selected: true,
                    provider_id: detail.identity.provider_id(),
                    channel_type: detail.identity.api().channel_type,
                    identity: Some(detail.identity),
                    operation: detail.identity.request_contract().operation(),
                    downstream_protocol: detail.downstream_protocol,
                    selection_reason: Some(detail.reason),
                    selection_failure: None,
                    total_count: i64::from(detail.total_count),
                    eligible_count: i64::from(detail.eligible_count),
                    protocol_match_count: i64::from(detail.protocol_match_count),
                });
            }
            DiagnosticDetailV5::ChannelApiPlanningFailed(detail) => {
                self.channel_apis.push(TestRequestDiagnosticChannelApi {
                    event_id,
                    selected: false,
                    provider_id: detail.provider_id,
                    channel_type: detail.channel_type,
                    identity: None,
                    operation: detail.operation,
                    downstream_protocol: detail.downstream_protocol,
                    selection_reason: None,
                    selection_failure: Some(detail.failure),
                    total_count: i64::from(detail.total_count),
                    eligible_count: i64::from(detail.eligible_count),
                    protocol_match_count: i64::from(detail.protocol_match_count),
                });
            }
            DiagnosticDetailV5::AclAllowed(detail) | DiagnosticDetailV5::AclDenied(detail) => {
                self.acls.push(TestRequestDiagnosticAcl {
                    event_id,
                    allowed: matches!(
                        detail.effect,
                        cyder_domain::request_evidence::AclEffectV1::Allow
                    ),
                    decision_origin: detail.origin.as_str().to_string(),
                    effect: detail.effect.as_str().to_string(),
                    rule_id: detail.rule_id,
                    rule_scope: detail.rule_scope.map(|scope| scope.as_str().to_string()),
                });
            }
            DiagnosticDetailV5::GovernanceAdmitted => {
                self.governance.push(TestRequestDiagnosticGovernance {
                    event_id,
                    decision: "ADMITTED".to_string(),
                    dimension: None,
                    limit_value: None,
                    observed_value: None,
                    retry_after_ms: None,
                    failure_kind: None,
                });
            }
            DiagnosticDetailV5::GovernanceRejected(detail) => {
                self.governance.push(TestRequestDiagnosticGovernance {
                    event_id,
                    decision: "REJECTED".to_string(),
                    dimension: Some(detail.dimension.as_str().to_string()),
                    limit_value: Some(detail.limit),
                    observed_value: Some(detail.observed),
                    retry_after_ms: detail.retry_after_ms,
                    failure_kind: None,
                });
            }
            DiagnosticDetailV5::GovernanceFailed(detail) => {
                self.governance.push(TestRequestDiagnosticGovernance {
                    event_id,
                    decision: "FAILED".to_string(),
                    dimension: None,
                    limit_value: None,
                    observed_value: None,
                    retry_after_ms: None,
                    failure_kind: Some(detail.failure.as_str().to_string()),
                });
            }
            DiagnosticDetailV5::UsageObservationDegraded(detail) => {
                self.usage.push(TestRequestDiagnosticUsage {
                    event_id,
                    reason: detail.reason.as_str().to_string(),
                    affected_fields: i64::from(detail.affected_fields.bits()),
                });
            }
            DiagnosticDetailV5::BillingDecision(detail) => {
                self.billing.push(TestRequestDiagnosticBilling {
                    event_id,
                    reason: detail.reason.as_str().to_string(),
                });
            }
            DiagnosticDetailV5::ProviderKeySelected(detail) => {
                self.provider_keys.push(TestRequestDiagnosticProviderKey {
                    event_id,
                    selected: true,
                    strategy: detail.strategy.as_str().to_string(),
                    eligible_count: i64::from(detail.eligible_count),
                    provider_key_id: Some(detail.provider_key_id),
                    failure_kind: None,
                });
            }
            DiagnosticDetailV5::ProviderKeySelectionFailed(detail) => {
                self.provider_keys.push(TestRequestDiagnosticProviderKey {
                    event_id,
                    selected: false,
                    strategy: detail.strategy.as_str().to_string(),
                    eligible_count: i64::from(detail.eligible_count),
                    provider_key_id: None,
                    failure_kind: Some(detail.failure.as_str().to_string()),
                });
            }
            DiagnosticDetailV5::PatchEvaluated(detail) => {
                let (suffix, suffix_truncated, suffix_original_bytes) =
                    optional_text(&detail.suffix)?;
                self.patch_evaluations
                    .push(TestRequestDiagnosticPatchEvaluation {
                        event_id,
                        provider_id: detail.provider_id,
                        request_contract: detail.request_contract,
                        model_id: detail.model_id,
                        suffix,
                        suffix_truncated,
                        suffix_original_bytes,
                        executable: detail.executable,
                        relevant_layer_count: i64::from(detail.relevant_layer_count),
                        applied_count: i64::from(detail.applied_count),
                        overridden_count: i64::from(detail.overridden_count),
                        conflict_count: i64::from(detail.conflict_count),
                        failure_kind: detail.failure.map(|failure| failure.as_str().to_string()),
                    });
            }
            DiagnosticDetailV5::PatchLayer(detail) => {
                self.patch_layers.push(TestRequestDiagnosticPatchLayer {
                    event_id,
                    variant_id: detail.variant_id,
                    version_id: detail.version_id,
                    origin: detail.origin.as_str().to_string(),
                    status: detail.status.as_str().to_string(),
                    rule_count: i64::from(detail.rule_count),
                    enabled: detail.enabled,
                    tombstone: detail.tombstone,
                });
            }
            DiagnosticDetailV5::PatchRuleApplied(detail) => {
                self.patch_rules.push(TestRequestDiagnosticPatchRule {
                    event_id,
                    disposition: "APPLIED".to_string(),
                    variant_id: detail.variant_id,
                    version_id: detail.version_id,
                    rule_ordinal: detail.rule_ordinal,
                    origin: detail.origin.as_str().to_string(),
                    placement: detail.placement,
                    target: detail.target.value().to_string(),
                    target_truncated: detail.target.truncated(),
                    target_original_bytes: count_i64(detail.target.original_bytes())?,
                    action: detail.action,
                    application_order: Some(i64::from(detail.application_order)),
                    effective_variant_id: None,
                    effective_version_id: None,
                    effective_rule_ordinal: None,
                });
            }
            DiagnosticDetailV5::PatchRuleOverridden(detail) => {
                self.patch_rules.push(TestRequestDiagnosticPatchRule {
                    event_id,
                    disposition: "OVERRIDDEN".to_string(),
                    variant_id: detail.variant_id,
                    version_id: detail.version_id,
                    rule_ordinal: detail.rule_ordinal,
                    origin: detail.origin.as_str().to_string(),
                    placement: detail.placement,
                    target: detail.target.value().to_string(),
                    target_truncated: detail.target.truncated(),
                    target_original_bytes: count_i64(detail.target.original_bytes())?,
                    action: detail.action,
                    application_order: None,
                    effective_variant_id: Some(detail.effective_variant_id),
                    effective_version_id: Some(detail.effective_version_id),
                    effective_rule_ordinal: Some(detail.effective_rule_ordinal),
                });
            }
            DiagnosticDetailV5::PatchConflict(detail) => {
                self.patch_conflicts
                    .push(TestRequestDiagnosticPatchConflict {
                        event_id,
                        lower_variant_id: detail.lower_variant_id,
                        lower_version_id: detail.lower_version_id,
                        lower_rule_ordinal: detail.lower_rule_ordinal,
                        lower_origin: detail.lower_origin.as_str().to_string(),
                        higher_variant_id: detail.higher_variant_id,
                        higher_version_id: detail.higher_version_id,
                        higher_rule_ordinal: detail.higher_rule_ordinal,
                        higher_origin: detail.higher_origin.as_str().to_string(),
                        placement: detail.placement,
                        lower_target: detail.lower_target.value().to_string(),
                        lower_target_truncated: detail.lower_target.truncated(),
                        lower_target_original_bytes: count_i64(
                            detail.lower_target.original_bytes(),
                        )?,
                        higher_target: detail.higher_target.value().to_string(),
                        higher_target_truncated: detail.higher_target.truncated(),
                        higher_target_original_bytes: count_i64(
                            detail.higher_target.original_bytes(),
                        )?,
                        target_relation: detail.target_relation.as_str().to_string(),
                    });
            }
            DiagnosticDetailV5::TransformSegmentSummarized(detail) => {
                self.transform_segments
                    .push(TestRequestDiagnosticTransformSegment {
                        event_id,
                        segment: detail.segment.as_str().to_string(),
                        total_fact_count: count_i64(detail.total_fact_count)?,
                        internal_retained_count: i64::from(detail.internal_retained_count),
                        internal_dropped_count: count_i64(detail.internal_dropped_count)?,
                        issue_group_retained_count: i64::from(detail.issue_group_retained_count),
                        omitted_fatal_issue_fact_count: count_i64(
                            detail.omitted_fatal_issue_fact_count,
                        )?,
                        omitted_reject_issue_fact_count: count_i64(
                            detail.omitted_reject_issue_fact_count,
                        )?,
                        omitted_major_loss_issue_fact_count: count_i64(
                            detail.omitted_major_loss_issue_fact_count,
                        )?,
                        omitted_observation_degraded_issue_fact_count: count_i64(
                            detail.omitted_observation_degraded_issue_fact_count,
                        )?,
                        omitted_minor_loss_issue_fact_count: count_i64(
                            detail.omitted_minor_loss_issue_fact_count,
                        )?,
                        passthrough_count: count_i64(detail.passthrough_count)?,
                        lossless_count: count_i64(detail.lossless_count)?,
                        controlled_loss_minor_count: count_i64(detail.controlled_loss_minor_count)?,
                        controlled_loss_major_count: count_i64(detail.controlled_loss_major_count)?,
                        explicit_reject_count: count_i64(detail.explicit_reject_count)?,
                        fatal_error_count: count_i64(detail.fatal_error_count)?,
                        observation_degraded_count: count_i64(detail.observation_degraded_count)?,
                        highest_outcome: evidence_enum(detail.highest_outcome.as_str()),
                    });
            }
            DiagnosticDetailV5::TransformIssueGrouped(detail) => {
                self.transform_issues
                    .push(TestRequestDiagnosticTransformIssue {
                        event_id,
                        segment: detail.segment.as_str().to_string(),
                        phase: evidence_enum(detail.phase.as_str()),
                        semantic_unit: evidence_enum(detail.semantic_unit.as_str()),
                        outcome: evidence_enum(detail.outcome.as_str()),
                        action: evidence_enum(detail.action.as_str()),
                        reason_code: evidence_enum(detail.reason_code.as_str()),
                        occurrence_count: count_i64(detail.occurrence_count)?,
                        first_internal_sequence: count_i64(detail.first_internal_sequence)?,
                        failure_origin: detail
                            .failure_origin
                            .map(|origin| evidence_enum(origin.as_str())),
                    });
            }
            DiagnosticDetailV5::CollectionTruncated(detail) => {
                self.truncations.push(TestRequestDiagnosticTruncation {
                    event_id,
                    event_limit: i64::from(detail.limit),
                    observed: count_i64(detail.observed)?,
                    recorded: i64::from(detail.recorded),
                    omitted: count_i64(detail.omitted)?,
                    omitted_applied: count_i64(detail.omitted_applied)?,
                    omitted_overridden: count_i64(detail.omitted_overridden)?,
                    omitted_conflict: count_i64(detail.omitted_conflict)?,
                });
            }
        }
        Ok(())
    }
}

fn count_i64(value: impl TryInto<i64>) -> Result<i64, DiagnosticTimelineError> {
    value
        .try_into()
        .map_err(|_| DiagnosticTimelineError::InvalidCollection)
}

fn evidence_enum(value: &str) -> String {
    value.to_ascii_uppercase()
}

fn optional_text(
    text: &Option<cyder_domain::request_evidence::DiagnosticTextV1>,
) -> Result<(Option<String>, Option<bool>, Option<i64>), DiagnosticTimelineError> {
    text.as_ref().map_or(Ok((None, None, None)), |text| {
        Ok((
            Some(text.value().to_string()),
            Some(text.truncated()),
            Some(count_i64(text.original_bytes())?),
        ))
    })
}

pub(crate) fn test_id_generator() -> &'static Arc<cyder_domain::id::IdGenerator> {
    static GENERATOR: OnceLock<Arc<cyder_domain::id::IdGenerator>> = OnceLock::new();
    GENERATOR.get_or_init(|| Arc::new(cyder_domain::id::IdGenerator::new(0)))
}

pub fn process_peak_resident_kib() -> Option<u64> {
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

struct TestDatabaseInner {
    _temp_dir: Option<TempDir>,
    db_url: String,
    runtime: Arc<DatabaseRuntime>,
    pool_size: u32,
}

#[derive(QueryableByName)]
struct DatabaseNameRow {
    #[diesel(sql_type = Text)]
    name: String,
}

#[derive(QueryableByName)]
struct PostgresIdentityRow {
    #[diesel(sql_type = Text)]
    database_name: String,
    #[diesel(sql_type = Text)]
    user_name: String,
    #[diesel(sql_type = Text)]
    server_version_num: String,
}

#[derive(QueryableByName)]
struct SqliteQueryPlanRow {
    #[diesel(sql_type = Integer)]
    #[diesel(column_name = id)]
    _id: i32,
    #[diesel(sql_type = Integer)]
    #[diesel(column_name = parent)]
    _parent: i32,
    #[diesel(sql_type = Integer)]
    #[diesel(column_name = notused)]
    _not_used: i32,
    #[diesel(sql_type = Text)]
    detail: String,
}

#[derive(QueryableByName)]
struct PostgresQueryPlanRow {
    #[diesel(sql_type = Text)]
    #[diesel(column_name = "QUERY PLAN")]
    detail: String,
}

#[derive(QueryableByName)]
struct PostgresDatabaseSizeRow {
    #[diesel(sql_type = BigInt)]
    bytes: i64,
}

#[derive(QueryableByName)]
struct FixtureCountRow {
    #[diesel(sql_type = BigInt)]
    count: i64,
}

#[derive(Clone)]
pub struct TestDatabase {
    inner: Arc<TestDatabaseInner>,
}

#[derive(Clone, Default)]
pub struct TestQueryCounter {
    queries: Arc<std::sync::atomic::AtomicU64>,
    coverage: Arc<std::sync::atomic::AtomicUsize>,
}

impl TestQueryCounter {
    pub fn queries(&self) -> u64 {
        self.queries.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn covered_connections(&self) -> usize {
        self.coverage.load(std::sync::atomic::Ordering::Relaxed)
    }
}

struct TestQueryRegistration(TestQueryCounter);

impl diesel::connection::Instrumentation for TestQueryRegistration {
    fn on_connection_event(&mut self, event: diesel::connection::InstrumentationEvent<'_>) {
        if matches!(
            event,
            diesel::connection::InstrumentationEvent::StartQuery { .. }
        ) {
            self.0
                .queries
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

impl Drop for TestQueryRegistration {
    fn drop(&mut self) {
        self.0
            .coverage
            .fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

pub struct TestPostgresAdvisoryLock {
    release: Option<std::sync::mpsc::Sender<()>>,
    task: tokio::task::JoinHandle<()>,
}

impl TestPostgresAdvisoryLock {
    pub async fn acquire(database_url: String, lock_id: i64) -> Self {
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let task = tokio::task::spawn_blocking(move || {
            let mut connection = PgConnection::establish(&database_url)
                .expect("PostgreSQL test advisory lock connection should establish");
            connection
                .batch_execute(&format!("SELECT pg_advisory_lock({lock_id});"))
                .expect("PostgreSQL test advisory lock should acquire");
            let _ = started_tx.send(());
            let _ = release_rx.recv();
            connection
                .batch_execute(&format!("SELECT pg_advisory_unlock({lock_id});"))
                .expect("PostgreSQL test advisory lock should release");
        });
        started_rx
            .await
            .expect("PostgreSQL test advisory lock holder should start");
        Self {
            release: Some(release_tx),
            task,
        }
    }

    pub async fn release(mut self) {
        self.release
            .take()
            .expect("PostgreSQL test advisory lock release should be single-use")
            .send(())
            .expect("PostgreSQL test advisory lock holder should remain alive");
        self.task
            .await
            .expect("PostgreSQL test advisory lock task should join");
    }
}

impl TestDatabase {
    pub fn reset_dedicated_postgres_schema(database_url: &str, expected_database_name: &str) {
        let mut connection = PgConnection::establish(database_url)
            .expect("dedicated postgres smoke database should be reachable");
        let database_name = diesel::sql_query("SELECT current_database()::text AS name")
            .get_result::<DatabaseNameRow>(&mut connection)
            .expect("postgres database name should query")
            .name;
        assert_eq!(database_name, expected_database_name);
        connection
            .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
            .expect("postgres smoke schema should reset");
    }

    pub fn reset_dedicated_postgres17_schema(
        database_url: &str,
        expected_database_name: &str,
        expected_user_name: &str,
    ) -> String {
        let mut connection = PgConnection::establish(database_url)
            .expect("dedicated PostgreSQL 17 boundary database should be reachable");
        let identity = diesel::sql_query(
            "SELECT current_database()::text AS database_name, \
                    current_user::text AS user_name, \
                    current_setting('server_version_num')::text AS server_version_num",
        )
        .get_result::<PostgresIdentityRow>(&mut connection)
        .expect("dedicated PostgreSQL 17 boundary identity should query");
        assert_eq!(identity.database_name, expected_database_name);
        assert_eq!(identity.user_name, expected_user_name);
        let version_number = identity
            .server_version_num
            .parse::<u32>()
            .expect("PostgreSQL server_version_num should be numeric");
        assert_eq!(
            version_number / 10_000,
            17,
            "boundary database must be PG17"
        );
        connection
            .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
            .expect("PostgreSQL 17 boundary schema should reset");
        identity.server_version_num
    }

    pub async fn new_sqlite(file_name: &str, pool_size: u32, config: DatabaseIoConfig) -> Self {
        let temp_dir = tempfile::tempdir().expect("async test database directory should create");
        let db_url = temp_dir
            .path()
            .join(file_name)
            .to_string_lossy()
            .into_owned();
        let startup = StartupDatabaseConnection::establish(&db_url, config.sqlite_busy_timeout())
            .expect("async test startup database should establish");
        drop(startup);
        let runtime = Arc::new(
            DatabaseRuntime::connect(&db_url, pool_size, config, Arc::clone(test_id_generator()))
                .await
                .expect("async test database runtime should connect"),
        );
        Self {
            inner: Arc::new(TestDatabaseInner {
                _temp_dir: Some(temp_dir),
                db_url,
                runtime,
                pool_size,
            }),
        }
    }

    /// Opens a SQLite database produced by an offline maintenance flow while
    /// retaining ownership of its temporary directory for the runtime's life.
    pub async fn from_existing_sqlite(
        temp_dir: TempDir,
        db_url: String,
        pool_size: u32,
        config: DatabaseIoConfig,
    ) -> Self {
        assert!(
            std::path::Path::new(&db_url).is_file(),
            "existing SQLite test database must already exist"
        );
        let startup = StartupDatabaseConnection::establish(&db_url, config.sqlite_busy_timeout())
            .expect("existing SQLite test startup database should establish");
        drop(startup);
        let runtime = Arc::new(
            DatabaseRuntime::connect(&db_url, pool_size, config, Arc::clone(test_id_generator()))
                .await
                .expect("existing SQLite test database runtime should connect"),
        );
        Self {
            inner: Arc::new(TestDatabaseInner {
                _temp_dir: Some(temp_dir),
                db_url,
                runtime,
                pool_size,
            }),
        }
    }

    pub async fn new_sqlite_default(file_name: &str) -> Self {
        Self::new_sqlite(
            file_name,
            DEFAULT_TEST_DATABASE_POOL_SIZE,
            DatabaseIoConfig::default(),
        )
        .await
    }

    pub async fn new_postgres(database_url: &str) -> Self {
        Self::new_postgres_with_config(
            database_url,
            DEFAULT_TEST_DATABASE_POOL_SIZE,
            DatabaseIoConfig::default(),
        )
        .await
    }

    pub async fn new_postgres_with_config(
        database_url: &str,
        pool_size: u32,
        config: DatabaseIoConfig,
    ) -> Self {
        let startup =
            StartupDatabaseConnection::establish(database_url, config.sqlite_busy_timeout())
                .expect("test PostgreSQL startup database should establish");
        drop(startup);
        let runtime = Arc::new(
            DatabaseRuntime::connect(
                database_url,
                pool_size,
                config,
                Arc::clone(test_id_generator()),
            )
            .await
            .expect("test PostgreSQL runtime should connect"),
        );
        Self {
            inner: Arc::new(TestDatabaseInner {
                _temp_dir: None,
                db_url: database_url.to_string(),
                runtime,
                pool_size,
            }),
        }
    }

    pub fn runtime(&self) -> Arc<DatabaseRuntime> {
        Arc::clone(&self.inner.runtime)
    }

    /// Instrument every connection of this isolated test pool, without global hooks.
    /// Install while idle and assert coverage after each measured operation: a pool
    /// replacement must invalidate the measurement instead of silently undercounting.
    pub async fn query_counter(&self) -> TestQueryCounter {
        use diesel_async::AsyncConnection;
        use std::sync::atomic::Ordering;
        let counter = TestQueryCounter::default();
        let barrier = Arc::new(tokio::sync::Barrier::new(self.inner.pool_size as usize));
        let results = futures::future::join_all((0..self.inner.pool_size).map(|_| {
            let barrier = Arc::clone(&barrier);
            let counter = counter.clone();
            self.inner
                .runtime
                .run_db(DatabaseWorkload::Foreground, move |connection| {
                    Box::pin(async move {
                        counter.coverage.fetch_add(1, Ordering::Relaxed);
                        let registration = TestQueryRegistration(counter);
                        match connection {
                            RuntimeConnection::Postgres(connection) => {
                                connection.set_instrumentation(registration)
                            }
                            RuntimeConnection::Sqlite(connection) => {
                                connection.set_instrumentation(registration)
                            }
                        }
                        barrier.wait().await;
                        Ok(())
                    })
                })
        }))
        .await;
        for result in results {
            result.expect("test pool instrumentation must cover every connection");
        }
        assert_eq!(counter.covered_connections(), self.inner.pool_size as usize);
        counter
    }

    pub fn database_url(&self) -> &str {
        &self.inner.db_url
    }

    /// Read small fixture counts without moving raw SQL into service tests.
    /// Table identifiers are test-owned, never user input or SQL expressions.
    pub fn fixture_row_counts(&self, tables: &[&str]) -> Vec<i64> {
        let mut connection = self.startup_connection();
        tables
            .iter()
            .map(|table| {
                assert!(
                    !table.is_empty()
                        && table.bytes().all(|byte| {
                            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'
                        }),
                    "fixture table must be a simple identifier"
                );
                let sql = format!("SELECT COUNT(*) AS count FROM \"{table}\"");
                match connection.backend_mut() {
                    StartupDatabaseBackend::Sqlite(connection) => {
                        diesel::sql_query(sql).get_result::<FixtureCountRow>(connection)
                    }
                    StartupDatabaseBackend::Postgres(connection) => {
                        diesel::sql_query(sql).get_result::<FixtureCountRow>(connection)
                    }
                }
                .expect("fixture table count should query")
                .count
            })
            .collect()
    }

    pub fn startup_connection(&self) -> StartupDatabaseConnection {
        StartupDatabaseConnection::establish(
            &self.inner.db_url,
            DatabaseIoConfig::default().sqlite_busy_timeout(),
        )
        .unwrap_or_else(|error| panic!("test startup connection should establish: {error}"))
    }

    pub async fn execute_unbounded_fixture_batch(&self, statement: impl Into<String>) {
        let database_url = self.inner.db_url.clone();
        let backend = self.inner.runtime.backend();
        let statement = statement.into();
        tokio::task::spawn_blocking(move || match backend {
            DatabaseBackendKind::Postgres => PgConnection::establish(&database_url)
                .expect("PostgreSQL scale fixture connection should establish")
                .batch_execute(&statement)
                .expect("PostgreSQL scale fixture should load"),
            DatabaseBackendKind::Sqlite => {
                let mut connection = SqliteConnection::establish(&database_url)
                    .expect("SQLite scale fixture connection should establish");
                connection
                    .batch_execute(&format!(
                        "PRAGMA busy_timeout = {};{statement}",
                        DatabaseIoConfig::default()
                            .sqlite_busy_timeout()
                            .as_millis()
                    ))
                    .expect("SQLite scale fixture should load");
            }
        })
        .await
        .expect("scale fixture blocking task should join");
    }

    /// Corrupt one immutable Provider Version inside an isolated test database,
    /// restoring the production immutability trigger in the same transaction.
    pub async fn replace_provider_version_config_json_for_test(
        &self,
        provider_version_id: i64,
        config_json: &str,
    ) {
        assert!(
            provider_version_id > 0,
            "Provider Version ID must be positive"
        );
        let escaped = config_json.replace('\'', "''");
        let statement = match self.inner.runtime.backend() {
            super::runtime::DatabaseBackendKind::Sqlite => format!(
                "BEGIN;\
                 DROP TRIGGER trg_immutable_provider_version_update;\
                 UPDATE provider_version SET config_json = '{escaped}' WHERE id = {provider_version_id};\
                 CREATE TRIGGER trg_immutable_provider_version_update BEFORE UPDATE ON provider_version \
                 BEGIN SELECT RAISE(ABORT, 'provider_version is immutable'); END;\
                 COMMIT;"
            ),
            super::runtime::DatabaseBackendKind::Postgres => format!(
                "BEGIN;\
                 DROP TRIGGER trg_immutable_provider_version ON provider_version;\
                 UPDATE provider_version SET config_json = '{escaped}' WHERE id = {provider_version_id};\
                 CREATE TRIGGER trg_immutable_provider_version BEFORE UPDATE OR DELETE ON provider_version \
                 FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();\
                 COMMIT;"
            ),
        };
        self.execute_unbounded_fixture_batch(statement).await;
    }

    /// Replace the type and config of one immutable Provider Version inside an
    /// isolated test database, restoring the production immutability trigger in
    /// the same transaction.
    pub async fn replace_provider_version_channel_for_test(
        &self,
        provider_version_id: i64,
        channel_type: &str,
        config_json: &str,
    ) {
        assert!(
            provider_version_id > 0,
            "Provider Version ID must be positive"
        );
        let escaped_type = channel_type.replace('\'', "''");
        let escaped_config = config_json.replace('\'', "''");
        let statement = match self.inner.runtime.backend() {
            super::runtime::DatabaseBackendKind::Sqlite => format!(
                "BEGIN;\
                 DROP TRIGGER trg_immutable_provider_version_update;\
                 UPDATE provider_version SET channel_type = '{escaped_type}', config_json = '{escaped_config}' WHERE id = {provider_version_id};\
                 CREATE TRIGGER trg_immutable_provider_version_update BEFORE UPDATE ON provider_version \
                 BEGIN SELECT RAISE(ABORT, 'provider_version is immutable'); END;\
                 COMMIT;"
            ),
            super::runtime::DatabaseBackendKind::Postgres => format!(
                "BEGIN;\
                 DROP TRIGGER trg_immutable_provider_version ON provider_version;\
                 UPDATE provider_version SET channel_type = '{escaped_type}', config_json = '{escaped_config}' WHERE id = {provider_version_id};\
                 CREATE TRIGGER trg_immutable_provider_version BEFORE UPDATE OR DELETE ON provider_version \
                 FOR EACH ROW EXECUTE FUNCTION r101_reject_mutation();\
                 COMMIT;"
            ),
        };
        match self.inner.runtime.backend() {
            super::runtime::DatabaseBackendKind::Sqlite => self
                .execute_sqlite_batch(statement)
                .await
                .expect("SQLite Provider-channel fixture mutation should succeed"),
            super::runtime::DatabaseBackendKind::Postgres => {
                self.execute_unbounded_fixture_batch(statement).await;
            }
        }
    }

    /// Replace one immutable Model kind inside an isolated test database while
    /// restoring the production identity trigger in the same transaction.
    pub async fn replace_model_kind_for_test(&self, model_id: i64, model_kind: &str) {
        assert!(model_id > 0, "Model ID must be positive");
        let escaped_kind = model_kind.replace('\'', "''");
        let statement = match self.inner.runtime.backend() {
            super::runtime::DatabaseBackendKind::Sqlite => format!(
                "BEGIN;\
                 DROP TRIGGER trg_model_identity;\
                 UPDATE model SET model_kind = '{escaped_kind}' WHERE id = {model_id};\
                 CREATE TRIGGER trg_model_identity BEFORE UPDATE ON model \
                 WHEN NEW.id <> OLD.id OR NEW.provider_id <> OLD.provider_id OR NEW.model_kind <> OLD.model_kind \
                 OR NEW.created_at <> OLD.created_at OR NEW.revision < OLD.revision \
                 BEGIN SELECT RAISE(ABORT, 'Model identity is immutable'); END;\
                 COMMIT;"
            ),
            super::runtime::DatabaseBackendKind::Postgres => format!(
                "BEGIN;\
                 DROP TRIGGER trg_model_identity ON model;\
                 UPDATE model SET model_kind = '{escaped_kind}' WHERE id = {model_id};\
                 CREATE TRIGGER trg_model_identity BEFORE UPDATE ON model FOR EACH ROW \
                 EXECUTE FUNCTION r101_allow_only_columns('current_version_id', 'current_public_name', 'billing_mode', 'current_rate_card_id', 'revision', 'deleted_at', 'updated_at');\
                 COMMIT;"
            ),
        };
        match self.inner.runtime.backend() {
            super::runtime::DatabaseBackendKind::Sqlite => self
                .execute_sqlite_batch(statement)
                .await
                .expect("SQLite Model-kind fixture mutation should succeed"),
            super::runtime::DatabaseBackendKind::Postgres => {
                self.execute_unbounded_fixture_batch(statement).await;
            }
        }
    }

    /// Seed the immutable identities referenced by the shared terminal Evidence fixture.
    /// The fixture remains deliberately small and uses the same Root/Version ownership
    /// graph on SQLite and PostgreSQL.
    pub async fn seed_terminal_evidence_identity_fixture(&self) {
        // SQL-only persistence identities: these dummy Secret bytes are not an
        // authentication or cryptography fixture.
        let binary_literal = match self.inner.runtime.backend() {
            super::runtime::DatabaseBackendKind::Postgres => "decode('01020304', 'hex')",
            super::runtime::DatabaseBackendKind::Sqlite => "X'01020304'",
        };
        self.execute_unbounded_fixture_batch(format!(
            r#"BEGIN;
             INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,deleted_at,created_at,updated_at)
                VALUES(201,202,'provider-key','deleted-later-provider',0,NULL,1,1);
             INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,channel_type,config_structure_version,config_json,created_at)
                VALUES(202,201,1,'deleted-later-provider',TRUE,'QUEUE','OPENAI',1,'{{"base_url_override":null,"use_proxy":false}}',1);
             INSERT INTO provider_credential(id,provider_id,credential_form,description,key_prefix,key_last4,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,secret_hmac,is_enabled,deleted_at,created_at,updated_at)
                VALUES(501,201,'API_KEY',NULL,'sk-test','test',{binary_literal},{binary_literal},1,'ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff','eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee',TRUE,NULL,1,1);
             INSERT INTO model(id,provider_id,current_version_id,current_public_name,model_kind,billing_mode,current_rate_card_id,revision,deleted_at,created_at,updated_at)
                VALUES(301,201,302,'gateway-model','CHAT','FREE',NULL,0,NULL,1,1);
             INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at)
                VALUES(302,301,201,1,'gateway-model','upstream-model',TRUE,TRUE,1);
             INSERT INTO logical_model(id,current_version_id,current_public_name,model_kind,description,revision,deleted_at,created_at,updated_at)
                VALUES(601,602,'public-model','CHAT',NULL,0,NULL,1,1);
             INSERT INTO logical_model_version(id,logical_model_id,version_no,public_name,target_model_id,is_enabled,created_at)
                VALUES(602,601,7,'public-model',301,TRUE,1);
             INSERT INTO api_key(id,current_version_id,current_name,description,revision,deleted_at,created_at,updated_at)
                VALUES(101,102,'deleted-later-api-key',NULL,0,NULL,1,1);
             INSERT INTO api_key_version(id,api_key_id,version_no,name,is_enabled,expires_at,default_action,rate_limit_rpm,max_concurrent_requests,quota_daily_requests,quota_daily_tokens,quota_monthly_tokens,created_at)
                VALUES(102,101,1,'deleted-later-api-key',TRUE,NULL,'ALLOW',NULL,NULL,NULL,NULL,NULL,1);
             INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_prefix,key_last4,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,created_at,revoked_at)
                VALUES(103,101,'ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff','cyde','last',NULL,NULL,NULL,NULL,1,NULL);
             COMMIT;"#
        )).await;
    }

    pub async fn execute_sqlite_batch(&self, statement: impl Into<String>) -> crate::DbResult<()> {
        let statement = statement.into();
        self.inner
            .runtime
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let RuntimeConnection::Sqlite(connection) = connection else {
                        return Err(crate::error::PersistenceError::InternalServerError(Some(
                            "SQLite test fixture used with a non-SQLite runtime".to_string(),
                        )));
                    };
                    diesel_async::SimpleAsyncConnection::batch_execute(
                        &mut **connection,
                        &statement,
                    )
                    .await
                    .map_err(|error| {
                        crate::error::PersistenceError::DatabaseFatal(Some(format!(
                            "SQLite test fixture statement failed: {error}"
                        )))
                    })
                })
            })
            .await
    }

    pub async fn insert_request_record_fixture(&self, record_id: i64) {
        assert!(record_id > 0 && record_id <= 0xffff_ffff_ffff);
        self.seed_terminal_evidence_identity_fixture().await;
        let statement = format!(
            "INSERT INTO request_record (
                record_id, request_id, api_key_id, api_key_version_id,
                api_key_credential_id, operation, downstream_protocol, upstream_protocol,
                stream_mode, requested_model_name, requested_model_namespace,
                requested_model_variant, status, terminal_stage, visibility, error_code,
                received_at, persisted_at, total_duration_ms,
                upstream_request_sent_after_ms, first_response_body_after_ms,
                first_token_after_ms
             ) VALUES (
                {record_id}, '00000000-0000-0000-0000-{record_id:012x}',
                101, 102, 103, 'GENERATION', 'OPENAI', NULL, 'UNKNOWN',
                'gateway-model', 'PHYSICAL', 'BASE', 'ERROR', 'parse',
                'not_visible', 'invalid_request_error', 100, 110, 10, NULL, NULL, NULL
             )"
        );
        self.execute_batch(statement)
            .await
            .expect("RequestRecord repository fixture should insert");
    }

    pub async fn execute_batch(&self, statement: impl Into<String>) -> crate::DbResult<()> {
        let statement = statement.into();
        self.inner
            .runtime
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    match connection {
                        RuntimeConnection::Postgres(connection) => {
                            diesel_async::SimpleAsyncConnection::batch_execute(
                                &mut **connection,
                                &statement,
                            )
                            .await
                            .map_err(crate::error::PersistenceError::from)
                        }
                        RuntimeConnection::Sqlite(connection) => {
                            diesel_async::SimpleAsyncConnection::batch_execute(
                                &mut **connection,
                                &statement,
                            )
                            .await
                            .map_err(crate::error::PersistenceError::from)
                        }
                    }
                })
            })
            .await
    }

    pub fn sqlite_query_plan(&self, query: &str) -> Vec<String> {
        let mut connection = SqliteConnection::establish(&self.inner.db_url)
            .expect("SQLite query-plan connection should establish");
        diesel::sql_query(format!("EXPLAIN QUERY PLAN {query}"))
            .load::<SqliteQueryPlanRow>(&mut connection)
            .expect("SQLite query plan should load")
            .into_iter()
            .map(|row| row.detail)
            .collect()
    }

    pub fn postgres_query_plan(&self, query: &str) -> Vec<String> {
        let mut connection = PgConnection::establish(&self.inner.db_url)
            .expect("PostgreSQL query-plan connection should establish");
        diesel::sql_query(format!("EXPLAIN {query}"))
            .load::<PostgresQueryPlanRow>(&mut connection)
            .expect("PostgreSQL query plan should load")
            .into_iter()
            .map(|row| row.detail)
            .collect()
    }

    pub fn postgres_database_size_bytes(&self) -> u64 {
        let mut connection = PgConnection::establish(&self.inner.db_url)
            .expect("PostgreSQL database-size connection should establish");
        let bytes =
            diesel::sql_query("SELECT pg_database_size(current_database())::bigint AS bytes")
                .get_result::<PostgresDatabaseSizeRow>(&mut connection)
                .expect("PostgreSQL database size should query")
                .bytes;
        u64::try_from(bytes).expect("PostgreSQL database size should be non-negative")
    }

    /// Current `public` relations only. Unlike `pg_database_size`, this does not
    /// retain bytes from a schema dropped between capacity repetitions.
    pub fn postgres_public_schema_size_bytes(&self) -> u64 {
        let mut connection = PgConnection::establish(&self.inner.db_url)
            .expect("PostgreSQL schema-size connection should establish");
        let bytes = diesel::sql_query(
            "SELECT COALESCE(SUM(pg_total_relation_size(c.oid)), 0)::bigint AS bytes
               FROM pg_class AS c
               JOIN pg_namespace AS n ON n.oid = c.relnamespace
              WHERE n.nspname = 'public' AND c.relkind IN ('r', 'm')",
        )
        .get_result::<PostgresDatabaseSizeRow>(&mut connection)
        .expect("PostgreSQL public schema size should query")
        .bytes;
        u64::try_from(bytes).expect("PostgreSQL public schema size should be non-negative")
    }
}

impl std::ops::Deref for TestDatabase {
    type Target = DatabaseRuntime;

    fn deref(&self) -> &Self::Target {
        self.inner.runtime.as_ref()
    }
}

#[cfg(test)]
mod current_diagnostic_view_tests {
    use super::*;
    use cyder_domain::{
        channel::{ApiRequestContractId, ChannelApiId, ChannelType},
        request_evidence::{DiagnosticCollectorV5, RequestRecordId},
    };

    #[test]
    fn timeline3_views_preserve_frozen_channel_and_patch_contract_without_source() {
        let id = RequestRecordId::parse("cbd3c9a0-b5cb-4375-b5e8-b44eddb8bc5c").unwrap();
        let timeline = DiagnosticTimelineV3::from_final_events(
            id.clone(),
            DiagnosticCollectorV5::full_contract_for_test(id, "safe.target").into_events(),
        )
        .unwrap();
        let rows = TestRequestDiagnosticRows::try_from_terminal_store(TestRequestDiagnostic {
            request_record_id: 7,
            payload_schema_version: 3,
            timeline_payload: timeline.canonical_payload().to_owned(),
        })
        .unwrap();
        assert!(
            rows.events
                .iter()
                .all(|event| event.event_schema_version == 5)
        );
        let selected = rows.channel_apis.iter().find(|api| api.selected).unwrap();
        let identity = selected.identity.unwrap();
        assert_eq!(selected.provider_id, identity.provider_id());
        assert_eq!(selected.channel_type, ChannelType::Openai);
        assert_eq!(identity.api().api_id, ChannelApiId::Responses);
        assert!(selected.selection_reason.is_some());
        assert!(selected.selection_failure.is_none());
        assert_eq!(rows.patch_evaluations[0].provider_id, 1);
        assert_eq!(
            rows.patch_evaluations[0].request_contract,
            ApiRequestContractId::Responses
        );
        assert_eq!(rows.transform_segments.len(), 2);
        assert_eq!(rows.transform_issues.len(), 64);
    }

    #[test]
    fn failed_api_plan_view_has_no_invented_selected_identity() {
        use cyder_domain::{
            enums::RequestOperation,
            request_evidence::{ChannelApiPlanningFailedDetailV3, ChannelApiPlanningFailureV2},
        };
        let id = RequestRecordId::parse("dbd3c9a0-b5cb-4375-b5e8-b44eddb8bc5c").unwrap();
        let mut collector = DiagnosticCollectorV5::new(id.clone());
        collector
            .try_record(
                ExecutionStage::Capability,
                1,
                DiagnosticDetailV5::ChannelApiPlanningFailed(ChannelApiPlanningFailedDetailV3 {
                    generation_planning_failure: Some(cyder_domain::request_evidence::FrozenGenerationPlanningFailure::try_from(cyder_domain::request_evidence::FrozenGenerationPlanningFailureInput {
                        policy: cyder_domain::request_evidence::FrozenGenerationApiPolicy::capture(1, 11, ChannelType::Openai, cyder_domain::channel::GenerationApiPolicy::initial(ChannelType::Openai)).unwrap(),
                        model_id: 2, model_version_id: 22, downstream_protocol: DownstreamProtocol::Openai,
                        candidates: ChannelType::Openai.generation_api_priority().iter().map(|&api_id| cyder_domain::request_evidence::GenerationCandidateEvidence { api_id, disposition: cyder_domain::request_evidence::GenerationCandidateDisposition::Excluded { reason: cyder_domain::request_evidence::GenerationCandidateExclusion::SemanticRejected } }).collect(),
                    }).unwrap()),
                    provider_id: 1,
                    channel_type: ChannelType::Openai,
                    operation: RequestOperation::Generation,
                    downstream_protocol: DownstreamProtocol::Openai,
                    failure: ChannelApiPlanningFailureV2::NoLegalApi,
                    total_count: 2,
                    eligible_count: 0,
                    protocol_match_count: 0,
                }),
            )
            .unwrap();
        let timeline =
            DiagnosticTimelineV3::from_final_events(id, collector.into_events()).unwrap();
        let rows = TestRequestDiagnosticRows::try_from_terminal_store(TestRequestDiagnostic {
            request_record_id: 7,
            payload_schema_version: 3,
            timeline_payload: timeline.canonical_payload().to_owned(),
        })
        .unwrap();
        assert_eq!(rows.channel_apis.len(), 1);
        let failed = &rows.channel_apis[0];
        assert!(!failed.selected);
        assert!(failed.identity.is_none());
        assert!(failed.selection_reason.is_none());
        assert_eq!(
            failed.selection_failure,
            Some(ChannelApiPlanningFailureV2::NoLegalApi)
        );
        assert_eq!(failed.provider_id, 1);
        assert_eq!(failed.operation, RequestOperation::Generation);
    }
}
