//! User-owned replenishment scheduler for the registered User schema.

#[cfg(test)]
#[path = "../../../../crates/database/tests/fixtures/user_foundation_transition/mod.rs"]
#[allow(dead_code)]
mod transition;

#[cfg(test)]
#[path = "../../../../crates/database/tests/fixtures/database_refactor_phase1/mod.rs"]
#[allow(dead_code)]
mod phase1_fixture;

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::Utc;
use chrono_tz::Tz;
use cyder_database::{
    credit_replenishment::{
        CreditReplenishmentDueCursor, CreditReplenishmentRepository,
        CreditReplenishmentRepositoryError, VersionServerTimezoneOutcome,
        user::{UserCreditReplenishmentRepository, UserCycleOutcome},
    },
    runtime::DatabaseRuntime,
};
use tokio_util::sync::CancellationToken;

use super::{CREDIT_REPLENISHMENT_DUE_PLAN_LIMIT, CREDIT_REPLENISHMENT_TICK_INTERVAL};
use crate::service::{
    lifecycle::{TaskReporter, TaskTickOutcome},
    runtime::credit::CreditRuntimeService,
};

#[async_trait]
pub(crate) trait UserWalletPublisher: Send + Sync {
    async fn publish_account(&self, account_id: i64) -> Result<(), String>;
}

