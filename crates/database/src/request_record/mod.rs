use std::collections::{BTreeMap, BTreeSet};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use cyder_tools::log::error;
use diesel::prelude::*;
use diesel::upsert::excluded;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use super::{
    DbResult,
    api_key_rollup::{
        _postgres_model as quota_postgres_model, _sqlite_model as quota_sqlite_model,
        ApiKeyQuotaRollupRow, quota_advisory_key,
    },
    cost_fact::{
        _postgres_model as cost_fact_postgres_model, _sqlite_model as cost_fact_sqlite_model,
        encode_aggregate as encode_cost_fact_aggregate,
    },
    cost_usd::{
        _postgres_model as cost_usd_postgres_model, _sqlite_model as cost_usd_sqlite_model,
        encode_fact_row as encode_cost_usd_fact_row,
        encode_initial_payload_row as encode_cost_usd_initial_payload_row,
    },
    credit::{
        _postgres_model as credit_postgres_model, _sqlite_model as credit_sqlite_model,
        CreditAccountRow, CreditBalanceProjectionRow, CreditSettlementRow, CreditTransactionRow,
    },
    credit_account::{CreditAccountSnapshot, CreditProjectionSnapshot},
    error::PersistenceError,
    fx::{
        _postgres_model as fx_postgres_model, _sqlite_model as fx_sqlite_model, FxRateFactRow,
        FxRateObservationRow,
    },
    request_artifact::{
        _postgres_model as artifact_postgres_model, _sqlite_model as artifact_sqlite_model,
        ArtifactLifecycleCursor, ArtifactLifecycleRecord, NewRequestArtifactRow,
        PersistedRequestArtifactV4, RequestArtifactRecordContext,
    },
    request_diagnostic::{
        self as diagnostic_store, _postgres_model as diagnostic_postgres_model,
        _sqlite_model as diagnostic_sqlite_model, RequestDiagnosticRecordContext,
        RequestDiagnosticTimeline,
    },
    runtime::{
        DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
    },
    usage_fact::{
        _postgres_model as usage_fact_postgres_model, _sqlite_model as usage_fact_sqlite_model,
        UsageFactRepository, encode_row as encode_usage_fact_row,
    },
};

use self::terminal::{
    _postgres_model as terminal_postgres_model, _sqlite_model as terminal_sqlite_model,
};

mod envelope_postgres_model {
    pub(super) use super::{
        artifact_postgres_model::*, cost_fact_postgres_model::*, cost_usd_postgres_model::*,
        credit_postgres_model::*, diagnostic_postgres_model::*, fx_postgres_model::*,
        quota_postgres_model::*, terminal_postgres_model::*, usage_fact_postgres_model::*,
    };
}

mod envelope_sqlite_model {
    pub(super) use super::{
        artifact_sqlite_model::*, cost_fact_sqlite_model::*, cost_usd_sqlite_model::*,
        credit_sqlite_model::*, diagnostic_sqlite_model::*, fx_sqlite_model::*,
        quota_sqlite_model::*, terminal_sqlite_model::*, usage_fact_sqlite_model::*,
    };
}

use {
    crate::schema::db_enum::{
        DbActualResponseMode, DbDownstreamProtocol, DbExecutionStage, DbModelKind,
        DbNullableUpstreamProtocol, DbRequestOperation, DbRequestRecordStatus, DbRequestStreamMode,
        DbResponseVisibility, DbUpstreamOutcome, DbUpstreamProtocol,
    },
    cyder_domain::credit::{
        CreditProjectionMutationDraft, CreditSettlementDraft, CreditTransactionDraft,
    },
    cyder_domain::enums::{
        CreditAccountStatus, CreditTransactionKind, DownstreamProtocol, ExecutionStage, ModelKind,
        ProxyErrorCode, RequestOperation, RequestRecordStatus, RequestStreamMode,
        ResponseVisibility, UpstreamProtocol,
    },
    cyder_domain::{
        logical_model::{RequestedModelNamespace, RequestedModelVariant},
        request_evidence::{
            ArtifactCaptureOutcomeV4, ArtifactKindV4, ArtifactObjectStateV4,
            ArtifactStorageBackendV4, BillingContextSnapshot, EvidenceEnvelopePayload,
            EvidenceErrorCategory, RequestRecord as DomainRequestRecord, RequestRecordId,
            TransformAction, TransformFailureOrigin, TransformProjectionOutcome,
            TransformReasonCode, TransformSegmentV3,
        },
        usage::UsageFact,
    },
};

const CURSOR_VERSION: u8 = 2;
const DEFAULT_LIST_LIMIT: i64 = 50;
const MAX_LIST_LIMIT: i64 = 200;

#[derive(QueryableByName)]
struct CreditAccountLockRow {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    id: i64,
}

