use super::*;
use crate::credit::CreditTransactionKind;
use chrono_tz::Tz;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditPlanVersionV2 {
    id: i64,
    user_id: i64,
    rules: CreditPlanRulesV2,
    created_at: i64,
}
impl CreditPlanVersionV2 {
    pub fn try_new(
        id: i64,
        user_id: i64,
        rules: CreditPlanRulesV2,
        created_at: i64,
    ) -> Result<Self, CreditErrorV2> {
        positive_id(id)?;
        positive_id(user_id)?;
        timestamp(created_at)?;
        Ok(Self {
            id,
            user_id,
            rules,
            created_at,
        })
    }
    pub const fn id(&self) -> i64 {
        self.id
    }
    pub const fn user_id(&self) -> i64 {
        self.user_id
    }
    pub fn rules(&self) -> &CreditPlanRulesV2 {
        &self.rules
    }
    pub const fn created_at(&self) -> i64 {
        self.created_at
    }
}

/// The eight-column current plan; schedule mutations do not consume config CAS.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditPlanStateV2 {
    user_id: i64,
    current_version_id: i64,
    revision: i64,
    enabled: bool,
    last_processed_cycle_key: Option<CreditCycleKeyV2>,
    next_scheduled_at: Option<i64>,
    created_at: i64,
    updated_at: i64,
}
impl CreditPlanStateV2 {
    #[allow(clippy::too_many_arguments)]
    pub fn from_storage(
        user_id: i64,
        current_version_id: i64,
        revision: i64,
        enabled: bool,
        last_processed_cycle_key: Option<CreditCycleKeyV2>,
        next_scheduled_at: Option<i64>,
        created_at: i64,
        updated_at: i64,
    ) -> Result<Self, CreditErrorV2> {
        positive_id(user_id)?;
        positive_id(current_version_id)?;
        timestamp(created_at)?;
        timestamp(updated_at)?;
        if let Some(at) = next_scheduled_at {
            timestamp(at)?;
        }
        if revision < 0 || updated_at < created_at || !enabled && next_scheduled_at.is_some() {
            return Err(CreditErrorV2::Invalid("plan state"));
        }
        Ok(Self {
            user_id,
            current_version_id,
            revision,
            enabled,
            last_processed_cycle_key,
            next_scheduled_at,
            created_at,
            updated_at,
        })
    }
    pub const fn user_id(&self) -> i64 {
        self.user_id
    }
    pub const fn current_version_id(&self) -> i64 {
        self.current_version_id
    }
    pub const fn revision(&self) -> i64 {
        self.revision
    }
    pub const fn enabled(&self) -> bool {
        self.enabled
    }
    pub fn last_processed_cycle_key(&self) -> Option<&CreditCycleKeyV2> {
        self.last_processed_cycle_key.as_ref()
    }
    pub const fn next_scheduled_at(&self) -> Option<i64> {
        self.next_scheduled_at
    }
    pub const fn created_at(&self) -> i64 {
        self.created_at
    }
    pub const fn updated_at(&self) -> i64 {
        self.updated_at
    }

    pub fn create(
        version: CreditPlanVersionV2,
        enabled: bool,
        user_enabled: bool,
        now: i64,
    ) -> Result<CreditPlanTransitionV2, CreditErrorV2> {
        let plan = Self::from_storage(
            version.user_id,
            version.id,
            0,
            enabled,
            None,
            None,
            now,
            now,
        )?;
        plan.context(&version, now)?;
        let mut next = plan.clone();
        let execution = if enabled && user_enabled {
            next.process_current(&version, now, CreditCycleReasonV2::PlanEnabled)?
        } else {
            None
        };
        Ok(CreditPlanTransitionV2 {
            plan: next,
            new_version: Some(version),
            execution,
        })
    }

