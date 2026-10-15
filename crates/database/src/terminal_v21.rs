//! Atomic Evidence V21 persistence. One validated graph owns
//! request, usage, cost, settlement, ledger, and credit projection writes.

use std::collections::BTreeMap;

use cyder_domain::{
    cost::{rate_card::v2::PriceSelectorV2, rating::v4::FrozenFxConversionV2},
    enums::CreditTransactionKind,
    request_evidence::{
        v17::{EvidenceTerminalStageV17, EvidenceTerminalStatusV17},
        v21::EvidenceEnvelopeV21,
    },
    usage::v2::{ImageSpecSource, UsageQuantityValue},
};
use diesel::{
    OptionalExtension, QueryableByName,
    backend::DieselReserveSpecialization,
    deserialize::FromSql,
    serialize::ToSql,
    sql_types::{BigInt, Binary, Bool, HasSqlType, Nullable, Text},
};
use thiserror::Error;

use crate::{
    error::PersistenceError,
    model_diagnostics::PreparedRequestDiagnosticContextV1,
    request_artifact::NewRequestArtifactRow,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};

use crate::sensitive_content::{
    PreparedSensitiveContentSummaryV1, SensitiveSummaryRepository, SensitiveSummaryRepositoryError,
};
pub use crate::terminal_v17::BillingProfileSnapshotV17;
use crate::terminal_v19::statement;
#[derive(Clone, Debug, serde::Serialize)]
pub struct ChannelSnapshotInputV21 {
    pub provider_version_id: i64,
    pub provider_credential_id: i64,
    pub credential_form: String,
    pub selection_reason: String,
    pub rules_version: i64,
    pub actual_upstream_method: String,
    pub actual_upstream_url: String,
    pub actual_upstream_url_truncated: bool,
    pub actual_upstream_url_original_bytes: i64,
}

#[derive(Clone, Debug)]
pub struct TerminalRequestInputV21 {
    pub record_id: i64,
    pub client_request_id: Option<String>,
    pub client_ip: Option<String>,
    pub logical_model_id: Option<i64>,
    pub logical_model_version_id: Option<i64>,
    pub requested_model_name: String,
    pub base_requested_model_name: Option<String>,
    pub resolved_patch_suffix: Option<String>,
    pub requested_model_namespace: String,
    pub requested_model_variant: String,
    pub visibility: String,
    pub upstream_outcome: String,
    pub actual_response_mode: String,
    pub error_code: Option<String>,
    pub received_at: i64,
    pub persisted_at: i64,
    pub total_duration_ms: i64,
    pub upstream_request_sent_after_ms: Option<i64>,
    pub first_response_body_after_ms: Option<i64>,
    pub first_token_after_ms: Option<i64>,
    pub upstream_request_sent_at: Option<i64>,
    pub upstream_response_headers_after_ms: Option<i64>,
    pub upstream_first_body_chunk_after_ms: Option<i64>,
    pub max_upstream_response_idle_ms: Option<i64>,
    pub downstream_route_id: String,
    pub upstream_http_status: Option<i64>,
    pub downstream_http_status: Option<i64>,
    pub error_http_status: Option<i64>,
    pub timeout_phase: Option<String>,
    pub retry_after_seconds: Option<i64>,
    pub error_summary: Option<String>,
    pub error_summary_truncated: Option<bool>,
    pub error_summary_original_bytes: Option<i64>,
    pub channel: Option<ChannelSnapshotInputV21>,
    pub diagnostic_context: Option<PreparedRequestDiagnosticContextV1>,
    pub billing_profiles: Vec<BillingProfileSnapshotV17>,
    pub envelope: EvidenceEnvelopeV21,
    pub sensitive_content_summary: Option<PreparedSensitiveContentSummaryV1>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalPersistOutcomeV21 {
    Inserted,
    Existing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalGraphSummaryV21 {
    pub record_id: i64,
    pub request_id: String,
    pub evidence_digest: Vec<u8>,
    pub evidence_schema_version: i64,
    pub cost_schema_version: Option<i64>,
    pub settlement_schema_version: Option<i64>,
    pub execution_components: i64,
    pub usage_quantities: i64,
    pub image_results: i64,
    pub cost_components: i64,
    pub cost_lines: i64,
    pub settlement_components: i64,
    pub debit_count: i64,
}

#[derive(Debug, Error)]
pub enum TerminalStoreV21Error {
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error(transparent)]
    HistoricalShared(#[from] crate::terminal_v19::TerminalStoreV19Error),
    #[error("User, Key and wallet do not have one frozen owner")]
    OwnerMismatch,
    #[error("terminal persistence input is invalid")]
    InvalidInput,
    #[error("request identity already exists with a different V21 graph")]
    IdempotencyConflict,
    #[error("persisted V21 graph is incomplete or inconsistent")]
    InconsistentGraph,
    #[error("credit projection could not be updated")]
    CreditConflict,
}

impl From<diesel::result::Error> for TerminalStoreV21Error {
    fn from(value: diesel::result::Error) -> Self {
        Self::Persistence(value.into())
    }
}

#[derive(QueryableByName)]
pub(crate) struct DigestRow {
    #[diesel(sql_type = Binary)]
    pub(crate) evidence_content_sha256: Vec<u8>,
    #[diesel(sql_type = Binary)]
    pub(crate) auxiliary_sha256: Vec<u8>,
    #[diesel(sql_type = Nullable<Binary>)]
    pub(crate) diagnostic_context_sha256: Option<Vec<u8>>,
}

#[derive(QueryableByName)]
struct SummaryRow {
    #[diesel(sql_type = BigInt)]
    record_id: i64,
    #[diesel(sql_type = Text)]
    request_id: String,
    #[diesel(sql_type = Binary)]
    evidence_digest: Vec<u8>,
    #[diesel(sql_type = BigInt)]
    evidence_schema_version: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    cost_schema_version: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    settlement_schema_version: Option<i64>,
    #[diesel(sql_type = BigInt)]
    execution_components: i64,
    #[diesel(sql_type = BigInt)]
    usage_quantities: i64,
    #[diesel(sql_type = BigInt)]
    image_results: i64,
    #[diesel(sql_type = BigInt)]
    cost_components: i64,
    #[diesel(sql_type = BigInt)]
    cost_lines: i64,
    #[diesel(sql_type = BigInt)]
    settlement_components: i64,
    #[diesel(sql_type = BigInt)]
    debit_count: i64,
}

pub struct TerminalStoreV21;

impl TerminalStoreV21 {
    pub async fn persist(
        database: &DatabaseRuntime,
        input: TerminalRequestInputV21,
    ) -> Result<TerminalPersistOutcomeV21, TerminalStoreV21Error> {
        validate_input(&input)?;
        let digest = decode_digest(input.envelope.content_digest())?;
        let auxiliary_digest = auxiliary_digest(&input)?;
        let request_id = input.envelope.request_id().as_str().to_owned();
        let transaction_id = input
            .envelope
            .terminal_credit()
            .and_then(|credit| credit.transaction)
            .map(|_| database.id_generator().generate_id());
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        no_models,
                        write_transaction(TerminalStoreV21Error),
                        async move |conn| {
                            // First statement takes the real Key row lock; no snapshot is opened before it.
                            let locked = diesel_async::RunQueryDsl::execute(
                                statement::Statement::new(
                                    "UPDATE api_key SET revision=revision WHERE id=$1",
                                )
                                .bind::<BigInt, _>(input.envelope.request_record().api_key_id),
                                &mut *conn,
                            )
                            .await?;
                            if locked != 1 {
                                return Err(TerminalStoreV21Error::OwnerMismatch);
                            }
                            if let Some(existing) = load_existing_digest(conn, &request_id).await? {
                                let diagnostic_digest = input
                                    .diagnostic_context
                                    .as_ref()
                                    .map(|context| context.digest.as_slice());
                                return if existing.evidence_content_sha256 == digest
                                    && existing.auxiliary_sha256 == auxiliary_digest
                                    && existing.diagnostic_context_sha256.as_deref()
                                        == diagnostic_digest
                                {
                                    Ok(TerminalPersistOutcomeV21::Existing)
                                } else {
                                    Err(TerminalStoreV21Error::IdempotencyConflict)
                                };
                            }
                            if !owner_matches(conn, &input).await? {
                                return Err(TerminalStoreV21Error::OwnerMismatch);
                            }
                            insert_terminal_graph(
                                conn,
                                &input,
                                &digest,
                                &auxiliary_digest,
                                transaction_id,
                            )
                            .await?;
                            Ok(TerminalPersistOutcomeV21::Inserted)
                        }
                    )
                })
            })
            .await
    }

    pub async fn load_summary(
        database: &DatabaseRuntime,
        request_id: String,
    ) -> Result<TerminalGraphSummaryV21, TerminalStoreV21Error> {
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let row = diesel_async::RunQueryDsl::get_result::<SummaryRow>(statement::Statement::new("SELECT r.record_id,r.request_id,r.evidence_content_sha256 AS evidence_digest,r.evidence_schema_version,(SELECT schema_version FROM cost_fact c WHERE c.request_record_id=r.record_id) AS cost_schema_version,(SELECT schema_version FROM credit_settlement c WHERE c.request_record_id=r.record_id) AS settlement_schema_version,(SELECT count(*) FROM request_execution_component c WHERE c.request_record_id=r.record_id) AS execution_components,(SELECT count(*) FROM request_usage_quantity q WHERE q.request_record_id=r.record_id) AS usage_quantities,(SELECT count(*) FROM request_image_result i WHERE i.request_record_id=r.record_id) AS image_results,(SELECT count(*) FROM cost_component c WHERE c.request_record_id=r.record_id) AS cost_components,(SELECT count(*) FROM cost_line l WHERE l.request_record_id=r.record_id) AS cost_lines,(SELECT count(*) FROM credit_settlement_component s WHERE s.request_record_id=r.record_id) AS settlement_components,(SELECT count(*) FROM credit_transaction t WHERE t.request_record_id=r.record_id AND t.kind='COST_DEBIT') AS debit_count FROM request_record r WHERE r.request_id=$1").bind::<Text,_>(&request_id), &mut **conn).await.map_err(PersistenceError::from)?;
                Ok(TerminalGraphSummaryV21 { record_id: row.record_id, request_id: row.request_id, evidence_digest: row.evidence_digest, evidence_schema_version: row.evidence_schema_version, cost_schema_version: row.cost_schema_version, settlement_schema_version: row.settlement_schema_version, execution_components: row.execution_components, usage_quantities: row.usage_quantities, image_results: row.image_results, cost_components: row.cost_components, cost_lines: row.cost_lines, settlement_components: row.settlement_components, debit_count: row.debit_count })
            })
        })).await
    }
}

