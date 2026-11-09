use super::{FxError, FxFactCandidate, FxRateFact, FxSource};
use crate::system_setting::{SystemSetting, SystemSettingValue};

/// Both dimensions must be captured/read under the setting→current-fact lock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FxStatePair {
    revision: i64,
    current_fact_id: Option<i64>,
}
impl FxStatePair {
    pub fn try_new(revision: i64, current_fact_id: Option<i64>) -> Result<Self, FxError> {
        if revision < 0 || current_fact_id.is_some_and(|id| id <= 0) {
            return Err(FxError::InvalidFact("state pair"));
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
pub struct FxControlState {
    setting: SystemSetting,
    current: Option<FxRateFact>,
}
impl FxControlState {
    pub fn try_new(setting: SystemSetting, current: Option<FxRateFact>) -> Result<Self, FxError> {
        if !matches!(setting.value(), SystemSettingValue::FxAutomaticEnabled(_)) {
            return Err(crate::system_setting::SystemSettingError::WrongKind.into());
        }
        Ok(Self { setting, current })
    }
    pub fn new_installation(now: i64) -> Result<Self, FxError> {
        Self::try_new(
            SystemSetting::initialize(SystemSettingValue::FxAutomaticEnabled(true), now)?,
            None,
        )
    }
    pub const fn setting(&self) -> SystemSetting {
        self.setting
    }
    pub fn current(&self) -> Option<&FxRateFact> {
        self.current.as_ref()
    }
    pub fn automatic_enabled(&self) -> bool {
        self.setting.value() == SystemSettingValue::FxAutomaticEnabled(true)
    }
    pub fn pair(&self) -> FxStatePair {
        FxStatePair {
            revision: self.setting.revision(),
            current_fact_id: self.current.as_ref().map(FxRateFact::id),
        }
    }

    /// Plan only; task 12 must persist setting + appended fact in one transaction.
    pub fn plan_manual(
        &self,
        expected: FxStatePair,
        target: FxFactCandidate,
        adopted_at: i64,
    ) -> Result<FxMutationPlan, FxError> {
        if target.source() != FxSource::Manual {
            return Err(FxError::InvalidFact("manual submission source"));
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
        Ok(FxMutationPlan {
            setting,
            fact_change: self.fact_change(target, adopted_at)?,
            refresh_immediately: false,
        })
    }

    pub fn plan_toggle(
        &self,
        expected: FxStatePair,
        enabled: bool,
        now: i64,
    ) -> Result<FxMutationPlan, FxError> {
        if enabled == self.automatic_enabled() {
            return Ok(self.unchanged());
        }
        self.check_pair(expected)?;
        Ok(FxMutationPlan {
            setting: self.setting.change(
                expected.revision,
                now,
                SystemSettingValue::FxAutomaticEnabled(enabled),
            )?,
            fact_change: FxFactChange::Keep,
            refresh_immediately: enabled,
        })
    }

    pub fn begin_automatic(&self) -> Result<FxAutomaticAttempt, FxError> {
        if !self.automatic_enabled() {
            return Err(FxError::AutomaticDisabled);
        }
        Ok(FxAutomaticAttempt(self.pair()))
    }

    /// Re-read the committed pair after fetching, under the same lock order.
    /// A stale automatic result is discarded even when its value happens to fit.
    pub fn plan_automatic(
        &self,
        attempt: FxAutomaticAttempt,
        target: FxFactCandidate,
        adopted_at: i64,
    ) -> Result<FxAutomaticDecision, FxError> {
        if !self.automatic_enabled() || attempt.0 != self.pair() {
            return Ok(FxAutomaticDecision::Discard);
        }
        if target.source() != FxSource::Ecb {
            return Err(FxError::InvalidFact("automatic submission source"));
        }
        Ok(FxAutomaticDecision::Publish(FxMutationPlan {
            setting: self.setting,
            fact_change: self.fact_change(target, adopted_at)?,
            refresh_immediately: false,
        }))
    }

    fn check_pair(&self, expected: FxStatePair) -> Result<(), FxError> {
        if expected != self.pair() {
            return Err(FxError::StateConflict);
        }
        Ok(())
    }
    fn same_current(&self, target: &FxFactCandidate) -> bool {
        self.current
            .as_ref()
            .is_some_and(|f| f.candidate().same_business_content(target))
    }
    fn fact_change(
        &self,
        candidate: FxFactCandidate,
        adopted_at: i64,
    ) -> Result<FxFactChange, FxError> {
        if self.same_current(&candidate) {
            return Ok(FxFactChange::Keep);
        }
        if adopted_at < 0
            || self
                .current
                .as_ref()
                .is_some_and(|f| adopted_at < f.effective_at())
        {
            return Err(FxError::InvalidFact("adoption time regressed"));
        }
        Ok(FxFactChange::Append(FxFactDraft {
            candidate,
            adopted_at,
            predecessor: self.current.as_ref().map(|f| (f.effective_at(), f.id())),
        }))
    }
    fn unchanged(&self) -> FxMutationPlan {
        FxMutationPlan {
            setting: self.setting,
            fact_change: FxFactChange::Keep,
            refresh_immediately: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FxAutomaticAttempt(FxStatePair);
impl FxAutomaticAttempt {
    pub const fn pair(self) -> FxStatePair {
        self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FxAutomaticDecision {
    Discard,
    Publish(FxMutationPlan),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxMutationPlan {
    setting: SystemSetting,
    fact_change: FxFactChange,
    refresh_immediately: bool,
}
impl FxMutationPlan {
    pub const fn setting(&self) -> SystemSetting {
        self.setting
    }
    pub fn fact_change(&self) -> &FxFactChange {
        &self.fact_change
    }
    pub const fn refresh_immediately(&self) -> bool {
        self.refresh_immediately
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FxFactChange {
    Keep,
    Append(FxFactDraft),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxFactDraft {
    candidate: FxFactCandidate,
    adopted_at: i64,
    predecessor: Option<(i64, i64)>,
}
impl FxFactDraft {
    pub fn materialize(&self, id: i64) -> Result<FxRateFact, FxError> {
        // ORDER BY effective_at DESC, id DESC must make the adopted row current.
        if self
            .predecessor
            .is_some_and(|(time, old_id)| time == self.adopted_at && id <= old_id)
        {
            return Err(FxError::InvalidFact("fact identity order at equal time"));
        }
        FxRateFact::try_new(id, self.candidate.clone(), self.adopted_at)
    }
}
