#[cfg(any(test, feature = "test-support"))]
use super::error::map_insert_error;
use super::read::{
    _postgres_model as read_postgres_model, _sqlite_model as read_sqlite_model,
    RequestRecordHistory, RequestRecordListHttpFacts, RequestRecordListProjectionRow,
};
use super::*;
use crate::cost_usd::{
    _postgres_model as cost_usd_postgres_model, _sqlite_model as cost_usd_sqlite_model,
    decode_fact_row as decode_cost_usd_fact_row,
    decode_initial_payload_row as decode_cost_usd_initial_payload_row,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct KeysetCursor {
    pub(super) received_at: i64,
    pub(super) record_id: i64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CursorPayload {
    version: u8,
    received_at: i64,
    record_id: i64,
    filters_fingerprint: String,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub(super) enum CursorCodecError {
    #[error("request record cursor is not valid base64url")]
    InvalidEncoding,
    #[error("request record cursor payload is malformed")]
    InvalidPayload,
    #[error("request record cursor version is unsupported")]
    UnsupportedVersion,
    #[error("request record cursor values are out of range")]
    OutOfRange,
    #[error("request record cursor does not match the active filters")]
    FilterMismatch,
}

#[derive(Debug, Clone)]
struct HistoryReference {
    record_id: i64,
    api_key_id: i64,
    api_key_version_id: i64,
    api_key_credential_id: i64,
    logical_model: Option<(i64, i64)>,
    provider: Option<(i64, i64)>,
    model: Option<(i64, i64)>,
    channel_snapshot_record_id: Option<i64>,
    operation: RequestOperation,
    downstream_protocol: DownstreamProtocol,
    upstream_protocol: Option<UpstreamProtocol>,
    dispatched: bool,
    provider_credential_id: Option<i64>,
}

impl HistoryReference {
    fn from_list(row: &RequestRecordListProjectionRow) -> Self {
        Self {
            record_id: row.record_id,
            api_key_id: row.api_key_id,
            api_key_version_id: row.api_key_version_id,
            api_key_credential_id: row.api_key_credential_id,
            logical_model: row.logical_model_id.zip(row.logical_model_version_id),
            provider: row.provider_id.zip(row.provider_version_id),
            model: row.model_id.zip(row.model_version_id),
            channel_snapshot_record_id: row.channel_snapshot_record_id,
            operation: row.operation,
            downstream_protocol: row.downstream_protocol,
            upstream_protocol: row.upstream_protocol,
            dispatched: row.upstream_request_sent_after_ms.is_some(),
            provider_credential_id: row.provider_credential_id,
        }
    }

    fn from_terminal(row: &TerminalRequestRecordRow) -> Self {
        Self {
            record_id: row.record_id,
            api_key_id: row.api_key_id,
            api_key_version_id: row.api_key_version_id,
            api_key_credential_id: row.api_key_credential_id,
            logical_model: row.logical_model_id.zip(row.logical_model_version_id),
            provider: row.provider_id.zip(row.provider_version_id),
            model: row.model_id.zip(row.model_version_id),
            channel_snapshot_record_id: row.channel_snapshot_record_id,
            operation: row.operation,
            downstream_protocol: row.downstream_protocol,
            upstream_protocol: row.upstream_protocol,
            dispatched: row.upstream_request_sent_after_ms.is_some(),
            provider_credential_id: row.provider_credential_id,
        }
    }
}

#[derive(Debug)]
struct HistoryRows {
    api_key_versions: Vec<(i64, i64, i64, String)>,
    api_key_credentials: Vec<(i64, i64, String, String)>,
    logical_roots: Vec<(i64, Option<i64>)>,
    logical_versions: Vec<(i64, i64, i64, String)>,
    provider_roots: Vec<(i64, String)>,
    provider_versions: Vec<(i64, i64, i64, String, String, i32, String)>,
    model_roots: Vec<(i64, i64, DbModelKind)>,
    model_versions: Vec<(i64, i64, i64, i64, String, String)>,
    channel_snapshots: Vec<RequestChannelApiSnapshotRow>,
}

fn inconsistent_history(message: &'static str) -> PersistenceError {
    PersistenceError::DatabaseFatal(Some(format!(
        "RequestRecord historical identity is inconsistent: {message}"
    )))
}

impl RequestRecordRepository {
    #[cfg(any(test, feature = "test-support"))]
    pub async fn evidence_schema_version_for_test(
        database: &DatabaseRuntime,
        request_id: &str,
    ) -> DbResult<i32> {
        let request_id = request_id.to_string();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::first::<i32>(
                            request_record_detail::table
                                .inner_join(request_record::table)
                                .filter(request_record::dsl::request_id.eq(&request_id))
                                .select(request_record_detail::dsl::evidence_schema_version),
                            &mut **conn,
                        )
                        .await
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to read Evidence schema version: {error}"
                            )))
                        })
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn insert(
        database: &DatabaseRuntime,
        record: &DomainRequestRecord,
    ) -> DbResult<RequestRecordRow> {
        let envelope = super::fixtures::terminal_envelope_fixture(record.clone())
            .map_err(|error| PersistenceError::InternalServerError(Some(error.to_string())))?;
        match Self::persist_envelope(database, &envelope).await {
            Ok(PersistOutcome::Inserted { .. }) => {}
            Ok(PersistOutcome::AlreadyPersisted { .. } | PersistOutcome::Conflict { .. }) => {
                return Err(PersistenceError::DatabaseDup(Some(
                    "request_id already has an immutable RequestRecord".to_string(),
                )));
            }
            Err(error) => {
                return Err(PersistenceError::DatabaseFatal(Some(format!(
                    "evidence persistence failed ({})",
                    error.category().as_str()
                ))));
            }
        }
        Self::get_by_request_id(database, record.request_id().as_str()).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn insert_record_without_child_facts_for_test(
        database: &DatabaseRuntime,
        record: &DomainRequestRecord,
    ) -> DbResult<TerminalRequestRecordRow> {
        let request_id = record.request_id().as_str().to_string();
        let envelope = super::fixtures::terminal_envelope_fixture(record.clone())
            .map_err(|error| PersistenceError::InternalServerError(Some(error.to_string())))?;
        let record_id = database.id_generator().generate_id();
        let persisted_at = chrono::Utc::now()
            .timestamp_millis()
            .max(record.timing().received_at);
        let new_record = NewTerminalRequestRecordAggregate::try_from_envelope(
            record_id,
            persisted_at,
            &envelope,
        )?;
        database
            .run_db(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(terminal_postgres_model, terminal_sqlite_model),
                        {
                            use diesel_async::AsyncConnection;
                            conn.transaction(async move |conn| {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::insert_into(request_record::table).values(
                                        NewTerminalRequestRecordRowDb::to_db(&new_record.parent),
                                    ),
                                    &mut *conn,
                                )
                                .await
                                .map_err(map_insert_error)?;
                                // The current snapshot FK/trigger requires its immutable detail first.
                                diesel_async::RunQueryDsl::execute(
                                    diesel::insert_into(request_record_detail::table).values(
                                        NewTerminalRequestRecordDetailRowDb::to_db(
                                            &new_record.detail,
                                        ),
                                    ),
                                    &mut *conn,
                                )
                                .await
                                .map_err(map_insert_error)?;
                                if let Some(snapshot) = new_record.channel_api.as_ref() {
                                    diesel_async::RunQueryDsl::execute(
                                        diesel::insert_into(request_channel_api_snapshot::table)
                                            .values(RequestChannelApiSnapshotRowDb::to_db(
                                                snapshot,
                                            )),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(map_insert_error)?;
                                }
                                Ok::<_, PersistenceError>(())
                            })
                            .await
                        }
                    )
                })
            })
            .await?;
        Self::get_terminal_parent_by_request_id(database, &request_id).await
    }

    #[cfg(any(test, feature = "test-support"))]
    async fn get_terminal_parent_by_request_id(
        database: &DatabaseRuntime,
        request_id: &str,
    ) -> DbResult<TerminalRequestRecordRow> {
        let request_id = request_id.to_string();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(terminal_postgres_model, terminal_sqlite_model),
                        {
                            diesel_async::RunQueryDsl::first::<TerminalRequestRecordRowDb>(
                                request_record::table
                                    .filter(request_record::dsl::request_id.eq(&request_id))
                                    .select(TerminalRequestRecordRowDb::as_select()),
                                &mut **conn,
                            )
                            .await
                            .map(TerminalRequestRecordRowDb::from_db)
                            .map_err(|error| match error {
                                diesel::result::Error::NotFound => {
                                    PersistenceError::NotFound(Some(request_id))
                                }
                                error => PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to read RequestRecord hot row: {error}"
                                ))),
                            })
                        }
                    )
                })
            })
            .await
    }
}