#[derive(Debug, Clone, Default)]
pub struct RequestRecordListFilters {
    pub request_id: Option<String>,
    pub client_request_id: Option<String>,
    pub api_key_id: Option<i64>,
    pub provider_id: Option<i64>,
    pub model_id: Option<i64>,
    pub channel_type: Option<cyder_domain::channel::ChannelType>,
    pub api_id: Option<cyder_domain::channel::ChannelApiId>,
    pub provider_credential_id: Option<i64>,
    pub logical_model_id: Option<i64>,
    pub requested_model_namespace: Option<RequestedModelNamespace>,
    pub requested_model_variant: Option<RequestedModelVariant>,
    pub operation: Option<RequestOperation>,
    pub status: Option<RequestRecordStatus>,
    pub stream_mode: Option<RequestStreamMode>,
    pub downstream_protocol: Option<DownstreamProtocol>,
    pub upstream_protocol: Option<UpstreamProtocol>,
    pub upstream_protocol_is_null: Option<bool>,
    pub terminal_stage: Option<ExecutionStage>,
    pub visibility: Option<ResponseVisibility>,
    pub error_code: Option<ProxyErrorCode>,
    pub received_at_from: Option<i64>,
    pub received_at_to: Option<i64>,
    pub total_duration_ms_min: Option<i64>,
    pub total_duration_ms_max: Option<i64>,
    pub known_token_lower_bound_min: Option<i64>,
    pub known_token_lower_bound_max: Option<i64>,
    pub transform_outcome: Option<TransformProjectionOutcome>,
    pub transform_segment: Option<TransformSegmentV3>,
    pub transform_issue_outcome: Option<TransformProjectionOutcome>,
    pub transform_action: Option<TransformAction>,
    pub transform_reason_code: Option<TransformReasonCode>,
    pub transform_failure_origin: Option<TransformFailureOrigin>,
    pub transform_failure_origin_is_null: Option<bool>,
}

#[derive(Debug, Clone, Default)]
pub struct RequestRecordListQuery {
    pub filters: RequestRecordListFilters,
    pub cursor: Option<String>,
    pub limit: Option<i64>,
    pub page: Option<i64>,
    pub page_size: Option<i64>,
    pub snapshot_at: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct RequestRecordListPage {
    pub items: Vec<RequestRecordListRow>,
    pub usage_facts: BTreeMap<i64, UsageFact>,
    pub cost_summaries: BTreeMap<i64, super::cost_fact::RequestCostSummary>,
    pub next_cursor: Option<String>,
    pub page: Option<i64>,
    pub page_size: Option<i64>,
    pub total: Option<i64>,
    pub snapshot_at: Option<i64>,
}

pub struct RequestRecordRepository;

pub(crate) mod _postgres_model {
    #[cfg(test)]
    pub(crate) use super::terminal::_postgres_model::{
        NewTerminalRequestRecordDetailRowDb, NewTerminalRequestRecordRowDb,
    };
    pub(crate) use super::terminal::_postgres_model::{
        RequestChannelApiSnapshotRowDb, TerminalRequestRecordDetailRowDb,
        TerminalRequestRecordRowDb,
    };
}
pub(crate) mod _sqlite_model {
    #[cfg(test)]
    pub(crate) use super::terminal::_sqlite_model::{
        NewTerminalRequestRecordDetailRowDb, NewTerminalRequestRecordRowDb,
    };
    pub(crate) use super::terminal::_sqlite_model::{
        RequestChannelApiSnapshotRowDb, TerminalRequestRecordDetailRowDb,
        TerminalRequestRecordRowDb,
    };
}

mod artifact;
mod channel_read;
mod credit;
mod diagnostic;
mod error;
mod mapping;
mod persist;
mod query;
mod read;
mod terminal;

pub(crate) use channel_read::decode_channel_snapshot;
pub(crate) use terminal::RequestChannelApiSnapshotRow;

pub use channel_read::{RequestChannelApiHistory, RequestPatchHistory, RequestPatchVariantHistory};
pub use read::{
    RequestApiKeyHistory, RequestLogicalModelHistory, RequestModelHistory,
    RequestProviderCredentialHistory, RequestProviderHistory, RequestRecordListRow,
    RequestRecordParentRow, RequestRecordRow, RequestTargetHistory, RequestUsdEvidence,
};
pub use terminal::TerminalRequestRecordRow;
pub(crate) use terminal::{
    NewTerminalRequestRecordAggregate, NewTerminalRequestRecordDetailRow,
    NewTerminalRequestRecordRow, TerminalRequestRecordDetailRow,
};

pub use error::{EvidenceConflictKind, EvidencePersistenceError, PersistOutcome};

#[cfg(any(test, feature = "test-support"))]
mod fixtures;
#[cfg(any(test, feature = "test-support"))]
pub use fixtures::{
    models_list_record_fixture, parse_error_record_fixture, success_record_fixture,
    terminal_envelope_fixture,
};

#[cfg(test)]
mod tests;