pub(crate) fn validate_input(input: &TerminalRequestInputV21) -> Result<(), TerminalStoreV21Error> {
    let record = input.envelope.request_record();
    let logical = input.logical_model_id.is_some() && input.logical_model_version_id.is_some();
    let namespace_valid = match input.requested_model_namespace.as_str() {
        "PHYSICAL" => input.logical_model_id.is_none() && input.logical_model_version_id.is_none(),
        "LOGICAL" => logical,
        _ => false,
    };
    let variant_valid = match input.requested_model_variant.as_str() {
        "BASE" => input.resolved_patch_suffix.is_none(),
        "SUFFIX" => input
            .resolved_patch_suffix
            .as_ref()
            .is_some_and(|s| cyder_domain::request_patch::validate_request_patch_suffix(s).is_ok()),
        _ => false,
    };
    let formed = match input.actual_response_mode.as_str() {
        "NOT_FORMED" => false,
        "NON_STREAMING" | "STREAMING" => true,
        _ => return Err(TerminalStoreV21Error::InvalidInput),
    };
    let success_visibility = record.terminal.status != EvidenceTerminalStatusV17::Succeeded
        || match input.actual_response_mode.as_str() {
            "NON_STREAMING" => input.visibility == "headers_committed",
            "STREAMING" => matches!(
                input.visibility.as_str(),
                "headers_committed" | "body_started"
            ),
            _ => false,
        };
    if !namespace_valid
        || !variant_valid
        || formed != record.terminal.downstream_formed
        || !success_visibility
        || record.dispatched() != input.upstream_request_sent_after_ms.is_some()
    {
        return Err(TerminalStoreV21Error::InvalidInput);
    }
    let credential = input.envelope.credentials();
    match (&credential.provider, &input.channel) {
        (None, None) => {}
        (Some(identity), Some(channel))
            if identity.provider_version_id == channel.provider_version_id
                && identity.provider_credential_id == channel.provider_credential_id
                && enum_text(&identity.credential_form)? == channel.credential_form => {}
        _ => return Err(TerminalStoreV21Error::InvalidInput),
    }
    validate_sensitive_summary(input)?;

    if input.record_id <= 0
        || input.persisted_at < input.received_at
        || input.total_duration_ms < 0
        || input.requested_model_name.is_empty()
        || input.billing_profiles.len()
            != input
                .envelope
                .request_record()
                .execution
                .as_ref()
                .map_or(0, |execution| execution.components.len())
    {
        return Err(TerminalStoreV21Error::InvalidInput);
    }
    let profiles = input
        .billing_profiles
        .iter()
        .map(|profile| (profile.component_id, profile))
        .collect::<BTreeMap<_, _>>();
    if profiles.len() != input.billing_profiles.len()
        || profiles
            .values()
            .any(|profile| profile.profile_id <= 0 || profile.profile_version_id <= 0)
    {
        return Err(TerminalStoreV21Error::InvalidInput);
    }
    // Relational profile IDs must be the same immutable identities included
    // in the V21 canonical graph, never a current-config reinterpretation.
    if let Some(context) = input.envelope.rating_context() {
        if context.components().iter().any(|component| {
            profiles
                .get(&component.identity.component_id)
                .is_none_or(|profile| {
                    profile.profile_id != component.profile.profile_id
                        || profile.profile_version_id != component.profile.profile_version_id
                })
        }) {
            return Err(TerminalStoreV21Error::InvalidInput);
        }
    }
    if input.envelope.request_record().dispatched() != input.channel.is_some() {
        return Err(TerminalStoreV21Error::InvalidInput);
    }
    let has_admin_channel = input
        .channel
        .as_ref()
        .is_some_and(|channel| channel.selection_reason == "ADMIN_DIAGNOSTIC");
    if has_admin_channel != (input.channel.is_some() && input.diagnostic_context.is_some()) {
        return Err(TerminalStoreV21Error::InvalidInput);
    }
    if let Some(context) = &input.diagnostic_context {
        let decoded =
            cyder_domain::model_diagnostics::DiagnosticRequestContext::decode(&context.payload)
                .map_err(|_| TerminalStoreV21Error::InvalidInput)?;
        let rebuilt = PreparedRequestDiagnosticContextV1::try_new(&decoded, context.created_at)
            .map_err(|_| TerminalStoreV21Error::InvalidInput)?;
        if diagnostic_identity(context) != diagnostic_identity(&rebuilt)
            || decoded.request_id() != input.envelope.request_id()
        {
            return Err(TerminalStoreV21Error::InvalidInput);
        }
        let record = input.envelope.request_record();
        let execution_mismatch = record.execution.as_ref().is_some_and(|execution| {
            execution.actual_api.channel_type.as_str() != context.channel_type
                || execution.actual_api.api_id.as_str() != context.api_id
                || enum_text(&execution.request_contract)
                    .map_or(true, |contract| contract != context.request_contract)
                || execution.components.first().is_none_or(|component| {
                    component.provider_id != context.provider_id
                        || component.model_id != context.model_id
                        || component.model_version_id != context.model_version_id
                })
        });
        if context.payload.len()
            > cyder_domain::model_diagnostics::MAX_DIAGNOSTIC_REQUEST_CONTEXT_BYTES
            || context.operation != enum_text(&record.operation)?
            || context.digest.len() != 32
            || execution_mismatch
            || input.channel.as_ref().is_some_and(|channel| {
                channel.selection_reason != "ADMIN_DIAGNOSTIC"
                    || channel.provider_version_id != context.provider_version_id
                    || channel.provider_credential_id != context.provider_credential_id
                    || channel.credential_form != context.credential_form
            })
        {
            return Err(TerminalStoreV21Error::InvalidInput);
        }
    }
    Ok(())
}