fn validate_filters(filters: &RequestRecordListFilters) -> DbResult<()> {
    if filters.upstream_protocol.is_some() && filters.upstream_protocol_is_null.is_some() {
        return Err(PersistenceError::ParamInvalid(Some(
            "upstream_protocol conflicts with upstream_protocol_is_null".to_string(),
        )));
    }
    if filters.transform_failure_origin.is_some()
        && filters.transform_failure_origin_is_null.is_some()
    {
        return Err(PersistenceError::ParamInvalid(Some(
            "transform_failure_origin conflicts with transform_failure_origin_is_null".to_string(),
        )));
    }
    for (value, name) in [
        (filters.api_key_id, "api_key_id"),
        (filters.provider_id, "provider_id"),
        (filters.model_id, "model_id"),
        (filters.provider_credential_id, "provider_credential_id"),
        (filters.logical_model_id, "logical_model_id"),
    ] {
        if value.is_some_and(|value| value <= 0) {
            return Err(PersistenceError::ParamInvalid(Some(format!(
                "{name} must be a positive integer"
            ))));
        }
    }
    if filters.logical_model_id.is_some() {
        if let Some(
            namespace @ (RequestedModelNamespace::Direct | RequestedModelNamespace::Unknown),
        ) = filters.requested_model_namespace
        {
            return Err(PersistenceError::ParamInvalid(Some(format!(
                "logical_model_id conflicts with requested_model_namespace {}",
                namespace.as_str()
            ))));
        }
        if filters.requested_model_variant == Some(RequestedModelVariant::Unknown) {
            return Err(PersistenceError::ParamInvalid(Some(
                "logical_model_id conflicts with requested_model_variant UNKNOWN".to_string(),
            )));
        }
    }
    if filters.requested_model_namespace == Some(RequestedModelNamespace::Unknown)
        && let Some(variant @ (RequestedModelVariant::Base | RequestedModelVariant::Suffix)) =
            filters.requested_model_variant
    {
        return Err(PersistenceError::ParamInvalid(Some(format!(
            "requested_model_namespace UNKNOWN conflicts with requested_model_variant {}",
            variant.as_str()
        ))));
    }
    for (minimum, maximum, name) in [
        (
            filters.received_at_from,
            filters.received_at_to,
            "received_at",
        ),
        (
            filters.total_duration_ms_min,
            filters.total_duration_ms_max,
            "total_duration_ms",
        ),
        (
            filters.known_token_lower_bound_min,
            filters.known_token_lower_bound_max,
            "known_token_lower_bound",
        ),
    ] {
        if minimum.is_some_and(|value| value < 0) || maximum.is_some_and(|value| value < 0) {
            return Err(PersistenceError::ParamInvalid(Some(format!(
                "{name} range must be non-negative"
            ))));
        }
        if let (Some(minimum), Some(maximum)) = (minimum, maximum)
            && minimum > maximum
        {
            return Err(PersistenceError::ParamInvalid(Some(format!(
                "{name} minimum must not exceed maximum"
            ))));
        }
    }
    Ok(())
}

