//! Whitelisted personal wallet DTOs. Amounts are exact signed decimal strings;
//! the ledger's source metadata never becomes administrator prose.

use super::{SelfAccountError, SelfAccountService, SelfSubject};
use chrono::Utc;
use cyder_database::{
    error::PersistenceError,
    user::self_credit::{
        UserSelfCreditCyclePosition, UserSelfCreditPosition, UserSelfCreditRepository,
    },
};
use cyder_domain::{
    credit::AccountCurrency,
    enums::{CreditReplenishmentInterval, CreditReplenishmentMode, CreditTransactionKind},
};
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfCreditPlan {
    pub enabled: bool,
    pub mode: CreditReplenishmentMode,
    pub amount_picos: String,
    pub cap_amount_picos: Option<String>,
    pub interval: CreditReplenishmentInterval,
    pub timezone: String,
    pub next_scheduled_at: Option<i64>,
}

#[derive(Debug, Serialize)]
pub(crate) struct SelfCreditSummary {
    pub currency: AccountCurrency,
    pub balance_picos: String,
    pub as_of_ms: i64,
    pub plan: Option<SelfCreditPlan>,
}

#[derive(Debug, Serialize)]
pub(crate) struct SelfCreditCycle {
    pub local_cycle_key: String,
    pub timezone: String,
    pub starts_at: i64,
    pub ends_at: i64,
}