#[async_trait]
impl UserWalletPublisher for CreditRuntimeService {
    async fn publish_account(&self, account_id: i64) -> Result<(), String> {
        CreditRuntimeService::publish_account(self, account_id)
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct UserReplenishmentTickReport {
    pub due_plan_count: usize,
    pub cycle_count: usize,
    pub grant_transaction_count: usize,
    pub zero_fixed_cycle_count: usize,
    pub advanced_count: usize,
    pub failed_plan_count: usize,
    pub publish_failure_count: usize,
    pub timezone_version_count: usize,
}

pub(crate) struct UserCreditReplenishmentService {
    database: Arc<DatabaseRuntime>,
    timezone: Tz,
    publisher: Arc<dyn UserWalletPublisher>,
    due_cursor: Mutex<Option<CreditReplenishmentDueCursor>>,
    timezone_cursor: Mutex<Option<i64>>,
    startup_cutoff_ms: Mutex<Option<i64>>,
}

impl UserCreditReplenishmentService {
    pub(crate) fn new(
        database: Arc<DatabaseRuntime>,
        timezone: Tz,
        publisher: Arc<dyn UserWalletPublisher>,
    ) -> Self {
        Self {
            database,
            timezone,
            publisher,
            due_cursor: Mutex::new(None),
            timezone_cursor: Mutex::new(None),
            startup_cutoff_ms: Mutex::new(None),
        }
    }

    pub(crate) async fn tick(
        &self,
        now_ms: i64,
        startup_recovery: bool,
    ) -> Result<UserReplenishmentTickReport, CreditReplenishmentRepositoryError> {
        if now_ms < 0 {
            return Err(CreditReplenishmentRepositoryError::Validation(
                "invalid User worker clock",
            ));
        }
        let cursor = *self.due_cursor.lock().expect("User due cursor poisoned");
        let mut plans = UserCreditReplenishmentRepository::list_due(
            &self.database,
            now_ms,
            cursor,
            CREDIT_REPLENISHMENT_DUE_PLAN_LIMIT,
        )
        .await?;
        if plans.is_empty() && cursor.is_some() {
            plans = UserCreditReplenishmentRepository::list_due(
                &self.database,
                now_ms,
                None,
                CREDIT_REPLENISHMENT_DUE_PLAN_LIMIT,
            )
            .await?;
        }
        *self.due_cursor.lock().expect("User due cursor poisoned") =
            plans.last().map(|plan| CreditReplenishmentDueCursor {
                next_scheduled_at: plan.next_scheduled_at,
                id: plan.id,
            });
        let mut report = UserReplenishmentTickReport {
            due_plan_count: plans.len(),
            ..Default::default()
        };
        let startup_cutoff = *self
            .startup_cutoff_ms
            .lock()
            .expect("User startup cutoff poisoned");
        for plan in plans {
            match UserCreditReplenishmentRepository::execute_due(
                &self.database,
                plan.id,
                now_ms,
                startup_recovery
                    || startup_cutoff.is_some_and(|cutoff| plan.next_scheduled_at <= cutoff),
            )
            .await
            {
                Ok(UserCycleOutcome::Applied { cycle, .. }) => {
                    report.cycle_count += 1;
                    if cycle.credit_transaction_id.is_some() {
                        report.grant_transaction_count += 1;
                    } else {
                        report.zero_fixed_cycle_count += 1;
                    }
                    if let Err(error) = self.publisher.publish_account(plan.credit_account_id).await
                    {
                        report.publish_failure_count += 1;
                        crate::warn_event!(
                            "credit_replenishment.user_wallet_publish_failed",
                            credit_account_id = plan.credit_account_id,
                            publisher_failure = error.to_string()
                        );
                    }
                }
                Ok(UserCycleOutcome::Advanced { .. }) => report.advanced_count += 1,
                Ok(
                    UserCycleOutcome::NotDue
                    | UserCycleOutcome::UserDisabled
                    | UserCycleOutcome::PlanDisabled
                    | UserCycleOutcome::AccountClosed,
                ) => {}
                Err(error) => {
                    report.failed_plan_count += 1;
                    crate::warn_event!(
                        "credit_replenishment.user_plan_failed",
                        plan_id = plan.id,
                        plan_failure = error.to_string()
                    );
                }
            }
        }
        let tz_cursor = *self
            .timezone_cursor
            .lock()
            .expect("User timezone cursor poisoned");
        let mut enabled = UserCreditReplenishmentRepository::list_enabled(
            &self.database,
            tz_cursor,
            CREDIT_REPLENISHMENT_DUE_PLAN_LIMIT,
        )
        .await?;
        if enabled.is_empty() && tz_cursor.is_some() {
            enabled = UserCreditReplenishmentRepository::list_enabled(
                &self.database,
                None,
                CREDIT_REPLENISHMENT_DUE_PLAN_LIMIT,
            )
            .await?;
        }
        *self
            .timezone_cursor
            .lock()
            .expect("User timezone cursor poisoned") = enabled.last().map(|plan| plan.id);
        for plan in enabled {
            if plan.next_scheduled_at <= now_ms {
                continue;
            }
            match CreditReplenishmentRepository::version_server_timezone(
                &self.database,
                plan.id,
                self.timezone,
                now_ms,
            )
            .await
            {
                Ok(VersionServerTimezoneOutcome::Appended(_)) => report.timezone_version_count += 1,
                Ok(_) => {}
                Err(error) => {
                    report.failed_plan_count += 1;
                    crate::warn_event!(
                        "credit_replenishment.user_timezone_failed",
                        plan_id = plan.id,
                        timezone_failure = error.to_string()
                    );
                }
            }
        }
        Ok(report)
    }

    pub(crate) async fn recover_startup(
        &self,
        now_ms: i64,
    ) -> Result<UserReplenishmentTickReport, CreditReplenishmentRepositoryError> {
        if now_ms < 0 {
            return Err(CreditReplenishmentRepositoryError::Validation(
                "invalid User recovery clock",
            ));
        }
        *self
            .startup_cutoff_ms
            .lock()
            .expect("User startup cutoff poisoned") = Some(now_ms);
        let mut after = None;
        let mut report = UserReplenishmentTickReport::default();
        loop {
            let plans = UserCreditReplenishmentRepository::list_due(
                &self.database,
                now_ms,
                after,
                CREDIT_REPLENISHMENT_DUE_PLAN_LIMIT,
            )
            .await?;
            if plans.is_empty() {
                break;
            }
            for plan in &plans {
                report.due_plan_count += 1;
                match UserCreditReplenishmentRepository::execute_due(
                    &self.database,
                    plan.id,
                    now_ms,
                    true,
                )
                .await
                {
                    Ok(UserCycleOutcome::Applied { cycle, .. }) => {
                        report.cycle_count += 1;
                        if cycle.credit_transaction_id.is_some() {
                            report.grant_transaction_count += 1;
                        } else {
                            report.zero_fixed_cycle_count += 1;
                        }
                        if let Err(error) =
                            self.publisher.publish_account(plan.credit_account_id).await
                        {
                            report.publish_failure_count += 1;
                            crate::warn_event!(
                                "credit_replenishment.user_wallet_publish_failed",
                                credit_account_id = plan.credit_account_id,
                                publisher_failure = error
                            );
                        }
                    }
                    Ok(UserCycleOutcome::Advanced { .. }) => report.advanced_count += 1,
                    Ok(_) => {}
                    Err(error) => {
                        report.failed_plan_count += 1;
                        crate::warn_event!(
                            "credit_replenishment.user_recovery_plan_failed",
                            plan_id = plan.id,
                            plan_failure = error.to_string()
                        );
                    }
                }
            }
            after = plans.last().map(|plan| CreditReplenishmentDueCursor {
                next_scheduled_at: plan.next_scheduled_at,
                id: plan.id,
            });
        }
        Ok(report)
    }

    pub(crate) async fn run_supervised(
        self: Arc<Self>,
        cancellation: CancellationToken,
        reporter: TaskReporter,
    ) {
        let now = Utc::now().timestamp_millis().max(0);
        if let Err(error) = self.recover_startup(now).await {
            crate::warn_event!(
                "credit_replenishment.user_startup_recovery_failed",
                startup_recovery_failure = error.to_string()
            );
            reporter.report_tick_outcome(TaskTickOutcome::Failed);
        }
        loop {
            if cancellation.is_cancelled() {
                break;
            }
            let now = Utc::now().timestamp_millis().max(0);
            match self.tick(now, false).await {
                Ok(report) => {
                    reporter.report_tick_outcome(
                        if report.failed_plan_count == 0 && report.publish_failure_count == 0 {
                            TaskTickOutcome::Succeeded
                        } else {
                            TaskTickOutcome::Failed
                        },
                    );
                }
                Err(error) => {
                    reporter.report_tick_outcome(TaskTickOutcome::Failed);
                    crate::warn_event!(
                        "credit_replenishment.user_tick_failed",
                        tick_failure = error.to_string()
                    );
                }
            }
            tokio::select! {
                biased;
                () = cancellation.cancelled() => break,
                () = tokio::time::sleep(CREDIT_REPLENISHMENT_TICK_INTERVAL) => {},
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_database::TestDatabase;

    use super::transition;

    #[tokio::test]
    async fn phase1_reset_plans_stay_disabled_until_manual_enable_and_keep_both_modes() {
        use cyder_domain::{
            credit::CreditReplenishmentPlanPayload,
            enums::{CreditReplenishmentInterval, CreditReplenishmentMode},
        };
        const NOW: i64 = 1_800_000_000_000;
        for mode in [
            CreditReplenishmentMode::TopUpTo,
            CreditReplenishmentMode::FixedGrant,
        ] {
            let database =
                TestDatabase::new_sqlite_default("phase1-replenishment-restart.sqlite").await;
            super::phase1_fixture::seed_source27(&database).await;
            let runtime = database.runtime();
            let source_revision=super::phase1_fixture::rows(&database,"SELECT CAST(revision AS TEXT) AS value FROM credit_replenishment_plan WHERE credit_account_id=91")[0].parse().unwrap();
            let payload = CreditReplenishmentPlanPayload {
                mode,
                interval: CreditReplenishmentInterval::Daily,
                grant_amount_micros: (mode == CreditReplenishmentMode::FixedGrant).then_some(1),
                cap_amount_micros: (mode == CreditReplenishmentMode::FixedGrant).then_some(2),
                target_amount_micros: (mode == CreditReplenishmentMode::TopUpTo).then_some(5),
            };
            let source = UserCreditReplenishmentRepository::replace(
                &runtime,
                91,
                source_revision,
                payload.clone(),
                chrono_tz::UTC,
                NOW - 1000,
            )
            .await
            .unwrap()
            .plan;
            database
                .apply_phase1_sqlite_for_test(NOW, cyder_database::Phase1MigrationFailure::None)
                .unwrap();
            let reset = UserCreditReplenishmentRepository::load_by_account(&runtime, 91)
                .await
                .unwrap()
                .unwrap();
            assert!(!reset.enabled && reset.next_scheduled_at.is_none());
            assert_eq!(
                reset.latest_version, source.latest_version,
                "reset retains the actual plan terms/version"
            );
            let rows = |sql: &str| super::phase1_fixture::rows(&database, sql);
            let balance = || {
                rows("SELECT CAST(available_amount_picos AS TEXT) AS value FROM credit_balance_projection WHERE credit_account_id=91")[0].parse::<i64>().unwrap()
            };
            assert_eq!(balance(), 0);
            let publisher = Arc::new(RecordingPublisher::default());
            let service = UserCreditReplenishmentService::new(
                runtime.clone(),
                chrono_tz::UTC,
                publisher.clone(),
            );
            let now = NOW + 3_600_000;
            let startup = service.tick(now, true).await.unwrap();
            assert_eq!(
                (startup.due_plan_count, startup.grant_transaction_count),
                (0, 0)
            );
            assert_eq!(balance(), 0);
            assert!(publisher.0.lock().unwrap().is_empty());
            let enabled = UserCreditReplenishmentRepository::replace(
                &runtime,
                91,
                reset.revision,
                payload.clone(),
                chrono_tz::UTC,
                now,
            )
            .await
            .unwrap();
            assert!(enabled.plan.enabled);
            assert_eq!(enabled.plan.latest_version.mode, mode);
            assert_eq!(
                balance(),
                if mode == CreditReplenishmentMode::TopUpTo {
                    5_000_000
                } else {
                    0
                }
            );
            assert_eq!(
                enabled.enable_cycle.is_some(),
                mode == CreditReplenishmentMode::TopUpTo
            );
            assert!(
                UserCreditReplenishmentRepository::replace(
                    &runtime,
                    91,
                    reset.revision,
                    payload,
                    chrono_tz::UTC,
                    now
                )
                .await
                .is_err(),
                "stale manual enable cannot issue a second grant"
            );
            let due = enabled.plan.next_scheduled_at.unwrap();
            let tick = service.tick(due + 1, false).await.unwrap();
            assert_eq!(tick.failed_plan_count, 0);
            let expected = if mode == CreditReplenishmentMode::TopUpTo {
                5_000_000
            } else {
                1_000_000
            };
            assert_eq!(balance(), expected);
            let count_before =
                rows("SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction");
            assert_eq!(
                service
                    .tick(due + 1, false)
                    .await
                    .unwrap()
                    .grant_transaction_count,
                0
            );
            assert_eq!(balance(), expected);
            assert_eq!(
                rows("SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction"),
                count_before
            );
            database.runtime().close_and_drain().await;
        }
    }

    #[derive(Default)]
    struct RecordingPublisher(Mutex<Vec<i64>>);

    #[async_trait]
    impl UserWalletPublisher for RecordingPublisher {
        async fn publish_account(&self, account_id: i64) -> Result<(), String> {
            self.0.lock().unwrap().push(account_id);
            Ok(())
        }
    }

    async fn seed_due_plans(
        database: &TestDatabase,
        disabled_count: i64,
        scheduled_at: i64,
    ) -> i64 {
        assert!(transition::apply(database, false).unwrap());
        let mut sql = String::from("BEGIN;");
        for index in 0..=disabled_count {
            let user_id = 10_000 + index;
            let account_id = 20_000 + index;
            let plan_id = 30_000 + index;
            let version_id = 40_000 + index;
            let enabled = if index == disabled_count { 1 } else { 0 };
            sql.push_str(&format!(
                "INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at) VALUES({user_id},'bulk_{index}','Bulk {index}',{enabled},0,1,1);\
                 INSERT INTO credit_account(id,user_id,currency_code,status,revision,created_at,updated_at) VALUES({account_id},{user_id},'USD','OPEN',0,1,1);\
                 INSERT INTO credit_balance_projection(credit_account_id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at) VALUES({account_id},0,0,0,0,1);\
                 INSERT INTO credit_replenishment_plan(id,credit_account_id,revision,enabled,next_scheduled_at,created_at,updated_at) VALUES({plan_id},{account_id},1,TRUE,{scheduled_at},1,1);\
                 INSERT INTO credit_replenishment_plan_version(id,plan_id,version_no,schema_version,mode,amount_picos,cap_amount_picos,interval_kind,timezone,effective_from,created_at) VALUES({version_id},{plan_id},1,1,'FIXED_GRANT',1000000,1000000,'DAILY','UTC',1,1);"
            ));
        }
        sql.push_str("COMMIT;");
        database.execute_batch(sql).await.unwrap();
        20_000 + disabled_count
    }

    #[tokio::test]
    async fn user_scheduler_filters_many_disabled_due_plans_and_publishes_one_wallet() {
        let database =
            TestDatabase::new_sqlite_default("user-replenishment-worker-page.sqlite").await;
        let boundary = chrono::TimeZone::with_ymd_and_hms(&Utc, 2026, 9, 26, 0, 0, 0)
            .unwrap()
            .timestamp_millis();
        let account_id = seed_due_plans(&database, 105, boundary).await;
        let publisher = Arc::new(RecordingPublisher::default());
        let service = UserCreditReplenishmentService::new(
            database.runtime(),
            chrono_tz::UTC,
            publisher.clone(),
        );
        let report = service.tick(boundary + 43_200_000, false).await.unwrap();
        assert_eq!(report.due_plan_count, 1);
        assert_eq!(report.cycle_count, 1);
        assert_eq!(report.grant_transaction_count, 1);
        assert_eq!(*publisher.0.lock().unwrap(), vec![account_id]);
        database.runtime().close_and_drain().await;
    }

    #[tokio::test]
    async fn user_scheduler_startup_cutoff_keeps_fixed_grants_skipped_until_next_boundary() {
        let database =
            TestDatabase::new_sqlite_default("user-replenishment-worker-recovery.sqlite").await;
        let boundary = chrono::TimeZone::with_ymd_and_hms(&Utc, 2026, 9, 26, 0, 0, 0)
            .unwrap()
            .timestamp_millis();
        let _ = seed_due_plans(&database, 0, boundary).await;
        let publisher = Arc::new(RecordingPublisher::default());
        let service = UserCreditReplenishmentService::new(
            database.runtime(),
            chrono_tz::UTC,
            publisher.clone(),
        );
        let recovered = service
            .recover_startup(boundary + 43_200_000)
            .await
            .unwrap();
        assert_eq!(recovered.advanced_count, 1);
        assert_eq!(recovered.cycle_count, 0);
        database
            .execute_batch(format!(
                "UPDATE credit_replenishment_plan SET next_scheduled_at={boundary} WHERE id=30000"
            ))
            .await
            .unwrap();
        let retry = service.tick(boundary + 43_200_001, false).await.unwrap();
        assert_eq!(retry.advanced_count, 1);
        assert_eq!(retry.cycle_count, 0);
        let tomorrow = boundary + 86_400_000;
        let next = service.tick(tomorrow + 43_200_000, false).await.unwrap();
        assert_eq!(next.cycle_count, 1);
        assert_eq!(*publisher.0.lock().unwrap(), vec![20_000]);
        database.runtime().close_and_drain().await;
    }
}