impl TerminalRequestInputV21 {
    pub fn canonical_size_bytes(&self) -> usize {
        self.envelope
            .canonical_size_bytes()
            .saturating_add(
                self.diagnostic_context
                    .as_ref()
                    .map_or(0, PreparedRequestDiagnosticContextV1::canonical_size_bytes),
            )
            .saturating_add(
                self.sensitive_content_summary
                    .as_ref()
                    .map_or(0, PreparedSensitiveContentSummaryV1::canonical_size_bytes),
            )
            .saturating_add(auxiliary_canonical(self).map_or(usize::MAX, |bytes| bytes.len()))
    }
}

pub(crate) async fn load_existing_digest<C>(
    conn: &mut C,
    request_id: &str,
) -> Result<Option<DigestRow>, TerminalStoreV21Error>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend> + FromSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    String: FromSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend> + FromSql<Binary, C::Backend>,
    DigestRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
{
    diesel_async::RunQueryDsl::get_result::<DigestRow>(statement::Statement::new("SELECT r.evidence_content_sha256,r.canonical_request_sha256 AS auxiliary_sha256,d.context_sha256 AS diagnostic_context_sha256 FROM request_record r LEFT JOIN request_diagnostic_context d ON d.request_record_id=r.record_id WHERE r.request_id=$1").bind::<Text,_>(request_id), conn)
        .await
        .optional()
        .map_err(PersistenceError::from)
        .map_err(Into::into)
}

