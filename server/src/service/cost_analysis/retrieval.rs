use std::collections::{BTreeMap, BTreeSet};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

use {
    cyder_database::{
        cost_analysis::{
            CostAnalysisGapProjectionRow, CostAnalysisLiveEntities, CostAnalysisProjectionCursor,
            CostAnalysisProjectionSnapshotEvent, CostAnalysisRepository,
            CostAnalysisRepositoryError, CostAnalysisUsageProjectionRow,
            StoredCostAnalysisProjection,
        },
        runtime::DatabaseWorkload,
    },
    cyder_domain::cost::{
        rate_card::CurrencyCode,
        rating::{RatingStatus, ReportedCostProfile, ReportedCostState},
    },
    cyder_domain::logical_model::{RequestedModelIdentity, RequestedModelNamespace},
    cyder_domain::request_evidence::LogicalModelSnapshot,
    cyder_domain::usage::{
        UsageBillability, UsageCompleteness, UsageDetail, UsageEvidenceSource, UsageFinality,
        UsageMeter,
    },
};

use super::{
    CostAnalysisCurrencyScope, CostAnalysisError, CostAnalysisFacets, CostAnalysisFacetsRequest,
    CostAnalysisFacetsResponse, CostAnalysisGapCode, CostAnalysisQueryRequest,
    CostAnalysisQueryResponse, CostAnalysisRequestsRequest, CostAnalysisRequestsResponse,
    CostAnalysisScopeRequest, CostAnalysisTimezone, CostGapDetail, CostRequestDetail,
    CurrencyFacetOption, DEFAULT_REQUEST_PAGE_SIZE, FacetOption, LogicalFacetOption,
    MAX_QUERY_SCAN_ROWS, NormalizedCostAnalysisScope, ProjectionFreshness,
    ReportedComparisonReason, ReportedComparisonState, RequestLocalCostDetail,
    RequestLogicalModelSnapshot, RequestReportedComparisonDetail, RequestReportedCostDetail,
    RequestUsageDetailValue, RequestUsageMeterValue, resolve_effective_timezone,
    validate_request_page_size,
};
use super::{
    query::{
        CostAnalysisAccumulator, CostAnalysisDimensionValue, CostAnalysisKernelGap,
        CostAnalysisKernelRow, CostAnalysisKernelUsageDetail, CostAnalysisKernelUsageMeter,
    },
    service::CostAnalysisService,
};

const DETAIL_CURSOR_VERSION: u8 = 2;
const DETAIL_CURSOR_SORT: &str = "cost_event_at_desc_request_record_id_desc";

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DetailCursorPayload {
    version: u8,
    cost_event_at: i64,
    request_record_id: i64,
    scope_fingerprint: String,
    sort: String,
}

impl CostAnalysisService {
    pub(crate) async fn facets(
        &self,
        request: CostAnalysisFacetsRequest,
        server_timezone: CostAnalysisTimezone,
    ) -> Result<CostAnalysisFacetsResponse, CostAnalysisError> {
        let (scope, _) = normalize_scope(request.scope, server_timezone)?;
        let (scan_count, freshness, facets) = self
            .fold_projection_snapshot(&scope, FacetAccumulator::default(), |accumulator, row| {
                accumulator.fold(&row)
            })
            .await?;
        let live_logical_model_ids = CostAnalysisRepository::load_live_logical_model_ids(
            self.database.as_ref(),
            &facets.logical_model_ids(),
            DatabaseWorkload::Foreground,
        )
        .await
        .map_err(|_| CostAnalysisError::Storage)?;
        Ok(CostAnalysisFacetsResponse {
            scope,
            scan_count,
            freshness,
            facets: facets.finish(&live_logical_model_ids),
        })
    }

    pub(crate) async fn query(
        &self,
        request: CostAnalysisQueryRequest,
        server_timezone: CostAnalysisTimezone,
    ) -> Result<CostAnalysisQueryResponse, CostAnalysisError> {
        super::validate_top_n(request.top_n)?;
        let (scope, timezone) = normalize_scope(request.scope, server_timezone)?;
        let accumulator =
            CostAnalysisAccumulator::new(scope.clone(), timezone, request.interval, request.top_n)?;
        let (_, freshness, accumulator) = self
            .fold_projection_snapshot(&scope, accumulator, |accumulator, stored| {
                accumulator.fold(&decode_kernel_row(&stored)?)
            })
            .await?;
        let live_logical_model_ids = CostAnalysisRepository::load_live_logical_model_ids(
            self.database.as_ref(),
            &accumulator.logical_model_ids(),
            DatabaseWorkload::Foreground,
        )
        .await
        .map_err(|_| CostAnalysisError::Storage)?;
        accumulator.finish(freshness, &live_logical_model_ids)
    }

    pub(crate) async fn requests(
        &self,
        request: CostAnalysisRequestsRequest,
        server_timezone: CostAnalysisTimezone,
    ) -> Result<CostAnalysisRequestsResponse, CostAnalysisError> {
        let limit = validate_request_page_size(request.limit.unwrap_or(DEFAULT_REQUEST_PAGE_SIZE))?;
        let (scope, _) = normalize_scope(request.scope, server_timezone)?;
        let fingerprint = cost_analysis_scope_fingerprint(&scope, DETAIL_CURSOR_SORT)?;
        let cursor = request
            .cursor
            .as_deref()
            .map(|value| decode_detail_cursor(value, &fingerprint))
            .transpose()?;
        let (active_epoch, freshness) = self.ready_query_context().await?;
        let page = CostAnalysisRepository::scan_filtered_projections(
            self.database.as_ref(),
            active_epoch,
            scope.range,
            &scope.filters,
            cursor,
            usize::from(limit),
            DatabaseWorkload::Foreground,
        )
        .await
        .map_err(|_| CostAnalysisError::Storage)?;
        let live_entities = CostAnalysisRepository::load_live_entities(
            self.database.as_ref(),
            &page.rows,
            DatabaseWorkload::Foreground,
        )
        .await
        .map_err(|_| CostAnalysisError::Storage)?;
        let items = page
            .rows
            .iter()
            .map(|row| decode_request_detail(row, Some(&live_entities)))
            .collect::<Result<Vec<_>, _>>()?;
        let next_cursor = page
            .next_cursor
            .map(|cursor| encode_detail_cursor(cursor, &fingerprint))
            .transpose()?;
        Ok(CostAnalysisRequestsResponse {
            scope,
            freshness,
            items,
            next_cursor,
        })
    }