    /// Saving amount/cap/mode is immediate but never executes or shifts a due job.
    pub fn edit_rules(
        &self,
        current: &CreditPlanVersionV2,
        target: CreditPlanVersionV2,
        expected_revision: i64,
        user_enabled: bool,
        now: i64,
    ) -> Result<CreditPlanTransitionV2, CreditErrorV2> {
        self.context(current, now)?;
        self.cas(expected_revision)?;
        if target.user_id != self.user_id {
            return Err(CreditErrorV2::Integrity("plan version owner"));
        }
        if !user_enabled && self.next_scheduled_at.is_some() {
            return Err(CreditErrorV2::Integrity("disabled User schedule"));
        }
        if target.rules == current.rules {
            return Ok(self.unchanged());
        }
        if target.rules.timezone() != current.rules.timezone() {
            return Err(CreditErrorV2::Invalid("synchronize server timezone first"));
        }
        let mut next = self.with_version(current, &target, now)?;
        if target.rules.interval() != current.rules.interval() {
            next.skip_current(&target, user_enabled, now)?;
        }
        Ok(CreditPlanTransitionV2 {
            plan: next,
            new_version: Some(target),
            execution: None,
        })
    }

    pub fn set_enabled(
        &self,
        current: &CreditPlanVersionV2,
        expected_revision: i64,
        enabled: bool,
        user_enabled: bool,
        now: i64,
    ) -> Result<CreditPlanTransitionV2, CreditErrorV2> {
        self.context(current, now)?;
        self.cas(expected_revision)?;
        if !user_enabled && self.next_scheduled_at.is_some() {
            return Err(CreditErrorV2::Integrity("disabled User schedule"));
        }
        if enabled == self.enabled {
            return Ok(self.unchanged());
        }
        let mut next = self.clone();
        next.enabled = enabled;
        next.revision = self
            .revision
            .checked_add(1)
            .ok_or(CreditErrorV2::Overflow)?;
        let execution = if enabled && user_enabled {
            next.process_current(current, now, CreditCycleReasonV2::PlanEnabled)?
        } else {
            next.next_scheduled_at = None;
            None
        };
        next.updated_at = now;
        Ok(CreditPlanTransitionV2 {
            plan: next,
            new_version: None,
            execution,
        })
    }

    /// Commit in the same transaction as the User change. No config revision bump.
    pub fn user_state_changed(
        &self,
        current: &CreditPlanVersionV2,
        user_enabled: bool,
        now: i64,
    ) -> Result<CreditPlanTransitionV2, CreditErrorV2> {
        self.context(current, now)?;
        let mut next = self.clone();
        let execution = if user_enabled && self.enabled {
            next.process_current(current, now, CreditCycleReasonV2::UserEnabled)?
        } else {
            next.next_scheduled_at = None;
            None
        };
        self.scheduled_transition(next, execution, now)
    }

    /// Startup and delayed scans use the same current-cycle behavior for both modes.
    pub fn run_due(
        &self,
        current: &CreditPlanVersionV2,
        user_enabled: bool,
        now: i64,
    ) -> Result<CreditPlanTransitionV2, CreditErrorV2> {
        self.context(current, now)?;
        let mut next = self.clone();
        if !self.enabled || !user_enabled {
            next.next_scheduled_at = None;
            return self.scheduled_transition(next, None, now);
        }
        if self.next_scheduled_at.is_none_or(|at| at > now) {
            return Ok(self.unchanged());
        }
        let execution = next.process_current(current, now, CreditCycleReasonV2::Scheduled)?;
        self.scheduled_transition(next, execution, now)
    }

    /// Internal server-timezone synchronization covers enabled and disabled plans.
    /// Retry in the same zone is a no-op, so startup cannot repeatedly skip cycles.
    pub fn sync_timezone(
        &self,
        current: &CreditPlanVersionV2,
        version_id: i64,
        timezone: Tz,
        user_enabled: bool,
        now: i64,
    ) -> Result<CreditPlanTransitionV2, CreditErrorV2> {
        self.context(current, now)?;
        if current.rules.timezone() == timezone {
            return Ok(self.unchanged());
        }
        let version = CreditPlanVersionV2::try_new(
            version_id,
            self.user_id,
            current.rules.with_timezone(timezone),
            now,
        )?;
        let mut next = self.with_version(current, &version, now)?;
        next.skip_current(&version, user_enabled, now)?;
        Ok(CreditPlanTransitionV2 {
            plan: next,
            new_version: Some(version),
            execution: None,
        })
    }

