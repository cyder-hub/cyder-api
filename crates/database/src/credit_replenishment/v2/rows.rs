use super::*;
use cyder_domain::credit::{CreditReplenishmentInterval, CreditReplenishmentMode};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Bool, Nullable, Text},
};

pub(crate) const PLAN_SELECT: &str = "SELECT p.user_id,p.current_version_id,p.revision,p.enabled,p.last_processed_cycle_key,p.next_scheduled_at,p.created_at,p.updated_at,v.id AS version_id,v.user_id AS version_user_id,v.mode,v.amount_picos,v.cap_amount_picos,v.interval_kind,v.timezone,v.created_at AS version_created_at FROM credit_replenishment_plan p JOIN credit_replenishment_plan_version v ON v.id=p.current_version_id WHERE p.user_id=$1";

#[derive(QueryableByName)]
pub(crate) struct PlanRowV2 {
    #[diesel(sql_type=BigInt)]
    user_id: i64,
    #[diesel(sql_type=BigInt)]
    current_version_id: i64,
    #[diesel(sql_type=BigInt)]
    revision: i64,
    #[diesel(sql_type=Bool)]
    enabled: bool,
    #[diesel(sql_type=Nullable<Text>)]
    last_processed_cycle_key: Option<String>,
    #[diesel(sql_type=Nullable<BigInt>)]
    next_scheduled_at: Option<i64>,
    #[diesel(sql_type=BigInt)]
    created_at: i64,
    #[diesel(sql_type=BigInt)]
    updated_at: i64,
    #[diesel(sql_type=BigInt)]
    version_id: i64,
    #[diesel(sql_type=BigInt)]
    version_user_id: i64,
    #[diesel(sql_type=Text)]
    mode: String,
    #[diesel(sql_type=BigInt)]
    amount_picos: i64,
    #[diesel(sql_type=Nullable<BigInt>)]
    cap_amount_picos: Option<i64>,
    #[diesel(sql_type=Text)]
    interval_kind: String,
    #[diesel(sql_type=Text)]
    timezone: String,
    #[diesel(sql_type=BigInt)]
    version_created_at: i64,
}
impl PlanRowV2 {
    pub(crate) fn decode(self) -> Result<PlanSnapshotV2, CreditErrorV2> {
        if self.user_id != self.version_user_id || self.current_version_id != self.version_id {
            return Err(CreditErrorV2::Integrity("current plan version owner"));
        }
        let invalid = || CreditErrorV2::Integrity("stored plan rule");
        let mode = match self.mode.as_str() {
            "FIXED_GRANT" => CreditReplenishmentMode::FixedGrant,
            "TOP_UP_TO" => CreditReplenishmentMode::TopUpTo,
            _ => return Err(invalid()),
        };
        let interval = match self.interval_kind.as_str() {
            "DAILY" => CreditReplenishmentInterval::Daily,
            "WEEKLY" => CreditReplenishmentInterval::Weekly,
            "MONTHLY" => CreditReplenishmentInterval::Monthly,
            _ => return Err(invalid()),
        };
        let timezone = self.timezone.parse().map_err(|_| invalid())?;
        let rules = CreditPlanRulesV2::new(
            CreditTermsV2::try_new(mode, self.amount_picos, self.cap_amount_picos)?,
            interval,
            timezone,
        );
        let version = CreditPlanVersionV2::try_new(
            self.version_id,
            self.user_id,
            rules,
            self.version_created_at,
        )?;
        let key = self
            .last_processed_cycle_key
            .map(|s| s.parse::<CreditCycleKeyV2>())
            .transpose()?;
        if key.as_ref().is_some_and(|k| k.interval() != interval)
            || self.version_created_at > self.updated_at
        {
            return Err(CreditErrorV2::Integrity("stored plan context"));
        }
        let plan = CreditPlanStateV2::from_storage(
            self.user_id,
            self.current_version_id,
            self.revision,
            self.enabled,
            key,
            self.next_scheduled_at,
            self.created_at,
            self.updated_at,
        )?;
        Ok(PlanSnapshotV2 { plan, version })
    }
}
