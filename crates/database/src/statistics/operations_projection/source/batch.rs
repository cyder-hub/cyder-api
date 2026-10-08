//! Bounded bulk loading for partial-minute edges. Every child query has an
//! explicit set of at most 500 already time/identity-filtered request IDs.
//! Single-request writers and edge readers share the exact same assembler.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

macro_rules! child {
    ($name:ident,$value:ty) => {
        #[derive(QueryableByName)]
        pub(in crate::statistics) struct $name {
            #[diesel(sql_type=BigInt)]
            request_record_id: i64,
            #[diesel(embed)]
            value: $value,
        }
    };
}
child!(BatchComponent, ComponentRow);
child!(BatchQuantity, QuantityRow);
child!(BatchIssue, IssueRow);
child!(BatchUsd, UsdRow);
child!(BatchAppend, AppendRow);
child!(BatchWallet, WalletRow);
child!(BatchAllocation, AllocationRow);

pub(in crate::statistics) async fn load_batch<C>(
    conn: &mut C,
    ids: &[i64],
) -> Result<Vec<OperationsProjectionSource>, PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Text>
        + HasSqlType<Binary>,
    HeaderRow: FromSqlRow<Untyped, C::Backend>,
    BatchComponent: FromSqlRow<Untyped, C::Backend>,
    BatchQuantity: FromSqlRow<Untyped, C::Backend>,
    BatchIssue: FromSqlRow<Untyped, C::Backend>,
    BatchUsd: FromSqlRow<Untyped, C::Backend>,
    BatchAppend: FromSqlRow<Untyped, C::Backend>,
    BatchWallet: FromSqlRow<Untyped, C::Backend>,
    BatchAllocation: FromSqlRow<Untyped, C::Backend>,
{
    if ids.is_empty() {
        return Ok(vec![]);
    }
    if ids.len() > 500
        || ids.iter().any(|id| *id <= 0)
        || ids.iter().copied().collect::<BTreeSet<_>>().len() != ids.len()
    {
        return Err(PersistenceError::ParamInvalid(Some(
            "invalid operations edge batch".into(),
        )));
    }
    // IDs originate from a bounded source query; validated numeric literals
    // avoid multiplying bind slots across nine independent child statements.
    let list = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
    let headers=diesel::sql_query(format!("SELECT r.record_id,r.received_at,r.evidence_schema_version,r.evidence_content_sha256,u.id AS trusted_user_id,r.username_snapshot,r.api_key_id,k.name AS key_name,r.logical_model_id,COALESCE(lv.public_name,rd.base_requested_model_name,r.requested_model_name) AS logical_name,r.downstream_protocol,r.operation,r.status,rd.actual_response_mode,rd.upstream_outcome,rd.upstream_http_status,r.error_code,cs.api_id,dc.source AS diagnostic_source,r.total_duration_ms,r.upstream_request_sent_after_ms,r.first_response_body_after_ms,r.first_token_after_ms FROM request_record r LEFT JOIN api_key a ON a.id=r.api_key_id LEFT JOIN users u ON u.id=r.user_id AND a.user_id=r.user_id LEFT JOIN api_key_version k ON k.id=r.api_key_version_id AND k.api_key_id=r.api_key_id LEFT JOIN logical_model_version lv ON lv.id=r.logical_model_version_id AND lv.logical_model_id=r.logical_model_id LEFT JOIN request_record_detail rd ON rd.request_record_id=r.record_id LEFT JOIN request_channel_api_snapshot cs ON cs.request_record_id=r.record_id LEFT JOIN request_diagnostic_context dc ON dc.request_record_id=r.record_id WHERE r.record_id IN ({list}) ORDER BY r.received_at,r.record_id LIMIT {}",ids.len()+1)).load::<HeaderRow>(conn).await.map_err(PersistenceError::from)?;
    if headers.len() != ids.len()
        || headers.iter().map(|h| h.record_id).collect::<BTreeSet<_>>()
            != ids.iter().copied().collect()
    {
        return Err(integrity("missing or duplicate edge header"));
    }
    let mut graphs = BTreeMap::new();
    for header in headers {
        graphs.insert(
            header.record_id,
            SourceGraph {
                header,
                components: vec![],
                quantities: vec![],
                issues: vec![],
                usd: vec![],
                wallet_usd: vec![],
                appends: vec![],
                wallets: vec![],
                allocations: vec![],
            },
        );
    }
    macro_rules! load {
        ($row:ty,$field:ident,$sql:expr,$bound:expr) => {{
            let limit = ids.len() * $bound;
            let sql = format!("{} LIMIT {}", $sql, limit + 1);
            let rows = diesel::sql_query(sql)
                .load::<$row>(conn)
                .await
                .map_err(PersistenceError::from)?;
            if rows.len() > limit {
                return Err(integrity("edge child batch exceeds bounded contract"));
            }
            for row in rows {
                graphs
                    .get_mut(&row.request_record_id)
                    .ok_or_else(|| integrity("unselected edge child"))?
                    .$field
                    .push(row.value);
            }
        }};
    }
    load!(
        BatchComponent,
        components,
        format!(
            "SELECT e.request_record_id,e.component_ordinal,e.component_role,e.model_id,e.public_name,e.provider_id,pv.name AS provider_name,e.usage_finality,COALESCE(c.billing_mode,bpv.billing_mode) AS billing_mode,c.status AS cost_status,c.currency_code,c.adjusted_subtotal_picos AS amount_picos FROM request_execution_component e LEFT JOIN provider_version pv ON pv.id=e.provider_version_id AND pv.provider_id=e.provider_id LEFT JOIN model_billing_profile_version bpv ON bpv.id=e.billing_profile_version_id AND bpv.profile_id=e.billing_profile_id LEFT JOIN cost_component c ON c.request_record_id=e.request_record_id AND c.component_ordinal=e.component_ordinal WHERE e.request_record_id IN ({list}) ORDER BY e.request_record_id,e.component_ordinal"
        ),
        MAX_USAGE_COMPONENTS
    );
    load!(
        BatchQuantity,
        quantities,
        format!(
            "SELECT request_record_id,component_ordinal,measure,direction,modality,cache_kind,purpose,observation_scope,accounting_role,availability,quantity,source,unknown_reason FROM request_usage_quantity WHERE request_record_id IN ({list}) ORDER BY request_record_id,component_ordinal,quantity_ordinal"
        ),
        MAX_USAGE_COMPONENTS * MAX_QUANTITIES_PER_COMPONENT
    );
    load!(
        BatchIssue,
        issues,
        format!(
            "SELECT request_record_id,component_ordinal,code FROM cost_issue WHERE request_record_id IN ({list}) ORDER BY request_record_id,component_ordinal,issue_ordinal"
        ),
        MAX_COST_ISSUES_V4
    );
    load!(
        BatchUsd,
        usd,
        format!(
            "SELECT request_record_id,amount_kind,component_ordinal,source_currency_code,source_amount_picos,usd_amount_picos FROM cost_usd_component WHERE request_record_id IN ({list}) AND amount_kind='VALUATION' ORDER BY request_record_id,component_ordinal"
        ),
        MAX_USAGE_COMPONENTS
    );
    load!(
        BatchUsd,
        wallet_usd,
        format!(
            "SELECT request_record_id,amount_kind,component_ordinal,source_currency_code,source_amount_picos,usd_amount_picos FROM cost_usd_component WHERE request_record_id IN ({list}) AND amount_kind='WALLET_DEBIT' ORDER BY request_record_id,component_ordinal"
        ),
        MAX_USAGE_COMPONENTS
    );
    load!(
        BatchAppend,
        appends,
        format!(
            "SELECT request_record_id,amount_kind,canonical_sha256 AS fingerprint FROM cost_usd_fact WHERE request_record_id IN ({list}) ORDER BY request_record_id,amount_kind"
        ),
        2
    );
    load!(
        BatchWallet,
        wallets,
        format!(
            "SELECT s.request_record_id,s.status,s.api_key_id,s.credit_account_id AS account_id,a.user_id AS account_user_id,a.currency_code AS account_currency,s.account_currency_code AS currency,s.converted_amount_picos AS amount,t.credit_account_id AS debit_account_id,da.currency_code AS debit_currency,t.amount_picos AS debit_amount FROM credit_settlement s LEFT JOIN credit_account a ON a.id=s.credit_account_id LEFT JOIN credit_transaction t ON t.request_record_id=s.request_record_id AND t.kind='COST_DEBIT' LEFT JOIN credit_account da ON da.id=t.credit_account_id WHERE s.request_record_id IN ({list}) ORDER BY s.request_record_id"
        ),
        1
    );
    load!(
        BatchAllocation,
        allocations,
        format!(
            "SELECT request_record_id,component_ordinal,account_currency_code AS currency,converted_amount_picos AS amount FROM credit_settlement_component WHERE request_record_id IN ({list}) ORDER BY request_record_id,component_ordinal"
        ),
        MAX_USAGE_COMPONENTS
    );
    ids.iter()
        .map(|id| {
            assemble(
                graphs
                    .remove(id)
                    .ok_or_else(|| integrity("missing assembled edge"))?,
                None,
            )
        })
        .collect()
}
