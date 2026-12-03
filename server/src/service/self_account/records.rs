//! Historical self request reads. Authorization is the persisted User
//! attribution, so revoking a Key or changing today's Catalog cannot erase a
//! User's retained evidence.

use chrono::Utc;
use cyder_database::{
    error::PersistenceError,
    query::{RequestCursor, RequestFilters, RequestQueryRepository, RequestSummary},
};
use cyder_domain::credit::format_picos_decimal;
use serde::Serialize;

use super::safe_error::{SelfRecordError, record_error as public_error};
use super::{SelfAccountError, SelfAccountService, SelfSubject};
mod wallet_pricing;
use wallet_pricing::SelfBilling;

#[derive(Clone, Debug)]
pub(crate) struct SelfRecordFilters {
    pub api_key_id: Option<i64>,
    pub model_id: Option<i64>,
    pub logical_model_id: Option<i64>,
    pub status: Option<String>,
    pub request_source: Option<String>,
    pub operation: Option<String>,
    pub downstream_protocol: Option<String>,
    pub received_at_from: Option<i64>,
    pub received_at_to: Option<i64>,
    pub cursor: Option<String>,
    pub limit: i64,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfRecordPage {
    pub items: Vec<SelfRecordSummary>,
    pub total: i64,
    pub next_cursor: Option<String>,
    pub snapshot_at: i64,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfRecordSummary {
    pub request_id: String,
    pub received_at: i64,
    pub key_name: String,
    pub key_mask: String,
    pub requested_model_name: Option<String>,
    pub provider_name: Option<String>,
    pub model_id: Option<String>,
    pub physical_model_name: Option<String>,
    pub logical_model_id: Option<String>,
    pub logical_model_name: Option<String>,
    pub operation: String,
    pub downstream_protocol: String,
    pub request_source: String,
    pub status: String,
    pub error: Option<SelfRecordError>,
    pub total_duration_ms: i64,
    pub first_token_after_ms: Option<i64>,
    pub upstream_request_sent_after_ms: Option<i64>,
    pub actual_response_mode: String,
    pub usage: SelfRecordUsage,
    pub consumption: SelfRecordConsumption,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfRecordUsage {
    pub status: Option<String>,
    pub known_token_lower_bound: Option<String>,
    pub primary_output_tokens: Option<String>,
    pub known_input_tokens: Option<String>,
    pub known_cache_read_input_tokens: Option<String>,
    pub known_output_tokens: Option<String>,
    pub known_input_images: Option<String>,
    pub known_output_images: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfRecordConsumption {
    pub state: &'static str,
    pub settlement_status: Option<String>,
    pub currency: Option<String>,
    pub amount: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfRecordDetail {
    pub summary: SelfRecordSummary,
    pub billing: SelfBilling,
    pub sensitive_content: Option<cyder_domain::sensitive_content::SensitiveContentSummary>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfRecordOptions {
    pub current_items: Vec<SelfRecordOption>,
    pub items: Vec<SelfRecordOption>,
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfRecordOption {
    pub kind: String,
    pub id: String,
    pub name: String,
    pub provider_id: Option<String>,
    pub provider_name: Option<String>,
}

impl SelfAccountService {
    pub(crate) async fn list_records(
        &self,
        subject: &SelfSubject,
        filters: SelfRecordFilters,
    ) -> Result<SelfRecordPage, SelfAccountError> {
        if !(1..=100).contains(&filters.limit) {
            return Err(SelfAccountError::Invalid);
        }
        let (snapshot_at, after) = match filters.cursor.as_deref() {
            Some(cursor) => parse_cursor(cursor)?,
            None => (Utc::now().timestamp_millis(), None),
        };
        let page = RequestQueryRepository::list_cursor(
            &self.database,
            RequestFilters {
                personal_owner: Some(subject.user_id()),
                api_key_id: filters.api_key_id,
                request_id: None,
                model_id: filters.model_id,
                logical_model_id: filters.logical_model_id,
                status: filters.status,
                request_source: filters.request_source,
                operation: filters.operation,
                downstream_protocol: filters.downstream_protocol,
                received_at_from: filters.received_at_from,
                received_at_to: filters.received_at_to,
                ..Default::default()
            },
            snapshot_at,
            after,
            None,
            filters.limit,
        )
        .await
        .map_err(read_error)?;
        Ok(SelfRecordPage {
            items: page
                .items
                .into_iter()
                .map(project_summary)
                .collect::<Result<_, _>>()?,
            total: page.total,
            next_cursor: page
                .next
                .map(|next| format!("{}:{}:{}", snapshot_at, next.received_at, next.record_id)),
            snapshot_at,
        })
    }

    pub(crate) async fn record_options(
        &self,
        subject: &SelfSubject,
        search: String,
        limit: i64,
        offset: i64,
    ) -> Result<SelfRecordOptions, SelfAccountError> {
        if !(1..=100).contains(&limit) || offset < 0 || search.len() > 100 {
            return Err(SelfAccountError::Invalid);
        }
        let current_items = self.current_record_model_options(subject, &search).await?;
        let options = RequestQueryRepository::user_filter_options(
            &self.database,
            subject.user_id(),
            search,
            limit,
            offset,
        )
        .await
        .map_err(read_error)?;
        Ok(SelfRecordOptions {
            current_items,
            items: options
                .items
                .into_iter()
                .map(|item| SelfRecordOption {
                    kind: item.kind,
                    id: item.id.to_string(),
                    name: item.name,
                    provider_id: item.provider_id.map(|id| id.to_string()),
                    provider_name: item.provider_name,
                })
                .collect(),
            total: options.total,
            limit: options.limit,
            offset: options.offset,
        })
    }

    pub(crate) async fn record_detail(
        &self,
        subject: &SelfSubject,
        request_id: String,
    ) -> Result<SelfRecordDetail, SelfAccountError> {
        let request = RequestQueryRepository::get_user_detail(
            &self.database,
            subject.user_id(),
            request_id.clone(),
        )
        .await
        .map_err(read_error)?
        .ok_or(SelfAccountError::NotFound)?;
        let billing = wallet_pricing::project(&request)?;
        // The User-bound native detail proves ownership before the M08 lookup.
        let sensitive_content = crate::service::request_evidence::sensitive_content::load_summary(
            &self.database,
            request_id,
        )
        .await
        .map_err(read_error)?;
        Ok(SelfRecordDetail {
            summary: project_summary(request.summary)?,
            billing,
            sensitive_content,
        })
    }
}

fn read_error(error: PersistenceError) -> SelfAccountError {
    match error {
        PersistenceError::ParamInvalid(_) => SelfAccountError::Invalid,
        _ => SelfAccountError::Unavailable,
    }
}

fn parse_cursor(value: &str) -> Result<(i64, Option<RequestCursor>), SelfAccountError> {
    let parts = value.split(':').collect::<Vec<_>>();
    let [snapshot, received, record] = parts.as_slice() else {
        return Err(SelfAccountError::Invalid);
    };
    let snapshot = snapshot
        .parse::<i64>()
        .map_err(|_| SelfAccountError::Invalid)?;
    let received = received
        .parse::<i64>()
        .map_err(|_| SelfAccountError::Invalid)?;
    let record = record
        .parse::<i64>()
        .map_err(|_| SelfAccountError::Invalid)?;
    if snapshot < 0 || received < 0 || received > snapshot || record <= 0 {
        return Err(SelfAccountError::Invalid);
    }
    Ok((
        snapshot,
        Some(RequestCursor {
            received_at: received,
            record_id: record,
        }),
    ))
}

fn project_summary(raw: RequestSummary) -> Result<SelfRecordSummary, SelfAccountError> {
    let error = public_error(&raw.record.status, raw.record.error_code.as_deref());
    let consumption = public_consumption(
        match raw.totals.wallet_settlement_status {
            cyder_domain::request_evidence::facts::WalletSettlementStatus::NotRequired => {
                "NOT_REQUIRED"
            }
            cyder_domain::request_evidence::facts::WalletSettlementStatus::Settled => "SETTLED",
            cyder_domain::request_evidence::facts::WalletSettlementStatus::PartiallySettled => {
                "PARTIALLY_SETTLED"
            }
            cyder_domain::request_evidence::facts::WalletSettlementStatus::Unsettled => "UNSETTLED",
        },
        raw.totals.wallet_amount_picos.get(),
        raw.data.wallet_currency_code.clone(),
    );
    Ok(SelfRecordSummary {
        request_id: raw.record.request_id,
        received_at: raw.record.received_at,
        key_name: raw
            .display
            .api_key_name
            .ok_or(SelfAccountError::Unavailable)?,
        key_mask: raw
            .display
            .api_key_mask
            .ok_or(SelfAccountError::Unavailable)?,
        requested_model_name: raw.record.requested_model_name,
        provider_name: raw.display.provider_name,
        model_id: raw.record.model_id.map(|id| id.to_string()),
        physical_model_name: raw.display.physical_model_name,
        logical_model_id: raw.record.logical_model_id.map(|id| id.to_string()),
        logical_model_name: raw.display.logical_model_name,
        operation: raw.record.operation,
        downstream_protocol: raw.record.downstream_protocol,
        request_source: raw.record.request_source,
        status: raw.record.status,
        error,
        total_duration_ms: raw.record.total_duration_ms,
        first_token_after_ms: raw.data.first_token_after_ms,
        upstream_request_sent_after_ms: raw.record.upstream_request_sent_after_ms,
        actual_response_mode: raw.record.actual_response_mode,
        usage: SelfRecordUsage {
            status: raw.totals.usage.status.map(|s| {
                match s {
                    cyder_domain::request_evidence::facts::UsageStatus::FinalComplete => {
                        "FINAL_COMPLETE"
                    }
                    cyder_domain::request_evidence::facts::UsageStatus::FinalPartial => {
                        "FINAL_PARTIAL"
                    }
                    cyder_domain::request_evidence::facts::UsageStatus::NonFinal => "NON_FINAL",
                }
                .to_owned()
            }),
            known_token_lower_bound: raw.totals.usage.known_token_lower_bound,
            primary_output_tokens: raw
                .totals
                .usage
                .primary_output_tokens
                .map(|n| n.get().to_string()),
            known_input_tokens: raw.totals.usage.known_input_tokens,
            known_cache_read_input_tokens: raw.totals.usage.known_cache_read_input_tokens,
            known_output_tokens: raw.totals.usage.known_output_tokens,
            known_input_images: raw.totals.usage.known_input_images,
            known_output_images: raw.totals.usage.known_output_images,
        },
        consumption,
    })
}

fn public_consumption(
    status: &str,
    amount: i64,
    currency: Option<String>,
) -> SelfRecordConsumption {
    SelfRecordConsumption {
        state: if amount > 0 {
            "DEBITED"
        } else {
            match status {
                "NOT_REQUIRED" => "NOT_CHARGED",
                "SETTLED" => "ZERO",
                _ => "UNSETTLED",
            }
        },
        settlement_status: Some(status.to_owned()),
        currency,
        // Actual debit is known even when the calculated price is incomplete.
        amount: Some(format_picos_decimal(amount)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cursor_rejects_invalid_and_cross_boundary_values() {
        for value in ["", "a:b:c", "1:2:3", "1:1:0", "1:1:1:1", "-1:0:1"] {
            assert!(parse_cursor(value).is_err(), "{value}");
        }
        assert_eq!(parse_cursor("10:9:8").unwrap().1.unwrap().record_id, 8);
    }
    #[test]
    fn error_descriptions_are_closed_and_never_repeat_provider_text() {
        assert_eq!(
            public_error("ERROR", Some("upstream_response_error"))
                .unwrap()
                .category,
            super::super::safe_error::SelfErrorCategory::Upstream
        );
        assert_eq!(
            public_error("ERROR", Some("SECRET_UPSTREAM_TEXT"))
                .unwrap()
                .category,
            super::super::safe_error::SelfErrorCategory::Gateway
        );
        assert!(public_error("SUCCESS", Some("server_error")).is_none());
    }
    #[test]
    fn wallet_states_distinguish_actual_debit_zero_noncharge_and_unsettled_price() {
        let debit = public_consumption("SETTLED", 1500, Some("CNY".into()));
        assert_eq!(debit.state, "DEBITED");
        assert_eq!(debit.amount.as_deref(), Some("0.0000000015"));
        let zero = public_consumption("SETTLED", 0, Some("CNY".into()));
        assert_eq!(zero.state, "ZERO");
        assert_eq!(zero.amount.as_deref(), Some("0"));
        let noncharge = public_consumption("NOT_REQUIRED", 0, None);
        assert_eq!(noncharge.state, "NOT_CHARGED");
        assert_eq!(noncharge.amount.as_deref(), Some("0"));
        for status in ["UNSETTLED", "PARTIALLY_SETTLED"] {
            let unknown = public_consumption(status, 0, Some("CNY".into()));
            assert_eq!(unknown.state, "UNSETTLED");
            assert_eq!(unknown.amount.as_deref(), Some("0"));
            assert_eq!(unknown.settlement_status.as_deref(), Some(status));
        }
        assert_eq!(
            public_consumption("PARTIALLY_SETTLED", 1, Some("CNY".into())).state,
            "DEBITED"
        );
    }
}
