use cyder_domain::{
    channel::ChannelApiId,
    cost::rating::v4::MAX_COST_ISSUES_V4,
    enums::{
        ActualResponseMode, DownstreamProtocol, RequestOperation, RequestRecordStatus,
        UpstreamOutcome,
    },
    statistics::{operations::*, quality::*},
    usage::v2::{
        MAX_QUANTITIES_PER_COMPONENT, MAX_USAGE_COMPONENTS, UsageComponentRole, UsageFactFinality,
    },
};
use diesel::{
    QueryableByName,
    backend::DieselReserveSpecialization,
    deserialize::FromSqlRow,
    serialize::ToSql,
    sql_types::{BigInt, Binary, HasSqlType, Nullable, Text, Untyped},
};
use diesel_async::{AsyncConnection, RunQueryDsl};
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

use super::{
    OperationsProjectionSource, PersistenceError, integrity, money::*, usage::QuantityRow,
};

mod batch;
mod query;
use super::statement::Statement;
pub(in crate::statistics) use batch::load_batch;

#[derive(QueryableByName)]
pub(super) struct HeaderRow {
    #[diesel(sql_type = BigInt)]
    record_id: i64,
    #[diesel(sql_type = BigInt)]
    received_at: i64,
    #[diesel(sql_type = BigInt)]
    evidence_schema_version: i64,
    #[diesel(sql_type = Binary)]
    evidence_content_sha256: Vec<u8>,
    #[diesel(sql_type = Nullable<BigInt>)]
    trusted_user_id: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    username_snapshot: Option<String>,
    #[diesel(sql_type = BigInt)]
    api_key_id: i64,
    #[diesel(sql_type = Nullable<Text>)]
    key_name: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    logical_model_id: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    logical_name: Option<String>,
    #[diesel(sql_type = Text)]
    downstream_protocol: String,
    #[diesel(sql_type = Text)]
    operation: String,
    #[diesel(sql_type = Text)]
    status: String,
    #[diesel(sql_type = Nullable<Text>)]
    actual_response_mode: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    upstream_outcome: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    upstream_http_status: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    error_code: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    api_id: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    diagnostic_source: Option<String>,
    #[diesel(sql_type = BigInt)]
    total_duration_ms: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    upstream_request_sent_after_ms: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    first_response_body_after_ms: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    first_token_after_ms: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, QueryableByName, Serialize)]
pub(super) struct ComponentRow {
    #[diesel(sql_type = BigInt)]
    pub component_ordinal: i64,
    #[diesel(sql_type = Text)]
    component_role: String,
    #[diesel(sql_type = BigInt)]
    model_id: i64,
    #[diesel(sql_type = Text)]
    public_name: String,
    #[diesel(sql_type = BigInt)]
    provider_id: i64,
    #[diesel(sql_type = Nullable<Text>)]
    provider_name: Option<String>,
    #[diesel(sql_type = Text)]
    usage_finality: String,
    #[diesel(sql_type = Nullable<Text>)]
    pub billing_mode: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub cost_status: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub currency_code: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    pub amount_picos: Option<i64>,
}

fn closed<T: DeserializeOwned>(value: &str) -> Result<T, PersistenceError> {
    serde_json::from_value(serde_json::Value::String(value.to_owned()))
        .map_err(|_| integrity("invalid closed source dimension"))
}

