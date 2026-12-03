//! Narrow ordinary request facts. This module never selects or measures a saved JSON body.
use super::{PersistenceError, integrity, source::query};
use crate::{
    query::{RequestDataSummary, RequestToolSummary, rows::RequestIntegrity, tools},
    runtime::{DatabaseRuntime, query_read::QueryReadScope},
};
use cyder_domain::{cost::rating::request::aggregate_wallet_status, request_evidence::facts::*};
use diesel::{
    QueryableByName,
    backend::DieselReserveSpecialization,
    deserialize::FromSqlRow,
    serialize::ToSql,
    sql_types::{BigInt, Bool, HasSqlType, Nullable, Text, Untyped},
};
use diesel_async::AsyncConnection;
use serde::de::DeserializeOwned;
use std::collections::{BTreeMap, BTreeSet};
#[cfg(test)]
mod tests;

#[derive(Clone, Debug, QueryableByName)]
pub(in crate::statistics) struct RootFactRow {
    #[diesel(sql_type=BigInt)]
    pub record_id: i64,
    #[diesel(sql_type=BigInt)]
    pub user_id: i64,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub api_key_id: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub logical_model_id: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub model_id: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub provider_id: Option<i64>,
    #[diesel(sql_type=Nullable<Text>)]
    pub api_id: Option<String>,
    #[diesel(sql_type=Text)]
    pub operation: String,
    #[diesel(sql_type=Text)]
    pub downstream_protocol: String,
    #[diesel(sql_type=Text)]
    pub status: String,
    #[diesel(sql_type=Nullable<Text>)]
    pub error_code: Option<String>,
    #[diesel(sql_type=Text)]
    pub upstream_outcome: String,
    #[diesel(sql_type=Text)]
    pub actual_response_mode: String,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub upstream_http_status: Option<i64>,
    #[diesel(sql_type=BigInt)]
    pub received_at: i64,
    #[diesel(sql_type=BigInt)]
    pub total_duration_ms: i64,
    #[diesel(sql_type=Text)]
    pub request_source: String,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub upstream_request_sent_after_ms: Option<i64>,
}