#[derive(Debug, Serialize)]
pub(crate) struct SelfCreditTransaction {
    pub id: String,
    pub kind: CreditTransactionKind,
    pub amount_picos: String,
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

#[derive(Debug, Serialize)]
pub(crate) struct SelfCreditChange {
    pub id: String,
    pub kind: CreditTransactionKind,
    pub amount_picos: String,
    pub balance_before_picos: String,
    pub balance_after_picos: String,
    pub currency: AccountCurrency,
    pub created_at: i64,
}

#[derive(Debug, Serialize)]
pub(crate) struct SelfCreditChanges {
    pub items: Vec<SelfCreditChange>,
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
fn parse_position(
    value: &str,
    now: i64,
    prefix: &str,
) -> Result<(i64, UserSelfCreditPosition), SelfAccountError> {
    if value.len() > 65 {
        return Err(SelfAccountError::Invalid);
    }
    let fields = value.split(':').collect::<Vec<_>>();
    if fields.len() != 4 || fields[0] != prefix {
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
    pub(crate) async fn credit_changes(
        &self,
        subject: &SelfSubject,
        cursor: Option<&str>,
        limit: i64,
    ) -> Result<SelfCreditChanges, SelfAccountError> {
        if !(1..=100).contains(&limit) {
            return Err(SelfAccountError::Invalid);
        }
        let now = Utc::now().timestamp_millis();
        let (as_of_ms, after) = match cursor {
            Some(value) => {
                let (snapshot, position) = parse_position(value, now, "f1")?;
                (snapshot, Some(position))
            }
            None => (now, None),
        };
        let page = UserSelfCreditRepository::changes(
            &self.database,
            subject.user_id(),
            as_of_ms,
            after,
            limit,
        )
        .await
        .map_err(read_error)?;
        Ok(SelfCreditChanges {
            items: page
                .items
                .into_iter()
                .map(|row| SelfCreditChange {
                    id: row.id.to_string(),
                    kind: row.kind,
                    amount_picos: row.amount_picos.to_string(),
                    balance_before_picos: row.balance_before_picos.to_string(),
                    balance_after_picos: row.balance_after_picos.to_string(),
                    currency: page.currency,
                    created_at: row.created_at,
                })
                .collect(),
            next_cursor: page
                .next
                .map(|position| format!("f1:{as_of_ms}:{}:{}", position.created_at, position.id)),
            as_of_ms,
            limit,
        })
    }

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
            as_of_ms,
            plan: value.plan.map(|snapshot| {
                let rules = snapshot.version.rules();
                let terms = rules.terms();
                SelfCreditPlan {
                    enabled: snapshot.plan.enabled(),
                    mode: terms.mode(),
                    amount_picos: terms.amount_picos().to_string(),
                    cap_amount_picos: terms.cap_amount_picos().map(|v| v.to_string()),
                    interval: rules.interval(),
                    timezone: rules.timezone().name().into(),
                    next_scheduled_at: snapshot.plan.next_scheduled_at(),
                }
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
                let (snapshot, position) = parse_position(value, now, "v1")?;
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
                currency: page.currency,
                created_at: row.created_at,
                request_id: row.request_id,
                cycle: row.cycle.map(|cycle| SelfCreditCycle {
                    local_cycle_key: cycle.local_cycle_key,
                    timezone: cycle.timezone,
                    starts_at: cycle.starts_at,
                    ends_at: cycle.ends_at,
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

#[derive(Debug, Serialize)]
pub(crate) struct SelfCreditCycleEntry {
    pub id: String,
    pub plan_version_id: String,
    pub balance_before_picos: String,
    #[serde(flatten)]
    pub cycle: SelfCreditCycle,
    pub amount_picos: String,
    pub currency: AccountCurrency,
    pub execution_reason: &'static str,
    pub executed_at: i64,
}
#[derive(Debug, Serialize)]
pub(crate) struct SelfCreditCycles {
    pub items: Vec<SelfCreditCycleEntry>,
    pub next_cursor: Option<String>,
    pub as_of_ms: i64,
    pub limit: i64,
}
impl SelfAccountService {
    pub(crate) async fn credit_cycles(
        &self,
        subject: &SelfSubject,
        cursor: Option<&str>,
        limit: i64,
    ) -> Result<SelfCreditCycles, SelfAccountError> {
        if !(1..=100).contains(&limit) {
            return Err(SelfAccountError::Invalid);
        }
        let now = Utc::now().timestamp_millis();
        let (as_of_ms, after) = match cursor {
            Some(value) => {
                let (snapshot, position) = parse_position(value, now, "c1")?;
                (
                    snapshot,
                    Some(UserSelfCreditCyclePosition {
                        executed_at: position.created_at,
                        id: position.id,
                    }),
                )
            }
            None => (now, None),
        };
        let page = UserSelfCreditRepository::cycles(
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
            .map(|row| SelfCreditCycleEntry {
                id: row.id.to_string(),
                plan_version_id: row.plan_version_id.to_string(),
                balance_before_picos: row.balance_before_picos.to_string(),
                cycle: SelfCreditCycle {
                    local_cycle_key: row.cycle.local_cycle_key,
                    timezone: row.cycle.timezone,
                    starts_at: row.cycle.starts_at,
                    ends_at: row.cycle.ends_at,
                },
                amount_picos: row.amount_picos.to_string(),
                currency: page.currency,
                execution_reason: row.execution_reason.as_str(),
                executed_at: row.executed_at,
            })
            .collect();
        Ok(SelfCreditCycles {
            items,
            next_cursor: page
                .next
                .map(|p| format!("c1:{as_of_ms}:{}:{}", p.executed_at, p.id)),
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
            assert!(parse_position(value, 100, "v1").is_err(), "{value}");
        }
        assert!(parse_position("v1:100:1:2", 100, "c1").is_err());
        assert!(parse_position("c1:100:1:2", 100, "v1").is_err());
        assert!(parse_position("c1:100:1:2", 100, "c1").is_ok());
        assert!(parse_position("f1:100:1:2", 100, "f1").is_ok());
        assert!(parse_position("v1:100:1:2", 100, "f1").is_err());
        assert!(parse_position("f1:100:1:2", 100, "v1").is_err());
        assert_eq!(
            parse_position("v1:100:1:9223372036854775807", 100, "v1").unwrap(),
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
            currency: AccountCurrency::Cny,
            created_at: 100,
            request_id: None,
            cycle: None,
        };
        let value = serde_json::to_value(row).unwrap();
        assert!(value.get("amount").is_none());
        assert_eq!(value["amount_picos"], "-9007199254740993");
        assert_eq!(value["currency"], "CNY");
        let keys = value.as_object().unwrap();
        assert_eq!(keys.len(), 7);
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

    #[test]
    fn funding_changes_expose_only_exact_balance_movements_and_posting_time() {
        let value = serde_json::to_value(SelfCreditChange {
            id: i64::MAX.to_string(),
            kind: CreditTransactionKind::ManualDeduct,
            amount_picos: "-9007199254740993".into(),
            balance_before_picos: "1".into(),
            balance_after_picos: "-9007199254740992".into(),
            currency: AccountCurrency::Usd,
            created_at: 100,
        })
        .unwrap();
        assert_eq!(value.as_object().unwrap().len(), 7);
        assert_eq!(value["balance_before_picos"], "1");
        assert_eq!(value["balance_after_picos"], "-9007199254740992");
        assert_eq!(value["amount_picos"], "-9007199254740993");
        for hidden in [
            "user_id",
            "plan_version_id",
            "operator",
            "reason",
            "request_id",
            "cycle",
            "local_cycle_key",
            "timezone",
        ] {
            assert!(value.get(hidden).is_none(), "{hidden}");
        }
    }
}