fn timing(
    header: &HeaderRow,
    dispatched: Option<bool>,
    mode: Option<ActualResponseMode>,
) -> (QualityTiming, bool) {
    let convert = |v: Option<i64>| v.and_then(|v| u64::try_from(v).ok());
    let mut value = QualityTiming {
        total_duration_ms: convert(Some(header.total_duration_ms)),
        upstream_request_sent_after_ms: convert(header.upstream_request_sent_after_ms),
        first_response_body_after_ms: convert(header.first_response_body_after_ms),
        first_token_after_ms: convert(header.first_token_after_ms),
    };
    let original = value;
    let mut invalid = header.total_duration_ms < 0
        || [
            header.upstream_request_sent_after_ms,
            header.first_response_body_after_ms,
            header.first_token_after_ms,
        ]
        .into_iter()
        .flatten()
        .any(|v| v < 0);
    if let Some(total) = value.total_duration_ms {
        for milestone in [
            &mut value.upstream_request_sent_after_ms,
            &mut value.first_response_body_after_ms,
            &mut value.first_token_after_ms,
        ] {
            if milestone.is_some_and(|v| v > total) {
                *milestone = None;
            }
        }
    }
    // Inconsistent historical milestones cannot support an interval. Retain a
    // valid full duration while making the affected milestone samples missing.
    if value.validate().is_err() {
        value.upstream_request_sent_after_ms = None;
        value.first_response_body_after_ms = None;
        value.first_token_after_ms = None;
    }
    if dispatched == Some(false) {
        value.upstream_request_sent_after_ms = None;
    }
    if mode == Some(ActualResponseMode::NotFormed) {
        value.first_response_body_after_ms = None;
    }
    invalid |= value != original;
    (value, invalid)
}

/// Called by a transaction owner. Every statement is constrained to one
/// request; LIMIT guards corrupted graphs before their allocation can grow.
pub(in crate::statistics) async fn load<C>(
    conn: &mut C,
    id: i64,
) -> Result<OperationsProjectionSource, PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Text>
        + HasSqlType<Binary>,
    i64: ToSql<BigInt, C::Backend>,
    HeaderRow: FromSqlRow<Untyped, C::Backend>,
    ComponentRow: FromSqlRow<Untyped, C::Backend>,
    QuantityRow: FromSqlRow<Untyped, C::Backend>,
    UsdRow: FromSqlRow<Untyped, C::Backend>,
    AppendRow: FromSqlRow<Untyped, C::Backend>,
    IssueRow: FromSqlRow<Untyped, C::Backend>,
    WalletRow: FromSqlRow<Untyped, C::Backend>,
    AllocationRow: FromSqlRow<Untyped, C::Backend>,
{
    load_masked(conn, id, None).await
}

