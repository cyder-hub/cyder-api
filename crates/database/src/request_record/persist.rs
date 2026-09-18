use chrono::{Datelike, TimeZone, Utc};
use cyder_domain::{
    api_key::ApiKeyQuotaWindowKind,
    canonical::ContentDigest,
    request_evidence::{
        DiagnosticDetailV5, DiagnosticTimelineV3, EVIDENCE_ENVELOPE_SCHEMA_VERSION_V16,
    },
    request_patch::{REQUEST_PATCH_RULES_SCHEMA_VERSION, RequestPatchRulesPayload},
};

use super::{credit::*, error::*, *};

const REQUEST_EVIDENCE_LOCK_NAMESPACE: i64 = 0x4556_4944_454E_0000;

#[derive(diesel::QueryableByName)]
struct GenerationPolicySourceRow {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    provider_id: i64,
    #[diesel(sql_type = diesel::sql_types::Text)]
    channel_type: String,
    #[diesel(sql_type = diesel::sql_types::Integer)]
    config_structure_version: i32,
    #[diesel(sql_type = diesel::sql_types::Text)]
    config_json: String,
}

impl GenerationPolicySourceRow {
    fn validate(
        self,
        frozen: &cyder_domain::request_evidence::FrozenGenerationApiPolicy,
    ) -> Result<(), EvidenceTransactionError> {
        let invalid = || EvidenceTransactionError::InvalidGenerationPolicySource;
        let channel = serde_json::from_value::<cyder_domain::channel::ChannelType>(
            serde_json::Value::String(self.channel_type),
        )
        .map_err(|_| invalid())?;
        let config = cyder_domain::channel::ChannelConfig::from_json(
            channel,
            u32::try_from(self.config_structure_version).map_err(|_| invalid())?,
            &self.config_json,
        )
        .map_err(|_| invalid())?;
        if self.provider_id != frozen.provider_id()
            || channel != frozen.channel_type()
            || config.generation_api_policy() != frozen.policy()
        {
            return Err(invalid());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PersistEnvelopeFailpoint {
    None,
    BeforeTransactionTransient,
    BeforeRequestRecordInsert,
    AfterRequestRecordInsert,
    AfterRequestDetailInsert,
    AfterChannelApiSnapshotInsert,
    AfterDiagnosticInsert,
    AfterUsageFactInsert,
    AfterInitialCostFactInsert,
    AfterUsdInitialInsert,
    AfterUsdFactInsert,
    AfterCreditSettlementInsert,
    AfterCreditTransactionInsert,
    AfterCreditProjectionUpdate,
    AfterQuotaRollupInsert,
    AfterArtifactInsert,
    AfterCommitAmbiguous,
}

#[derive(Debug)]
enum PersistenceAttemptOutcome {
    Committed(PersistOutcome),
    UniqueCollision,
}

#[derive(Debug, Clone, Copy, Default)]
struct PatchReferenceRequirement {
    maximum_rule_ordinal: u16,
    exact_rule_count: Option<u32>,
    expected_model_id: Option<Option<i64>>,
}

fn fail_if(
    actual: PersistEnvelopeFailpoint,
    expected: PersistEnvelopeFailpoint,
) -> Result<(), EvidenceTransactionError> {
    if actual == expected {
        Err(EvidenceTransactionError::Injected)
    } else {
        Ok(())
    }
}

fn permanent(category: EvidenceErrorCategory) -> EvidencePersistenceError {
    EvidencePersistenceError::Permanent { category }
}

pub(super) fn is_supported_evidence_schema(schema_version: i32) -> bool {
    schema_version == 15
        || i32::try_from(EVIDENCE_ENVELOPE_SCHEMA_VERSION_V16) == Ok(schema_version)
}

fn request_advisory_key(request_id: &RequestRecordId) -> i64 {
    let digest = Sha256::digest(request_id.as_str().as_bytes());
    let mut bytes = [0_u8; 8];
    bytes.copy_from_slice(&digest[..8]);
    i64::from_be_bytes(bytes) ^ REQUEST_EVIDENCE_LOCK_NAMESPACE
}

fn quota_window_starts(timestamp_ms: i64) -> Result<(i64, i64), EvidencePersistenceError> {
    let timestamp = Utc
        .timestamp_millis_opt(timestamp_ms)
        .single()
        .ok_or_else(|| permanent(EvidenceErrorCategory::Validation))?;
    let day = Utc
        .with_ymd_and_hms(
            timestamp.year(),
            timestamp.month(),
            timestamp.day(),
            0,
            0,
            0,
        )
        .single()
        .ok_or_else(|| permanent(EvidenceErrorCategory::Validation))?
        .timestamp_millis();
    let month = Utc
        .with_ymd_and_hms(timestamp.year(), timestamp.month(), 1, 0, 0, 0)
        .single()
        .ok_or_else(|| permanent(EvidenceErrorCategory::Validation))?
        .timestamp_millis();
    Ok((day, month))
}

fn include_patch_reference(
    references: &mut BTreeMap<(i64, i64), PatchReferenceRequirement>,
    variant_id: i64,
    version_id: i64,
    rule_ordinal: Option<u16>,
    exact_rule_count: Option<u32>,
) -> Result<(), EvidencePersistenceError> {
    if variant_id <= 0 || version_id <= 0 || rule_ordinal == Some(0) {
        return Err(permanent(EvidenceErrorCategory::Validation));
    }
    let requirement = references.entry((variant_id, version_id)).or_default();
    requirement.maximum_rule_ordinal = requirement
        .maximum_rule_ordinal
        .max(rule_ordinal.unwrap_or_default());
    if let Some(exact) = exact_rule_count {
        if requirement
            .exact_rule_count
            .is_some_and(|current| current != exact)
        {
            return Err(permanent(EvidenceErrorCategory::Validation));
        }
        requirement.exact_rule_count = Some(exact);
    }
    Ok(())
}

fn collect_patch_references(
    timeline: &DiagnosticTimelineV3,
    record: &DomainRequestRecord,
) -> Result<BTreeMap<(i64, i64), PatchReferenceRequirement>, EvidencePersistenceError> {
    let mut references = BTreeMap::new();
    for event in timeline.events() {
        match event.detail() {
            DiagnosticDetailV5::PatchLayer(detail) => include_patch_reference(
                &mut references,
                detail.variant_id,
                detail.version_id,
                None,
                Some(detail.rule_count),
            )?,
            DiagnosticDetailV5::PatchRuleApplied(detail) => include_patch_reference(
                &mut references,
                detail.variant_id,
                detail.version_id,
                Some(detail.rule_ordinal),
                None,
            )?,
            DiagnosticDetailV5::PatchRuleOverridden(detail) => {
                include_patch_reference(
                    &mut references,
                    detail.variant_id,
                    detail.version_id,
                    Some(detail.rule_ordinal),
                    None,
                )?;
                include_patch_reference(
                    &mut references,
                    detail.effective_variant_id,
                    detail.effective_version_id,
                    Some(detail.effective_rule_ordinal),
                    None,
                )?;
            }
            DiagnosticDetailV5::PatchConflict(detail) => {
                include_patch_reference(
                    &mut references,
                    detail.lower_variant_id,
                    detail.lower_version_id,
                    Some(detail.lower_rule_ordinal),
                    None,
                )?;
                include_patch_reference(
                    &mut references,
                    detail.higher_variant_id,
                    detail.higher_version_id,
                    Some(detail.higher_rule_ordinal),
                    None,
                )?;
            }
            _ => {}
        }
    }
    if let Some(patch) = record
        .target()
        .and_then(|target| target.channel_api.as_ref())
        .and_then(|api| api.request_patch())
    {
        for (variant, model_id) in [
            (patch.provider_base(), None),
            (patch.model_base(), Some(patch.model_id())),
            (patch.provider_suffix(), None),
            (patch.model_suffix(), Some(patch.model_id())),
        ] {
            if let Some(variant) = variant {
                include_patch_reference(
                    &mut references,
                    variant.variant_id(),
                    variant.version_id(),
                    None,
                    None,
                )?;
                references
                    .get_mut(&(variant.variant_id(), variant.version_id()))
                    .ok_or_else(|| permanent(EvidenceErrorCategory::Validation))?
                    .expected_model_id = Some(model_id);
            }
        }
    }
    Ok(references)
}

macro_rules! load_existing_envelope {
    ($conn:expr, $request_id:expr, $schema_version:expr, $content_sha256:expr) => {{
        async {
            let record_id = diesel_async::RunQueryDsl::first::<i64>(
                request_record::table
                    .filter(request_record::dsl::request_id.eq($request_id))
                    .select(request_record::dsl::record_id),
                &mut *$conn,
            )
            .await
            .optional()?;
            let Some(existing_request_record_id) = record_id else {
                return Ok::<_, EvidenceTransactionError>(None);
            };
            let detail = diesel_async::RunQueryDsl::first::<TerminalRequestRecordDetailRowDb>(
                request_record_detail::table
                    .filter(
                        request_record_detail::dsl::request_record_id
                            .eq(existing_request_record_id),
                    )
                    .select(TerminalRequestRecordDetailRowDb::as_select()),
                &mut *$conn,
            )
            .await
            .optional()?;
            let Some(detail) = detail.map(TerminalRequestRecordDetailRowDb::from_db) else {
                return Ok(Some(PersistOutcome::Conflict {
                    existing_request_record_id,
                    conflict_kind: EvidenceConflictKind::RecordWithoutDetail,
                }));
            };
            if !is_supported_evidence_schema(detail.evidence_schema_version) {
                return Err(EvidenceTransactionError::UnsupportedSchemaVersion);
            }
            if detail.evidence_schema_version == $schema_version
                && detail.evidence_content_sha256.as_slice() == $content_sha256
            {
                Ok(Some(PersistOutcome::AlreadyPersisted {
                    request_record_id: existing_request_record_id,
                }))
            } else {
                Ok(Some(PersistOutcome::Conflict {
                    existing_request_record_id,
                    conflict_kind: EvidenceConflictKind::ConflictingTerminal,
                }))
            }
        }
        .await
    }};
}

impl RequestRecordRepository {
    pub async fn persist_envelope<E>(
        database: &DatabaseRuntime,
        envelope: &E,
    ) -> Result<PersistOutcome, EvidencePersistenceError>
    where
        E: EvidenceEnvelopePayload + ?Sized,
    {
        Self::persist_envelope_inner(database, envelope, PersistEnvelopeFailpoint::None).await
    }

    #[cfg(test)]
    pub(super) async fn persist_envelope_with_failpoint<E>(
        database: &DatabaseRuntime,
        envelope: &E,
        failpoint: PersistEnvelopeFailpoint,
    ) -> Result<PersistOutcome, EvidencePersistenceError>
    where
        E: EvidenceEnvelopePayload + ?Sized,
    {
        Self::persist_envelope_inner(database, envelope, failpoint).await
    }

    async fn persist_envelope_inner<E>(
        database: &DatabaseRuntime,
        envelope: &E,
        failpoint: PersistEnvelopeFailpoint,
    ) -> Result<PersistOutcome, EvidencePersistenceError>
    where
        E: EvidenceEnvelopePayload + ?Sized,
    {
        if failpoint == PersistEnvelopeFailpoint::BeforeTransactionTransient {
            return Err(EvidencePersistenceError::Transient {
                category: EvidenceErrorCategory::Execution,
            });
        }
        let schema_version = i32::try_from(envelope.schema_version())
            .map_err(|_| permanent(EvidenceErrorCategory::Encoding))?;
        if i32::try_from(EVIDENCE_ENVELOPE_SCHEMA_VERSION_V16) != Ok(schema_version) {
            return Err(permanent(EvidenceErrorCategory::Encoding));
        }
        let record_id = database.id_generator().generate_id();
        let received_at = envelope.request_record().timing().received_at;
        let persisted_at = Utc::now().timestamp_millis().max(received_at);
        let new_record =
            NewTerminalRequestRecordAggregate::try_from_envelope(record_id, persisted_at, envelope)
                .map_err(|_| permanent(EvidenceErrorCategory::Validation))?;
        let expected_content_sha256 = new_record.detail.evidence_content_sha256.clone();
        let request_id = envelope.request_id().clone();
        let diagnostic_timeline = envelope.diagnostic_timeline().clone();
        if diagnostic_timeline.request_id() != &request_id {
            return Err(permanent(EvidenceErrorCategory::Validation));
        }
        let diagnostic = diagnostic_store::MappedRequestDiagnostic::try_from_timeline(
            record_id,
            &diagnostic_timeline,
        )
        .map_err(|_| permanent(EvidenceErrorCategory::Validation))?;
        let patch_references =
            collect_patch_references(&diagnostic_timeline, envelope.request_record())?;
        // A failed plan has no selected-API row. Bind its proof to the same
        // immutable configuration source inside the evidence transaction.
        let failed_generation_policies = diagnostic_timeline
            .events()
            .iter()
            .filter_map(|event| {
                let DiagnosticDetailV5::ChannelApiPlanningFailed(detail) = event.detail() else {
                    return None;
                };
                detail
                    .generation_planning_failure
                    .as_ref()
                    .map(|proof| proof.policy().clone())
            })
            .collect::<Vec<_>>();
        let failed_patch_contract = diagnostic_timeline.events().iter().find_map(|event| {
            let DiagnosticDetailV5::PatchEvaluated(detail) = event.detail() else {
                return None;
            };
            if detail.executable {
                return None;
            }
            match detail.request_contract {
                cyder_domain::channel::ApiRequestContractId::ChatCompletions => {
                    Some("CHAT_COMPLETIONS")
                }
                cyder_domain::channel::ApiRequestContractId::Responses => Some("RESPONSES"),
                cyder_domain::channel::ApiRequestContractId::AnthropicMessages => {
                    Some("ANTHROPIC_MESSAGES")
                }
                cyder_domain::channel::ApiRequestContractId::GeminiGenerateContent => {
                    Some("GEMINI_GENERATE_CONTENT")
                }
                _ => None,
            }
        });
        let usage_fact = envelope
            .usage_fact()
            .map(|fact| encode_usage_fact_row(record_id, fact))
            .transpose()
            .map_err(|_| permanent(EvidenceErrorCategory::Validation))?;
        let usage_totals = envelope
            .usage_fact()
            .map(|fact| fact.derived_totals())
            .transpose()
            .map_err(|_| permanent(EvidenceErrorCategory::Validation))?;
        let cost_fact = envelope
            .initial_cost_fact()
            .map(|fact| encode_cost_fact_aggregate(record_id, persisted_at, fact))
            .transpose()
            .map_err(|_| permanent(EvidenceErrorCategory::Validation))?;
        let usd_initial_payload = envelope
            .usd_initial_capture()
            .map(|capture| encode_cost_usd_initial_payload_row(record_id, capture, persisted_at))
            .transpose()
            .map_err(|_| permanent(EvidenceErrorCategory::Validation))?;
        let usd_fact = envelope
            .usd_initial_capture()
            .filter(|capture| capture.valuation().available().is_some())
            .map(|capture| {
                cyder_domain::cost::UsdCostFact::try_new(
                    record_id,
                    capture.source().clone(),
                    capture.valuation().clone(),
                    cyder_domain::cost::UsdCaptureSource::Realtime,
                    persisted_at,
                )
                .map_err(|_| permanent(EvidenceErrorCategory::Validation))
            })
            .transpose()?
            .map(|fact| encode_cost_usd_fact_row(&fact))
            .transpose()
            .map_err(|_| permanent(EvidenceErrorCategory::Validation))?;
        let artifacts = envelope
            .artifact_initial_manifests()
            .iter()
            .map(|manifest| NewRequestArtifactRow::try_from_manifest(record_id, manifest))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| permanent(EvidenceErrorCategory::Validation))?;
        let completed_at = received_at
            .checked_add(envelope.request_record().timing().total_duration_ms)
            .ok_or_else(|| permanent(EvidenceErrorCategory::Validation))?;
        let (day_window_start, month_window_start) = quota_window_starts(completed_at)?;
        let known_token_lower_bound =
            usage_totals.map_or(0, |totals| totals.known_token_lower_bound);
        let token_usage_gap_count =
            i64::from(usage_totals.is_some_and(|totals| totals.token_usage_gap));
        let quota_rows = [
            ApiKeyQuotaRollupRow {
                api_key_id: new_record.parent.api_key_id,
                window_kind: ApiKeyQuotaWindowKind::Day,
                window_start: day_window_start,
                request_count: 1,
                known_token_lower_bound,
                token_usage_gap_count,
            },
            ApiKeyQuotaRollupRow {
                api_key_id: new_record.parent.api_key_id,
                window_kind: ApiKeyQuotaWindowKind::Month,
                window_start: month_window_start,
                request_count: 1,
                known_token_lower_bound,
                token_usage_gap_count,
            },
        ];
        let billing_context = envelope.billing_context().cloned();
        let settlement = envelope.credit_settlement().cloned();
        let transaction_draft = envelope.credit_transaction().copied();
        let projection_draft = envelope.credit_balance_projection().copied();
        if settlement.is_some() != projection_draft.is_some()
            || settlement.is_none() && transaction_draft.is_some()
            || settlement.is_some() && cost_fact.is_none()
        {
            return Err(permanent(EvidenceErrorCategory::Validation));
        }
        let transaction_id = transaction_draft.map(|_| database.id_generator().generate_id());
        let backend = database.backend();
        let advisory_key = request_advisory_key(&request_id);

        let attempt_request_id = request_id.as_str().to_string();
        let lookup_content_sha256 = expected_content_sha256.clone();
        let attempt = database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(envelope_postgres_model, envelope_sqlite_model),
                        insert_rows(insert_rows),
                        {
                            use diesel::OptionalExtension;
                            use diesel_async::AsyncConnection;

                            let transaction_result: Result<
                                PersistOutcome,
                                EvidenceTransactionError,
                            > = conn
                                .transaction(async move |conn| {
                                    match backend {
                                        DatabaseBackendKind::Postgres => {
                                            diesel_async::RunQueryDsl::execute(
                                                diesel::sql_query(format!(
                                                    "SELECT pg_advisory_xact_lock({advisory_key})"
                                                )),
                                                &mut *conn,
                                            )
                                            .await?;
                                        }
                                        DatabaseBackendKind::Sqlite => {
                                            diesel_async::RunQueryDsl::execute(
                                                diesel::update(request_record::table.filter(
                                                    request_record::dsl::record_id.eq(i64::MIN),
                                                ))
                                                .set(
                                                    request_record::dsl::record_id.eq(i64::MIN),
                                                ),
                                                &mut *conn,
                                            )
                                            .await?;
                                        }
                                    }
                                    if let Some(outcome) = load_existing_envelope!(
                                        conn,
                                        &attempt_request_id,
                                        schema_version,
                                        lookup_content_sha256.as_slice()
                                    )? {
                                        return Ok(outcome);
                                    }

                                    if backend == DatabaseBackendKind::Postgres {
                                        diesel_async::RunQueryDsl::execute(
                                            diesel::sql_query(format!(
                                                "SELECT pg_advisory_xact_lock({})",
                                                quota_advisory_key(new_record.parent.api_key_id)
                                            )),
                                            &mut *conn,
                                        )
                                        .await?;
                                    }

                                    for policy in failed_generation_policies {
                                        let source = diesel_async::RunQueryDsl::get_result::<GenerationPolicySourceRow>(
                                            diesel::sql_query("SELECT provider_id, channel_type, config_structure_version, config_json FROM provider_version WHERE id = $1")
                                                .bind::<diesel::sql_types::BigInt, _>(policy.provider_version_id()),
                                            &mut *conn,
                                        ).await.optional()?.ok_or(EvidenceTransactionError::InvalidGenerationPolicySource)?;
                                        source.validate(&policy)?;
                                    }

                                    if !patch_references.is_empty() {
                                        let version_ids = patch_references
                                            .keys()
                                            .map(|(_, version_id)| *version_id)
                                            .collect::<Vec<_>>();
                                        let versions = diesel_async::RunQueryDsl::load::<(
                                            i64,
                                            i64,
                                            i16,
                                            String,
                                            Vec<u8>,
                                            i64,
                                            Option<i64>,
                                            String,
                                        )>(
                                            request_patch_variant_version::table
                                                .inner_join(request_patch_variant::table.on(
                                                    request_patch_variant::dsl::id.eq(request_patch_variant_version::dsl::variant_id),
                                                ))
                                                .filter(
                                                    request_patch_variant_version::dsl::id
                                                        .eq_any(version_ids),
                                                )
                                                .select((
                                                    request_patch_variant_version::dsl::id,
                                                    request_patch_variant_version::dsl::variant_id,
                                                    request_patch_variant_version::dsl::rules_schema_version,
                                                    request_patch_variant_version::dsl::rules_payload,
                                                    request_patch_variant_version::dsl::payload_hash,
                                                    request_patch_variant::dsl::provider_id,
                                                    request_patch_variant::dsl::model_id,
                                                    request_patch_variant::dsl::request_contract,
                                                )),
                                            &mut *conn,
                                        )
                                        .await?;
                                        if versions.len() != patch_references.len() {
                                            return Err(EvidenceTransactionError::Injected);
                                        }
                                        for (
                                            version_id,
                                            variant_id,
                                            rules_schema_version,
                                            rules_payload,
                                            payload_hash,
                                            provider_id,
                                            model_id,
                                            request_contract,
                                        ) in versions
                                        {
                                            let Some(requirement) =
                                                patch_references.get(&(variant_id, version_id))
                                            else {
                                                return Err(EvidenceTransactionError::Injected);
                                            };
                                            let (expected_provider_id, expected_model_id, expected_contract) =
                                                if let Some(snapshot) = new_record.channel_api.as_ref() {
                                                    (
                                                        snapshot.provider_id,
                                                        snapshot.model_id,
                                                        snapshot.request_contract.as_str(),
                                                    )
                                                } else {
                                                    let (Some(provider_id), Some(model_id), Some(contract)) = (
                                                        new_record.parent.provider_id,
                                                        new_record.parent.model_id,
                                                        failed_patch_contract,
                                                    ) else {
                                                        return Err(EvidenceTransactionError::Injected);
                                                    };
                                                    (provider_id, model_id, contract)
                                                };
                                            if provider_id != expected_provider_id
                                                || request_contract != expected_contract
                                                || model_id.is_some_and(|model_id| model_id != expected_model_id)
                                                || requirement.expected_model_id.is_some_and(|expected| expected != model_id)
                                            {
                                                return Err(EvidenceTransactionError::Injected);
                                            }
                                            if u32::try_from(rules_schema_version)
                                                != Ok(REQUEST_PATCH_RULES_SCHEMA_VERSION)
                                            {
                                                return Err(EvidenceTransactionError::Injected);
                                            }
                                            let digest = ContentDigest::try_from_slice(&payload_hash)
                                                .map_err(|_| EvidenceTransactionError::Injected)?;
                                            let payload = RequestPatchRulesPayload::decode(
                                                &rules_payload,
                                                digest,
                                            )
                                            .map_err(|_| EvidenceTransactionError::Injected)?;
                                            let rule_count = u32::try_from(payload.rules().len())
                                                .map_err(|_| EvidenceTransactionError::Injected)?;
                                            if u32::from(requirement.maximum_rule_ordinal)
                                                > rule_count
                                                || requirement
                                                    .exact_rule_count
                                                    .is_some_and(|expected| expected != rule_count)
                                            {
                                                return Err(EvidenceTransactionError::Injected);
                                            }
                                        }
                                    }

                                    let mut locked_credit = if let Some(settlement) = settlement.as_ref() {
                                        if backend == DatabaseBackendKind::Postgres {
                                            let locked = diesel_async::RunQueryDsl::get_result::<
                                                CreditAccountLockRow,
                                            >(
                                                diesel::sql_query(format!(
                                                    "SELECT id FROM credit_account WHERE id = {} FOR UPDATE",
                                                    settlement.credit_account_id
                                                )),
                                                &mut *conn,
                                            )
                                            .await
                                            .optional()?;
                                            if locked.as_ref().map(|row| row.id)
                                                != Some(settlement.credit_account_id)
                                            {
                                                return Err(EvidenceTransactionError::Injected);
                                            }
                                            let locked = diesel_async::RunQueryDsl::get_result::<
                                                CreditAccountLockRow,
                                            >(
                                                diesel::sql_query(format!(
                                                    "SELECT credit_account_id AS id FROM credit_balance_projection WHERE credit_account_id = {} FOR UPDATE",
                                                    settlement.credit_account_id
                                                )),
                                                &mut *conn,
                                            )
                                            .await
                                            .optional()?;
                                            if locked.as_ref().map(|row| row.id)
                                                != Some(settlement.credit_account_id)
                                            {
                                                return Err(EvidenceTransactionError::Injected);
                                            }
                                        }
                                        let account = diesel_async::RunQueryDsl::first::<
                                            CreditAccountRowDb,
                                        >(
                                            credit_account::table
                                                .filter(
                                                    credit_account::dsl::id
                                                        .eq(settlement.credit_account_id),
                                                )
                                                .select(CreditAccountRowDb::as_select()),
                                            &mut *conn,
                                        )
                                        .await
                                        .optional()?
                                        .map(CreditAccountRowDb::from_db)
                                        .ok_or(EvidenceTransactionError::Injected)?;
                                        let projection = diesel_async::RunQueryDsl::first::<
                                            CreditBalanceProjectionRowDb,
                                        >(
                                            credit_balance_projection::table
                                                .filter(
                                                    credit_balance_projection::dsl::credit_account_id
                                                        .eq(settlement.credit_account_id),
                                                )
                                                .select(CreditBalanceProjectionRowDb::as_select()),
                                            &mut *conn,
                                        )
                                        .await
                                        .optional()?
                                        .map(CreditBalanceProjectionRowDb::from_db)
                                        .ok_or(EvidenceTransactionError::Injected)?;
                                        let fx_fact = diesel_async::RunQueryDsl::first::<
                                            FxRateFactRowDb,
                                        >(
                                            fx_rate_fact::table
                                                .filter(
                                                    fx_rate_fact::dsl::id
                                                        .eq(settlement.fx_rate_fact_id),
                                                )
                                                .select(FxRateFactRowDb::as_select()),
                                            &mut *conn,
                                        )
                                        .await
                                        .optional()?
                                        .map(FxRateFactRowDb::from_db)
                                        .ok_or(EvidenceTransactionError::Injected)?;
                                        let fx_observation = diesel_async::RunQueryDsl::first::<
                                            FxRateObservationRowDb,
                                        >(
                                            fx_rate_observation::table
                                                .filter(
                                                    fx_rate_observation::dsl::id
                                                        .eq(fx_fact.observation_id),
                                                )
                                                .select(FxRateObservationRowDb::as_select()),
                                            &mut *conn,
                                        )
                                        .await
                                        .optional()?
                                        .map(FxRateObservationRowDb::from_db)
                                        .ok_or(EvidenceTransactionError::Injected)?;
                                        validate_credit_persistence_basis(
                                            new_record.parent.api_key_id,
                                            billing_context
                                                .as_ref()
                                                .ok_or(EvidenceTransactionError::Injected)?,
                                            settlement,
                                            transaction_draft.as_ref(),
                                            projection_draft
                                                .as_ref()
                                                .ok_or(EvidenceTransactionError::Injected)?,
                                            &account,
                                            &projection,
                                            &fx_fact,
                                            &fx_observation,
                                        )?;
                                        Some((account, projection))
                                    } else {
                                        None
                                    };

                                    fail_if(
                                        failpoint,
                                        PersistEnvelopeFailpoint::BeforeRequestRecordInsert,
                                    )?;
                                    let affected = diesel_async::RunQueryDsl::execute(
                                        diesel::insert_into(request_record::table).values(
                                            NewTerminalRequestRecordRowDb::to_db(
                                                &new_record.parent,
                                            ),
                                        ),
                                        &mut *conn,
                                    )
                                    .await?;
                                    if affected != 1 {
                                        return Err(EvidenceTransactionError::Injected);
                                    }
                                    fail_if(
                                        failpoint,
                                        PersistEnvelopeFailpoint::AfterRequestRecordInsert,
                                    )?;

                                    let affected = diesel_async::RunQueryDsl::execute(
                                        diesel::insert_into(request_record_detail::table).values(
                                            NewTerminalRequestRecordDetailRowDb::to_db(
                                                &new_record.detail,
                                            ),
                                        ),
                                        &mut *conn,
                                    )
                                    .await?;
                                    if affected != 1 {
                                        return Err(EvidenceTransactionError::Injected);
                                    }
                                    fail_if(
                                        failpoint,
                                        PersistEnvelopeFailpoint::AfterRequestDetailInsert,
                                    )?;

                                    if let Some(row) = new_record.channel_api.as_ref() {
                                        let affected = diesel_async::RunQueryDsl::execute(
                                            diesel::insert_into(request_channel_api_snapshot::table)
                                                .values(RequestChannelApiSnapshotRowDb::to_db(row)),
                                            &mut *conn,
                                        )
                                        .await?;
                                        if affected != 1 {
                                            return Err(EvidenceTransactionError::Injected);
                                        }
                                    }
                                    fail_if(
                                        failpoint,
                                        PersistEnvelopeFailpoint::AfterChannelApiSnapshotInsert,
                                    )?;

                                    let affected = diesel_async::RunQueryDsl::execute(
                                        diesel::insert_into(request_diagnostic::table).values(
                                            NewRequestDiagnosticRowDb::to_db(
                                                &diagnostic.timeline,
                                            ),
                                        ),
                                        &mut *conn,
                                    )
                                    .await?;
                                    if affected != 1 {
                                        return Err(EvidenceTransactionError::Injected);
                                    }
                                    if !diagnostic.segments.is_empty() {
                                        let rows = diagnostic
                                            .segments
                                            .iter()
                                            .map(NewRequestTransformSegmentProjectionRowDb::to_db)
                                            .collect::<Vec<_>>();
                                        if insert_rows!(
                                            &mut *conn,
                                            request_transform_segment_projection::table,
                                            &rows
                                        ) != rows.len()
                                        {
                                            return Err(EvidenceTransactionError::Injected);
                                        }
                                    }
                                    if !diagnostic.issues.is_empty() {
                                        let rows = diagnostic
                                            .issues
                                            .iter()
                                            .map(NewRequestTransformIssueProjectionRowDb::to_db)
                                            .collect::<Vec<_>>();
                                        if insert_rows!(
                                            &mut *conn,
                                            request_transform_issue_projection::table,
                                            &rows
                                        ) != rows.len()
                                        {
                                            return Err(EvidenceTransactionError::Injected);
                                        }
                                    }
                                    fail_if(
                                        failpoint,
                                        PersistEnvelopeFailpoint::AfterDiagnosticInsert,
                                    )?;

                                    if let Some(row) = usage_fact.as_ref() {
                                        let affected = diesel_async::RunQueryDsl::execute(
                                            diesel::insert_into(usage_fact::table)
                                                .values(UsageFactRowDb::to_db(row)),
                                            &mut *conn,
                                        )
                                        .await?;
                                        if affected != 1 {
                                            return Err(EvidenceTransactionError::Injected);
                                        }
                                    }
                                    fail_if(
                                        failpoint,
                                        PersistEnvelopeFailpoint::AfterUsageFactInsert,
                                    )?;

                                    if let Some(row) = cost_fact.as_ref() {
                                        let affected = diesel_async::RunQueryDsl::execute(
                                            diesel::insert_into(cost_fact::table)
                                                .values(CostFactRowDb::to_db(row)),
                                            &mut *conn,
                                        )
                                        .await?;
                                        if affected != 1 {
                                            return Err(EvidenceTransactionError::Injected);
                                        }
                                    }
                                    fail_if(
                                        failpoint,
                                        PersistEnvelopeFailpoint::AfterInitialCostFactInsert,
                                    )?;

                                    if let Some(row) = usd_initial_payload.as_ref() {
                                        let affected = diesel_async::RunQueryDsl::execute(
                                            diesel::insert_into(request_record_usd_initial::table)
                                                .values(CostUsdInitialPayloadRowDb::to_db(row)),
                                            &mut *conn,
                                        )
                                        .await?;
                                        if affected != 1 {
                                            return Err(EvidenceTransactionError::Injected);
                                        }
                                    }
                                    fail_if(
                                        failpoint,
                                        PersistEnvelopeFailpoint::AfterUsdInitialInsert,
                                    )?;

                                    if let Some(row) = usd_fact.as_ref() {
                                        let affected = diesel_async::RunQueryDsl::execute(
                                            diesel::insert_into(cost_usd_fact::table)
                                                .values(CostUsdFactRowDb::to_db(row)),
                                            &mut *conn,
                                        )
                                        .await?;
                                        if affected != 1 {
                                            return Err(EvidenceTransactionError::Injected);
                                        }
                                    }
                                    fail_if(
                                        failpoint,
                                        PersistEnvelopeFailpoint::AfterUsdFactInsert,
                                    )?;

                                    let mut committed_credit_account = None;
                                    if let Some(settlement) = settlement.as_ref() {
                                        let (account, mut projection) = locked_credit
                                            .take()
                                            .ok_or(EvidenceTransactionError::Injected)?;
                                        let settlement_row = CreditSettlementRow {
                                            request_record_id: record_id,
                                            schema_version: i16::try_from(settlement.schema_version)
                                                .map_err(|_| EvidenceTransactionError::Injected)?,
                                            api_key_id: settlement.api_key_id,
                                            credit_account_id: settlement.credit_account_id,
                                            fx_rate_fact_id: settlement.fx_rate_fact_id,
                                            status: settlement.status,
                                            account_currency_code: settlement.account_currency,
                                            converted_amount_picos: settlement
                                                .converted_amount_picos,
                                            failure_reason: settlement
                                                .failure_reason
                                                .map(|reason| reason.as_str().to_string()),
                                            created_at: persisted_at,
                                        };
                                        let affected = diesel_async::RunQueryDsl::execute(
                                            diesel::insert_into(credit_settlement::table).values(
                                                CreditSettlementRowDb::to_db(&settlement_row),
                                            ),
                                            &mut *conn,
                                        )
                                        .await?;
                                        if affected != 1 {
                                            return Err(EvidenceTransactionError::Injected);
                                        }
                                        fail_if(
                                            failpoint,
                                            PersistEnvelopeFailpoint::AfterCreditSettlementInsert,
                                        )?;

                                        if let Some(draft) = transaction_draft {
                                            let transaction = CreditTransactionRow {
                                                id: transaction_id
                                                    .ok_or(EvidenceTransactionError::Injected)?,
                                                credit_account_id: settlement.credit_account_id,
                                                kind: draft.kind,
                                                amount_picos: draft.amount_picos,
                                                manager_operation_id: None,
                                                request_record_id: Some(record_id),
                                                replenishment_cycle_id: None,
                                                created_at: persisted_at,
                                            };
                                            let affected = diesel_async::RunQueryDsl::execute(
                                                diesel::insert_into(credit_transaction::table)
                                                    .values(CreditTransactionRowDb::to_db(
                                                        &transaction,
                                                    )),
                                                &mut *conn,
                                            )
                                            .await?;
                                            if affected != 1 {
                                                return Err(EvidenceTransactionError::Injected);
                                            }
                                        }
                                        fail_if(
                                            failpoint,
                                            PersistEnvelopeFailpoint::AfterCreditTransactionInsert,
                                        )?;

                                        let old_revision = projection.revision;
                                        apply_credit_projection_mutation(
                                            &mut projection,
                                            projection_draft
                                                .as_ref()
                                                .ok_or(EvidenceTransactionError::Injected)?,
                                            persisted_at,
                                        )?;
                                        let affected = diesel_async::RunQueryDsl::execute(
                                            diesel::update(
                                                credit_balance_projection::table
                                                    .filter(
                                                        credit_balance_projection::dsl::credit_account_id
                                                            .eq(projection.credit_account_id),
                                                    )
                                                    .filter(
                                                        credit_balance_projection::dsl::revision
                                                            .eq(old_revision),
                                                    ),
                                            )
                                            .set((
                                                credit_balance_projection::dsl::revision
                                                    .eq(projection.revision),
                                                credit_balance_projection::dsl::available_amount_picos
                                                    .eq(projection.available_amount_picos),
                                                credit_balance_projection::dsl::consumed_amount_picos
                                                    .eq(projection.consumed_amount_picos),
                                                credit_balance_projection::dsl::unknown_exposure_count
                                                    .eq(projection.unknown_exposure_count),
                                                credit_balance_projection::dsl::updated_at
                                                    .eq(projection.updated_at),
                                            )),
                                            &mut *conn,
                                        )
                                        .await?;
                                        if affected != 1 {
                                            return Err(EvidenceTransactionError::Injected);
                                        }
                                        fail_if(
                                            failpoint,
                                            PersistEnvelopeFailpoint::AfterCreditProjectionUpdate,
                                        )?;
                                        committed_credit_account =
                                            Some(credit_account_snapshot(account, projection)?);
                                    }

                                    for row in &quota_rows {
                                        let query = diesel::insert_into(api_key_quota_rollup::table)
                                            .values(ApiKeyQuotaRollupRowDb::to_db(row))
                                            .on_conflict((
                                                api_key_quota_rollup::dsl::api_key_id,
                                                api_key_quota_rollup::dsl::window_kind,
                                                api_key_quota_rollup::dsl::window_start,
                                            ))
                                            .do_update()
                                            .set((
                                                api_key_quota_rollup::dsl::request_count.eq(
                                                    api_key_quota_rollup::dsl::request_count
                                                        + excluded(
                                                            api_key_quota_rollup::dsl::request_count,
                                                        ),
                                                ),
                                                api_key_quota_rollup::dsl::known_token_lower_bound
                                                    .eq(
                                                        api_key_quota_rollup::dsl::known_token_lower_bound
                                                            + excluded(
                                                                api_key_quota_rollup::dsl::known_token_lower_bound,
                                                            ),
                                                    ),
                                                api_key_quota_rollup::dsl::token_usage_gap_count
                                                    .eq(
                                                        api_key_quota_rollup::dsl::token_usage_gap_count
                                                            + excluded(
                                                                api_key_quota_rollup::dsl::token_usage_gap_count,
                                                            ),
                                                    ),
                                            ));
                                        if diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                            .await?
                                            != 1
                                        {
                                            return Err(EvidenceTransactionError::Injected);
                                        }
                                    }
                                    fail_if(
                                        failpoint,
                                        PersistEnvelopeFailpoint::AfterQuotaRollupInsert,
                                    )?;

                                    if !artifacts.is_empty() {
                                        let rows = artifacts
                                            .iter()
                                            .map(NewRequestArtifactRowDb::to_db)
                                            .collect::<Vec<_>>();
                                        if insert_rows!(
                                            &mut *conn,
                                            request_artifact::table,
                                            &rows
                                        ) != rows.len()
                                        {
                                            return Err(EvidenceTransactionError::Injected);
                                        }
                                    }
                                    fail_if(
                                        failpoint,
                                        PersistEnvelopeFailpoint::AfterArtifactInsert,
                                    )?;

                                    Ok(PersistOutcome::Inserted {
                                        request_record_id: record_id,
                                        credit_account: committed_credit_account,
                                    })
                                })
                                .await;

                            match transaction_result {
                                Ok(outcome) => {
                                    Ok(PersistenceAttemptOutcome::Committed(outcome))
                                }
                                Err(error) if is_unique_violation(&error) => {
                                    Ok(PersistenceAttemptOutcome::UniqueCollision)
                                }
                                Err(error) => Err(classify_transaction_error(error, backend)),
                            }
                        }
                    )
                })
            })
            .await;

        match attempt {
            Ok(PersistenceAttemptOutcome::Committed(outcome))
                if failpoint == PersistEnvelopeFailpoint::AfterCommitAmbiguous
                    && matches!(outcome, PersistOutcome::Inserted { .. }) =>
            {
                match Self::resolve_existing_envelope(
                    database,
                    request_id.as_str(),
                    schema_version,
                    &expected_content_sha256,
                )
                .await
                {
                    Ok(Some(outcome)) => Ok(outcome),
                    Ok(None) | Err(_) => Err(EvidencePersistenceError::Transient {
                        category: EvidenceErrorCategory::OperationDeadline,
                    }),
                }
            }
            Ok(PersistenceAttemptOutcome::Committed(outcome)) => Ok(outcome),
            Ok(PersistenceAttemptOutcome::UniqueCollision) => Self::resolve_existing_envelope(
                database,
                request_id.as_str(),
                schema_version,
                &expected_content_sha256,
            )
            .await?
            .ok_or_else(|| permanent(EvidenceErrorCategory::Constraint)),
            Err(error) if error.may_have_committed() => {
                match Self::resolve_existing_envelope(
                    database,
                    request_id.as_str(),
                    schema_version,
                    &expected_content_sha256,
                )
                .await
                {
                    Ok(Some(outcome)) => Ok(outcome),
                    Ok(None) | Err(_) => Err(error),
                }
            }
            Err(error) => Err(error),
        }
    }

    async fn resolve_existing_envelope(
        database: &DatabaseRuntime,
        request_id: &str,
        schema_version: i32,
        content_sha256: &[u8],
    ) -> Result<Option<PersistOutcome>, EvidencePersistenceError> {
        let request_id = request_id.to_string();
        let content_sha256 = content_sha256.to_vec();
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(envelope_postgres_model, envelope_sqlite_model),
                        {
                            use diesel::OptionalExtension;
                            load_existing_envelope!(
                                conn,
                                &request_id,
                                schema_version,
                                content_sha256.as_slice()
                            )
                            .map_err(|error| classify_transaction_error(error, backend))
                        }
                    )
                })
            })
            .await
    }
}
