//! Minimal browser home projections. Resource counts use the same published
//! visibility snapshot as the self model directory.

use cyder_database::{
    user::{UserKeyRepository, UserKeySummary, UserRepository},
    user_key_policy::UserKeyPolicyRepository,
};
use serde::Serialize;

use super::{SelfAccountError, SelfAccountService, SelfSubject};

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfOverview {
    pub balance_picos: String,
    pub currency: String,
    pub rate_limit_rpm: Option<i32>,
    pub max_concurrent_requests: Option<i32>,
    pub key_count: i64,
    pub max_keys_per_user: i32,
    pub visible_model_count: usize,
    pub browser_origin: Option<String>,
    pub key_status: UserKeySummary,
    pub credit_plan: Option<super::credit::SelfCreditPlan>,
}

impl SelfAccountService {
    pub(crate) async fn overview(
        &self,
        subject: &SelfSubject,
        browser_origin: Option<&str>,
    ) -> Result<SelfOverview, SelfAccountError> {
        let account = UserRepository::get(&self.database, subject.user_id())
            .await
            .map_err(|_| SelfAccountError::Unavailable)?;
        let keys = UserKeyRepository::summary_for_user(
            &self.database,
            subject.user_id(),
            chrono::Utc::now().timestamp_millis(),
        )
        .await
        .map_err(|_| SelfAccountError::Unavailable)?;
        let policy = UserKeyPolicyRepository::get(&self.database)
            .await
            .map_err(|_| SelfAccountError::Unavailable)?;
        let (models, _) = self.visible_model_rows(subject).await?;
        let credit = self.credit_summary(subject).await?;
        let admission = account.admission_policy.governance();
        Ok(SelfOverview {
            balance_picos: credit.balance_picos,
            currency: credit.currency.as_str().to_owned(),
            rate_limit_rpm: admission.rate_limit_rpm(),
            max_concurrent_requests: admission.max_concurrent_requests(),
            key_count: keys.total,
            max_keys_per_user: policy.max_keys_per_user(),
            visible_model_count: models.len(),
            browser_origin: browser_origin.map(str::to_owned),
            key_status: keys,
            credit_plan: credit.plan,
        })
    }
}

pub(super) fn format_picos_i128(value: i128) -> String {
    let negative = value < 0;
    let magnitude = value.unsigned_abs();
    let whole = magnitude / 1_000_000_000_000;
    let fraction = magnitude % 1_000_000_000_000;
    if fraction == 0 {
        return format!("{}{whole}", if negative { "-" } else { "" });
    }
    format!(
        "{}{}.{:012}",
        if negative { "-" } else { "" },
        whole,
        fraction
    )
    .trim_end_matches('0')
    .to_owned()
}