#[derive(Clone, Debug, QueryableByName)]
pub(in crate::statistics) struct Display {
    #[diesel(sql_type=Text)]
    pub user_name: String,
    #[diesel(sql_type=Nullable<Text>)]
    pub api_key_name: Option<String>,
    #[diesel(sql_type=Nullable<Text>)]
    pub provider_name: Option<String>,
    #[diesel(sql_type=Nullable<Text>)]
    pub physical_model_name: Option<String>,
    #[diesel(sql_type=Nullable<Text>)]
    pub logical_model_name: Option<String>,
}
#[derive(Clone, Debug, QueryableByName)]
pub(in crate::statistics) struct ParentFacts {
    #[diesel(embed)]
    pub record: RootFactRow,
    #[diesel(embed)]
    pub data: RequestDataSummary,
    #[diesel(embed)]
    pub display: Display,
    #[diesel(embed)]
    pub integrity: RequestIntegrity,
    #[diesel(sql_type=Bool)]
    history_complete: bool,
}
pub(super) fn closed<T: DeserializeOwned>(value: &str) -> Result<T, PersistenceError> {
    serde_json::from_value(serde_json::Value::String(value.to_owned()))
        .map_err(|_| integrity("invalid closed native statistics column"))
}
impl ParentFacts {
    pub fn validate(&self) -> Result<(), PersistenceError> {
        if self.record.model_id.is_some() && self.record.provider_id.is_none() {
            return Err(integrity("primary model lacks its saved Provider"));
        }
        if !self.history_complete {
            return Err(integrity("saved identity association"));
        }
        self.data.usage()?;
        self.data.money()?;
        for status in [
            &self.data.primary_pricing_status,
            &self.data.primary_cost_status,
        ] {
            closed::<PricingStatus>(status)?;
        }
        closed::<WalletSettlementStatus>(&self.data.primary_wallet_settlement_status)?;
        for status in [
            &self.data.request_transform_status,
            &self.data.response_transform_status,
        ] {
            closed::<TransformStatus>(status)?;
        }
        closed::<RequestSource>(&self.record.request_source)?;
        Ok(())
    }
    pub fn verify_wallet(
        &self,
        amount: i64,
        required: bool,
        statuses: [bool; 4],
    ) -> Result<WalletSettlementStatus, PersistenceError> {
        if self.record.api_key_id.is_none()
            && (required
                || statuses[1..].contains(&true)
                || self.data.wallet_currency_code.is_some())
        {
            return Err(integrity(
                "system diagnostic has saved wallet participation",
            ));
        }
        if amount < 0
            || amount == 0 && self.integrity.debit_amount_picos.is_some()
            || amount > 0
                && (self.integrity.debit_amount_picos != Some(-amount)
                    || self.integrity.debit_user_id != Some(self.record.user_id)
                    || self.data.wallet_currency_code.is_none())
            || (amount > 0 || required)
                && self.data.wallet_currency_code.is_some()
                && self.data.wallet_currency_code != self.integrity.account_currency
        {
            return Err(integrity(
                "native owner wallet sum disagrees with posted User ledger",
            ));
        }
        Ok(aggregate_wallet_status(
            [
                WalletSettlementStatus::NotRequired,
                WalletSettlementStatus::Settled,
                WalletSettlementStatus::PartiallySettled,
                WalletSettlementStatus::Unsettled,
            ]
            .into_iter()
            .enumerate()
            .filter(|(i, _)| statuses[*i])
            .map(|(_, s)| s),
        ))
    }
}
pub(super) const JOINS: &str = "FROM request_record r JOIN request_record_data d ON d.request_record_id=r.record_id LEFT JOIN users u ON u.id=r.user_id LEFT JOIN api_key k ON k.id=r.api_key_id AND k.user_id=r.user_id LEFT JOIN api_key_credential kc ON kc.id=r.api_key_credential_id AND kc.api_key_id=r.api_key_id LEFT JOIN provider p ON p.id=r.provider_id LEFT JOIN provider_version pv ON pv.id=r.provider_version_id AND pv.provider_id=r.provider_id LEFT JOIN provider_credential pc ON pc.id=r.provider_credential_id AND pc.provider_id=r.provider_id LEFT JOIN model_version mv ON mv.id=r.model_version_id AND mv.model_id=r.model_id AND mv.provider_id=r.provider_id LEFT JOIN model m ON m.id=r.model_id LEFT JOIN logical_model_version lv ON lv.id=r.logical_model_version_id AND lv.logical_model_id=r.logical_model_id LEFT JOIN logical_model l ON l.id=r.logical_model_id LEFT JOIN credit_transaction ct ON ct.request_record_id=r.record_id AND ct.kind='COST_DEBIT' LEFT JOIN credit_account ca ON ca.user_id=r.user_id AND r.api_key_id IS NOT NULL";
const ROOT_COLUMNS: &str = "r.record_id,r.user_id,r.api_key_id,r.logical_model_id,r.model_id,r.provider_id,r.api_id,r.operation,r.downstream_protocol,r.status,r.error_code,r.upstream_outcome,r.actual_response_mode,r.upstream_http_status,r.received_at,r.total_duration_ms,r.request_source,r.upstream_request_sent_after_ms";
const PROOF_COLUMNS: &str = "ct.amount_picos AS debit_amount_picos,ct.user_id AS debit_user_id,ca.currency_code AS account_currency,((r.model_version_id IS NULL OR mv.public_name IS NOT NULL) AND (r.logical_model_version_id IS NULL OR lv.public_name IS NOT NULL) AND (r.provider_version_id IS NULL OR pv.channel_type IS NOT NULL) AND (r.provider_credential_id IS NULL OR pc.key_mask IS NOT NULL) AND (kc.key_mask IS NOT NULL OR (r.request_source='ADMIN_DIAGNOSTIC' AND r.api_key_id IS NULL AND r.api_key_credential_id IS NULL))) AS history_complete";
pub(super) async fn load_parents<C>(
    conn: &mut C,
    database: &DatabaseRuntime,
    ids: &[i64],
    personal: bool,
) -> Result<Vec<ParentFacts>, PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    String: ToSql<Text, C::Backend>,
    ParentFacts: FromSqlRow<Untyped, C::Backend>,
{
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    if ids.len() > 512
        || ids.iter().any(|id| *id <= 0)
        || ids.iter().collect::<BTreeSet<_>>().len() != ids.len()
    {
        return Err(integrity("invalid parent statistics batch"));
    }
    let data = crate::query::rows::DATA_FIELDS
        .iter()
        .map(|field| format!("d.{field}"))
        .collect::<Vec<_>>()
        .join(",");
    let model = if personal {
        "mv.public_name"
    } else {
        "m.current_public_name"
    };
    let logical = if personal {
        "lv.public_name"
    } else {
        "l.current_public_name"
    };
    let sql = format!(
        "SELECT {ROOT_COLUMNS},{data},u.nickname AS user_name,k.name AS api_key_name,p.name AS provider_name,{model} AS physical_model_name,{logical} AS logical_model_name,{PROOF_COLUMNS} {JOINS} WHERE r.record_id IN ({})",
        query::list(ids)
    );
    QueryReadScope::check_current(database)?;
    let rows = query::load::<C, ParentFacts>(conn, sql, ids, ids.len() + 1).await?;
    let mut indexed = BTreeMap::new();
    for row in rows {
        row.validate()?;
        if indexed.insert(row.record.record_id, row).is_some() {
            return Err(integrity("parent statistics query multiplied a request"));
        }
    }
    if indexed.len() != ids.len() {
        return Err(integrity("missing parent statistics row"));
    }
    ids.iter()
        .map(|id| {
            indexed
                .remove(id)
                .ok_or_else(|| integrity("missing parent statistics identity"))
        })
        .collect()
}
pub(super) async fn scan_tools<C, F>(
    conn: &mut C,
    database: &DatabaseRuntime,
    parents: &[i64],
    personal: bool,
    postgres: bool,
    visit: F,
) -> Result<(), PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    String: ToSql<Text, C::Backend>,
    RequestToolSummary: FromSqlRow<Untyped, C::Backend>,
    F: FnMut(RequestToolSummary) -> Result<(), PersistenceError> + Send,
{
    let columns = if personal {
        crate::query::rows::TOOL_COLUMNS.to_owned()
    } else {
        crate::query::rows::TOOL_COLUMNS.replace(
            "mv.public_name AS model_name",
            "(SELECT current_public_name FROM model WHERE id=mv.model_id) AS model_name",
        )
    };
    let columns = columns
        .replace(
            "t.upstream_reported_model",
            "CAST(NULL AS TEXT) AS upstream_reported_model",
        )
        .replace(
            "mv.upstream_model_name AS upstream_model_name",
            "CAST(NULL AS TEXT) AS upstream_model_name",
        );
    tools::scan::<C, RequestToolSummary, _>(conn, database, parents, &columns, postgres, visit)
        .await
}
