//! Historical self request reads. Authorization is the persisted User
//! attribution, so revoking a Key or changing today's Catalog cannot erase a
//! User's retained evidence.

use std::collections::HashMap;

use chrono::Utc;
use cyder_database::{
    error::PersistenceError,
    query_v2::{
        QueryV2Repository, UserRequestFiltersV1, UserRequestRawV1, UserRequestReadCursorV1,
    },
};
use cyder_domain::credit::format_picos_decimal;
use serde::Serialize;

use super::{SelfAccountError, SelfAccountService, SelfSubject};

#[derive(Clone, Debug)]
pub(crate) struct SelfRecordFilters {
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
    pub requested_model_name: String,
    pub model_id: Option<i64>,
    pub physical_model_name: Option<String>,
    pub logical_model_id: Option<i64>,
    pub logical_model_name: Option<String>,
    pub operation: String,
    pub downstream_protocol: String,
    pub request_source: String,
    pub status: String,
    pub error: Option<SelfRecordError>,
    pub total_duration_ms: i64,
    pub first_token_after_ms: Option<i64>,
    pub usage: SelfRecordUsage,
    pub consumption: SelfRecordConsumption,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfRecordError {
    pub category: &'static str,
    pub description: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfRecordUsage {
    pub completeness: Option<String>,
    pub known_input_tokens: Option<i64>,
    pub known_cache_read_input_tokens: Option<i64>,
    pub known_output_tokens: Option<i64>,
    pub known_input_images: Option<i64>,
    pub known_output_images: Option<i64>,
    pub unknown_quantity_count: Option<i64>,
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
    pub usage_quantities: Vec<SelfUsageQuantity>,
    pub valuation_lines: Vec<SelfValuationLine>,
    pub sensitive_content: Option<cyder_domain::sensitive_content::SensitiveContentSummaryV1>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfUsageQuantity {
    pub component_ordinal: i64,
    pub measure: String,
    pub direction: String,
    pub modality: String,
    pub cache_kind: String,
    pub purpose: String,
    pub availability: String,
    pub quantity: Option<i64>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfValuationLine {
    pub component_ordinal: i64,
    pub currency: String,
    pub selector_kind: String,
    pub measure: Option<String>,
    pub direction: Option<String>,
    pub modality: Option<String>,
    pub cache_kind: Option<String>,
    pub purpose: Option<String>,
    pub quantity: i64,
    pub pricing_quantity: i64,
    pub unit_amount: String,
    pub amount: String,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfRecordOptions {
    pub items: Vec<SelfRecordOption>,
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfRecordOption {
    pub kind: String,
    pub id: i64,
    pub name: String,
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
        let page = QueryV2Repository::list_user_requests(
            &self.database,
            subject.user_id(),
            UserRequestFiltersV1 {
                request_id: None,
                model_id: filters.model_id,
                logical_model_id: filters.logical_model_id,
                status: filters.status,
                request_source: filters.request_source,
                operation: filters.operation,
                downstream_protocol: filters.downstream_protocol,
                received_at_from: filters.received_at_from,
                received_at_to: filters.received_at_to,
            },
            snapshot_at,
            after,
            filters.limit,
        )
        .await
        .map_err(read_error)?;
        Ok(SelfRecordPage {
            items: page.items.into_iter().map(project_summary).collect(),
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
        let options = QueryV2Repository::user_request_filter_options(
            &self.database,
            subject.user_id(),
            search,
            limit,
            offset,
        )
        .await
        .map_err(read_error)?;
        Ok(SelfRecordOptions {
            items: options
                .items
                .into_iter()
                .map(|item| SelfRecordOption {
                    kind: item.kind,
                    id: item.id,
                    name: item.name,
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
        let request = QueryV2Repository::get_user_request(
            &self.database,
            subject.user_id(),
            request_id.clone(),
        )
        .await
        .map_err(read_error)?
        .ok_or(SelfAccountError::NotFound)?;
        // Ownership has been proved by the User-bound request query above.
        let (quantities, components, lines, sensitive_content) = tokio::try_join!(
            QueryV2Repository::load_usage_quantities(&self.database, request.record_id),
            QueryV2Repository::load_cost_components(&self.database, request.record_id),
            QueryV2Repository::load_cost_lines(&self.database, request.record_id),
            crate::service::request_evidence::sensitive_content::load_summary(
                &self.database,
                request_id
            ),
        )
        .map_err(read_error)?;
        let currency_by_component = components
            .into_iter()
            .filter(|component| component.valuation_applicable)
            .filter_map(|component| {
                component
                    .source_currency_code
                    .map(|currency| (component.component_ordinal, currency))
            })
            .collect::<HashMap<_, _>>();
        let valuation_lines = lines
            .into_iter()
            .filter_map(|line| {
                let currency = currency_by_component.get(&line.component_ordinal)?.clone();
                Some(SelfValuationLine {
                    component_ordinal: line.component_ordinal,
                    currency,
                    selector_kind: line.selector_kind,
                    measure: line.measure,
                    direction: line.direction,
                    modality: line.modality,
                    cache_kind: line.cache_kind,
                    purpose: line.purpose,
                    quantity: line.quantity,
                    pricing_quantity: line.pricing_quantity,
                    unit_amount: format_picos_decimal(line.unit_amount_picos),
                    amount: format_picos_decimal(line.amount_picos),
                })
            })
            .collect();
        Ok(SelfRecordDetail {
            summary: project_summary(request),
            usage_quantities: quantities
                .into_iter()
                .map(|item| SelfUsageQuantity {
                    component_ordinal: item.component_ordinal,
                    measure: item.measure,
                    direction: item.direction,
                    modality: item.modality,
                    cache_kind: item.cache_kind,
                    purpose: item.purpose,
                    availability: item.availability,
                    quantity: item.quantity,
                })
                .collect(),
            valuation_lines,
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

fn parse_cursor(value: &str) -> Result<(i64, Option<UserRequestReadCursorV1>), SelfAccountError> {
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
        Some(UserRequestReadCursorV1 {
            received_at: received,
            record_id: record,
        }),
    ))
}

fn project_summary(raw: UserRequestRawV1) -> SelfRecordSummary {
    let error = public_error(&raw.status, raw.error_code.as_deref());
    let consumption = public_consumption(&raw);
    SelfRecordSummary {
        request_id: raw.request_id,
        received_at: raw.received_at,
        key_name: raw.api_key_name,
        requested_model_name: raw.requested_model_name.clone(),
        model_id: raw.model_id,
        physical_model_name: raw.physical_model_name,
        logical_model_id: raw.logical_model_id,
        logical_model_name: raw.logical_model_id.map(|_| raw.requested_model_name),
        operation: raw.operation,
        downstream_protocol: raw.downstream_protocol,
        request_source: raw.request_source,
        status: raw.status,
        error,
        total_duration_ms: raw.total_duration_ms,
        first_token_after_ms: raw.first_token_after_ms,
        usage: SelfRecordUsage {
            completeness: raw.usage_completeness,
            known_input_tokens: raw.known_input_tokens,
            known_cache_read_input_tokens: raw.known_cache_read_input_tokens,
            known_output_tokens: raw.known_output_tokens,
            known_input_images: raw.known_input_images,
            known_output_images: raw.known_output_images,
            unknown_quantity_count: raw.unknown_usage_count,
        },
        consumption,
    }
}

fn public_error(status: &str, code: Option<&str>) -> Option<SelfRecordError> {
    let (category, description) = match status {
        "SUCCESS" => return None,
        "CANCELLED" => ("CANCELLED", "The request was cancelled."),
        "ERROR" => match code.unwrap_or("") {
            "authentication_error" | "api_key_disabled_error" | "api_key_expired_error" => {
                ("CREDENTIAL", "The request credential was unavailable.")
            }
            "permission_error" => ("ACCESS", "The request was not permitted."),
            "rate_limit_error" | "concurrency_limit_error" | "quota_exhausted_error" => {
                ("LIMIT", "A request limit was reached.")
            }
            "credit_balance_exhausted" => ("BALANCE", "Available credit was insufficient."),
            "invalid_request_error"
            | "request_body_too_large_error"
            | "unsupported_capability_error"
            | "request_patch_conflict_error" => ("REQUEST", "The request could not be accepted."),
            "upstream_timeout_error" => ("UPSTREAM_TIMEOUT", "The upstream service timed out."),
            "upstream_rate_limit_error" => (
                "UPSTREAM_LIMIT",
                "The upstream service limited the request.",
            ),
            value if value.starts_with("upstream_") => (
                "UPSTREAM",
                "The upstream service could not complete the request.",
            ),
            _ => ("GATEWAY", "The gateway could not complete the request."),
        },
        _ => ("GATEWAY", "The gateway could not complete the request."),
    };
    Some(SelfRecordError {
        category,
        description,
    })
}

fn public_consumption(raw: &UserRequestRawV1) -> SelfRecordConsumption {
    if let Some(delta) = raw.wallet_debit_delta_picos {
        if let (Some(amount), Some(currency)) = (
            delta.checked_neg().filter(|value| *value >= 0),
            raw.wallet_debit_currency.clone(),
        ) {
            return SelfRecordConsumption {
                state: if amount == 0 { "ZERO" } else { "DEBITED" },
                settlement_status: raw.settlement_status.clone(),
                currency: Some(currency),
                amount: Some(format_picos_decimal(amount)),
            };
        }
    }
    if raw.settlement_status.as_deref() == Some("SETTLED") {
        if raw.settled_amount_picos == Some(0)
            && let Some(currency) = raw.settlement_currency.clone()
        {
            return SelfRecordConsumption {
                state: "ZERO",
                settlement_status: raw.settlement_status.clone(),
                currency: Some(currency),
                amount: Some("0".into()),
            };
        }
        return SelfRecordConsumption {
            state: "UNKNOWN",
            settlement_status: raw.settlement_status.clone(),
            currency: None,
            amount: None,
        };
    }
    if raw.wallet_required == Some(false) {
        return SelfRecordConsumption {
            state: "NOT_CHARGED",
            settlement_status: raw.settlement_status.clone(),
            currency: None,
            amount: None,
        };
    }
    if raw.settlement_status.is_some() {
        return SelfRecordConsumption {
            state: "UNSETTLED",
            settlement_status: raw.settlement_status.clone(),
            currency: raw.settlement_currency.clone(),
            amount: None,
        };
    }
    SelfRecordConsumption {
        state: "UNKNOWN",
        settlement_status: None,
        currency: None,
        amount: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw() -> UserRequestRawV1 {
        UserRequestRawV1 {
            record_id: 1,
            request_id: "00000000-0000-0000-0000-000000000001".into(),
            received_at: 1,
            api_key_name: "retained-key".into(),
            requested_model_name: "retained-name".into(),
            physical_model_name: Some("physical".into()),
            logical_model_id: None,
            model_id: Some(3),
            operation: "CONVERSATION".into(),
            downstream_protocol: "OPENAI".into(),
            request_source: "STANDARD".into(),
            status: "SUCCESS".into(),
            error_code: None,
            total_duration_ms: 1,
            first_token_after_ms: None,
            usage_completeness: None,
            known_input_tokens: None,
            known_cache_read_input_tokens: None,
            known_output_tokens: None,
            known_input_images: None,
            known_output_images: None,
            unknown_usage_count: None,
            settlement_status: None,
            settled_amount_picos: None,
            settlement_currency: None,
            wallet_debit_delta_picos: None,
            wallet_debit_currency: None,
            wallet_required: None,
        }
    }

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
            "UPSTREAM"
        );
        assert_eq!(
            public_error("ERROR", Some("SECRET_UPSTREAM_TEXT"))
                .unwrap()
                .category,
            "GATEWAY"
        );
        assert!(public_error("SUCCESS", Some("server_error")).is_none());
    }

    #[test]
    fn wallet_states_distinguish_ledger_debit_zero_noncharge_and_unknown() {
        let mut value = raw();
        assert_eq!(public_consumption(&value).state, "UNKNOWN");
        value.wallet_required = Some(false);
        assert_eq!(public_consumption(&value).state, "NOT_CHARGED");
        value.wallet_required = Some(true);
        value.settlement_status = Some("UNSETTLED".into());
        assert_eq!(public_consumption(&value).state, "UNSETTLED");
        value.settlement_status = Some("SETTLED".into());
        value.settled_amount_picos = Some(0);
        value.settlement_currency = Some("USD".into());
        let zero = public_consumption(&value);
        assert_eq!(zero.state, "ZERO");
        assert_eq!(zero.amount.as_deref(), Some("0"));
        value.settled_amount_picos = Some(100);
        assert_eq!(public_consumption(&value).state, "UNKNOWN");
        value.wallet_debit_delta_picos = Some(-100);
        value.wallet_debit_currency = Some("USD".into());
        let debit = public_consumption(&value);
        assert_eq!(debit.state, "DEBITED");
        assert_eq!(debit.amount.as_deref(), Some("0.0000000001"));
        assert_eq!(debit.currency.as_deref(), Some("USD"));
        assert_eq!(debit.settlement_status.as_deref(), Some("SETTLED"));
        value.settlement_status = Some("PARTIALLY_SETTLED".into());
        assert_eq!(
            public_consumption(&value).settlement_status.as_deref(),
            Some("PARTIALLY_SETTLED")
        );
    }
}