    pub(super) async fn ready_query_context(
        &self,
    ) -> Result<(i64, ProjectionFreshness), CostAnalysisError> {
        let status = self.status().await?;
        if status.mode != super::CostAnalysisProjectionMode::Ready {
            return Err(CostAnalysisError::ProjectionUnavailable);
        }
        Ok((status.active_epoch, status.freshness))
    }

    pub(super) async fn precount(
        &self,
        active_epoch: i64,
        scope: &NormalizedCostAnalysisScope,
        maximum: Option<u64>,
    ) -> Result<u64, CostAnalysisError> {
        let count = CostAnalysisRepository::count_filtered_projections(
            self.database.as_ref(),
            active_epoch,
            scope.range,
            &scope.filters,
            DatabaseWorkload::Foreground,
        )
        .await
        .map_err(|_| CostAnalysisError::Storage)?;
        if let Some(maximum) = maximum {
            enforce_scan_limit(count, maximum)?;
        }
        Ok(count)
    }

    async fn fold_projection_snapshot<T, F>(
        &self,
        scope: &NormalizedCostAnalysisScope,
        mut accumulator: T,
        mut fold: F,
    ) -> Result<(u64, ProjectionFreshness, T), CostAnalysisError>
    where
        T: Send + 'static,
        F: FnMut(&mut T, StoredCostAnalysisProjection) -> Result<(), CostAnalysisError>,
    {
        let database = self.database.clone();
        let range = scope.range;
        let filters = scope.filters.clone();
        let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
        let producer = tokio::spawn(async move {
            CostAnalysisRepository::stream_filtered_projection_snapshot(
                database.as_ref(),
                range,
                &filters,
                MAX_QUERY_SCAN_ROWS,
                sender,
                DatabaseWorkload::Foreground,
            )
            .await
        });
        let mut context = None;
        let mut folded = 0_u64;
        let mut fold_error = None;
        while let Some(event) = receiver.recv().await {
            match event {
                CostAnalysisProjectionSnapshotEvent::Start { state, count } => {
                    if context.is_some() {
                        fold_error.get_or_insert(CostAnalysisError::ProjectionIntegrity);
                        continue;
                    }
                    match super::reconciliation::status_from_state(
                        &state,
                        chrono::Utc::now().timestamp_millis().max(0),
                    ) {
                        Ok(status) => context = Some((count, status.freshness)),
                        Err(error) => fold_error = Some(error),
                    }
                }
                CostAnalysisProjectionSnapshotEvent::Batch(rows) => {
                    if context.is_none() {
                        fold_error.get_or_insert(CostAnalysisError::ProjectionIntegrity);
                        continue;
                    }
                    if fold_error.is_some() {
                        continue;
                    }
                    for row in rows {
                        if let Err(error) = fold(&mut accumulator, row) {
                            fold_error = Some(error);
                            break;
                        }
                        folded = folded
                            .checked_add(1)
                            .ok_or(CostAnalysisError::AmountOutOfRange)?;
                    }
                }
            }
        }
        let producer_result = producer.await.map_err(|_| CostAnalysisError::Storage)?;
        if let Some(error) = fold_error {
            return Err(error);
        }
        producer_result.map_err(map_query_repository_error)?;
        let (count, freshness) = context.ok_or(CostAnalysisError::ProjectionIntegrity)?;
        if folded != count {
            return Err(CostAnalysisError::ProjectionIntegrity);
        }
        Ok((count, freshness, accumulator))
    }
}

pub(super) fn normalize_scope(
    scope: CostAnalysisScopeRequest,
    server_timezone: CostAnalysisTimezone,
) -> Result<(NormalizedCostAnalysisScope, CostAnalysisTimezone), CostAnalysisError> {
    let range = super::CostAnalysisTimeRange::try_new(scope.range.start_time, scope.range.end_time)
        .map_err(|error| CostAnalysisError::InvalidRequest(error.to_string()))?;
    if [
        scope.filters.api_key_id,
        scope.filters.provider_id,
        scope.filters.model_id,
        scope.filters.source_id,
    ]
    .into_iter()
    .flatten()
    .any(|value| value <= 0)
    {
        return Err(CostAnalysisError::InvalidRequest(
            "identity filters must be positive".into(),
        ));
    }
    scope
        .filters
        .validate()
        .map_err(|error| CostAnalysisError::InvalidRequest(error.to_string()))?;
    let timezone = resolve_effective_timezone(scope.timezone.as_deref(), server_timezone)
        .map_err(|error| CostAnalysisError::InvalidRequest(error.to_string()))?;
    let currency_scope = if scope.filters.currency_code.is_some() {
        CostAnalysisCurrencyScope::SingleCurrency
    } else {
        CostAnalysisCurrencyScope::OverallCoverage
    };
    Ok((
        NormalizedCostAnalysisScope {
            range,
            effective_timezone: timezone.name().to_string(),
            filters: scope.filters,
            currency_scope,
        },
        timezone,
    ))
}