pub(super) fn filters_fingerprint(filters: &RequestRecordListFilters) -> DbResult<String> {
    let mut canonical = BTreeMap::<&str, serde_json::Value>::new();
    macro_rules! include_filter {
        ($name:literal, $value:expr) => {
            if let Some(value) = $value {
                canonical.insert(
                    $name,
                    serde_json::to_value(value).map_err(|error| {
                        PersistenceError::InternalServerError(Some(format!(
                            "Failed to canonicalize RequestRecord filters: {error}"
                        )))
                    })?,
                );
            }
        };
    }
    include_filter!("api_key_id", filters.api_key_id);
    include_filter!("client_request_id", filters.client_request_id.as_ref());
    include_filter!("downstream_protocol", filters.downstream_protocol);
    include_filter!("error_code", filters.error_code);
    include_filter!("model_id", filters.model_id);
    include_filter!("logical_model_id", filters.logical_model_id);
    include_filter!("operation", filters.operation);
    include_filter!("provider_id", filters.provider_id);
    include_filter!("provider_credential_id", filters.provider_credential_id);
    include_filter!(
        "requested_model_namespace",
        filters.requested_model_namespace
    );
    include_filter!("requested_model_variant", filters.requested_model_variant);
    include_filter!("received_at_from", filters.received_at_from);
    include_filter!("received_at_to", filters.received_at_to);
    include_filter!("request_id", filters.request_id.as_ref());
    include_filter!("channel_type", filters.channel_type);
    include_filter!("api_id", filters.api_id);
    include_filter!("status", filters.status);
    include_filter!("stream_mode", filters.stream_mode);
    include_filter!("terminal_stage", filters.terminal_stage);
    include_filter!("total_duration_ms_max", filters.total_duration_ms_max);
    include_filter!("total_duration_ms_min", filters.total_duration_ms_min);
    include_filter!(
        "known_token_lower_bound_max",
        filters.known_token_lower_bound_max
    );
    include_filter!(
        "known_token_lower_bound_min",
        filters.known_token_lower_bound_min
    );
    include_filter!("upstream_protocol", filters.upstream_protocol);
    include_filter!(
        "upstream_protocol_is_null",
        filters.upstream_protocol_is_null
    );
    include_filter!("visibility", filters.visibility);
    include_filter!("transform_outcome", filters.transform_outcome);
    include_filter!("transform_segment", filters.transform_segment);
    include_filter!("transform_issue_outcome", filters.transform_issue_outcome);
    include_filter!("transform_action", filters.transform_action);
    include_filter!("transform_reason_code", filters.transform_reason_code);
    include_filter!("transform_failure_origin", filters.transform_failure_origin);
    include_filter!(
        "transform_failure_origin_is_null",
        filters.transform_failure_origin_is_null
    );

    let bytes = serde_json::to_vec(&canonical).map_err(|error| {
        PersistenceError::InternalServerError(Some(format!(
            "Failed to encode RequestRecord filters: {error}"
        )))
    })?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

pub(super) fn encode_cursor(
    cursor: KeysetCursor,
    filters_fingerprint: &str,
) -> Result<String, CursorCodecError> {
    if cursor.received_at < 0 || cursor.record_id <= 0 {
        return Err(CursorCodecError::OutOfRange);
    }
    let payload = CursorPayload {
        version: CURSOR_VERSION,
        received_at: cursor.received_at,
        record_id: cursor.record_id,
        filters_fingerprint: filters_fingerprint.to_string(),
    };
    let bytes = serde_json::to_vec(&payload).map_err(|_| CursorCodecError::InvalidPayload)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

pub(super) fn decode_cursor(
    value: &str,
    expected_filters_fingerprint: &str,
) -> Result<KeysetCursor, CursorCodecError> {
    let bytes = URL_SAFE_NO_PAD
        .decode(value)
        .map_err(|_| CursorCodecError::InvalidEncoding)?;
    let payload: CursorPayload =
        serde_json::from_slice(&bytes).map_err(|_| CursorCodecError::InvalidPayload)?;
    if payload.version != CURSOR_VERSION {
        return Err(CursorCodecError::UnsupportedVersion);
    }
    if payload.received_at < 0 || payload.record_id <= 0 {
        return Err(CursorCodecError::OutOfRange);
    }
    if payload.filters_fingerprint != expected_filters_fingerprint {
        return Err(CursorCodecError::FilterMismatch);
    }
    Ok(KeysetCursor {
        received_at: payload.received_at,
        record_id: payload.record_id,
    })
}

fn assemble_histories(
    references: Vec<HistoryReference>,
    rows: HistoryRows,
) -> DbResult<BTreeMap<i64, RequestRecordHistory>> {
    let api_key_versions = rows
        .api_key_versions
        .into_iter()
        .map(|(id, root_id, version_no, name)| (id, (root_id, version_no, name)))
        .collect::<BTreeMap<_, _>>();
    let api_key_credentials = rows
        .api_key_credentials
        .into_iter()
        .map(|(id, root_id, prefix, last4)| (id, (root_id, prefix, last4)))
        .collect::<BTreeMap<_, _>>();
    let logical_roots = rows.logical_roots.into_iter().collect::<BTreeMap<_, _>>();
    let logical_versions = rows
        .logical_versions
        .into_iter()
        .map(|(id, root_id, version_no, name)| (id, (root_id, version_no, name)))
        .collect::<BTreeMap<_, _>>();
    let provider_roots = rows.provider_roots.into_iter().collect::<BTreeMap<_, _>>();
    let provider_versions = rows
        .provider_versions
        .into_iter()
        .map(
            |(id, root_id, version_no, name, channel, config_version, config)| {
                (
                    id,
                    (root_id, version_no, name, channel, config_version, config),
                )
            },
        )
        .collect::<BTreeMap<_, _>>();
    let model_roots = rows
        .model_roots
        .into_iter()
        .map(|(id, provider_id, model_kind)| (id, (provider_id, model_kind.into())))
        .collect::<BTreeMap<i64, (i64, ModelKind)>>();
    let model_versions = rows
        .model_versions
        .into_iter()
        .map(
            |(id, root_id, provider_id, version_no, name, upstream_name)| {
                (id, (root_id, provider_id, version_no, name, upstream_name))
            },
        )
        .collect::<BTreeMap<_, _>>();
    let channel_snapshots = rows
        .channel_snapshots
        .into_iter()
        .map(|row| (row.request_record_id, row))
        .collect::<BTreeMap<_, _>>();

    references
        .into_iter()
        .map(|reference| {
            let (api_key_owner, api_key_version_no, api_key_name) = api_key_versions
                .get(&reference.api_key_version_id)
                .ok_or_else(|| inconsistent_history("missing API Key Version"))?;
            let (credential_owner, key_prefix, key_last4) = api_key_credentials
                .get(&reference.api_key_credential_id)
                .ok_or_else(|| inconsistent_history("missing API Key Credential"))?;
            if *api_key_owner != reference.api_key_id || *credential_owner != reference.api_key_id {
                return Err(inconsistent_history("API Key ownership mismatch"));
            }
            let api_key = RequestApiKeyHistory {
                id: reference.api_key_id,
                version_id: reference.api_key_version_id,
                version_no: *api_key_version_no,
                name: api_key_name.clone(),
                credential_id: reference.api_key_credential_id,
                key_prefix: key_prefix.clone(),
                key_last4: key_last4.clone(),
            };

            let logical_model = match reference.logical_model {
                None => None,
                Some((root_id, version_id)) => {
                    let deleted_at = logical_roots
                        .get(&root_id)
                        .ok_or_else(|| inconsistent_history("missing Logical Model Root"))?;
                    let (version_owner, version_no, public_name) = logical_versions
                        .get(&version_id)
                        .ok_or_else(|| inconsistent_history("missing Logical Model Version"))?;
                    if *version_owner != root_id {
                        return Err(inconsistent_history("Logical Model ownership mismatch"));
                    }
                    Some(RequestLogicalModelHistory {
                        id: root_id,
                        version_id,
                        version_no: *version_no,
                        public_name: public_name.clone(),
                        exists: deleted_at.is_none(),
                    })
                }
            };

            let target = match (reference.provider, reference.model) {
                (None, None) if reference.channel_snapshot_record_id.is_none()
                    && reference.provider_credential_id.is_none() && !reference.dispatched
                    && !channel_snapshots.contains_key(&reference.record_id) => None,
                (Some((provider_id, provider_version_id)), Some((model_id, model_version_id))) => {
                    let provider_key = provider_roots
                        .get(&provider_id)
                        .ok_or_else(|| inconsistent_history("missing Provider Root"))?;
                    let (provider_owner, provider_version_no, provider_name, provider_channel, provider_config_version, provider_config_json) = provider_versions
                        .get(&provider_version_id)
                        .ok_or_else(|| inconsistent_history("missing Provider Version"))?;
                    let (model_provider_id, model_kind) = model_roots
                        .get(&model_id)
                        .ok_or_else(|| inconsistent_history("missing Model Root"))?;
                    let (
                        model_owner,
                        model_version_provider_id,
                        model_version_no,
                        model_name,
                        upstream_model_name,
                    ) = model_versions
                        .get(&model_version_id)
                        .ok_or_else(|| inconsistent_history("missing Model Version"))?;
                    if *provider_owner != provider_id
                        || *model_provider_id != provider_id
                        || *model_owner != model_id
                        || *model_version_provider_id != provider_id
                    {
                        return Err(inconsistent_history("target ownership mismatch"));
                    }

                    let provider = RequestProviderHistory {
                        id: provider_id,
                        version_id: provider_version_id,
                        version_no: *provider_version_no,
                        provider_key: provider_key.clone(),
                        name: provider_name.clone(),
                    };
                    let model = RequestModelHistory {
                        id: model_id,
                        version_id: model_version_id,
                        version_no: *model_version_no,
                        public_name: model_name.clone(),
                        upstream_model_name: upstream_model_name.clone(),
                        model_kind: *model_kind,
                    };
                    let channel_api = match reference.channel_snapshot_record_id {
                        None if reference.provider_credential_id.is_none() && !reference.dispatched
                            && !channel_snapshots.contains_key(&reference.record_id) => None,
                        Some(snapshot_record_id) if snapshot_record_id == reference.record_id => {
                            let snapshot = channel_snapshots.get(&snapshot_record_id)
                                .ok_or_else(|| inconsistent_history("missing channel API snapshot"))?;
                            let api = super::channel_read::decode_channel_snapshot(snapshot.clone())?;
                            let identity = api.identity;
                            if let Some(policy) = &api.generation_api_policy {
                                // Validate the already-frozen policy against its exact immutable
                                // version source; never infer a historical policy from the live root.
                                let channel: cyder_domain::channel::ChannelType = serde_json::from_value(serde_json::Value::String(provider_channel.clone())).map_err(|_| inconsistent_history("invalid Provider Version channel"))?;
                                let config = cyder_domain::channel::ChannelConfig::from_json(channel, u32::try_from(*provider_config_version).map_err(|_| inconsistent_history("invalid Provider Config version"))?, provider_config_json).map_err(|_| inconsistent_history("invalid frozen Provider Version config"))?;
                                if policy.policy() != config.generation_api_policy() || policy.channel_type() != channel {
                                    return Err(inconsistent_history("generation policy differs from its immutable Provider Version"));
                                }
                            }

                            let wire = identity.request_contract().wire_protocol();
                            let downstream_wire = match reference.downstream_protocol {
                                DownstreamProtocol::Openai => UpstreamProtocol::Openai,
                                DownstreamProtocol::Responses => UpstreamProtocol::Responses,
                                DownstreamProtocol::Anthropic => UpstreamProtocol::Anthropic,
                                DownstreamProtocol::Gemini => UpstreamProtocol::Gemini,
                            };
                            if identity.provider_id() != provider_id
                                || identity.provider_version_id() != provider_version_id
                                || identity.model_id() != model_id
                                || identity.model_version_id() != model_version_id
                                || identity.request_contract().operation() != reference.operation
                                || api.provider_credential.as_ref().map(|credential| credential.id) != reference.provider_credential_id
                                || api.selection_reason == cyder_domain::request_evidence::ChannelApiSelectionReason::ProtocolMatch
                                    && wire != downstream_wire
                                || api.generation_selection.as_ref().is_some_and(|proof| proof.downstream_protocol() != reference.downstream_protocol)
                                || reference.upstream_protocol.is_some_and(|actual| actual != wire)
                                || reference.dispatched && (api.provider_credential.is_none()
                                    || api.actual_upstream_method.is_none() || api.actual_upstream_url.is_none()
                                    || reference.operation == RequestOperation::Generation
                                        && !api.request_patch.as_ref().is_some_and(|patch| patch.executable))
                            {
                                return Err(inconsistent_history("channel API snapshot owner/dispatch mismatch"));
                            }
                            Some(api)
                        }
                        _ => return Err(inconsistent_history("invalid channel API snapshot reference")),
                    };
                    Some(RequestTargetHistory {
                        provider,
                        model,
                        channel_api,
                    })
                }
                _ => return Err(inconsistent_history("incomplete target identity")),
            };

            Ok((
                reference.record_id,
                RequestRecordHistory {
                    api_key,
                    logical_model,
                    target,
                },
            ))
        })
        .collect()
}

impl RequestRecordRepository {
    pub async fn list(
        database: &DatabaseRuntime,
        input: RequestRecordListQuery,
    ) -> DbResult<RequestRecordListPage> {
        validate_filters(&input.filters)?;
        let numbered =
            input.page.is_some() || input.page_size.is_some() || input.snapshot_at.is_some();
        if numbered && (input.cursor.is_some() || input.limit.is_some()) {
            return Err(PersistenceError::ParamInvalid(Some(
                "page pagination cannot be combined with cursor pagination".into(),
            )));
        }
        let page_number = input.page.unwrap_or(1);
        let limit = if numbered {
            input.page_size.unwrap_or(DEFAULT_LIST_LIMIT)
        } else {
            input.limit.unwrap_or(DEFAULT_LIST_LIMIT)
        };
        if !(1..=MAX_LIST_LIMIT).contains(&limit) {
            return Err(PersistenceError::ParamInvalid(Some(format!(
                "page size must be between 1 and {MAX_LIST_LIMIT}"
            ))));
        }
        if page_number <= 0 {
            return Err(PersistenceError::ParamInvalid(Some(
                "page must be positive".into(),
            )));
        }
        let page_offset = page_number
            .checked_sub(1)
            .and_then(|value| value.checked_mul(limit))
            .ok_or_else(|| PersistenceError::ParamInvalid(Some("page is too large".into())))?;
        let snapshot_at = numbered.then(|| {
            input
                .snapshot_at
                .unwrap_or_else(|| chrono::Utc::now().timestamp_millis().max(0))
        });
        if snapshot_at.is_some_and(|value| value < 0) {
            return Err(PersistenceError::ParamInvalid(Some(
                "snapshot_at must not be negative".into(),
            )));
        }
        let fingerprint = filters_fingerprint(&input.filters)?;
        let cursor = input
            .cursor
            .as_deref()
            .map(|value| decode_cursor(value, &fingerprint))
            .transpose()
            .map_err(|error| PersistenceError::ParamInvalid(Some(error.to_string())))?;
        let filters = input.filters;
        let query_fingerprint = fingerprint.clone();
        let (projections, next_cursor, total) = database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(read_postgres_model, read_sqlite_model),
                        {
                            let mut query = request_record::table.into_boxed();
                            if let Some(value) = filters.request_id.as_deref() {
                                query = query.filter(request_record::dsl::request_id.eq(value));
                            }
                            if let Some(value) = filters.client_request_id.as_deref() {
                                query =
                                    query.filter(request_record::dsl::client_request_id.eq(value));
                            }
                            if let Some(value) = filters.api_key_id {
                                query = query.filter(request_record::dsl::api_key_id.eq(value));
                            }
                            if let Some(value) = filters.provider_id {
                                query = query.filter(request_record::dsl::provider_id.eq(value));
                            }
                            if let Some(value) = filters.model_id {
                                query = query.filter(request_record::dsl::model_id.eq(value));
                            }
                            if filters.channel_type.is_some() || filters.api_id.is_some() {
                                let mut snapshot_ids = request_channel_api_snapshot::table
                                    .select(request_channel_api_snapshot::dsl::request_record_id)
                                    .into_boxed();
                                if let Some(value) = filters.channel_type {
                                    snapshot_ids = snapshot_ids.filter(
                                        request_channel_api_snapshot::dsl::channel_type
                                            .eq(super::mapping::enum_storage_name(value)?),
                                    );
                                }
                                if let Some(value) = filters.api_id {
                                    snapshot_ids = snapshot_ids.filter(
                                        request_channel_api_snapshot::dsl::api_id
                                            .eq(super::mapping::enum_storage_name(value)?),
                                    );
                                }
                                query = query
                                    .filter(request_record::dsl::record_id.eq_any(snapshot_ids));
                            }
                            if let Some(value) = filters.provider_credential_id {
                                query = query
                                    .filter(request_record::dsl::provider_credential_id.eq(value));
                            }
                            if let Some(value) = filters.logical_model_id {
                                query =
                                    query.filter(request_record::dsl::logical_model_id.eq(value));
                            }
                            if let Some(value) = filters.requested_model_namespace {
                                query = match value {
                                    RequestedModelNamespace::Direct => query.filter(
                                        request_record::dsl::requested_model_namespace
                                            .eq("PHYSICAL"),
                                    ),
                                    RequestedModelNamespace::Logical => query.filter(
                                        request_record::dsl::requested_model_namespace
                                            .eq("LOGICAL"),
                                    ),
                                    RequestedModelNamespace::Unknown => query.filter(
                                        request_record::dsl::requested_model_namespace
                                            .eq("__UNKNOWN__"),
                                    ),
                                };
                            }
                            if let Some(value) = filters.requested_model_variant {
                                query = match value {
                                    RequestedModelVariant::Base => query.filter(
                                        request_record::dsl::requested_model_variant.eq("BASE"),
                                    ),
                                    RequestedModelVariant::Suffix => query.filter(
                                        request_record::dsl::requested_model_variant.eq("SUFFIX"),
                                    ),
                                    RequestedModelVariant::Unknown => query.filter(
                                        request_record::dsl::requested_model_variant
                                            .eq("__UNKNOWN__"),
                                    ),
                                };
                            }
                            if let Some(value) = filters.operation {
                                query = query.filter(
                                    request_record::dsl::operation
                                        .eq(DbRequestOperation::from(value)),
                                );
                            }
                            if let Some(value) = filters.status {
                                query = query.filter(
                                    request_record::dsl::status
                                        .eq(DbRequestRecordStatus::from(value)),
                                );
                            }
                            if let Some(value) = filters.stream_mode {
                                query = query.filter(
                                    request_record::dsl::stream_mode
                                        .eq(DbRequestStreamMode::from(value)),
                                );
                            }
                            if let Some(value) = filters.downstream_protocol {
                                query = query.filter(
                                    request_record::dsl::downstream_protocol
                                        .eq(DbDownstreamProtocol::from(value)),
                                );
                            }
                            if let Some(value) = filters.upstream_protocol {
                                query = query.filter(
                                    request_record::dsl::upstream_protocol
                                        .eq(DbUpstreamProtocol::from(value)),
                                );
                            }
                            if let Some(is_null) = filters.upstream_protocol_is_null {
                                query = if is_null {
                                    query.filter(request_record::dsl::upstream_protocol.is_null())
                                } else {
                                    query.filter(
                                        request_record::dsl::upstream_protocol.is_not_null(),
                                    )
                                };
                            }
                            if let Some(value) = filters.terminal_stage {
                                query = query.filter(
                                    request_record::dsl::terminal_stage
                                        .eq(DbExecutionStage::from(value)),
                                );
                            }
                            if let Some(value) = filters.visibility {
                                query = query.filter(
                                    request_record::dsl::visibility
                                        .eq(DbResponseVisibility::from(value)),
                                );
                            }
                            if let Some(value) = filters.error_code {
                                query = query.filter(
                                    request_record::dsl::error_code.eq(Some(value.as_str())),
                                );
                            }
                            if let Some(value) = filters.received_at_from {
                                query = query.filter(request_record::dsl::received_at.ge(value));
                            }
                            if let Some(value) = filters.received_at_to {
                                query = query.filter(request_record::dsl::received_at.lt(value));
                            }
                            if let Some(value) = filters.total_duration_ms_min {
                                query =
                                    query.filter(request_record::dsl::total_duration_ms.ge(value));
                            }
                            if let Some(value) = filters.total_duration_ms_max {
                                query =
                                    query.filter(request_record::dsl::total_duration_ms.le(value));
                            }
                            if filters.known_token_lower_bound_min.is_some()
                                || filters.known_token_lower_bound_max.is_some()
                            {
                                let mut usage_ids = usage_fact::table
                                    .select(usage_fact::dsl::request_record_id)
                                    .into_boxed();
                                if let Some(value) = filters.known_token_lower_bound_min {
                                    usage_ids = usage_ids
                                        .filter(usage_fact::dsl::known_token_lower_bound.ge(value));
                                }
                                if let Some(value) = filters.known_token_lower_bound_max {
                                    usage_ids = usage_ids
                                        .filter(usage_fact::dsl::known_token_lower_bound.le(value));
                                }
                                query =
                                    query.filter(request_record::dsl::record_id.eq_any(usage_ids));
                            }
                            let transform_filters =
                                crate::transform_diagnostics::TransformDiagnosticFilters {
                                    outcome: filters.transform_outcome,
                                    segment: filters.transform_segment,
                                    issue_outcome: filters.transform_issue_outcome,
                                    action: filters.transform_action,
                                    reason_code: filters.transform_reason_code,
                                    failure_origin: filters.transform_failure_origin,
                                    failure_origin_is_null: filters
                                        .transform_failure_origin_is_null,
                                };
                            if let Some(predicate) =
                                crate::transform_diagnostics::request_record_filter_predicate(
                                    "request_record",
                                    transform_filters,
                                )
                            {
                                query = query.filter(diesel::dsl::sql::<diesel::sql_types::Bool>(
                                    &predicate,
                                ));
                            }
                            if let Some(snapshot_at) = snapshot_at {
                                query =
                                    query.filter(request_record::dsl::persisted_at.le(snapshot_at));
                            }
                            if numbered {
                                let rows = diesel_async::RunQueryDsl::load::<(
                                    RequestRecordListProjectionRowDb,
                                    i64,
                                )>(
                                    query
                                        .order((
                                            request_record::dsl::received_at.desc(),
                                            request_record::dsl::record_id.desc(),
                                        ))
                                        .offset(page_offset)
                                        .limit(limit)
                                        .select((
                                            RequestRecordListProjectionRowDb::as_select(),
                                            diesel::dsl::sql::<diesel::sql_types::BigInt>(
                                                "COUNT(*) OVER()",
                                            ),
                                        )),
                                    &mut **conn,
                                )
                                .await
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to list numbered RequestRecord projections: {error}"
                                    )))
                                })?;
                                let total = rows.first().map_or(0, |(_, total)| *total);
                                let rows = rows
                                    .into_iter()
                                    .map(|(row, _)| RequestRecordListProjectionRowDb::from_db(row))
                                    .collect::<Vec<_>>();
                                return Ok((rows, None, Some(total)));
                            }
                            if let Some(cursor) = cursor {
                                query = query.filter(
                                    request_record::dsl::received_at.lt(cursor.received_at).or(
                                        request_record::dsl::received_at
                                            .eq(cursor.received_at)
                                            .and(
                                                request_record::dsl::record_id.lt(cursor.record_id),
                                            ),
                                    ),
                                );
                            }

                            let mut rows = diesel_async::RunQueryDsl::load::<
                                RequestRecordListProjectionRowDb,
                            >(
                                query
                                    .order((
                                        request_record::dsl::received_at.desc(),
                                        request_record::dsl::record_id.desc(),
                                    ))
                                    .limit(limit + 1)
                                    .select(RequestRecordListProjectionRowDb::as_select()),
                                &mut **conn,
                            )
                            .await
                            .map(|rows| {
                                rows.into_iter()
                                    .map(RequestRecordListProjectionRowDb::from_db)
                                    .collect::<Vec<_>>()
                            })
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to list RequestRecord hot projections: {error}"
                                )))
                            })?;
                            let has_more = rows.len() > limit as usize;
                            if has_more {
                                rows.pop();
                            }
                            let next_cursor = if has_more {
                                rows.last()
                                    .map(|row| {
                                        encode_cursor(
                                            KeysetCursor {
                                                received_at: row.received_at,
                                                record_id: row.record_id,
                                            },
                                            &query_fingerprint,
                                        )
                                    })
                                    .transpose()
                                    .map_err(|error| {
                                        PersistenceError::InternalServerError(Some(
                                            error.to_string(),
                                        ))
                                    })?
                            } else {
                                None
                            };
                            Ok((rows, next_cursor, None))
                        }
                    )
                })
            })
            .await?;

        let record_ids = projections
            .iter()
            .map(|row| row.record_id)
            .collect::<Vec<_>>();
        let references = projections
            .iter()
            .map(HistoryReference::from_list)
            .collect::<Vec<_>>();
        let mut http = Self::load_list_http_facts(database, &record_ids).await?;
        let mut histories = Self::load_histories(database, references).await?;
        let usage_facts =
            UsageFactRepository::load_for_request_records(database, &record_ids).await?;
        let cost_summaries =
            crate::cost_fact::CostFactRepository::load_request_summaries(database, &record_ids)
                .await
                .map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
        let items = projections
            .into_iter()
            .map(|row| {
                let http = http
                    .remove(&row.record_id)
                    .ok_or_else(|| inconsistent_history("missing list Detail facts"))?;
                let history = histories
                    .remove(&row.record_id)
                    .ok_or_else(|| inconsistent_history("missing list historical labels"))?;
                Ok(RequestRecordListRow::from_parts(row, http, history))
            })
            .collect::<DbResult<Vec<_>>>()?;
        Ok(RequestRecordListPage {
            items,
            usage_facts,
            cost_summaries,
            next_cursor,
            page: numbered.then_some(page_number),
            page_size: numbered.then_some(limit),
            total,
            snapshot_at,
        })
    }
}