pub(crate) async fn insert_terminal_graph<C>(
    conn: &mut C,
    input: &TerminalRequestInputV21,
    digest: &[u8],
    auxiliary_digest: &[u8],
    transaction_id: Option<i64>,
) -> Result<(), TerminalStoreV21Error>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i32: ToSql<diesel::sql_types::Integer, C::Backend>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend> + FromSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    String: FromSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend> + FromSql<Binary, C::Backend>,
{
    let record = input.envelope.request_record();
    let request_id = record.request_id.as_str();
    let status = match record.terminal.status {
        EvidenceTerminalStatusV17::Succeeded => "SUCCESS",
        EvidenceTerminalStatusV17::Cancelled => "CANCELLED",
        EvidenceTerminalStatusV17::Rejected
        | EvidenceTerminalStatusV17::Failed
        | EvidenceTerminalStatusV17::DeliveryFailed => "ERROR",
    };
    let terminal_stage = match record.terminal.stage {
        EvidenceTerminalStageV17::Admission
        | EvidenceTerminalStageV17::Parse
        | EvidenceTerminalStageV17::PreDispatch => "PRE_DISPATCH",
        EvidenceTerminalStageV17::Upstream | EvidenceTerminalStageV17::Transform => "UPSTREAM",
        EvidenceTerminalStageV17::DownstreamDelivery => "DOWNSTREAM_DELIVERY",
    };
    let identity = input.envelope.user_identity();
    diesel_async::RunQueryDsl::execute(statement::Statement::new("INSERT INTO request_record(record_id,request_id,client_request_id,user_id,username_snapshot,api_key_id,api_key_credential_id,logical_model_id,logical_model_version_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,error_code,received_at,persisted_at,total_duration_ms,upstream_request_sent_after_ms,first_response_body_after_ms,first_token_after_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22,$23,$24,21,$25,$26)")
            .bind::<BigInt,_>(input.record_id).bind::<Text,_>(request_id).bind::<Nullable<Text>,_>(input.client_request_id.as_deref())
            .bind::<BigInt,_>(identity.user_id()).bind::<Text,_>(identity.username().as_str())
            .bind::<BigInt,_>(record.api_key_id).bind::<BigInt,_>(input.envelope.credentials().api_key_credential_id)
            .bind::<Nullable<BigInt>,_>(input.logical_model_id).bind::<Nullable<BigInt>,_>(input.logical_model_version_id).bind::<Text,_>(enum_text(&record.operation)?).bind::<Text,_>(enum_text(&record.downstream_protocol)?)
            .bind::<Text,_>(&input.requested_model_name).bind::<Text,_>(&input.requested_model_namespace).bind::<Text,_>(&input.requested_model_variant).bind::<Text,_>(status).bind::<Text,_>(terminal_stage).bind::<Text,_>(&input.visibility)
            .bind::<Nullable<Text>,_>(input.error_code.as_deref()).bind::<BigInt,_>(input.received_at).bind::<BigInt,_>(input.persisted_at).bind::<BigInt,_>(input.total_duration_ms)
            .bind::<Nullable<BigInt>,_>(input.upstream_request_sent_after_ms).bind::<Nullable<BigInt>,_>(input.first_response_body_after_ms).bind::<Nullable<BigInt>,_>(input.first_token_after_ms).bind::<Binary,_>(digest.to_vec()).bind::<Binary,_>(auxiliary_digest.to_vec()), &mut *conn).await.map_err(PersistenceError::from)?;
    insert_diagnostic_context(conn, input).await?;
    insert_detail_and_channel(conn, input).await?;
    insert_execution_and_usage(conn, input).await?;
    insert_cost(conn, input, digest).await?;
    insert_settlement(conn, input, transaction_id).await?;
    if input.envelope.cost_fact().is_some() {
        crate::query_v2::usd::valuation(conn, input.record_id, input.persisted_at).await?;
        crate::query_v2::usd::wallet(conn, input.record_id, input.persisted_at).await?;
    }
    insert_diagnostics(conn, input).await?;
    insert_artifacts(conn, input).await?;
    if let Some(summary) = &input.sensitive_content_summary {
        SensitiveSummaryRepository::insert_in_transaction(conn, input.record_id, summary).await?;
    }

    Ok(())
}

async fn insert_diagnostic_context<C>(
    conn: &mut C,
    input: &TerminalRequestInputV21,
) -> Result<(), TerminalStoreV21Error>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend>,
{
    let Some(context) = &input.diagnostic_context else {
        return Ok(());
    };
    diesel_async::RunQueryDsl::execute(
        statement::Statement::new("INSERT INTO request_diagnostic_context(request_record_id,schema_version,source,entry_kind,case_id,template_version,step_ordinal,provider_id,provider_version_id,model_id,model_version_id,channel_type,api_id,request_contract,operation,is_stream,provider_credential_id,credential_form,context_payload,context_sha256,created_at) VALUES($1,$2,'ADMIN_DIAGNOSTIC',$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20)")
            .bind::<BigInt, _>(input.record_id)
            .bind::<BigInt, _>(context.schema_version)
            .bind::<Text, _>(&context.entry_kind)
            .bind::<Text, _>(&context.case_id)
            .bind::<BigInt, _>(context.template_version)
            .bind::<BigInt, _>(context.step_ordinal)
            .bind::<BigInt, _>(context.provider_id)
            .bind::<BigInt, _>(context.provider_version_id)
            .bind::<BigInt, _>(context.model_id)
            .bind::<BigInt, _>(context.model_version_id)
            .bind::<Text, _>(&context.channel_type)
            .bind::<Text, _>(&context.api_id)
            .bind::<Text, _>(&context.request_contract)
            .bind::<Text, _>(&context.operation)
            .bind::<Bool, _>(context.is_stream)
            .bind::<BigInt, _>(context.provider_credential_id)
            .bind::<Text, _>(&context.credential_form)
            .bind::<Text, _>(&context.payload)
            .bind::<Binary, _>(context.digest.clone())
            .bind::<BigInt, _>(context.created_at),
        &mut *conn,
    )
    .await
    .map_err(PersistenceError::from)?;
    Ok(())
}

async fn insert_artifacts<C>(
    conn: &mut C,
    input: &TerminalRequestInputV21,
) -> Result<(), TerminalStoreV21Error>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend>,
{
    for manifest in input.envelope.artifact_initial_manifests() {
        let row = NewRequestArtifactRow::try_from_manifest(input.record_id, manifest)
            .map_err(|_| TerminalStoreV21Error::InvalidInput)?;
        diesel_async::RunQueryDsl::execute(
            statement::Statement::new("INSERT INTO request_artifact(request_record_id,artifact_kind,capture_outcome,storage_backend,object_state,object_state_updated_at,last_verified_at,manifest_schema_version,manifest_payload,manifest_sha256) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)")
                .bind::<BigInt, _>(row.request_record_id)
                .bind::<Text, _>(&row.artifact_kind)
                .bind::<Text, _>(&row.capture_outcome)
                .bind::<Nullable<Text>, _>(row.storage_backend.as_deref())
                .bind::<Text, _>(&row.object_state)
                .bind::<BigInt, _>(row.object_state_updated_at)
                .bind::<Nullable<BigInt>, _>(row.last_verified_at)
                .bind::<BigInt, _>(row.manifest_schema_version)
                .bind::<Text, _>(&row.manifest_payload)
                .bind::<Binary, _>(row.manifest_sha256),
            &mut *conn,
        )
        .await
        .map_err(PersistenceError::from)?;
    }
    Ok(())
}

