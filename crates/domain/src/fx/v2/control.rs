use super::{FxErrorV2, FxFactCandidateV2, FxRateFactV2, FxSourceV2};
use crate::system_setting::{SystemSetting, SystemSettingValue};

/// Both dimensions must be captured/read under the setting→current-fact lock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FxStatePairV2 {
    revision: i64,
    current_fact_id: Option<i64>,
}
impl FxStatePairV2 {
    pub fn try_new(revision: i64, current_fact_id: Option<i64>) -> Result<Self, FxErrorV2> {
        if revision < 0 || current_fact_id.is_some_and(|id| id <= 0) {
            return Err(FxErrorV2::InvalidFact("state pair"));
        }
        Ok(Self {
            revision,
            current_fact_id,
        })
    }
    pub const fn revision(self) -> i64 {
        self.revision
    }
    pub const fn current_fact_id(self) -> Option<i64> {
        self.current_fact_id
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxControlStateV2 {
    setting: SystemSetting,
    current: Option<FxRateFactV2>,
}
impl FxControlStateV2 {
    pub fn try_new(
        setting: SystemSetting,
        current: Option<FxRateFactV2>,
    ) -> Result<Self, FxErrorV2> {
        if !matches!(setting.value(), SystemSettingValue::FxAutomaticEnabled(_)) {
            return Err(crate::system_setting::SystemSettingError::WrongKind.into());
        }
        Ok(Self { setting, current })
    }
    pub fn new_installation(now: i64) -> Result<Self, FxErrorV2> {
        Self::try_new(
            SystemSetting::initialize(SystemSettingValue::FxAutomaticEnabled(true), now)?,
            None,
        )
    }
    pub const fn setting(&self) -> SystemSetting {
        self.setting
    }
    pub fn current(&self) -> Option<&FxRateFactV2> {
        self.current.as_ref()
    }
    pub fn automatic_enabled(&self) -> bool {
        self.setting.value() == SystemSettingValue::FxAutomaticEnabled(true)
    }
    pub fn pair(&self) -> FxStatePairV2 {
        FxStatePairV2 {
            revision: self.setting.revision(),
            current_fact_id: self.current.as_ref().map(FxRateFactV2::id),
        }
    }

    /// Plan only; task 12 must persist setting + appended fact in one transaction.
    pub fn plan_manual(
        &self,
        expected: FxStatePairV2,
        target: FxFactCandidateV2,
        adopted_at: i64,
    ) -> Result<FxMutationPlanV2, FxErrorV2> {
        if target.source() != FxSourceV2::Manual {
            return Err(FxErrorV2::InvalidFact("manual submission source"));
        }
        let same = self.same_current(&target);
        // Complete target includes the disabled switch. This is checked before
        // CAS so a retry can return the already committed result unchanged.
        if same && !self.automatic_enabled() {
            return Ok(self.unchanged());
        }
        self.check_pair(expected)?;
        let setting = if self.automatic_enabled() {
            self.setting.change(
                expected.revision,
                adopted_at,
                SystemSettingValue::FxAutomaticEnabled(false),
            )?
        } else {
            self.setting
        };
        Ok(FxMutationPlanV2 {
            setting,
            fact_change: self.fact_change(target, adopted_at)?,
            refresh_immediately: false,
        })
    }

    pub fn plan_toggle(
        &self,
        expected: FxStatePairV2,
        enabled: bool,
        now: i64,
    ) -> Result<FxMutationPlanV2, FxErrorV2> {
        if enabled == self.automatic_enabled() {
            return Ok(self.unchanged());
        }
        self.check_pair(expected)?;
        Ok(FxMutationPlanV2 {
            setting: self.setting.change(
                expected.revision,
                now,
                SystemSettingValue::FxAutomaticEnabled(enabled),
            )?,
            fact_change: FxFactChangeV2::Keep,
            refresh_immediately: enabled,
        })
    }

    pub fn begin_automatic(&self) -> Result<FxAutomaticAttemptV2, FxErrorV2> {
        if !self.automatic_enabled() {
            return Err(FxErrorV2::AutomaticDisabled);
        }
        Ok(FxAutomaticAttemptV2(self.pair()))
    }

    /// Re-read the committed pair after fetching, under the same lock order.
    /// A stale automatic result is discarded even when its value happens to fit.
    pub fn plan_automatic(
        &self,
        attempt: FxAutomaticAttemptV2,
        target: FxFactCandidateV2,
        adopted_at: i64,
    ) -> Result<FxAutomaticDecisionV2, FxErrorV2> {
        if !self.automatic_enabled() || attempt.0 != self.pair() {
            return Ok(FxAutomaticDecisionV2::Discard);
        }
        if target.source() != FxSourceV2::Ecb {
            return Err(FxErrorV2::InvalidFact("automatic submission source"));
        }
        Ok(FxAutomaticDecisionV2::Publish(FxMutationPlanV2 {
            setting: self.setting,
            fact_change: self.fact_change(target, adopted_at)?,
            refresh_immediately: false,
        }))
    }

    fn check_pair(&self, expected: FxStatePairV2) -> Result<(), FxErrorV2> {
        if expected != self.pair() {
            return Err(FxErrorV2::StateConflict);
        }
        Ok(())
    }
    fn same_current(&self, target: &FxFactCandidateV2) -> bool {
        self.current
            .as_ref()
            .is_some_and(|f| f.candidate().same_business_content(target))
    }
    fn fact_change(
        &self,
        candidate: FxFactCandidateV2,
        adopted_at: i64,
    ) -> Result<FxFactChangeV2, FxErrorV2> {
        if self.same_current(&candidate) {
            return Ok(FxFactChangeV2::Keep);
        }
        if adopted_at < 0
            || self
                .current
                .as_ref()
                .is_some_and(|f| adopted_at < f.effective_at())
        {
            return Err(FxErrorV2::InvalidFact("adoption time regressed"));
        }
        Ok(FxFactChangeV2::Append(FxFactDraftV2 {
            candidate,
            adopted_at,
            predecessor: self.current.as_ref().map(|f| (f.effective_at(), f.id())),
        }))
    }
    fn unchanged(&self) -> FxMutationPlanV2 {
        FxMutationPlanV2 {
            setting: self.setting,
            fact_change: FxFactChangeV2::Keep,
            refresh_immediately: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FxAutomaticAttemptV2(FxStatePairV2);
impl FxAutomaticAttemptV2 {
    pub const fn pair(self) -> FxStatePairV2 {
        self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FxAutomaticDecisionV2 {
    Discard,
    Publish(FxMutationPlanV2),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxMutationPlanV2 {
    setting: SystemSetting,
    fact_change: FxFactChangeV2,
    refresh_immediately: bool,
}
impl FxMutationPlanV2 {
    pub const fn setting(&self) -> SystemSetting {
        self.setting
    }
    pub fn fact_change(&self) -> &FxFactChangeV2 {
        &self.fact_change
    }
    pub const fn refresh_immediately(&self) -> bool {
        self.refresh_immediately
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FxFactChangeV2 {
    Keep,
    Append(FxFactDraftV2),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxFactDraftV2 {
    candidate: FxFactCandidateV2,
    adopted_at: i64,
    predecessor: Option<(i64, i64)>,
}
impl FxFactDraftV2 {
    pub fn materialize(&self, id: i64) -> Result<FxRateFactV2, FxErrorV2> {
        // ORDER BY effective_at DESC, id DESC must make the adopted row current.
        if self
            .predecessor
            .is_some_and(|(time, old_id)| time == self.adopted_at && id <= old_id)
        {
            return Err(FxErrorV2::InvalidFact("fact identity order at equal time"));
        }
        FxRateFactV2::try_new(id, self.candidate.clone(), self.adopted_at)
    }
}