impl RequestRecordRepository {
    pub async fn get_by_request_id(
        database: &DatabaseRuntime,
        request_id: &str,
    ) -> DbResult<RequestRecordRow> {
        let request_id = request_id.to_string();
        let (parent, detail) = database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(terminal_postgres_model, terminal_sqlite_model),
                        {
                            let parent =
                                diesel_async::RunQueryDsl::first::<TerminalRequestRecordRowDb>(
                                    request_record::table
                                        .filter(request_record::dsl::request_id.eq(&request_id))
                                        .select(TerminalRequestRecordRowDb::as_select()),
                                    &mut **conn,
                                )
                                .await
                                .map(TerminalRequestRecordRowDb::from_db)
                                .map_err(|error| match error {
                                    diesel::result::Error::NotFound => {
                                        PersistenceError::NotFound(Some(request_id.clone()))
                                    }
                                    error => PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to read RequestRecord hot row: {error}"
                                    ))),
                                })?;
                            let detail = diesel_async::RunQueryDsl::first::<
                                TerminalRequestRecordDetailRowDb,
                            >(
                                request_record_detail::table
                                    .filter(
                                        request_record_detail::dsl::request_record_id
                                            .eq(parent.record_id),
                                    )
                                    .select(TerminalRequestRecordDetailRowDb::as_select()),
                                &mut **conn,
                            )
                            .await
                            .map(TerminalRequestRecordDetailRowDb::from_db)
                            .map_err(|error| match error {
                                diesel::result::Error::NotFound => {
                                    PersistenceError::DatabaseFatal(Some(
                                        "RequestRecord is missing its required Detail".to_string(),
                                    ))
                                }
                                error => PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to read RequestRecord Detail: {error}"
                                ))),
                            })?;
                            Ok((parent, detail))
                        }
                    )
                })
            })
            .await?;
        validate_detail(&parent, &detail)?;
        let mut histories =
            Self::load_histories(database, vec![HistoryReference::from_terminal(&parent)]).await?;
        let history = histories
            .remove(&parent.record_id)
            .ok_or_else(|| inconsistent_history("missing assembled history"))?;
        Ok(RequestRecordRow::from_parts(parent, detail, history))
    }

    pub async fn get_with_usage_fact_by_request_id(
        database: &DatabaseRuntime,
        request_id: &str,
    ) -> DbResult<(RequestRecordRow, Option<UsageFact>)> {
        let row = Self::get_by_request_id(database, request_id).await?;
        let mut facts =
            UsageFactRepository::load_for_request_records(database, &[row.record_id()]).await?;
        let fact = facts.remove(&row.record_id());
        Ok((row, fact))
    }

    pub async fn get_usd_evidence_by_request_id(
        database: &DatabaseRuntime,
        request_id: &str,
    ) -> DbResult<RequestUsdEvidence> {
        let row = Self::get_by_request_id(database, request_id).await?;
        let record_id = row.record_id();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(cost_usd_postgres_model, cost_usd_sqlite_model),
                        {
                            let initial_payload =
                                diesel_async::RunQueryDsl::first::<CostUsdInitialPayloadRowDb>(
                                    request_record_usd_initial::table
                                        .filter(
                                            request_record_usd_initial::dsl::request_record_id
                                                .eq(record_id),
                                        )
                                        .select(CostUsdInitialPayloadRowDb::as_select()),
                                    &mut **conn,
                                )
                                .await
                                .optional()
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to read initial USD payload: {error}"
                                    )))
                                })?
                                .map(|row| decode_cost_usd_initial_payload_row(row.from_db()))
                                .transpose()
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Initial USD payload integrity failed: {error}"
                                    )))
                                })?;
                            let fact = diesel_async::RunQueryDsl::first::<CostUsdFactRowDb>(
                                cost_usd_fact::table
                                    .filter(cost_usd_fact::dsl::request_record_id.eq(record_id))
                                    .select(CostUsdFactRowDb::as_select()),
                                &mut **conn,
                            )
                            .await
                            .optional()
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to read USD fact: {error}"
                                )))
                            })?
                            .map(|row| decode_cost_usd_fact_row(row.from_db()))
                            .transpose()
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "USD fact integrity failed: {error}"
                                )))
                            })?;
                            Ok(RequestUsdEvidence {
                                initial_payload,
                                fact,
                            })
                        }
                    )
                })
            })
            .await
    }

    pub async fn get_by_record_id_for_metrics(
        database: &DatabaseRuntime,
        record_id: i64,
    ) -> DbResult<RequestRecordRow> {
        let mut rows = Self::load_by_record_ids(database, &[record_id]).await?;
        rows.remove(&record_id).ok_or_else(|| {
            PersistenceError::NotFound(Some(format!("RequestRecord id={record_id}")))
        })
    }

    pub async fn load_existing_logical_model_ids(
        database: &DatabaseRuntime,
        logical_model_ids: &[i64],
    ) -> DbResult<BTreeSet<i64>> {
        if logical_model_ids.is_empty() {
            return Ok(BTreeSet::new());
        }
        let logical_model_ids = logical_model_ids.to_vec();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::load::<i64>(
                            logical_model::table
                                .filter(logical_model::dsl::id.eq_any(logical_model_ids))
                                .filter(logical_model::dsl::deleted_at.is_null())
                                .select(logical_model::dsl::id),
                            &mut **conn,
                        )
                        .await
                        .map(|ids| ids.into_iter().collect())
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to load live Logical Model identities: {error}"
                            )))
                        })
                    })
                })
            })
            .await
    }

    async fn load_list_http_facts(
        database: &DatabaseRuntime,
        record_ids: &[i64],
    ) -> DbResult<BTreeMap<i64, RequestRecordListHttpFacts>> {
        if record_ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        let record_ids = record_ids.to_vec();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::load::<(
                            i64,
                            Option<String>,
                            Option<String>,
                            DbUpstreamOutcome,
                            DbActualResponseMode,
                            Option<i32>,
                            Option<i32>,
                            Option<i32>,
                        )>(
                            request_record_detail::table
                                .filter(
                                    request_record_detail::dsl::request_record_id
                                        .eq_any(record_ids),
                                )
                                .select((
                                    request_record_detail::dsl::request_record_id,
                                    request_record_detail::dsl::base_requested_model_name,
                                    request_record_detail::dsl::resolved_patch_suffix,
                                    request_record_detail::dsl::upstream_outcome,
                                    request_record_detail::dsl::actual_response_mode,
                                    request_record_detail::dsl::upstream_http_status,
                                    request_record_detail::dsl::downstream_http_status,
                                    request_record_detail::dsl::error_http_status,
                                )),
                            &mut **conn,
                        )
                        .await
                        .map(|rows| {
                            rows.into_iter()
                                .map(
                                    |(
                                        record_id,
                                        base_requested_model_name,
                                        resolved_patch_suffix,
                                        upstream_outcome,
                                        actual_response_mode,
                                        upstream_http_status,
                                        downstream_http_status,
                                        error_http_status,
                                    )| {
                                        (
                                            record_id,
                                            RequestRecordListHttpFacts {
                                                base_requested_model_name,
                                                resolved_patch_suffix,
                                                upstream_outcome: upstream_outcome.into(),
                                                actual_response_mode: actual_response_mode.into(),
                                                upstream_http_status,
                                                downstream_http_status,
                                                error_http_status,
                                            },
                                        )
                                    },
                                )
                                .collect()
                        })
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to load RequestRecord list HTTP facts: {error}"
                            )))
                        })
                    })
                })
            })
            .await
    }
}