async fn insert_detail_and_channel<C>(
    conn: &mut C,
    input: &TerminalRequestInputV21,
) -> Result<(), TerminalStoreV21Error>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend>,
{
    diesel_async::RunQueryDsl::execute(statement::Statement::new("INSERT INTO request_record_detail(request_record_id,client_ip,downstream_route_id,base_requested_model_name,resolved_patch_suffix,upstream_outcome,actual_response_mode,upstream_http_status,downstream_http_status,error_http_status,timeout_phase,retry_after_seconds,error_summary,error_summary_truncated,error_summary_original_bytes,upstream_request_sent_at,upstream_response_headers_after_ms,upstream_first_body_chunk_after_ms,max_upstream_response_idle_ms) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19)")
        .bind::<BigInt,_>(input.record_id).bind::<Nullable<Text>,_>(input.client_ip.as_deref()).bind::<Text,_>(&input.downstream_route_id).bind::<Nullable<Text>,_>(input.base_requested_model_name.as_deref()).bind::<Nullable<Text>,_>(input.resolved_patch_suffix.as_deref()).bind::<Text,_>(&input.upstream_outcome).bind::<Text,_>(&input.actual_response_mode)
        .bind::<Nullable<BigInt>,_>(input.upstream_http_status).bind::<Nullable<BigInt>,_>(input.downstream_http_status).bind::<Nullable<BigInt>,_>(input.error_http_status).bind::<Nullable<Text>,_>(input.timeout_phase.as_deref()).bind::<Nullable<BigInt>,_>(input.retry_after_seconds).bind::<Nullable<Text>,_>(input.error_summary.as_deref()).bind::<Nullable<Bool>,_>(input.error_summary_truncated).bind::<Nullable<BigInt>,_>(input.error_summary_original_bytes).bind::<Nullable<BigInt>,_>(input.upstream_request_sent_at).bind::<Nullable<BigInt>,_>(input.upstream_response_headers_after_ms).bind::<Nullable<BigInt>,_>(input.upstream_first_body_chunk_after_ms).bind::<Nullable<BigInt>,_>(input.max_upstream_response_idle_ms), &mut *conn).await.map_err(PersistenceError::from)?;
    if let (Some(execution), Some(channel)) =
        (&input.envelope.request_record().execution, &input.channel)
    {
        diesel_async::RunQueryDsl::execute(statement::Statement::new("INSERT INTO request_channel_api_snapshot(request_record_id,provider_id,provider_version_id,channel_type,api_id,request_contract,rules_version,selection_reason,provider_credential_id,credential_form,actual_upstream_method,actual_upstream_url,actual_upstream_url_truncated,actual_upstream_url_original_bytes) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14)")
        .bind::<BigInt,_>(input.record_id).bind::<BigInt,_>(execution.components[0].provider_id).bind::<BigInt,_>(channel.provider_version_id).bind::<Text,_>(execution.actual_api.channel_type.as_str()).bind::<Text,_>(execution.actual_api.api_id.as_str()).bind::<Text,_>(enum_text(&execution.request_contract)?).bind::<BigInt,_>(channel.rules_version).bind::<Text,_>(&channel.selection_reason).bind::<BigInt,_>(channel.provider_credential_id).bind::<Text,_>(&channel.credential_form).bind::<Text,_>(&channel.actual_upstream_method).bind::<Text,_>(&channel.actual_upstream_url).bind::<Bool,_>(channel.actual_upstream_url_truncated).bind::<BigInt,_>(channel.actual_upstream_url_original_bytes), &mut *conn).await.map_err(PersistenceError::from)?;
    }
    Ok(())
}

async fn insert_execution_and_usage<C>(
    conn: &mut C,
    input: &TerminalRequestInputV21,
) -> Result<(), TerminalStoreV21Error>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend>,
{
    let profiles = input
        .billing_profiles
        .iter()
        .map(|v| (v.component_id, v))
        .collect::<BTreeMap<_, _>>();
    let usage = input.envelope.usage_fact();
    let components = usage.components();
    if let Some(execution) = &input.envelope.request_record().execution {
        for identity in &execution.components {
            let profile = profiles
                .get(&identity.component_id)
                .ok_or(TerminalStoreV21Error::InvalidInput)?;
            let usage_component = components
                .iter()
                .find(|v| v.identity().component_id == identity.component_id)
                .ok_or(TerminalStoreV21Error::InvalidInput)?;
            diesel_async::RunQueryDsl::execute(statement::Statement::new("INSERT INTO request_execution_component(request_record_id,component_ordinal,component_role,billing_scene,provider_id,provider_version_id,model_id,model_version_id,public_name,upstream_model_name,billing_profile_id,billing_profile_version_id,producer_profile,usage_finality) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14)")
        .bind::<BigInt,_>(input.record_id).bind::<BigInt,_>(i64::from(identity.component_id)).bind::<Text,_>(enum_text(&identity.role)?).bind::<Text,_>(enum_text(&identity.scene)?).bind::<BigInt,_>(identity.provider_id).bind::<BigInt,_>(input.channel.as_ref().ok_or(TerminalStoreV21Error::InvalidInput)?.provider_version_id).bind::<BigInt,_>(identity.model_id).bind::<BigInt,_>(identity.model_version_id).bind::<Text,_>(identity.public_name.as_str()).bind::<Text,_>(identity.upstream_model_name.as_str()).bind::<BigInt,_>(profile.profile_id).bind::<BigInt,_>(profile.profile_version_id).bind::<Text,_>(enum_text(&usage_component.producer_profile())?).bind::<Text,_>(enum_text(&usage_component.finality())?), &mut *conn).await.map_err(PersistenceError::from)?;
        }
    }
    diesel_async::RunQueryDsl::execute(statement::Statement::new("INSERT INTO request_usage_fact(request_record_id,schema_version,applicability,completeness,finality,request_count,known_token_lower_bound,producer_profile,created_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)").bind::<BigInt,_>(input.record_id).bind::<BigInt,_>(i64::from(usage.schema_version())).bind::<Text,_>(enum_text(&usage.applicability())?).bind::<Text,_>(enum_text(&usage.completeness())?).bind::<Text,_>(enum_text(&usage.finality())?).bind::<Nullable<BigInt>,_>((usage.applicability()==cyder_domain::usage::v2::UsageFactApplicability::Applicable).then_some(i64::from(usage.request_count()))).bind::<BigInt,_>(known_token_lower_bound(usage)?).bind::<Nullable<Text>,_>(components.first().map(|v|enum_text(&v.producer_profile())).transpose()?.as_deref()).bind::<BigInt,_>(input.persisted_at), &mut *conn).await.map_err(PersistenceError::from)?;
    for component in components {
        for (ordinal, quantity) in component.quantities().iter().enumerate() {
            let (availability, value, source, reason) = match quantity.value {
                UsageQuantityValue::Known { quantity, source } => (
                    "KNOWN",
                    Some(i64::try_from(quantity).map_err(|_| TerminalStoreV21Error::InvalidInput)?),
                    Some(enum_text(&source)?),
                    None,
                ),
                UsageQuantityValue::Unknown { reason } => {
                    ("UNKNOWN", None, None, Some(enum_text(&reason)?))
                }
                UsageQuantityValue::NotApplicable => ("NOT_APPLICABLE", None, None, None),
            };
            diesel_async::RunQueryDsl::execute(statement::Statement::new("INSERT INTO request_usage_quantity(request_record_id,component_ordinal,quantity_ordinal,measure,direction,modality,cache_kind,purpose,observation_scope,accounting_role,availability,quantity,source,unknown_reason) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14)").bind::<BigInt,_>(input.record_id).bind::<BigInt,_>(i64::from(component.identity().component_id)).bind::<BigInt,_>(i64::try_from(ordinal).map_err(|_|TerminalStoreV21Error::InvalidInput)?).bind::<Text,_>(enum_text(&quantity.key.measure)?).bind::<Text,_>(enum_text(&quantity.key.direction)?).bind::<Text,_>(enum_text(&quantity.key.modality)?).bind::<Text,_>(enum_text(&quantity.key.cache)?).bind::<Text,_>(enum_text(&quantity.key.purpose)?).bind::<Text,_>(enum_text(&quantity.key.scope)?).bind::<Text,_>(enum_text(&quantity.accounting_role)?).bind::<Text,_>(availability).bind::<Nullable<BigInt>,_>(value).bind::<Nullable<Text>,_>(source.as_deref()).bind::<Nullable<Text>,_>(reason.as_deref()), &mut *conn).await.map_err(PersistenceError::from)?;
        }
        for (ordinal, image) in component.image_results().iter().enumerate() {
            let result_id = format!(
                "{}:{}",
                image.identity.namespace.as_str(),
                image.identity.native_id.as_str()
            );
            diesel_async::RunQueryDsl::execute(statement::Statement::new("INSERT INTO request_image_result(request_record_id,component_ordinal,result_ordinal,result_id,result_class,source,phase,occurrence_ordinal,projected,content_sha256) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,NULL)").bind::<BigInt,_>(input.record_id).bind::<BigInt,_>(i64::from(component.identity().component_id)).bind::<BigInt,_>(i64::try_from(ordinal).map_err(|_|TerminalStoreV21Error::InvalidInput)?).bind::<Text,_>(result_id).bind::<Text,_>(enum_text(&image.class)?).bind::<Text,_>(enum_text(&image.source)?).bind::<Text,_>(enum_text(&image.class)?).bind::<BigInt,_>(i64::try_from(ordinal).map_err(|_|TerminalStoreV21Error::InvalidInput)?).bind::<Bool,_>(image.downstream_materialized), &mut *conn).await.map_err(PersistenceError::from)?;
            if let Some(spec) = &image.spec {
                insert_image_spec(
                    conn,
                    input.record_id,
                    component.identity().component_id,
                    ordinal,
                    spec,
                )
                .await?;
            }
        }
    }
    Ok(())
}