pub(crate) fn cost_analysis_scope_fingerprint(
    scope: &NormalizedCostAnalysisScope,
    binding: &str,
) -> Result<String, CostAnalysisError> {
    #[derive(Serialize)]
    struct Fingerprint<'a> {
        version: u8,
        binding: &'a str,
        scope: &'a NormalizedCostAnalysisScope,
    }
    let bytes = serde_json::to_vec(&Fingerprint {
        version: 2,
        binding,
        scope,
    })
    .map_err(|_| CostAnalysisError::ProjectionIntegrity)?;
    Ok(Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn encode_detail_cursor(
    cursor: CostAnalysisProjectionCursor,
    fingerprint: &str,
) -> Result<String, CostAnalysisError> {
    serde_json::to_vec(&DetailCursorPayload {
        version: DETAIL_CURSOR_VERSION,
        cost_event_at: cursor.cost_event_at,
        request_record_id: cursor.request_record_id,
        scope_fingerprint: fingerprint.to_string(),
        sort: DETAIL_CURSOR_SORT.to_string(),
    })
    .map(|bytes| URL_SAFE_NO_PAD.encode(bytes))
    .map_err(|_| CostAnalysisError::ProjectionIntegrity)
}

fn decode_detail_cursor(
    value: &str,
    fingerprint: &str,
) -> Result<CostAnalysisProjectionCursor, CostAnalysisError> {
    let bytes = URL_SAFE_NO_PAD
        .decode(value)
        .map_err(|_| invalid_cursor())?;
    let payload =
        serde_json::from_slice::<DetailCursorPayload>(&bytes).map_err(|_| invalid_cursor())?;
    if payload.version != DETAIL_CURSOR_VERSION
        || payload.cost_event_at < 0
        || payload.request_record_id <= 0
        || payload.scope_fingerprint != fingerprint
        || payload.sort != DETAIL_CURSOR_SORT
    {
        return Err(invalid_cursor());
    }
    Ok(CostAnalysisProjectionCursor {
        cost_event_at: payload.cost_event_at,
        request_record_id: payload.request_record_id,
    })
}

fn invalid_cursor() -> CostAnalysisError {
    CostAnalysisError::InvalidRequest("cost analysis cursor is invalid for this scope".into())
}

fn map_query_repository_error(error: CostAnalysisRepositoryError) -> CostAnalysisError {
    match error {
        CostAnalysisRepositoryError::QueryScopeTooLarge { .. } => {
            CostAnalysisError::QueryScopeTooLarge
        }
        CostAnalysisRepositoryError::ProjectionUnavailable => {
            CostAnalysisError::ProjectionUnavailable
        }
        CostAnalysisRepositoryError::Integrity(_) => CostAnalysisError::ProjectionIntegrity,
        _ => CostAnalysisError::Storage,
    }
}

fn enforce_scan_limit(count: u64, maximum: u64) -> Result<(), CostAnalysisError> {
    if count > maximum {
        Err(CostAnalysisError::QueryScopeTooLarge)
    } else {
        Ok(())
    }
}

#[derive(Default)]
struct FacetAccumulator {
    api_keys: BTreeMap<(String, i64), u64>,
    providers: BTreeMap<(String, i64), u64>,
    models: BTreeMap<(String, i64), u64>,
    sources: BTreeMap<(String, i64), u64>,
    logical_models: BTreeMap<i64, LogicalFacetAccumulator>,
    direct: u64,
    unresolved_logical: u64,
    unknown_namespace: u64,
    currencies: BTreeMap<CurrencyCode, u64>,
    unassigned: u64,
}

#[derive(Clone, Debug)]
struct LogicalFacetAccumulator {
    request_count: u64,
    latest_event_key: (i64, i64),
    snapshot_label: String,
}

impl FacetAccumulator {
    fn fold(&mut self, row: &StoredCostAnalysisProjection) -> Result<(), CostAnalysisError> {
        let parent = &row.parent;
        increment_map(
            &mut self.api_keys,
            (parent.api_key_name.clone(), parent.api_key_id),
        )?;
        if let (Some(id), Some(label)) = (parent.provider_id, parent.provider_name.as_ref()) {
            increment_map(&mut self.providers, (label.clone(), id))?;
        }
        if let (Some(id), Some(label)) = (parent.model_id, parent.model_name.as_ref()) {
            increment_map(&mut self.models, (label.clone(), id))?;
        }
        if let (Some(id), Some(label)) = (parent.source_id, parent.source_label.as_ref()) {
            increment_map(&mut self.sources, (label.clone(), id))?;
        }
        match decode_enum::<RequestedModelNamespace>(&parent.requested_model_namespace)? {
            RequestedModelNamespace::Direct => {
                require_no_logical_identity(parent)?;
                increment_count(&mut self.direct)?;
            }
            RequestedModelNamespace::Unknown => {
                require_no_logical_identity(parent)?;
                increment_count(&mut self.unknown_namespace)?;
            }
            RequestedModelNamespace::Logical => match (
                parent.logical_model_id,
                parent.logical_model_name_snapshot.as_deref(),
            ) {
                (Some(id), Some(label)) if id > 0 && !label.is_empty() => {
                    let event_key = (parent.cost_event_at, parent.request_record_id);
                    let accumulator =
                        self.logical_models
                            .entry(id)
                            .or_insert_with(|| LogicalFacetAccumulator {
                                request_count: 0,
                                latest_event_key: event_key,
                                snapshot_label: label.to_string(),
                            });
                    increment_count(&mut accumulator.request_count)?;
                    if event_key > accumulator.latest_event_key {
                        accumulator.latest_event_key = event_key;
                        accumulator.snapshot_label = label.to_string();
                    }
                }
                (None, None) => increment_count(&mut self.unresolved_logical)?,
                _ => return Err(CostAnalysisError::ProjectionIntegrity),
            },
        }
        if let Some(value) = parent.local_currency_code.as_deref() {
            increment_map(&mut self.currencies, decode_currency(value)?)?;
        } else {
            self.unassigned = self
                .unassigned
                .checked_add(1)
                .ok_or(CostAnalysisError::AmountOutOfRange)?;
        }
        Ok(())
    }

    fn logical_model_ids(&self) -> Vec<i64> {
        self.logical_models.keys().copied().collect()
    }

    fn finish(self, live_logical_model_ids: &BTreeSet<i64>) -> CostAnalysisFacets {
        let mut logical_models = self
            .logical_models
            .into_iter()
            .map(|(id, accumulator)| LogicalFacetOption {
                id,
                snapshot_label: accumulator.snapshot_label,
                exists: live_logical_model_ids.contains(&id),
                request_count: accumulator.request_count,
            })
            .collect::<Vec<_>>();
        logical_models.sort_by(|left, right| {
            left.snapshot_label
                .cmp(&right.snapshot_label)
                .then_with(|| left.id.cmp(&right.id))
        });
        CostAnalysisFacets {
            api_keys: finish_identity_facets(self.api_keys),
            providers: finish_identity_facets(self.providers),
            models: finish_identity_facets(self.models),
            sources: finish_identity_facets(self.sources),
            logical_models,
            direct_request_count: self.direct,
            unresolved_logical_request_count: self.unresolved_logical,
            unknown_namespace_request_count: self.unknown_namespace,
            currencies: self
                .currencies
                .into_iter()
                .map(|(currency_code, request_count)| CurrencyFacetOption {
                    currency_code,
                    request_count,
                })
                .collect(),
            unassigned_currency_request_count: self.unassigned,
        }
    }
}

fn require_no_logical_identity(
    parent: &cyder_database::cost_analysis::CostAnalysisRequestProjectionRow,
) -> Result<(), CostAnalysisError> {
    if parent.logical_model_id.is_some()
        || parent.logical_model_name_snapshot.is_some()
        || parent.logical_model_revision.is_some()
    {
        Err(CostAnalysisError::ProjectionIntegrity)
    } else {
        Ok(())
    }
}

fn increment_count(count: &mut u64) -> Result<(), CostAnalysisError> {
    *count = count
        .checked_add(1)
        .ok_or(CostAnalysisError::AmountOutOfRange)?;
    Ok(())
}

fn increment_map<K: Ord>(map: &mut BTreeMap<K, u64>, key: K) -> Result<(), CostAnalysisError> {
    let count = map.entry(key).or_default();
    *count = count
        .checked_add(1)
        .ok_or(CostAnalysisError::AmountOutOfRange)?;
    Ok(())
}

fn finish_identity_facets(values: BTreeMap<(String, i64), u64>) -> Vec<FacetOption> {
    values
        .into_iter()
        .map(|((snapshot_label, id), request_count)| FacetOption {
            id,
            snapshot_label,
            request_count,
        })
        .collect()
}

fn decode_kernel_row(
    stored: &StoredCostAnalysisProjection,
) -> Result<CostAnalysisKernelRow, CostAnalysisError> {
    let parent = &stored.parent;
    let usage = &stored.usage;
    Ok(CostAnalysisKernelRow {
        request_record_id: parent.request_record_id,
        cost_event_at: parent.cost_event_at,
        upstream_dispatched: parent.upstream_dispatched,
        api_key: CostAnalysisDimensionValue {
            id: parent.api_key_id,
            snapshot_label: parent.api_key_name.clone(),
        },
        provider: dimension(parent.provider_id, parent.provider_name.as_deref())?,
        model: dimension(parent.model_id, parent.model_name.as_deref())?,
        source: dimension(parent.source_id, parent.source_label.as_deref())?,
        requested_model_namespace: decode_enum(&parent.requested_model_namespace)?,
        logical_model_id: parent.logical_model_id,
        logical_model_name_snapshot: parent.logical_model_name_snapshot.clone(),
        usage_billability: decode_optional_billability(usage.usage_billability)?,
        rating_status: decode_optional_enum(parent.rating_status.as_deref())?,
        local_currency_code: decode_optional_currency(parent.local_currency_code.as_deref())?,
        calculated_amount_picos: parent.calculated_amount_picos,
        known_subtotal_amount_picos: parent.known_subtotal_amount_picos,
        usage_meters: kernel_usage_meters(usage)?,
        usage_details: kernel_usage_details(usage)?,
        reported_profile: decode_enum(&parent.reported_profile)?,
        reported_state: decode_enum(&parent.reported_state)?,
        reported_currency_code: decode_optional_currency(parent.reported_currency_code.as_deref())?,
        reported_amount_picos: parent.reported_amount_picos,
        gaps: stored
            .gaps
            .iter()
            .map(|gap| {
                Ok(CostAnalysisKernelGap {
                    code: decode_gap_code(&gap.code)?,
                    meter: gap
                        .meter
                        .as_deref()
                        .map(str::parse)
                        .transpose()
                        .map_err(|_| CostAnalysisError::ProjectionIntegrity)?,
                })
            })
            .collect::<Result<Vec<_>, CostAnalysisError>>()?,
    })
}

pub(super) fn decode_request_detail(
    stored: &StoredCostAnalysisProjection,
    live_entities: Option<&CostAnalysisLiveEntities>,
) -> Result<CostRequestDetail, CostAnalysisError> {
    let parent = &stored.parent;
    let usage = &stored.usage;
    let rating_status = decode_optional_enum(parent.rating_status.as_deref())?;
    let local_currency = decode_optional_currency(parent.local_currency_code.as_deref())?;
    let reported_profile = decode_enum(&parent.reported_profile)?;
    let reported_state = decode_enum(&parent.reported_state)?;
    let reported_currency = decode_optional_currency(parent.reported_currency_code.as_deref())?;
    let comparison = request_comparison(
        rating_status,
        local_currency.as_ref(),
        parent.calculated_amount_picos,
        reported_profile,
        reported_state,
        reported_currency.as_ref(),
        parent.reported_amount_picos,
    )?;
    let requested_model = RequestedModelIdentity::from_persisted(
        parent.requested_model_name.clone(),
        parent.base_requested_model_name.clone(),
        parent.resolved_patch_suffix.clone(),
    );
    if requested_model.namespace != decode_enum(&parent.requested_model_namespace)?
        || requested_model.variant != decode_enum(&parent.requested_model_variant)?
    {
        return Err(CostAnalysisError::ProjectionIntegrity);
    }
    let logical_model = decode_logical_model_snapshot(
        parent.logical_model_id,
        parent.logical_model_name_snapshot.clone(),
        parent.logical_model_revision,
        requested_model.namespace,
        live_entities,
    )?;
    Ok(CostRequestDetail {
        request_record_id: parent.request_record_id,
        request_id: parent.request_id.clone(),
        cost_event_at: parent.cost_event_at,
        received_at: parent.received_at,
        completed_at: parent.completed_at,
        api_key_id: parent.api_key_id,
        api_key_name: parent.api_key_name.clone(),
        api_key_prefix: parent.api_key_prefix.clone(),
        api_key_last4: parent.api_key_last4.clone(),
        requested_model,
        logical_model,
        provider_id: parent.provider_id,
        provider_name: parent.provider_name.clone(),
        provider_exists: live_entities
            .is_some_and(|entities| entities.provider_exists(parent.provider_id)),
        model_id: parent.model_id,
        model_name: parent.model_name.clone(),
        model_exists: live_entities.is_some_and(|entities| entities.model_exists(parent.model_id)),
        source_id: parent.source_id,
        source_name: parent.source_label.clone(),
        source_exists: live_entities
            .is_some_and(|entities| entities.source_exists(parent.source_id, parent.provider_id)),
        downstream_protocol: decode_enum(&parent.downstream_protocol)?,
        upstream_protocol: decode_optional_enum(parent.upstream_protocol.as_deref())?,
        model_kind: decode_optional_enum(parent.model_kind.as_deref())?,
        request_status: decode_enum(&parent.request_status)?,
        usage_billability: decode_optional_billability(usage.usage_billability)?,
        usage_completeness: decode_optional_completeness(usage.usage_completeness)?,
        usage_finality: decode_optional_finality(usage.usage_finality)?,
        usage_meters: detail_usage_meters(usage)?,
        usage_details: detail_usage_details(usage)?,
        local_cost: RequestLocalCostDetail {
            rating_status,
            context_state: decode_optional_enum(parent.context_state.as_deref())?,
            currency_code: local_currency,
            calculated_amount_picos: parent.calculated_amount_picos,
            known_subtotal_amount_picos: parent.known_subtotal_amount_picos,
            rate_card_id: parent.rate_card_id,
            rate_card_exists: live_entities
                .is_some_and(|entities| entities.rate_card_exists(parent.rate_card_id)),
            rate_card_version_id: parent.rate_card_version_id,
            rate_card_version_number: parent.rate_card_version_number,
            promotion_id: parent.promotion_id,
        },
        reported_cost: RequestReportedCostDetail {
            profile: reported_profile,
            state: reported_state,
            currency_code: reported_currency,
            reported_amount_picos: parent.reported_amount_picos,
        },
        reported_comparison: comparison,
        gaps: stored
            .gaps
            .iter()
            .map(decode_gap_detail)
            .collect::<Result<_, _>>()?,
    })
}

fn decode_logical_model_snapshot(
    id: Option<i64>,
    name_snapshot: Option<String>,
    revision: Option<i64>,
    namespace: RequestedModelNamespace,
    live_entities: Option<&CostAnalysisLiveEntities>,
) -> Result<Option<RequestLogicalModelSnapshot>, CostAnalysisError> {
    match (id, name_snapshot, revision) {
        (None, None, None) => Ok(None),
        (Some(id), Some(name_snapshot), Some(revision))
            if namespace == RequestedModelNamespace::Logical =>
        {
            let snapshot = LogicalModelSnapshot::try_new(id, name_snapshot, revision)
                .map_err(|_| CostAnalysisError::ProjectionIntegrity)?;
            Ok(Some(RequestLogicalModelSnapshot {
                id: snapshot.id,
                name_snapshot: snapshot.name,
                revision: snapshot.revision,
                exists: live_entities
                    .is_some_and(|entities| entities.logical_model_exists(Some(snapshot.id))),
            }))
        }
        _ => Err(CostAnalysisError::ProjectionIntegrity),
    }
}

fn dimension(
    id: Option<i64>,
    label: Option<&str>,
) -> Result<Option<CostAnalysisDimensionValue>, CostAnalysisError> {
    match (id, label) {
        (None, None) => Ok(None),
        (Some(id), Some(label)) if id > 0 && !label.is_empty() => {
            Ok(Some(CostAnalysisDimensionValue {
                id,
                snapshot_label: label.to_string(),
            }))
        }
        _ => Err(CostAnalysisError::ProjectionIntegrity),
    }
}

fn kernel_usage_meters(
    usage: &CostAnalysisUsageProjectionRow,
) -> Result<Vec<CostAnalysisKernelUsageMeter>, CostAnalysisError> {
    usage_meter_pairs(usage)
        .into_iter()
        .filter_map(|(meter, quantity, source)| {
            source.map(|source| {
                decode_usage_value(quantity, source)
                    .map(|(quantity, _)| CostAnalysisKernelUsageMeter { meter, quantity })
            })
        })
        .collect()
}

fn kernel_usage_details(
    usage: &CostAnalysisUsageProjectionRow,
) -> Result<Vec<CostAnalysisKernelUsageDetail>, CostAnalysisError> {
    usage_detail_pairs(usage)
        .into_iter()
        .filter_map(|(detail, quantity, source)| {
            source.map(|source| {
                decode_usage_value(quantity, source)
                    .map(|(quantity, _)| CostAnalysisKernelUsageDetail { detail, quantity })
            })
        })
        .collect()
}

fn detail_usage_meters(
    usage: &CostAnalysisUsageProjectionRow,
) -> Result<Vec<RequestUsageMeterValue>, CostAnalysisError> {
    usage_meter_pairs(usage)
        .into_iter()
        .filter_map(|(meter, quantity, source)| {
            source.map(|source| {
                decode_usage_value(quantity, source).map(|(quantity, source)| {
                    RequestUsageMeterValue {
                        meter,
                        quantity,
                        source: Some(source),
                    }
                })
            })
        })
        .collect()
}

fn detail_usage_details(
    usage: &CostAnalysisUsageProjectionRow,
) -> Result<Vec<RequestUsageDetailValue>, CostAnalysisError> {
    usage_detail_pairs(usage)
        .into_iter()
        .filter_map(|(detail, quantity, source)| {
            source.map(|source| {
                decode_usage_value(quantity, source).map(|(quantity, source)| {
                    RequestUsageDetailValue {
                        detail,
                        quantity,
                        source: Some(source),
                    }
                })
            })
        })
        .collect()
}

fn usage_meter_pairs(
    usage: &CostAnalysisUsageProjectionRow,
) -> [(UsageMeter, Option<i64>, Option<i16>); 7] {
    [
        (
            UsageMeter::TokenUncachedInput,
            usage.token_uncached_input_quantity,
            usage.token_uncached_input_source,
        ),
        (
            UsageMeter::TokenCacheWrite,
            usage.token_cache_write_quantity,
            usage.token_cache_write_source,
        ),
        (
            UsageMeter::TokenCacheRead,
            usage.token_cache_read_quantity,
            usage.token_cache_read_source,
        ),
        (
            UsageMeter::TokenOutput,
            usage.token_output_quantity,
            usage.token_output_source,
        ),
        (
            UsageMeter::RequestCount,
            usage.request_count_quantity,
            usage.request_count_source,
        ),
        (
            UsageMeter::ImageInputCount,
            usage.image_input_count_quantity,
            usage.image_input_count_source,
        ),
        (
            UsageMeter::ImageOutputCount,
            usage.image_output_count_quantity,
            usage.image_output_count_source,
        ),
    ]
}

fn usage_detail_pairs(
    usage: &CostAnalysisUsageProjectionRow,
) -> [(UsageDetail, Option<i64>, Option<i16>); 3] {
    [
        (
            UsageDetail::ReasoningOutputTokens,
            usage.reasoning_output_tokens_quantity,
            usage.reasoning_output_tokens_source,
        ),
        (
            UsageDetail::ImageInputTokens,
            usage.image_input_tokens_quantity,
            usage.image_input_tokens_source,
        ),
        (
            UsageDetail::ImageOutputTokens,
            usage.image_output_tokens_quantity,
            usage.image_output_tokens_source,
        ),
    ]
}

fn decode_usage_value(
    quantity: Option<i64>,
    source: i16,
) -> Result<(Option<i64>, UsageEvidenceSource), CostAnalysisError> {
    match (quantity, source) {
        (None, 0) => Ok((None, UsageEvidenceSource::Unavailable)),
        (Some(quantity), 1) if quantity >= 0 => {
            Ok((Some(quantity), UsageEvidenceSource::ProviderReported))
        }
        (Some(quantity), 2) if quantity >= 0 => {
            Ok((Some(quantity), UsageEvidenceSource::DerivedExact))
        }
        _ => Err(CostAnalysisError::ProjectionIntegrity),
    }
}

fn decode_gap_detail(
    gap: &CostAnalysisGapProjectionRow,
) -> Result<CostGapDetail, CostAnalysisError> {
    Ok(CostGapDetail {
        ordinal: u16::try_from(gap.ordinal).map_err(|_| CostAnalysisError::ProjectionIntegrity)?,
        code: decode_gap_code(&gap.code)?,
        meter: gap
            .meter
            .as_deref()
            .map(str::parse)
            .transpose()
            .map_err(|_| CostAnalysisError::ProjectionIntegrity)?,
        rule_id: gap.rule_id,
        safe_message: gap.safe_message.clone(),
    })
}

fn decode_gap_code(value: &str) -> Result<CostAnalysisGapCode, CostAnalysisError> {
    decode_enum(value)
}

fn decode_enum<T: DeserializeOwned>(value: &str) -> Result<T, CostAnalysisError> {
    serde_json::from_value(serde_json::Value::String(value.to_string()))
        .map_err(|_| CostAnalysisError::ProjectionIntegrity)
}

fn decode_optional_enum<T: DeserializeOwned>(
    value: Option<&str>,
) -> Result<Option<T>, CostAnalysisError> {
    value.map(decode_enum).transpose()
}

fn decode_currency(value: &str) -> Result<CurrencyCode, CostAnalysisError> {
    CurrencyCode::parse(value).map_err(|_| CostAnalysisError::ProjectionIntegrity)
}

fn decode_optional_currency(
    value: Option<&str>,
) -> Result<Option<CurrencyCode>, CostAnalysisError> {
    value.map(decode_currency).transpose()
}

fn decode_optional_billability(
    value: Option<i16>,
) -> Result<Option<UsageBillability>, CostAnalysisError> {
    value
        .map(|value| match value {
            0 => Ok(UsageBillability::NotBillable),
            1 => Ok(UsageBillability::Billable),
            _ => Err(CostAnalysisError::ProjectionIntegrity),
        })
        .transpose()
}

fn decode_optional_completeness(
    value: Option<i16>,
) -> Result<Option<UsageCompleteness>, CostAnalysisError> {
    value
        .map(|value| match value {
            0 => Ok(UsageCompleteness::Partial),
            1 => Ok(UsageCompleteness::Complete),
            _ => Err(CostAnalysisError::ProjectionIntegrity),
        })
        .transpose()
}

fn decode_optional_finality(
    value: Option<i16>,
) -> Result<Option<UsageFinality>, CostAnalysisError> {
    value
        .map(|value| match value {
            0 => Ok(UsageFinality::NonFinal),
            1 => Ok(UsageFinality::Final),
            _ => Err(CostAnalysisError::ProjectionIntegrity),
        })
        .transpose()
}

#[allow(clippy::too_many_arguments)]
fn request_comparison(
    rating_status: Option<RatingStatus>,
    local_currency: Option<&CurrencyCode>,
    calculated_amount_picos: Option<i64>,
    reported_profile: ReportedCostProfile,
    reported_state: ReportedCostState,
    reported_currency: Option<&CurrencyCode>,
    reported_amount_picos: Option<i64>,
) -> Result<RequestReportedComparisonDetail, CostAnalysisError> {
    let reason = if reported_profile == ReportedCostProfile::None {
        ReportedComparisonReason::ProducerNotConfigured
    } else if reported_state == ReportedCostState::Absent {
        ReportedComparisonReason::ReportedCostMissing
    } else if reported_state == ReportedCostState::Invalid {
        ReportedComparisonReason::ReportedCostInvalid
    } else if rating_status != Some(RatingStatus::Rated) {
        ReportedComparisonReason::LocalCostNotRated
    } else if local_currency.is_none() {
        ReportedComparisonReason::LocalCurrencyUnavailable
    } else if local_currency != reported_currency {
        ReportedComparisonReason::CurrencyMismatch
    } else {
        ReportedComparisonReason::Comparable
    };
    let state = match reason {
        ReportedComparisonReason::ProducerNotConfigured => ReportedComparisonState::NotConfigured,
        ReportedComparisonReason::Comparable => ReportedComparisonState::Comparable,
        _ => ReportedComparisonState::NotComparable,
    };
    let difference_amount_picos = if state == ReportedComparisonState::Comparable {
        Some(
            reported_amount_picos
                .ok_or(CostAnalysisError::ProjectionIntegrity)?
                .checked_sub(calculated_amount_picos.ok_or(CostAnalysisError::ProjectionIntegrity)?)
                .ok_or(CostAnalysisError::AmountOutOfRange)?,
        )
    } else {
        None
    };
    Ok(RequestReportedComparisonDetail {
        state,
        reason,
        difference_amount_picos,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::cost::analysis::CostAnalysisFilter;
    use cyder_domain::logical_model::RequestedModelVariant;
    use std::sync::Arc;
    use {
        crate::config::CostAnalysisConfig,
        cyder_database::{
            TestDatabase,
            cost_analysis::CostAnalysisRepository,
            request_record::{PersistOutcome, RequestRecordRepository, success_record_fixture},
            runtime::DatabaseWorkload,
        },
        cyder_domain::request_evidence::EvidenceEnvelopeV11,
    };

    fn scope(timezone: &str, provider_id: Option<i64>) -> NormalizedCostAnalysisScope {
        NormalizedCostAnalysisScope {
            range: super::super::CostAnalysisTimeRange::try_new(1, 10).unwrap(),
            effective_timezone: timezone.into(),
            filters: CostAnalysisFilter {
                provider_id,
                ..Default::default()
            },
            currency_scope: CostAnalysisCurrencyScope::OverallCoverage,
        }
    }

    #[test]
    fn cursor_is_versioned_and_bound_to_scope_timezone_and_sort() {
        let fingerprint =
            cost_analysis_scope_fingerprint(&scope("UTC", Some(2)), DETAIL_CURSOR_SORT).unwrap();
        let encoded = encode_detail_cursor(
            CostAnalysisProjectionCursor {
                cost_event_at: 7,
                request_record_id: 3,
            },
            &fingerprint,
        )
        .unwrap();
        assert_eq!(
            decode_detail_cursor(&encoded, &fingerprint).unwrap(),
            CostAnalysisProjectionCursor {
                cost_event_at: 7,
                request_record_id: 3,
            }
        );
        let other_filter =
            cost_analysis_scope_fingerprint(&scope("UTC", Some(4)), DETAIL_CURSOR_SORT).unwrap();
        assert!(decode_detail_cursor(&encoded, &other_filter).is_err());
        let other_timezone =
            cost_analysis_scope_fingerprint(&scope("Asia/Shanghai", Some(2)), DETAIL_CURSOR_SORT)
                .unwrap();
        assert!(decode_detail_cursor(&encoded, &other_timezone).is_err());
        let mut logical_id_scope = scope("UTC", Some(2));
        logical_id_scope.filters.logical_model_id = Some(7);
        let logical_id =
            cost_analysis_scope_fingerprint(&logical_id_scope, DETAIL_CURSOR_SORT).unwrap();
        assert!(decode_detail_cursor(&encoded, &logical_id).is_err());
        let mut namespace_scope = scope("UTC", Some(2));
        namespace_scope.filters.requested_model_namespace = Some(RequestedModelNamespace::Direct);
        let namespace =
            cost_analysis_scope_fingerprint(&namespace_scope, DETAIL_CURSOR_SORT).unwrap();
        assert!(decode_detail_cursor(&encoded, &namespace).is_err());
        let mut variant_scope = scope("UTC", Some(2));
        variant_scope.filters.requested_model_variant = Some(RequestedModelVariant::Suffix);
        let variant = cost_analysis_scope_fingerprint(&variant_scope, DETAIL_CURSOR_SORT).unwrap();
        assert!(decode_detail_cursor(&encoded, &variant).is_err());
        assert!(decode_detail_cursor("not-base64", &fingerprint).is_err());
    }

    #[test]
    fn exact_scan_limit_rejects_one_million_and_one_without_saturation() {
        assert_eq!(enforce_scan_limit(1_000_000, MAX_QUERY_SCAN_ROWS), Ok(()));
        assert_eq!(
            enforce_scan_limit(1_000_001, MAX_QUERY_SCAN_ROWS),
            Err(CostAnalysisError::QueryScopeTooLarge)
        );
    }

    #[test]
    fn r54_cost_logical_filter_conflicts_reach_service_as_invalid_requests() {
        let cases = [
            CostAnalysisFilter {
                logical_model_id: Some(7),
                requested_model_namespace: Some(RequestedModelNamespace::Direct),
                ..Default::default()
            },
            CostAnalysisFilter {
                logical_model_id: Some(7),
                requested_model_variant: Some(RequestedModelVariant::Unknown),
                ..Default::default()
            },
            CostAnalysisFilter {
                requested_model_namespace: Some(RequestedModelNamespace::Unknown),
                requested_model_variant: Some(RequestedModelVariant::Base),
                ..Default::default()
            },
        ];
        let utc = CostAnalysisTimezone::parse("UTC").unwrap();
        for filters in cases {
            let result = normalize_scope(
                CostAnalysisScopeRequest {
                    range: super::super::CostAnalysisTimeRange::try_new(1, 10).unwrap(),
                    timezone: None,
                    filters,
                },
                utc,
            );
            assert!(matches!(result, Err(CostAnalysisError::InvalidRequest(_))));
        }
    }

    #[test]
    fn request_comparison_reason_matrix_is_explicit() {
        let usd = CurrencyCode::parse("USD").unwrap();
        let cny = CurrencyCode::parse("CNY").unwrap();
        let comparable = request_comparison(
            Some(RatingStatus::Rated),
            Some(&usd),
            Some(9),
            ReportedCostProfile::OpenrouterUsageCostUsd,
            ReportedCostState::Reported,
            Some(&usd),
            Some(12),
        )
        .unwrap();
        assert_eq!(comparable.state, ReportedComparisonState::Comparable);
        assert_eq!(comparable.difference_amount_picos, Some(3));
        let mismatch = request_comparison(
            Some(RatingStatus::Rated),
            Some(&cny),
            Some(9),
            ReportedCostProfile::OpenrouterUsageCostUsd,
            ReportedCostState::Reported,
            Some(&usd),
            Some(12),
        )
        .unwrap();
        assert_eq!(mismatch.reason, ReportedComparisonReason::CurrencyMismatch);
        assert_eq!(mismatch.difference_amount_picos, None);
    }

    async fn persist_and_project(
        database: &TestDatabase,
        service: &CostAnalysisService,
        request_id: &str,
        received_at: i64,
    ) -> i64 {
        let record = success_record_fixture(request_id, received_at);
        let envelope =
            EvidenceEnvelopeV11::try_new(record.request_id.clone(), record, Vec::new(), Vec::new())
                .unwrap();
        let request_record_id = match RequestRecordRepository::persist_envelope(database, &envelope)
            .await
            .unwrap()
        {
            PersistOutcome::Inserted {
                request_record_id, ..
            } => request_record_id,
            outcome => panic!("unexpected persistence outcome: {outcome:?}"),
        };
        service.refresh_request(request_record_id).await.unwrap();
        request_record_id
    }

    async fn retrieval_contract(database: TestDatabase) {
        let service = Arc::new(CostAnalysisService::new(
            database.runtime(),
            CostAnalysisConfig::default(),
        ));
        service
            .rebuild_to_completion_for_test()
            .await
            .expect("empty post-upgrade projection must be explicitly made READY");
        let first = persist_and_project(
            &database,
            &service,
            "75a50000-0000-4000-8000-000000000801",
            1_700_000_000_000,
        )
        .await;
        let second = persist_and_project(
            &database,
            &service,
            "75a50000-0000-4000-8000-000000000802",
            1_700_000_000_100,
        )
        .await;
        let first_projection =
            CostAnalysisRepository::load_projection(&database, first, DatabaseWorkload::Foreground)
                .await
                .unwrap()
                .unwrap();
        let second_projection = CostAnalysisRepository::load_projection(
            &database,
            second,
            DatabaseWorkload::Foreground,
        )
        .await
        .unwrap()
        .unwrap();
        let mut facet_accumulator = FacetAccumulator::default();
        let mut logical_old = first_projection.clone();
        logical_old.parent.request_record_id = 1;
        logical_old.parent.cost_event_at = 10;
        logical_old.parent.requested_model_namespace = "LOGICAL".into();
        logical_old.parent.logical_model_id = Some(777);
        logical_old.parent.logical_model_name_snapshot = Some("Old snapshot".into());
        let mut logical_tie_winner = first_projection.clone();
        logical_tie_winner.parent.request_record_id = 2;
        logical_tie_winner.parent.cost_event_at = 10;
        logical_tie_winner.parent.requested_model_namespace = "LOGICAL".into();
        logical_tie_winner.parent.logical_model_id = Some(777);
        logical_tie_winner.parent.logical_model_name_snapshot = Some("Tie winner".into());
        let mut direct = first_projection.clone();
        direct.parent.requested_model_namespace = "DIRECT".into();
        direct.parent.logical_model_id = None;
        direct.parent.logical_model_name_snapshot = None;
        let mut unknown = first_projection.clone();
        unknown.parent.requested_model_namespace = "UNKNOWN".into();
        unknown.parent.logical_model_id = None;
        unknown.parent.logical_model_name_snapshot = None;
        let mut unresolved = first_projection.clone();
        unresolved.parent.requested_model_namespace = "LOGICAL".into();
        unresolved.parent.logical_model_id = None;
        unresolved.parent.logical_model_name_snapshot = None;
        for row in [logical_tie_winner, direct, unknown, unresolved, logical_old] {
            facet_accumulator.fold(&row).unwrap();
        }
        let logical_facets = facet_accumulator.finish(&BTreeSet::from([777]));
        assert_eq!(
            logical_facets.logical_models,
            vec![LogicalFacetOption {
                id: 777,
                snapshot_label: "Tie winner".into(),
                exists: true,
                request_count: 2,
            }]
        );
        assert_eq!(logical_facets.direct_request_count, 1);
        assert_eq!(logical_facets.unresolved_logical_request_count, 1);
        assert_eq!(logical_facets.unknown_namespace_request_count, 1);
        let range = super::super::CostAnalysisTimeRange::try_new(
            first_projection
                .parent
                .cost_event_at
                .min(second_projection.parent.cost_event_at),
            first_projection
                .parent
                .cost_event_at
                .max(second_projection.parent.cost_event_at)
                .saturating_add(1),
        )
        .unwrap();
        let request_scope = || CostAnalysisScopeRequest {
            range,
            timezone: Some("America/New_York".into()),
            filters: CostAnalysisFilter::default(),
        };
        let utc = CostAnalysisTimezone::parse("UTC").unwrap();
        let facets = service
            .facets(
                CostAnalysisFacetsRequest {
                    scope: request_scope(),
                },
                utc,
            )
            .await
            .unwrap();
        assert_eq!(facets.scan_count, 2);
        assert_eq!(facets.scope.effective_timezone, "America/New_York");
        assert_eq!(facets.facets.api_keys.len(), 1);
        assert_eq!(
            facets.facets.api_keys[0].snapshot_label,
            first_projection.parent.api_key_name
        );

        let query = service
            .query(
                CostAnalysisQueryRequest {
                    scope: request_scope(),
                    interval: super::super::CostAnalysisInterval::Hour,
                    top_n: 5,
                },
                utc,
            )
            .await
            .unwrap();
        assert_eq!(query.scan_count, 2);
        assert_eq!(query.request_coverage.total_request_count, 2);
        assert!(query.money.is_none());

        let first_page = service
            .requests(
                CostAnalysisRequestsRequest {
                    scope: request_scope(),
                    cursor: None,
                    limit: Some(1),
                },
                utc,
            )
            .await
            .unwrap();
        assert_eq!(first_page.items.len(), 1);
        assert!(!first_page.items[0].provider_exists);
        assert!(!first_page.items[0].model_exists);
        assert!(!first_page.items[0].source_exists);
        assert!(!first_page.items[0].local_cost.rate_card_exists);
        let cursor = first_page.next_cursor.clone().unwrap();
        let second_page = service
            .requests(
                CostAnalysisRequestsRequest {
                    scope: request_scope(),
                    cursor: Some(cursor.clone()),
                    limit: Some(1),
                },
                utc,
            )
            .await
            .unwrap();
        assert_eq!(second_page.items.len(), 1);
        assert_ne!(
            first_page.items[0].request_record_id,
            second_page.items[0].request_record_id
        );
        assert!(second_page.next_cursor.is_none());

        let mut mismatched_scopes = Vec::new();
        let mut physical = request_scope();
        physical.filters.provider_id = Some(9_999);
        mismatched_scopes.push(physical);
        let mut logical_id = request_scope();
        logical_id.filters.logical_model_id = Some(9_999);
        mismatched_scopes.push(logical_id);
        let mut namespace = request_scope();
        namespace.filters.requested_model_namespace = Some(RequestedModelNamespace::Direct);
        mismatched_scopes.push(namespace);
        let mut variant = request_scope();
        variant.filters.requested_model_variant = Some(RequestedModelVariant::Suffix);
        mismatched_scopes.push(variant);
        for mismatched_scope in mismatched_scopes {
            assert!(matches!(
                service
                    .requests(
                        CostAnalysisRequestsRequest {
                            scope: mismatched_scope,
                            cursor: Some(cursor.clone()),
                            limit: Some(1),
                        },
                        utc,
                    )
                    .await,
                Err(CostAnalysisError::InvalidRequest(_))
            ));
        }

        let (normalized, _) = normalize_scope(request_scope(), utc).unwrap();
        let active_epoch = service.status().await.unwrap().active_epoch;
        assert_eq!(
            service.precount(active_epoch, &normalized, Some(0)).await,
            Err(CostAnalysisError::QueryScopeTooLarge)
        );
    }

    #[tokio::test]
    async fn sqlite_facets_query_precount_and_detail_cursor_use_one_scope_contract() {
        retrieval_contract(
            TestDatabase::new_sqlite_default("r75-cost-analysis-retrieval.sqlite").await,
        )
        .await;
    }

    #[tokio::test]
    #[ignore = "requires dedicated PostgreSQL 17 database cyder_r75_migration_test"]
    async fn postgres17_facets_query_precount_and_detail_cursor_use_one_scope_contract() {
        let database_url = std::env::var("CYDER_TEST_POSTGRES_URL")
            .expect("CYDER_TEST_POSTGRES_URL must name the dedicated PostgreSQL 17 database");
        TestDatabase::reset_dedicated_postgres17_schema(
            &database_url,
            "cyder_r75_migration_test",
            "postgres",
        );
        retrieval_contract(TestDatabase::new_postgres(&database_url).await).await;
    }
}