fn validate_detail(
    parent: &TerminalRequestRecordRow,
    detail: &TerminalRequestRecordDetailRow,
) -> DbResult<()> {
    if parent.record_id != detail.request_record_id {
        return Err(inconsistent_history("Detail owner mismatch"));
    }
    if !super::persist::is_supported_evidence_schema(detail.evidence_schema_version) {
        return Err(PersistenceError::DatabaseFatal(Some(
            "RequestRecord Detail uses an unsupported Evidence schema".to_string(),
        )));
    }
    if detail.evidence_content_sha256.len() != 32 {
        return Err(PersistenceError::DatabaseFatal(Some(
            "RequestRecord Detail has an invalid Evidence digest".to_string(),
        )));
    }
    if parent.upstream_request_sent_after_ms.is_some() != detail.upstream_request_sent_at.is_some()
    {
        return Err(inconsistent_history(
            "dispatch wall-clock/offset shape mismatch",
        ));
    }
    Ok(())
}

impl RequestRecordRepository {
    pub async fn load_by_record_ids(
        database: &DatabaseRuntime,
        record_ids: &[i64],
    ) -> DbResult<BTreeMap<i64, RequestRecordRow>> {
        const MAX_BATCH: usize = 5_000;
        if record_ids.len() > MAX_BATCH || record_ids.iter().any(|id| *id <= 0) {
            return Err(PersistenceError::ParamInvalid(Some(
                "RequestRecord history batch must contain at most 5,000 positive ids".into(),
            )));
        }
        let record_ids = record_ids
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        if record_ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        let rows = database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(terminal_postgres_model, terminal_sqlite_model),
                        {
                            diesel_async::RunQueryDsl::load::<(
                                TerminalRequestRecordRowDb,
                                TerminalRequestRecordDetailRowDb,
                            )>(
                                request_record::table
                                    .inner_join(request_record_detail::table)
                                    .filter(request_record::dsl::record_id.eq_any(&record_ids))
                                    .order(request_record::dsl::record_id.asc())
                                    .select((
                                        TerminalRequestRecordRowDb::as_select(),
                                        TerminalRequestRecordDetailRowDb::as_select(),
                                    )),
                                &mut **conn,
                            )
                            .await
                            .map(|rows| {
                                rows.into_iter()
                                    .map(|(parent, detail)| {
                                        (
                                            TerminalRequestRecordRowDb::from_db(parent),
                                            TerminalRequestRecordDetailRowDb::from_db(detail),
                                        )
                                    })
                                    .collect::<Vec<_>>()
                            })
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to load Cost Analysis RequestRecord batch: {error}"
                                )))
                            })
                        }
                    )
                })
            })
            .await?;
        for (parent, detail) in &rows {
            validate_detail(parent, detail)?;
        }
        let references = rows
            .iter()
            .map(|(parent, _)| HistoryReference::from_terminal(parent))
            .collect();
        let mut histories = Self::load_histories(database, references).await?;
        rows.into_iter()
            .map(|(parent, detail)| {
                let record_id = parent.record_id;
                let history = histories
                    .remove(&record_id)
                    .ok_or_else(|| inconsistent_history("missing Cost Analysis history"))?;
                Ok((
                    record_id,
                    RequestRecordRow::from_parts(parent, detail, history),
                ))
            })
            .collect()
    }

    async fn load_histories(
        database: &DatabaseRuntime,
        references: Vec<HistoryReference>,
    ) -> DbResult<BTreeMap<i64, RequestRecordHistory>> {
        if references.is_empty() {
            return Ok(BTreeMap::new());
        }
        let api_key_version_ids = references
            .iter()
            .map(|reference| reference.api_key_version_id)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let api_key_credential_ids = references
            .iter()
            .map(|reference| reference.api_key_credential_id)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let logical_root_ids = references
            .iter()
            .filter_map(|reference| reference.logical_model.map(|value| value.0))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let logical_version_ids = references
            .iter()
            .filter_map(|reference| reference.logical_model.map(|value| value.1))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let provider_root_ids = references
            .iter()
            .filter_map(|reference| reference.provider.map(|value| value.0))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let provider_version_ids = references
            .iter()
            .filter_map(|reference| reference.provider.map(|value| value.1))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let model_root_ids = references
            .iter()
            .filter_map(|reference| reference.model.map(|value| value.0))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let model_version_ids = references
            .iter()
            .filter_map(|reference| reference.model.map(|value| value.1))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let snapshot_record_ids = references
            .iter()
            .map(|reference| reference.record_id)
            .collect::<Vec<_>>();

        let rows = database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(terminal_postgres_model, terminal_sqlite_model),
                        {
                            let api_key_versions =
                                diesel_async::RunQueryDsl::load::<(i64, i64, i64, String)>(
                                    api_key_version::table
                                        .filter(
                                            api_key_version::dsl::id.eq_any(api_key_version_ids),
                                        )
                                        .select((
                                            api_key_version::dsl::id,
                                            api_key_version::dsl::api_key_id,
                                            api_key_version::dsl::version_no,
                                            api_key_version::dsl::name,
                                        )),
                                    &mut **conn,
                                )
                                .await?;
                            let api_key_credentials =
                                diesel_async::RunQueryDsl::load::<(i64, i64, String, String)>(
                                    api_key_credential::table
                                        .filter(
                                            api_key_credential::dsl::id
                                                .eq_any(api_key_credential_ids),
                                        )
                                        .select((
                                            api_key_credential::dsl::id,
                                            api_key_credential::dsl::api_key_id,
                                            api_key_credential::dsl::key_prefix,
                                            api_key_credential::dsl::key_last4,
                                        )),
                                    &mut **conn,
                                )
                                .await?;
                            let logical_roots =
                                diesel_async::RunQueryDsl::load::<(i64, Option<i64>)>(
                                    logical_model::table
                                        .filter(logical_model::dsl::id.eq_any(logical_root_ids))
                                        .select((
                                            logical_model::dsl::id,
                                            logical_model::dsl::deleted_at,
                                        )),
                                    &mut **conn,
                                )
                                .await?;
                            let logical_versions =
                                diesel_async::RunQueryDsl::load::<(i64, i64, i64, String)>(
                                    logical_model_version::table
                                        .filter(
                                            logical_model_version::dsl::id
                                                .eq_any(logical_version_ids),
                                        )
                                        .select((
                                            logical_model_version::dsl::id,
                                            logical_model_version::dsl::logical_model_id,
                                            logical_model_version::dsl::version_no,
                                            logical_model_version::dsl::public_name,
                                        )),
                                    &mut **conn,
                                )
                                .await?;
                            let provider_roots = diesel_async::RunQueryDsl::load::<(i64, String)>(
                                provider::table
                                    .filter(provider::dsl::id.eq_any(provider_root_ids))
                                    .select((provider::dsl::id, provider::dsl::provider_key)),
                                &mut **conn,
                            )
                            .await?;
                            let provider_versions = diesel_async::RunQueryDsl::load::<(
                                i64,
                                i64,
                                i64,
                                String,
                                String,
                                i32,
                                String,
                            )>(
                                provider_version::table
                                    .filter(provider_version::dsl::id.eq_any(provider_version_ids))
                                    .select((
                                        provider_version::dsl::id,
                                        provider_version::dsl::provider_id,
                                        provider_version::dsl::version_no,
                                        provider_version::dsl::name,
                                        provider_version::dsl::channel_type,
                                        provider_version::dsl::config_structure_version,
                                        provider_version::dsl::config_json,
                                    )),
                                &mut **conn,
                            )
                            .await?;
                            let model_roots =
                                diesel_async::RunQueryDsl::load::<(i64, i64, DbModelKind)>(
                                    model::table
                                        .filter(model::dsl::id.eq_any(model_root_ids))
                                        .select((
                                            model::dsl::id,
                                            model::dsl::provider_id,
                                            model::dsl::model_kind,
                                        )),
                                    &mut **conn,
                                )
                                .await?;
                            let model_versions = diesel_async::RunQueryDsl::load::<(
                                i64,
                                i64,
                                i64,
                                i64,
                                String,
                                String,
                            )>(
                                model_version::table
                                    .filter(model_version::dsl::id.eq_any(model_version_ids))
                                    .select((
                                        model_version::dsl::id,
                                        model_version::dsl::model_id,
                                        model_version::dsl::provider_id,
                                        model_version::dsl::version_no,
                                        model_version::dsl::public_name,
                                        model_version::dsl::upstream_model_name,
                                    )),
                                &mut **conn,
                            )
                            .await?;
                            let channel_snapshots =
                                diesel_async::RunQueryDsl::load::<RequestChannelApiSnapshotRowDb>(
                                    request_channel_api_snapshot::table
                                        .filter(
                                            request_channel_api_snapshot::dsl::request_record_id
                                                .eq_any(snapshot_record_ids),
                                        )
                                        .select(RequestChannelApiSnapshotRowDb::as_select()),
                                    &mut **conn,
                                )
                                .await?
                                .into_iter()
                                .map(RequestChannelApiSnapshotRowDb::from_db)
                                .collect();
                            Ok(HistoryRows {
                                api_key_versions,
                                api_key_credentials,
                                logical_roots,
                                logical_versions,
                                provider_roots,
                                provider_versions,
                                model_roots,
                                model_versions,
                                channel_snapshots,
                            })
                        }
                    )
                })
            })
            .await
            .map_err(|error| match error {
                PersistenceError::DatabaseFatal(_) => error,
                error => PersistenceError::DatabaseFatal(Some(format!(
                    "Failed to batch RequestRecord historical labels: {error}"
                ))),
            })?;
        assemble_histories(references, rows)
    }
}