async fn insert_image_spec<C>(
    conn: &mut C,
    record_id: i64,
    component_id: u16,
    ordinal: usize,
    spec: &cyder_domain::usage::v2::ImageSpec,
) -> Result<(), TerminalStoreV21Error>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend>,
{
    diesel_async::RunQueryDsl::execute(statement::Statement::new("INSERT INTO request_image_spec(request_record_id,component_ordinal,result_ordinal,width,width_source,height,height_source,resolution_namespace,resolution_value,resolution_source,quality_namespace,quality_value,quality_source) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)").bind::<BigInt,_>(record_id).bind::<BigInt,_>(i64::from(component_id)).bind::<BigInt,_>(i64::try_from(ordinal).map_err(|_|TerminalStoreV21Error::InvalidInput)?).bind::<Nullable<BigInt>,_>(spec.width.as_ref().map(|v|i64::from(v.value))).bind::<Nullable<Text>,_>(spec.width.as_ref().map(|v|image_spec_source(v.source))).bind::<Nullable<BigInt>,_>(spec.height.as_ref().map(|v|i64::from(v.value))).bind::<Nullable<Text>,_>(spec.height.as_ref().map(|v|image_spec_source(v.source))).bind::<Nullable<Text>,_>(spec.resolution_tier.as_ref().map(|v|v.namespace.as_str())).bind::<Nullable<Text>,_>(spec.resolution_tier.as_ref().map(|v|v.value.as_str())).bind::<Nullable<Text>,_>(spec.resolution_tier.as_ref().map(|v|image_spec_source(v.source))).bind::<Nullable<Text>,_>(spec.quality.as_ref().map(|v|v.namespace.as_str())).bind::<Nullable<Text>,_>(spec.quality.as_ref().map(|v|v.value.as_str())).bind::<Nullable<Text>,_>(spec.quality.as_ref().map(|v|image_spec_source(v.source))), conn).await.map_err(PersistenceError::from)?;
    Ok(())
}

async fn insert_cost<C>(
    conn: &mut C,
    input: &TerminalRequestInputV21,
    _digest: &[u8],
) -> Result<(), TerminalStoreV21Error>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    String: FromSql<Text, C::Backend>,
    bool: ToSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend> + FromSql<Binary, C::Backend>,
{
    let Some(cost) = input.envelope.cost_fact() else {
        return Ok(());
    };
    let context = input
        .envelope
        .rating_context()
        .ok_or(TerminalStoreV21Error::InvalidInput)?;
    let prepared = crate::cost_v7::PreparedCostFactV7::try_new(
        input.record_id,
        input.persisted_at,
        input.envelope.usage_fact(),
        context.clone(),
        cost.clone(),
    )?;
    crate::cost_v7::insert_prepared_cost_v7(conn, &prepared).await?;
    Ok(())
}