pub(super) async fn load_masked<C>(
    conn: &mut C,
    id: i64,
    requested_usd_mask: Option<u8>,
) -> Result<OperationsProjectionSource, PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Text>
        + HasSqlType<Binary>,
    i64: ToSql<BigInt, C::Backend>,
    HeaderRow: FromSqlRow<Untyped, C::Backend>,
    ComponentRow: FromSqlRow<Untyped, C::Backend>,
    QuantityRow: FromSqlRow<Untyped, C::Backend>,
    UsdRow: FromSqlRow<Untyped, C::Backend>,
    AppendRow: FromSqlRow<Untyped, C::Backend>,
    IssueRow: FromSqlRow<Untyped, C::Backend>,
    WalletRow: FromSqlRow<Untyped, C::Backend>,
    AllocationRow: FromSqlRow<Untyped, C::Backend>,
{
    if id <= 0 {
        return Err(PersistenceError::ParamInvalid(Some(
            "invalid request record ID".into(),
        )));
    }
    let header = Statement::<C::Backend>::new("SELECT r.record_id,r.received_at,r.evidence_schema_version,r.evidence_content_sha256,u.id AS trusted_user_id,r.username_snapshot,r.api_key_id,k.name AS key_name,r.logical_model_id,COALESCE(lv.public_name,rd.base_requested_model_name,r.requested_model_name) AS logical_name,r.downstream_protocol,r.operation,r.status,rd.actual_response_mode,rd.upstream_outcome,rd.upstream_http_status,r.error_code,cs.api_id,dc.source AS diagnostic_source,r.total_duration_ms,r.upstream_request_sent_after_ms,r.first_response_body_after_ms,r.first_token_after_ms FROM request_record r LEFT JOIN api_key a ON a.id=r.api_key_id LEFT JOIN users u ON u.id=r.user_id AND a.user_id=r.user_id LEFT JOIN api_key_version k ON k.id=r.api_key_version_id AND k.api_key_id=r.api_key_id LEFT JOIN logical_model_version lv ON lv.id=r.logical_model_version_id AND lv.logical_model_id=r.logical_model_id LEFT JOIN request_record_detail rd ON rd.request_record_id=r.record_id LEFT JOIN request_channel_api_snapshot cs ON cs.request_record_id=r.record_id LEFT JOIN request_diagnostic_context dc ON dc.request_record_id=r.record_id WHERE r.record_id=$1".into())
        .bind::<BigInt,_>(id).get_result::<HeaderRow>(conn).await.map_err(PersistenceError::from)?;
    if header.evidence_content_sha256.len() != 32 {
        return Err(integrity("invalid evidence digest"));
    }
    let components = Statement::<C::Backend>::new("SELECT e.component_ordinal,e.component_role,e.model_id,e.public_name,e.provider_id,pv.name AS provider_name,e.usage_finality,COALESCE(c.billing_mode,bpv.billing_mode) AS billing_mode,c.status AS cost_status,c.currency_code,c.adjusted_subtotal_picos AS amount_picos FROM request_execution_component e LEFT JOIN provider_version pv ON pv.id=e.provider_version_id AND pv.provider_id=e.provider_id LEFT JOIN model_billing_profile_version bpv ON bpv.id=e.billing_profile_version_id AND bpv.profile_id=e.billing_profile_id LEFT JOIN cost_component c ON c.request_record_id=e.request_record_id AND c.component_ordinal=e.component_ordinal WHERE e.request_record_id=$1 ORDER BY e.component_ordinal LIMIT 9".into())
        .bind::<BigInt,_>(id).load::<ComponentRow>(conn).await.map_err(PersistenceError::from)?;
    let quantities = Statement::<C::Backend>::new("SELECT component_ordinal,measure,direction,modality,cache_kind,purpose,observation_scope,accounting_role,availability,quantity,source,unknown_reason FROM request_usage_quantity WHERE request_record_id=$1 ORDER BY component_ordinal,quantity_ordinal LIMIT 257".into())
        .bind::<BigInt,_>(id).load::<QuantityRow>(conn).await.map_err(PersistenceError::from)?;
    let issues = Statement::<C::Backend>::new(format!("SELECT component_ordinal,code FROM cost_issue WHERE request_record_id=$1 ORDER BY component_ordinal,issue_ordinal LIMIT {}", MAX_COST_ISSUES_V4 + 1))
        .bind::<BigInt,_>(id).load::<IssueRow>(conn).await.map_err(PersistenceError::from)?;
    let usd = Statement::<C::Backend>::new("SELECT amount_kind,component_ordinal,source_currency_code,source_amount_picos,usd_amount_picos FROM cost_usd_component WHERE request_record_id=$1 AND amount_kind='VALUATION' ORDER BY component_ordinal LIMIT 9".into())
        .bind::<BigInt,_>(id).load::<UsdRow>(conn).await.map_err(PersistenceError::from)?;
    let wallet_usd = Statement::<C::Backend>::new("SELECT amount_kind,component_ordinal,source_currency_code,source_amount_picos,usd_amount_picos FROM cost_usd_component WHERE request_record_id=$1 AND amount_kind='WALLET_DEBIT' ORDER BY component_ordinal LIMIT 9".into())
        .bind::<BigInt,_>(id).load::<UsdRow>(conn).await.map_err(PersistenceError::from)?;
    let appends = Statement::<C::Backend>::new("SELECT amount_kind,canonical_sha256 AS fingerprint FROM cost_usd_fact WHERE request_record_id=$1 ORDER BY amount_kind LIMIT 3".into())
        .bind::<BigInt,_>(id).load::<AppendRow>(conn).await.map_err(PersistenceError::from)?;
    let wallets = Statement::<C::Backend>::new("SELECT s.status,s.api_key_id,s.credit_account_id AS account_id,a.user_id AS account_user_id,a.currency_code AS account_currency,s.account_currency_code AS currency,s.converted_amount_picos AS amount,t.credit_account_id AS debit_account_id,da.currency_code AS debit_currency,t.amount_picos AS debit_amount FROM credit_settlement s LEFT JOIN credit_account a ON a.id=s.credit_account_id LEFT JOIN credit_transaction t ON t.request_record_id=s.request_record_id AND t.kind='COST_DEBIT' LEFT JOIN credit_account da ON da.id=t.credit_account_id WHERE s.request_record_id=$1 LIMIT 2".into())
        .bind::<BigInt,_>(id).load::<WalletRow>(conn).await.map_err(PersistenceError::from)?;
    let allocations = Statement::<C::Backend>::new("SELECT component_ordinal,account_currency_code AS currency,converted_amount_picos AS amount FROM credit_settlement_component WHERE request_record_id=$1 ORDER BY component_ordinal LIMIT 9".into())
        .bind::<BigInt,_>(id).load::<AllocationRow>(conn).await.map_err(PersistenceError::from)?;
    assemble(
        SourceGraph {
            header,
            components,
            quantities,
            issues,
            usd,
            wallet_usd,
            appends,
            wallets,
            allocations,
        },
        requested_usd_mask,
    )
}