    fn context(&self, current: &CreditPlanVersionV2, now: i64) -> Result<(), CreditErrorV2> {
        timestamp(now)?;
        if current.id != self.current_version_id
            || current.user_id != self.user_id
            || current.created_at > now
            || now < self.updated_at
            || self
                .last_processed_cycle_key
                .as_ref()
                .is_some_and(|k| k.interval() != current.rules.interval())
        {
            return Err(CreditErrorV2::Integrity("current plan context"));
        }
        Ok(())
    }
    fn cas(&self, expected: i64) -> Result<(), CreditErrorV2> {
        if expected != self.revision {
            return Err(CreditErrorV2::Conflict);
        }
        Ok(())
    }
    fn with_version(
        &self,
        current: &CreditPlanVersionV2,
        target: &CreditPlanVersionV2,
        now: i64,
    ) -> Result<Self, CreditErrorV2> {
        if target.id == current.id || target.created_at != now || target.user_id != self.user_id {
            return Err(CreditErrorV2::Integrity("new immutable version"));
        }
        Ok(Self {
            current_version_id: target.id,
            revision: self
                .revision
                .checked_add(1)
                .ok_or(CreditErrorV2::Overflow)?,
            updated_at: now,
            ..self.clone()
        })
    }
    fn skip_current(
        &mut self,
        version: &CreditPlanVersionV2,
        user_enabled: bool,
        now: i64,
    ) -> Result<(), CreditErrorV2> {
        let window = version.rules.window_at(now)?;
        if !self
            .last_processed_cycle_key
            .as_ref()
            .is_some_and(|k| k.already_covers(&window.key))
        {
            self.last_processed_cycle_key = Some(window.key);
        }
        self.next_scheduled_at = (self.enabled && user_enabled).then_some(window.next_at);
        Ok(())
    }
    fn process_current(
        &mut self,
        version: &CreditPlanVersionV2,
        now: i64,
        reason: CreditCycleReasonV2,
    ) -> Result<Option<CreditCycleIntentV2>, CreditErrorV2> {
        let window = version.rules.window_at(now)?;
        self.next_scheduled_at = Some(window.next_at);
        if self
            .last_processed_cycle_key
            .as_ref()
            .is_some_and(|k| k.already_covers(&window.key))
        {
            return Ok(None);
        }
        self.last_processed_cycle_key = Some(window.key.clone());
        Ok(Some(CreditCycleIntentV2 {
            version: version.clone(),
            key: window.key,
            reason,
            executed_at: now,
        }))
    }
    fn scheduled_transition(
        &self,
        mut next: Self,
        execution: Option<CreditCycleIntentV2>,
        now: i64,
    ) -> Result<CreditPlanTransitionV2, CreditErrorV2> {
        if next != *self {
            next.updated_at = now;
        }
        Ok(CreditPlanTransitionV2 {
            plan: next,
            new_version: None,
            execution,
        })
    }
    fn unchanged(&self) -> CreditPlanTransitionV2 {
        CreditPlanTransitionV2 {
            plan: self.clone(),
            new_version: None,
            execution: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditPlanTransitionV2 {
    pub plan: CreditPlanStateV2,
    pub new_version: Option<CreditPlanVersionV2>,
    /// Persist the processed key/schedule only if this intent's posting succeeds.
    pub execution: Option<CreditCycleIntentV2>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreditCycleReasonV2 {
    Scheduled,
    PlanEnabled,
    UserEnabled,
}
impl CreditCycleReasonV2 {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Scheduled => "SCHEDULED",
            Self::PlanEnabled => "PLAN_ENABLED",
            Self::UserEnabled => "USER_ENABLED",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditCycleIntentV2 {
    version: CreditPlanVersionV2,
    key: CreditCycleKeyV2,
    reason: CreditCycleReasonV2,
    executed_at: i64,
}
impl CreditCycleIntentV2 {
    pub fn version(&self) -> &CreditPlanVersionV2 {
        &self.version
    }
    pub fn key(&self) -> &CreditCycleKeyV2 {
        &self.key
    }
    pub const fn reason(&self) -> CreditCycleReasonV2 {
        self.reason
    }
    /// Read the wallet under User→wallet→plan locks; no balance is cached here.
    pub fn post(
        &self,
        wallet: &CreditWalletV2,
        cycle_id: Option<i64>,
    ) -> Result<CreditCyclePostingV2, CreditErrorV2> {
        if wallet.user_id() != self.version.user_id {
            return Err(CreditErrorV2::Integrity("cycle wallet owner"));
        }
        let (grant, _) = self
            .version
            .rules
            .terms()
            .apply(wallet.amounts().available())?;
        let next_wallet = wallet.grant(grant, self.executed_at)?;
        if grant == 0 {
            return Ok(CreditCyclePostingV2 {
                wallet: next_wallet,
                cycle: None,
                transaction: None,
            });
        }
        let cycle = CreditCycleFactV2::from_storage(
            cycle_id.ok_or(CreditErrorV2::Invalid(
                "positive grant needs cycle identity",
            ))?,
            &self.version,
            self.key.clone(),
            wallet.amounts().available(),
            self.reason,
            self.executed_at,
        )?;
        let transaction = CreditTransactionDraftV2::try_new(
            wallet.user_id(),
            CreditTransactionKind::PeriodicGrant,
            grant,
            CreditSourceV2::Cycle(cycle.id),
            self.executed_at,
        )?;
        Ok(CreditCyclePostingV2 {
            wallet: next_wallet,
            cycle: Some(cycle),
            transaction: Some(transaction),
        })
    }
}

/// Seven columns, with no duplicated granted amount or scheduled/created time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditCycleFactV2 {
    id: i64,
    user_id: i64,
    plan_version_id: i64,
    local_cycle_key: CreditCycleKeyV2,
    balance_before_picos: i64,
    execution_reason: CreditCycleReasonV2,
    executed_at: i64,
}
impl CreditCycleFactV2 {
    pub fn from_storage(
        id: i64,
        version: &CreditPlanVersionV2,
        local_cycle_key: CreditCycleKeyV2,
        balance_before_picos: i64,
        execution_reason: CreditCycleReasonV2,
        executed_at: i64,
    ) -> Result<Self, CreditErrorV2> {
        positive_id(id)?;
        timestamp(executed_at)?;
        if version.created_at > executed_at
            || version.rules.window_at(executed_at)?.key != local_cycle_key
            || version.rules.terms().apply(balance_before_picos)?.0 == 0
        {
            return Err(CreditErrorV2::Integrity(
                "cycle rule, key or positive grant",
            ));
        }
        Ok(Self {
            id,
            user_id: version.user_id,
            plan_version_id: version.id,
            local_cycle_key,
            balance_before_picos,
            execution_reason,
            executed_at,
        })
    }
    pub const fn id(&self) -> i64 {
        self.id
    }
    pub const fn user_id(&self) -> i64 {
        self.user_id
    }
    pub const fn plan_version_id(&self) -> i64 {
        self.plan_version_id
    }
    pub fn local_cycle_key(&self) -> &CreditCycleKeyV2 {
        &self.local_cycle_key
    }
    pub const fn balance_before_picos(&self) -> i64 {
        self.balance_before_picos
    }
    pub const fn execution_reason(&self) -> CreditCycleReasonV2 {
        self.execution_reason
    }
    pub const fn executed_at(&self) -> i64 {
        self.executed_at
    }
    pub fn posted_amount(
        &self,
        version: &CreditPlanVersionV2,
        transaction: &CreditTransactionV2,
    ) -> Result<i64, CreditErrorV2> {
        let e = transaction.entry();
        if version.id != self.plan_version_id
            || version.user_id != self.user_id
            || e.user_id() != self.user_id
            || e.source() != CreditSourceV2::Cycle(self.id)
            || e.kind() != CreditTransactionKind::PeriodicGrant
            || e.created_at() != self.executed_at
            || version.rules.terms().apply(self.balance_before_picos)?.0 != e.amount_picos()
        {
            return Err(CreditErrorV2::Integrity("cycle ledger association"));
        }
        Ok(e.amount_picos())
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditCyclePostingV2 {
    pub wallet: CreditWalletV2,
    pub cycle: Option<CreditCycleFactV2>,
    pub transaction: Option<CreditTransactionDraftV2>,
}