async fn insert_settlement<C>(
    conn: &mut C,
    input: &TerminalRequestInputV21,
    transaction_id: Option<i64>,
) -> Result<(), TerminalStoreV21Error>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend>,
{
    let Some(terminal) = input.envelope.terminal_credit() else {
        return Ok(());
    };
    let s = &terminal.settlement;
    diesel_async::RunQueryDsl::execute(statement::Statement::new("INSERT INTO credit_settlement(request_record_id,schema_version,api_key_id,credit_account_id,status,account_currency_code,converted_amount_picos,unknown_exposure_added,failure_reason,created_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,NULL,$9)").bind::<BigInt,_>(input.record_id).bind::<BigInt,_>(i64::from(s.schema_version)).bind::<BigInt,_>(s.api_key_id).bind::<BigInt,_>(s.credit_account_id).bind::<Text,_>(enum_text(&s.status)?).bind::<Text,_>(s.account_currency.as_str()).bind::<Nullable<BigInt>,_>(s.converted_amount_picos).bind::<Bool,_>(s.adds_unknown_exposure()).bind::<BigInt,_>(input.persisted_at), &mut *conn).await.map_err(PersistenceError::from)?;
    let context = input
        .envelope
        .rating_context()
        .ok_or(TerminalStoreV21Error::InvalidInput)?;
    for component in &s.components {
        let rating = context
            .component(component.component_id)
            .ok_or(TerminalStoreV21Error::InvalidInput)?;
        let (fx_kind, fx_id, num, den) = fx_columns(rating.wallet_fx.as_ref());
        diesel_async::RunQueryDsl::execute(statement::Statement::new("INSERT INTO credit_settlement_component(request_record_id,component_ordinal,source_currency_code,source_amount_picos,fx_kind,fx_rate_fact_id,fx_numerator,fx_denominator,account_currency_code,converted_amount_picos,issue_code) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)").bind::<BigInt,_>(input.record_id).bind::<BigInt,_>(i64::from(component.component_id)).bind::<Nullable<Text>,_>(component.source_currency.as_ref().map(|v|v.as_str())).bind::<Nullable<BigInt>,_>(component.source_amount_picos).bind::<Text,_>(fx_kind).bind::<Nullable<BigInt>,_>(fx_id).bind::<Nullable<BigInt>,_>(num).bind::<Nullable<BigInt>,_>(den).bind::<Text,_>(s.account_currency.as_str()).bind::<Nullable<BigInt>,_>(component.converted_amount_picos).bind::<Nullable<Text>,_>(component.issue.as_ref().map(enum_text).transpose()?.as_deref()), &mut *conn).await.map_err(PersistenceError::from)?;
    }
    let projection = &terminal.projection;
    let affected=diesel_async::RunQueryDsl::execute(statement::Statement::new("UPDATE credit_balance_projection SET revision=revision+1,available_amount_picos=available_amount_picos+$1,consumed_amount_picos=consumed_amount_picos+$2,unknown_exposure_count=unknown_exposure_count+$3,updated_at=$4 WHERE credit_account_id=$5").bind::<BigInt,_>(projection.available_amount_delta_picos).bind::<BigInt,_>(projection.consumed_amount_delta_picos).bind::<BigInt,_>(i64::try_from(projection.unknown_exposure_delta).map_err(|_|TerminalStoreV21Error::InvalidInput)?).bind::<BigInt,_>(input.persisted_at).bind::<BigInt,_>(s.credit_account_id), &mut *conn).await.map_err(PersistenceError::from)?;
    if affected != 1 {
        return Err(TerminalStoreV21Error::CreditConflict);
    };
    if let Some(tx) = terminal.transaction {
        diesel_async::RunQueryDsl::execute(statement::Statement::new("INSERT INTO credit_transaction(id,credit_account_id,kind,amount_picos,request_record_id,created_at) VALUES($1,$2,$3,$4,$5,$6)").bind::<BigInt,_>(transaction_id.ok_or(TerminalStoreV21Error::InvalidInput)?).bind::<BigInt,_>(s.credit_account_id).bind::<Text,_>(match tx.kind{CreditTransactionKind::CostDebit=>"COST_DEBIT",_=>return Err(TerminalStoreV21Error::InvalidInput)}).bind::<BigInt,_>(tx.amount_picos).bind::<BigInt,_>(input.record_id).bind::<BigInt,_>(input.persisted_at), &mut *conn).await.map_err(PersistenceError::from)?;
    }
    Ok(())
}

async fn insert_diagnostics<C>(
    conn: &mut C,
    input: &TerminalRequestInputV21,
) -> Result<(), TerminalStoreV21Error>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend>,
{
    for d in input.envelope.diagnostics() {
        diesel_async::RunQueryDsl::execute(statement::Statement::new("INSERT INTO request_diagnostic(request_record_id,ordinal,code,component_ordinal,detail) VALUES($1,$2,$3,$4,$5)").bind::<BigInt,_>(input.record_id).bind::<BigInt,_>(i64::from(d.sequence)).bind::<Text,_>(enum_text(&d.code)?).bind::<Nullable<BigInt>,_>(d.component_id.map(i64::from)).bind::<Nullable<Text>,_>(d.selector.as_ref().map(selector_text).transpose()?.as_deref()), &mut *conn).await.map_err(PersistenceError::from)?;
    }
    Ok(())
}

fn known_token_lower_bound(
    usage: &cyder_domain::usage::v2::RequestUsageFact,
) -> Result<i64, TerminalStoreV21Error> {
    let mut total = 0_i64;
    for quantity in usage.components().iter().flat_map(|v| v.quantities()) {
        if quantity.accounting_role != cyder_domain::usage::v2::UsageAccountingRole::Chargeable {
            continue;
        }
        if let (
            cyder_domain::usage::v2::UsageMeasure::Token,
            UsageQuantityValue::Known { quantity, .. },
        ) = (quantity.key.measure, quantity.value)
        {
            total = total
                .checked_add(
                    i64::try_from(quantity).map_err(|_| TerminalStoreV21Error::InvalidInput)?,
                )
                .ok_or(TerminalStoreV21Error::InvalidInput)?;
        }
    }
    Ok(total)
}
fn fx_columns(
    fx: Option<&FrozenFxConversionV2>,
) -> (&'static str, Option<i64>, Option<i64>, Option<i64>) {
    match fx {
        Some(FrozenFxConversionV2::Identity { .. }) => ("IDENTITY", None, Some(1), Some(1)),
        Some(FrozenFxConversionV2::Rate {
            fx_rate_fact_id,
            ratio,
            ..
        }) => (
            "RATE",
            Some(*fx_rate_fact_id),
            Some(ratio.numerator()),
            Some(ratio.denominator()),
        ),
        Some(FrozenFxConversionV2::Missing { .. }) | None => ("MISSING", None, None, None),
    }
}
fn selector_text(value: &PriceSelectorV2) -> Result<String, TerminalStoreV21Error> {
    serde_json::to_string(value).map_err(|_| TerminalStoreV21Error::InvalidInput)
}
fn image_spec_source(value: ImageSpecSource) -> &'static str {
    match value {
        ImageSpecSource::ProviderReported => "PROVIDER_REPORTED",
        ImageSpecSource::DecodedHeader => "DECODED_HEADER",
        ImageSpecSource::ContractGuaranteed => "CONTRACT_GUARANTEED",
        ImageSpecSource::RequestDeclared => "REQUEST_DECLARED",
    }
}
pub(crate) fn enum_text<T: serde::Serialize>(value: &T) -> Result<String, TerminalStoreV21Error> {
    match serde_json::to_value(value).map_err(|_| TerminalStoreV21Error::InvalidInput)? {
        serde_json::Value::String(v) => Ok(v),
        _ => Err(TerminalStoreV21Error::InvalidInput),
    }
}
pub(crate) fn decode_digest(value: &str) -> Result<Vec<u8>, TerminalStoreV21Error> {
    if value.len() != 64 {
        return Err(TerminalStoreV21Error::InvalidInput);
    };
    (0..32)
        .map(|i| {
            u8::from_str_radix(&value[i * 2..i * 2 + 2], 16)
                .map_err(|_| TerminalStoreV21Error::InvalidInput)
        })
        .collect()
}

