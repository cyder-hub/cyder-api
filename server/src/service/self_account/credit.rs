//! Whitelisted personal wallet DTOs. Amounts are exact signed decimal strings;
//! the ledger's source metadata never becomes administrator prose.

use super::{SelfAccountError, SelfAccountService, SelfSubject};
use chrono::Utc;
use cyder_database::{
    error::PersistenceError,
    user::self_credit::{UserSelfCreditPosition, UserSelfCreditRepository},
};
use cyder_domain::{
    credit::{AccountCurrency, format_picos_decimal},
    enums::{CreditReplenishmentInterval, CreditReplenishmentMode, CreditTransactionKind},
};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub(crate) struct SelfCreditPlan {
    pub enabled: bool,
    pub mode: CreditReplenishmentMode,
    pub amount_picos: String,
    pub amount: String,
    pub cap_amount_picos: Option<String>,
    pub cap_amount: Option<String>,
    pub interval: CreditReplenishmentInterval,
    pub timezone: String,
    pub next_scheduled_at: Option<i64>,
}

#[derive(Debug, Serialize)]
pub(crate) struct SelfCreditSummary {
    pub currency: AccountCurrency,
    pub balance_picos: String,
    pub balance: String,
    pub as_of_ms: i64,
    pub plan: Option<SelfCreditPlan>,
}

#[derive(Debug, Serialize)]
pub(crate) struct SelfCreditCycle {
    pub local_cycle_key: String,
    pub scheduled_at: i64,
}

#[derive(Debug, Serialize)]
pub(crate) struct SelfCreditTransaction {
    pub id: String,
    pub kind: CreditTransactionKind,
    pub amount_picos: String,
    pub amount: String,
    pub currency: AccountCurrency,
    pub created_at: i64,
    pub request_id: Option<String>,
    pub cycle: Option<SelfCreditCycle>,
}

#[derive(Debug, Serialize)]
pub(crate) struct SelfCreditTransactions {
    pub items: Vec<SelfCreditTransaction>,
    pub next_cursor: Option<String>,
    pub as_of_ms: i64,
    pub limit: i64,
}

fn read_error(error: PersistenceError) -> SelfAccountError {
    match error {
        PersistenceError::ParamInvalid(_) => SelfAccountError::Invalid,
        PersistenceError::NotFound(_) => SelfAccountError::NotFound,
        _ => SelfAccountError::Unavailable,
    }
}

/// The cursor contains only bounded position data. It never chooses an owner,
/// account, currency or query predicate; altering it can only move within your
/// own ledger. The first admission time remains fixed across pages.
fn parse_cursor(value: &str, now: i64) -> Result<(i64, UserSelfCreditPosition), SelfAccountError> {
    if value.len() > 65 {
        return Err(SelfAccountError::Invalid);
    }
    let fields = value.split(':').collect::<Vec<_>>();
    if fields.len() != 4 || fields[0] != "v1" {
        return Err(SelfAccountError::Invalid);
    }
    let number = |value: &str| {
        if value.is_empty()
            || value.len() > 19
            || !value.bytes().all(|byte| byte.is_ascii_digit())
            || value.len() > 1 && value.starts_with('0')
        {
            return Err(SelfAccountError::Invalid);
        }
        value.parse::<i64>().map_err(|_| SelfAccountError::Invalid)
    };
    let snapshot = number(fields[1])?;
    let created_at = number(fields[2])?;
    let id = number(fields[3])?;
    if snapshot > now || created_at > snapshot || id <= 0 {
        return Err(SelfAccountError::Invalid);
    }
    Ok((snapshot, UserSelfCreditPosition { created_at, id }))
}