struct SourceGraph {
    header: HeaderRow,
    components: Vec<ComponentRow>,
    quantities: Vec<QuantityRow>,
    issues: Vec<IssueRow>,
    usd: Vec<UsdRow>,
    wallet_usd: Vec<UsdRow>,
    appends: Vec<AppendRow>,
    wallets: Vec<WalletRow>,
    allocations: Vec<AllocationRow>,
}

fn assemble(
    graph: SourceGraph,
    requested_usd_mask: Option<u8>,
) -> Result<OperationsProjectionSource, PersistenceError> {
    #[cfg(any(test, feature = "test-support"))]
    let _measurement = crate::runtime::measurement::measure_source_assembly();
    let SourceGraph {
        header,
        components,
        quantities,
        issues,
        usd,
        wallet_usd,
        appends,
        mut wallets,
        allocations,
    } = graph;
    if header.evidence_content_sha256.len() != 32 {
        return Err(integrity("invalid evidence digest"));
    }
    if components.len() > MAX_USAGE_COMPONENTS
        || quantities.len() > MAX_USAGE_COMPONENTS * MAX_QUANTITIES_PER_COMPONENT
        || issues.len() > MAX_COST_ISSUES_V4
        || usd.len() > MAX_USAGE_COMPONENTS
        || wallet_usd.len() > MAX_USAGE_COMPONENTS
        || appends.len() > 2
        || wallets.len() > 1
        || allocations.len() > MAX_USAGE_COMPONENTS
    {
        return Err(integrity("source graph exceeds bounded contract"));
    }
    if quantities.iter().any(|q| {
        !components
            .iter()
            .any(|c| c.component_ordinal == q.component_ordinal)
    }) || usd.iter().any(|u| {
        !components
            .iter()
            .any(|c| c.component_ordinal == u.component_ordinal)
    }) || allocations.iter().any(|a| {
        !components
            .iter()
            .any(|c| c.component_ordinal == a.component_ordinal)
    }) {
        return Err(integrity("source child lacks execution component"));
    }
    let wallet_applicable = if components.is_empty() {
        header.api_id.is_some() || header.upstream_outcome.as_deref() != Some("NOT_DISPATCHED")
    } else {
        components.iter().any(|c| {
            c.billing_mode
                .as_deref()
                .and_then(|p| {
                    cyder_domain::cost::accounting::RetainedAccountingPolicy::from_storage(p).ok()
                })
                .is_none_or(|p| p.requires_wallet())
        })
    };
    let money_inputs = std::sync::Arc::new(MoneySnapshotInputs {
        evidence_fingerprint: header.evidence_content_sha256.clone(),
        trusted_user_id: header.trusted_user_id,
        api_key_id: header.api_key_id,
        components: components.clone(),
        issues: issues.clone(),
        usd,
        wallet_usd,
        appends,
        wallet_header: wallets.pop(),
        allocations,
    });
    let money_snapshot = money_inputs.snapshot(requested_usd_mask, wallet_applicable)?;
    let usd = &money_snapshot.usd;
    let wallet_observation = money_snapshot.wallet;
    let status: RequestRecordStatus = closed(&header.status)?;
    let mode: Option<ActualResponseMode> = header
        .actual_response_mode
        .as_deref()
        .map(closed)
        .transpose()?;
    let outcome: Option<UpstreamOutcome> =
        header.upstream_outcome.as_deref().map(closed).transpose()?;
    let api: Option<ChannelApiId> = header.api_id.as_deref().map(closed).transpose()?;
    let dispatched = if api.is_some() {
        Some(true)
    } else if outcome == Some(UpstreamOutcome::NotDispatched) {
        Some(false)
    } else {
        None
    };
    let failure = classify_quality_failure(QualityFailureEvidence {
        status,
        code: header
            .error_code
            .as_deref()
            .and_then(retained_proxy_error_code),
        dispatched,
        upstream_outcome: outcome,
        upstream_http_status: header
            .upstream_http_status
            .and_then(|v| u16::try_from(v).ok())
            .filter(|v| (100..=599).contains(v)),
        user_known: header.trusted_user_id.is_some(),
        primary_model_known: components.iter().any(|c| c.component_role == "PRIMARY"),
    });
    let dimensions = OperationsDimensions {
        request_record_id: header.record_id,
        received_at: header.received_at,
        user: header.trusted_user_id.map(|id| OperationsFrozenIdentity {
            id,
            name: header.username_snapshot.clone(),
        }),
        api_key: Some(OperationsFrozenIdentity {
            id: header.api_key_id,
            name: header.key_name.clone(),
        }),
        logical_model: header.logical_model_id.map(|id| OperationsFrozenIdentity {
            id,
            name: header.logical_name.clone(),
        }),
        protocol: closed::<DownstreamProtocol>(&header.downstream_protocol)?,
        operation: closed::<RequestOperation>(&header.operation)?,
        status,
        response_mode: mode,
        source: match header.diagnostic_source.as_deref() {
            Some("ADMIN_DIAGNOSTIC") => OperationsTrafficSource::FormalDiagnostic,
            Some(_) => OperationsTrafficSource::Unknown,
            None if header.evidence_schema_version >= 14 => OperationsTrafficSource::Traffic,
            None => OperationsTrafficSource::Unknown,
        },
        failure_category: failure.map(|f| f.category),
    };
    let primary_finality = components
        .iter()
        .find(|c| c.component_role == "PRIMARY")
        .map(|c| match c.usage_finality.as_str() {
            "FINAL" => Ok(UsageFactFinality::Final),
            "NON_FINAL" => Ok(UsageFactFinality::NonFinal),
            _ => Err(integrity("invalid usage finality")),
        })
        .transpose()?;
    let execution = components
        .iter()
        .map(|c| {
            let quantities = quantities
                .iter()
                .filter(|q| q.component_ordinal == c.component_ordinal)
                .map(QuantityRow::quantity)
                .collect::<Result<Vec<_>, _>>()?;
            OperationsComponent::try_new(OperationsComponentInput {
                ordinal: u16::try_from(c.component_ordinal)
                    .map_err(|_| integrity("invalid component ordinal"))?,
                role: closed::<UsageComponentRole>(&c.component_role)?,
                model: Some(OperationsFrozenIdentity {
                    id: c.model_id,
                    name: Some(c.public_name.clone()),
                }),
                provider: Some(OperationsFrozenIdentity {
                    id: c.provider_id,
                    name: c.provider_name.clone(),
                }),
                channel_api: api,
                quantities,
                valuation: observation(
                    c,
                    usd.iter()
                        .find(|u| u.component_ordinal == c.component_ordinal),
                    &issues,
                    wallet_observation,
                    false,
                )?,
                cost: observation(
                    c,
                    usd.iter()
                        .find(|u| u.component_ordinal == c.component_ordinal),
                    &issues,
                    wallet_observation,
                    true,
                )?,
            })
            .map_err(integrity)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let request =
        OperationsRequest::try_new(dimensions, execution, wallet_observation).map_err(integrity)?;
    let (timing, invalid_timing) = timing(&header, dispatched, mode);
    let quality = OperationsQualityTotals::observe(
        &QualityRequestInput {
            status,
            operation: request.dimensions().operation,
            response_mode: mode,
            dispatched,
            timing,
            primary: request.primary(),
            primary_finality,
        },
        QualitySelection {
            status: Some(status),
        },
    )
    .map_err(integrity)?;
    Ok(OperationsProjectionSource {
        request,
        quality,
        failure,
        source_fingerprint: header.evidence_content_sha256,
        money_fingerprint: money_snapshot.fingerprint,
        invalid_timing,
        wallet_usd: money_snapshot.wallet_usd,
        usd_mask: money_snapshot.mask,
        money_inputs,
        wallet_applicable,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MoneySnapshotInputs {
    evidence_fingerprint: Vec<u8>,
    trusted_user_id: Option<i64>,
    api_key_id: i64,
    components: Vec<ComponentRow>,
    issues: Vec<IssueRow>,
    usd: Vec<UsdRow>,
    wallet_usd: Vec<UsdRow>,
    appends: Vec<AppendRow>,
    wallet_header: Option<WalletRow>,
    allocations: Vec<AllocationRow>,
}

struct MoneySnapshot {
    mask: u8,
    usd: Vec<UsdRow>,
    wallet: cyder_domain::statistics::self_statistics::SelfStatisticsWalletObservation,
    wallet_usd: OperationsMoneyTotals,
    fingerprint: Vec<u8>,
}

impl MoneySnapshotInputs {
    fn snapshot(
        &self,
        requested: Option<u8>,
        applicable: bool,
    ) -> Result<MoneySnapshot, PersistenceError> {
        let observed = self.appends.iter().try_fold(0_u8, |mask, append| {
            if append.fingerprint.len() != 32 {
                return Err(integrity("invalid USD append digest"));
            }
            match append.amount_kind.as_str() {
                "VALUATION" => Ok(mask | 1),
                "WALLET_DEBIT" => Ok(mask | 2),
                _ => Err(integrity("invalid USD append kind")),
            }
        })?;
        if (observed & 1 == 0 && !self.usd.is_empty())
            || (observed & 2 == 0 && !self.wallet_usd.is_empty())
        {
            return Err(integrity("USD component has no immutable parent fact"));
        }
        let mask = requested.unwrap_or(observed);
        if mask & !3 != 0 || mask & !observed != 0 {
            return Err(integrity("prior USD append is no longer retained"));
        }
        let usd = if mask & 1 != 0 {
            self.usd.clone()
        } else {
            vec![]
        };
        let wallet_usd = if mask & 2 != 0 {
            self.wallet_usd.clone()
        } else {
            vec![]
        };
        let appends = self
            .appends
            .iter()
            .filter(|a| {
                (a.amount_kind == "VALUATION" && mask & 1 != 0)
                    || (a.amount_kind == "WALLET_DEBIT" && mask & 2 != 0)
            })
            .cloned()
            .collect::<Vec<_>>();
        let wallet = wallet(
            self.wallet_header.as_ref(),
            &self.allocations,
            self.trusted_user_id,
            self.api_key_id,
        )?;
        let wallet_usd_totals =
            super::wallet_usd::project(wallet, &self.allocations, &wallet_usd, applicable)?;
        let mut fingerprint = Sha256::new();
        fingerprint.update(b"operations.money.snapshot.v1\0");
        fingerprint.update(&self.evidence_fingerprint);
        fingerprint.update(
            serde_json::to_vec(&(
                &self.components,
                &self.issues,
                &usd,
                &wallet_usd,
                &appends,
                &self.wallet_header,
                &self.allocations,
            ))
            .map_err(|_| integrity("money snapshot encoding"))?,
        );
        Ok(MoneySnapshot {
            mask,
            usd,
            wallet,
            wallet_usd: wallet_usd_totals,
            fingerprint: fingerprint.finalize().to_vec(),
        })
    }
}

impl OperationsProjectionSource {
    /// Reconstruct only the old monetary view from this transaction's retained
    /// inputs. Request identity, quantities and quality come from the same graph.
    pub(in crate::statistics) fn at_usd_mask(&self, mask: u8) -> Result<Self, PersistenceError> {
        let snapshot = self
            .money_inputs
            .snapshot(Some(mask), self.wallet_applicable)?;
        let components = self
            .request
            .components()
            .iter()
            .map(|component| {
                let mut input = component.identity().clone();
                let row = self
                    .money_inputs
                    .components
                    .iter()
                    .find(|r| r.component_ordinal == i64::from(input.ordinal))
                    .ok_or_else(|| integrity("missing frozen money component"))?;
                let usd = snapshot
                    .usd
                    .iter()
                    .find(|r| r.component_ordinal == row.component_ordinal);
                input.valuation =
                    observation(row, usd, &self.money_inputs.issues, snapshot.wallet, false)?;
                input.cost =
                    observation(row, usd, &self.money_inputs.issues, snapshot.wallet, true)?;
                OperationsComponent::try_new(input).map_err(integrity)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut value = self.clone();
        value.request = OperationsRequest::try_new(
            self.request.dimensions().clone(),
            components,
            snapshot.wallet,
        )
        .map_err(integrity)?;
        value.money_fingerprint = snapshot.fingerprint;
        value.wallet_usd = snapshot.wallet_usd;
        value.usd_mask = snapshot.mask;
        Ok(value)
    }
}

#[derive(QueryableByName)]
pub(super) struct MoneyStateRow {
    #[diesel(sql_type=Binary)]
    source_fingerprint: Vec<u8>,
    #[diesel(sql_type=Binary)]
    projection_fingerprint: Vec<u8>,
    #[diesel(sql_type=BigInt)]
    usd_mask: i64,
}

pub(in crate::statistics) async fn refresh_money<C>(
    conn: &mut C,
    prepared: &mut super::PreparedOperationsSource,
    now: i64,
) -> Result<(), PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Text>
        + HasSqlType<Binary>,
    i64: ToSql<BigInt, C::Backend>,
    HeaderRow: FromSqlRow<Untyped, C::Backend>,
    ComponentRow: FromSqlRow<Untyped, C::Backend>,
    QuantityRow: FromSqlRow<Untyped, C::Backend>,
    UsdRow: FromSqlRow<Untyped, C::Backend>,
    AppendRow: FromSqlRow<Untyped, C::Backend>,
    IssueRow: FromSqlRow<Untyped, C::Backend>,
    WalletRow: FromSqlRow<Untyped, C::Backend>,
    AllocationRow: FromSqlRow<Untyped, C::Backend>,
    String: ToSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend>,
    Option<String>: ToSql<Nullable<Text>, C::Backend>,
    MoneyStateRow: FromSqlRow<Untyped, C::Backend>,
{
    use diesel::OptionalExtension;
    let id = prepared.source.request.dimensions().request_record_id;
    let source_fingerprint = prepared.source.source_fingerprint.clone();
    let money_fingerprint = prepared.source.money_fingerprint.clone();
    let usd_mask = prepared.source.usd_mask;
    crate::statistics::ingest_batch::check_budget()?;
    let prior=diesel::sql_query("SELECT source_fingerprint,projection_fingerprint,usd_mask FROM statistics_operations_money_state WHERE request_record_id=$1")
        .bind::<BigInt,_>(id).get_result::<MoneyStateRow>(conn).await.optional().map_err(PersistenceError::from)?;
    if let Some(prior) = prior {
        if prior.source_fingerprint != source_fingerprint {
            return Err(integrity("money source identity changed"));
        }
        if prior.projection_fingerprint == money_fingerprint {
            return Ok(());
        }
        let mask = u8::try_from(prior.usd_mask).map_err(|_| integrity("stored USD mask"))?;
        let mut previous = prepared.at_usd_mask(mask)?;
        if previous.source.money_fingerprint != prior.projection_fingerprint {
            return Err(integrity("immutable money source changed"));
        }
        super::writer::write_money(conn, &mut previous, now, true).await?;
    }
    super::writer::write_money(conn, prepared, now, false).await?;
    crate::statistics::ingest_batch::check_budget()?;
    diesel::sql_query("INSERT INTO statistics_operations_money_state(request_record_id,source_fingerprint,projection_fingerprint,usd_mask,updated_at) VALUES($1,$2,$3,$4,$5) ON CONFLICT(request_record_id) DO UPDATE SET projection_fingerprint=EXCLUDED.projection_fingerprint,usd_mask=EXCLUDED.usd_mask,updated_at=EXCLUDED.updated_at")
        .bind::<BigInt,_>(id).bind::<Binary,_>(source_fingerprint).bind::<Binary,_>(money_fingerprint)
        .bind::<BigInt,_>(i64::from(usd_mask)).bind::<BigInt,_>(now).execute(conn).await.map_err(PersistenceError::from)?;
    Ok(())
}