impl From<SensitiveSummaryRepositoryError> for TerminalStoreV21Error {
    fn from(error: SensitiveSummaryRepositoryError) -> Self {
        match error {
            SensitiveSummaryRepositoryError::Invalid => Self::InvalidInput,
            SensitiveSummaryRepositoryError::Persistence(error) => Self::Persistence(error),
        }
    }
}
fn validate_sensitive_summary(
    input: &TerminalRequestInputV21,
) -> Result<(), TerminalStoreV21Error> {
    if let Some(prepared) = &input.sensitive_content_summary {
        let summary = prepared.validate()?;
        let facts = summary.input();
        if summary.request_id() != input.envelope.request_id()
            || facts.user_id != input.envelope.user_identity().user_id()
            || input
                .envelope
                .request_record()
                .execution
                .as_ref()
                .is_some_and(|e| {
                    e.components
                        .iter()
                        .find(|c| c.role == cyder_domain::usage::v2::UsageComponentRole::Primary)
                        .is_none_or(|c| facts.provider_id != Some(c.provider_id))
                })
            || (input.envelope.request_record().operation
                != cyder_domain::enums::RequestOperation::Conversation
                && facts.status != cyder_domain::sensitive_content::EvaluationStatus::NotApplicable)
        {
            return Err(TerminalStoreV21Error::InvalidInput);
        }
    }
    Ok(())
}
fn auxiliary_canonical(
    input: &TerminalRequestInputV21,
) -> Result<cyder_domain::canonical::CanonicalJsonBytes, TerminalStoreV21Error> {
    let value = serde_json::json!({
        "envelope_digest":input.envelope.content_digest(),
        "client_request_id":input.client_request_id,
        "client_ip":input.client_ip,
        "logical_model_id":input.logical_model_id,
        "logical_model_version_id":input.logical_model_version_id,
        "requested_model_name":input.requested_model_name,
        "base_requested_model_name":input.base_requested_model_name,
        "resolved_patch_suffix":input.resolved_patch_suffix,
        "requested_model_namespace":input.requested_model_namespace,
        "requested_model_variant":input.requested_model_variant,
        "visibility":input.visibility,
        "upstream_outcome":input.upstream_outcome,
        "actual_response_mode":input.actual_response_mode,
        "error_code":input.error_code,
        "received_at":input.received_at,
        "persisted_at":input.persisted_at,
        "total_duration_ms":input.total_duration_ms,
        "upstream_request_sent_after_ms":input.upstream_request_sent_after_ms,
        "first_response_body_after_ms":input.first_response_body_after_ms,
        "first_token_after_ms":input.first_token_after_ms,
        "upstream_request_sent_at":input.upstream_request_sent_at,
        "upstream_response_headers_after_ms":input.upstream_response_headers_after_ms,
        "upstream_first_body_chunk_after_ms":input.upstream_first_body_chunk_after_ms,
        "max_upstream_response_idle_ms":input.max_upstream_response_idle_ms,
        "downstream_route_id":input.downstream_route_id,
        "upstream_http_status":input.upstream_http_status,
        "downstream_http_status":input.downstream_http_status,
        "error_http_status":input.error_http_status,
        "timeout_phase":input.timeout_phase,
        "retry_after_seconds":input.retry_after_seconds,
        "error_summary":input.error_summary,
        "error_summary_truncated":input.error_summary_truncated,
        "error_summary_original_bytes":input.error_summary_original_bytes,
        "channel":input.channel,
        "billing_profiles":input.billing_profiles.iter().map(|p|(p.component_id,p.profile_id,p.profile_version_id)).collect::<Vec<_>>(),
        "diagnostic_context":input.diagnostic_context.as_ref().map(diagnostic_identity),
        "sensitive_content_summary":input.sensitive_content_summary.as_ref().map(|s|&s.digest),
    });
    let canonical = cyder_domain::canonical::CanonicalJsonCodec::try_new(
        1024 * 1024,
        cyder_domain::canonical::MAX_CANONICAL_JSON_DEPTH,
    )
    .map_err(|_| TerminalStoreV21Error::InvalidInput)?
    .encode(&value)
    .map_err(|_| TerminalStoreV21Error::InvalidInput)?;
    Ok(canonical)
}
fn auxiliary_digest(input: &TerminalRequestInputV21) -> Result<Vec<u8>, TerminalStoreV21Error> {
    let canonical = auxiliary_canonical(input)?;
    Ok(cyder_domain::canonical::ContentDigest::compute(
        "evidence.terminal.v21.auxiliary",
        21,
        &canonical,
    )
    .map_err(|_| TerminalStoreV21Error::InvalidInput)?
    .as_bytes()
    .to_vec())
}
#[derive(QueryableByName)]
struct OwnerRow {
    #[diesel(sql_type=BigInt)]
    id: i64,
}
async fn owner_matches<C>(
    conn: &mut C,
    input: &TerminalRequestInputV21,
) -> Result<bool, TerminalStoreV21Error>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    bool: ToSql<Bool, C::Backend> + FromSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    String: FromSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend> + FromSql<Binary, C::Backend>,
    OwnerRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
{
    let row = diesel_async::RunQueryDsl::get_result::<OwnerRow>(
        statement::Statement::new("SELECT u.id FROM users u JOIN api_key k ON k.user_id=u.id JOIN credit_account a ON a.user_id=u.id WHERE u.id=$1 AND k.id=$2 AND ($3 IS NULL OR a.id=$3)").bind::<BigInt,_>(input.envelope.user_identity().user_id()).bind::<BigInt,_>(input.envelope.request_record().api_key_id).bind::<Nullable<BigInt>,_>(input.envelope.request_record().execution.as_ref().and_then(|e|e.credit.as_ref()).map(|c|c.credit_account_id)),
        conn,
    )
    .await
    .optional()?;
    Ok(row.is_some_and(|value| value.id == input.envelope.user_identity().user_id()))
}

fn diagnostic_identity(d: &PreparedRequestDiagnosticContextV1) -> serde_json::Value {
    serde_json::json!({"schema_version":d.schema_version,"entry_kind":d.entry_kind,"case_id":d.case_id,"template_version":d.template_version,"step_ordinal":d.step_ordinal,"provider_id":d.provider_id,"provider_version_id":d.provider_version_id,"model_id":d.model_id,"model_version_id":d.model_version_id,"channel_type":d.channel_type,"api_id":d.api_id,"request_contract":d.request_contract,"operation":d.operation,"is_stream":d.is_stream,"provider_credential_id":d.provider_credential_id,"credential_form":d.credential_form,"payload":d.payload,"digest":d.digest,"created_at":d.created_at})
}