impl SelfAccountService {
    pub(crate) async fn credit_summary(
        &self,
        subject: &SelfSubject,
    ) -> Result<SelfCreditSummary, SelfAccountError> {
        let as_of_ms = Utc::now().timestamp_millis();
        let value = UserSelfCreditRepository::summary(&self.database, subject.user_id())
            .await
            .map_err(read_error)?;
        Ok(SelfCreditSummary {
            currency: value.currency,
            balance_picos: value.balance_picos.to_string(),
            balance: format_picos_decimal(value.balance_picos),
            as_of_ms,
            plan: value.plan.map(|plan| SelfCreditPlan {
                enabled: plan.enabled,
                mode: plan.latest_version.mode,
                amount_picos: plan.latest_version.amount_picos.to_string(),
                amount: format_picos_decimal(plan.latest_version.amount_picos),
                cap_amount_picos: plan
                    .latest_version
                    .cap_amount_picos
                    .map(|value| value.to_string()),
                cap_amount: plan
                    .latest_version
                    .cap_amount_picos
                    .map(format_picos_decimal),
                interval: plan.latest_version.interval,
                timezone: plan.latest_version.timezone,
                next_scheduled_at: plan.next_scheduled_at,
            }),
        })
    }

    pub(crate) async fn credit_transactions(
        &self,
        subject: &SelfSubject,
        cursor: Option<&str>,
        limit: i64,
    ) -> Result<SelfCreditTransactions, SelfAccountError> {
        if !(1..=100).contains(&limit) {
            return Err(SelfAccountError::Invalid);
        }
        let now = Utc::now().timestamp_millis();
        let (as_of_ms, after) = match cursor {
            Some(value) => {
                let (snapshot, position) = parse_cursor(value, now)?;
                (snapshot, Some(position))
            }
            None => (now, None),
        };
        let page = UserSelfCreditRepository::transactions(
            &self.database,
            subject.user_id(),
            as_of_ms,
            after,
            limit,
        )
        .await
        .map_err(read_error)?;
        let items = page
            .items
            .into_iter()
            .map(|row| SelfCreditTransaction {
                id: row.id.to_string(),
                kind: row.kind,
                amount_picos: row.amount_picos.to_string(),
                amount: format_picos_decimal(row.amount_picos),
                currency: page.currency,
                created_at: row.created_at,
                request_id: row.request_id,
                cycle: row.cycle.map(|cycle| SelfCreditCycle {
                    local_cycle_key: cycle.local_cycle_key,
                    scheduled_at: cycle.scheduled_at,
                }),
            })
            .collect();
        Ok(SelfCreditTransactions {
            items,
            next_cursor: page
                .next
                .map(|position| format!("v1:{as_of_ms}:{}:{}", position.created_at, position.id)),
            as_of_ms,
            limit,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn position_cursor_rejects_malformed_future_overflow_and_out_of_window_values() {
        for value in [
            "",
            "v2:100:1:2",
            "v1:100:1:0",
            "v1:100:101:2",
            "v1:101:1:2",
            "v1:100:-1:2",
            "v1:100:01:2",
            "v1:100:1:9223372036854775808",
            "v1:100:1:2:owner",
            "v1:100:1:+2",
            "v1:100:1: 2",
        ] {
            assert!(parse_cursor(value, 100).is_err(), "{value}");
        }
        assert_eq!(
            parse_cursor("v1:100:1:9223372036854775807", 100).unwrap(),
            (
                100,
                UserSelfCreditPosition {
                    created_at: 1,
                    id: i64::MAX
                }
            )
        );
    }

    #[test]
    fn exact_signed_wallet_dto_never_exposes_internal_adjustment_fields() {
        let row = SelfCreditTransaction {
            id: i64::MAX.to_string(),
            kind: CreditTransactionKind::ManualSet,
            amount_picos: "-9007199254740993".into(),
            amount: format_picos_decimal(-9007199254740993),
            currency: AccountCurrency::Cny,
            created_at: 100,
            request_id: None,
            cycle: None,
        };
        let value = serde_json::to_value(row).unwrap();
        assert_eq!(value["amount"], "-9007.199254740993");
        assert_eq!(value["amount_picos"], "-9007199254740993");
        assert_eq!(value["currency"], "CNY");
        let keys = value.as_object().unwrap();
        assert_eq!(keys.len(), 8);
        for field in [
            "reason",
            "remark",
            "operator",
            "manager_operation_id",
            "user_id",
            "api_key_id",
            "credit_account_id",
            "request_record_id",
            "balance_after",
            "revision",
        ] {
            assert!(!keys.contains_key(field));
        }
    }
}
