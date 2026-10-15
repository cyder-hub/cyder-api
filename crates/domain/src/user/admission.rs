use super::{UserError, UserGovernancePolicy};
use serde::Serialize;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct UserAdmissionPolicyDraft {
    pub rate_limit_rpm: Option<i32>,
    pub max_concurrent_requests: Option<i32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserAdmissionPolicyState {
    pub user_id: i64,
    pub rate_limit_rpm: Option<i32>,
    pub max_concurrent_requests: Option<i32>,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserAdmissionPolicy {
    governance: UserGovernancePolicy,
    revision: i64,
    created_at: i64,
    updated_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserAdmissionPolicyPlan {
    Noop,
    Update {
        expected_revision: i64,
        next: UserAdmissionPolicy,
    },
}

impl UserAdmissionPolicy {
    pub fn create(
        user_id: i64,
        now_ms: i64,
        draft: UserAdmissionPolicyDraft,
    ) -> Result<Self, UserError> {
        Self::from_state(UserAdmissionPolicyState {
            user_id,
            rate_limit_rpm: draft.rate_limit_rpm,
            max_concurrent_requests: draft.max_concurrent_requests,
            revision: 1,
            created_at: now_ms,
            updated_at: now_ms,
        })
    }

    pub fn from_state(state: UserAdmissionPolicyState) -> Result<Self, UserError> {
        let governance = UserGovernancePolicy::try_new(
            state.user_id,
            state.rate_limit_rpm,
            state.max_concurrent_requests,
        )?;
        if state.revision < 0 || state.created_at < 0 || state.updated_at < state.created_at {
            return Err(UserError::InvalidState);
        }
        Ok(Self {
            governance,
            revision: state.revision,
            created_at: state.created_at,
            updated_at: state.updated_at,
        })
    }

    pub const fn governance(self) -> UserGovernancePolicy {
        self.governance
    }
    pub const fn user_id(self) -> i64 {
        self.governance.user_id()
    }
    pub const fn revision(self) -> i64 {
        self.revision
    }
    pub const fn state(self) -> UserAdmissionPolicyState {
        UserAdmissionPolicyState {
            user_id: self.user_id(),
            rate_limit_rpm: self.governance.rate_limit_rpm(),
            max_concurrent_requests: self.governance.max_concurrent_requests(),
            revision: self.revision,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }

    pub fn plan_update(
        self,
        expected_revision: i64,
        now_ms: i64,
        draft: UserAdmissionPolicyDraft,
    ) -> Result<UserAdmissionPolicyPlan, UserError> {
        if expected_revision != self.revision {
            return Err(UserError::RevisionConflict);
        }
        if now_ms < self.updated_at {
            return Err(UserError::InvalidState);
        }
        let governance = UserGovernancePolicy::try_new(
            self.user_id(),
            draft.rate_limit_rpm,
            draft.max_concurrent_requests,
        )?;
        if governance == self.governance {
            return Ok(UserAdmissionPolicyPlan::Noop);
        }
        let revision = self.revision.checked_add(1).ok_or(UserError::Overflow)?;
        Ok(UserAdmissionPolicyPlan::Update {
            expected_revision,
            next: Self {
                governance,
                revision,
                created_at: self.created_at,
                updated_at: now_ms,
            },
        })
    }
}

/// Both persisted owners participate in the admission fence. Neither counter
/// can replace the other when an account is disabled or its limits change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct UserGovernanceRevision {
    user_revision: i64,
    policy_revision: i64,
}

impl UserGovernanceRevision {
    pub fn try_new(user_revision: i64, policy_revision: i64) -> Result<Self, UserError> {
        if user_revision < 0 || policy_revision < 0 {
            return Err(UserError::InvalidState);
        }
        Ok(Self {
            user_revision,
            policy_revision,
        })
    }
    pub const fn user_revision(self) -> i64 {
        self.user_revision
    }
    pub const fn policy_revision(self) -> i64 {
        self.policy_revision
    }
    pub const fn covers(self, other: Self) -> bool {
        self.user_revision >= other.user_revision && self.policy_revision >= other.policy_revision
    }
}

impl fmt::Display for UserGovernanceRevision {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "user={}, policy={}",
            self.user_revision, self.policy_revision
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn limits(rpm: Option<i32>, concurrency: Option<i32>) -> UserAdmissionPolicyDraft {
        UserAdmissionPolicyDraft {
            rate_limit_rpm: rpm,
            max_concurrent_requests: concurrency,
        }
    }
    #[test]
    fn admission_revision_changes_only_for_changed_valid_limits() {
        let policy =
            UserAdmissionPolicy::create(9, 1_800_000_000_123, limits(Some(3), Some(1))).unwrap();
        assert_eq!(policy.revision(), 1);
        assert_eq!(
            policy.plan_update(1, 1_800_000_000_456, limits(Some(3), Some(1))),
            Ok(UserAdmissionPolicyPlan::Noop)
        );
        let UserAdmissionPolicyPlan::Update { next, .. } = policy
            .plan_update(1, 1_800_000_000_456, limits(None, Some(2)))
            .unwrap()
        else {
            panic!("changed limits");
        };
        assert_eq!(next.revision(), 2);
        assert_eq!(next.state().created_at, policy.state().created_at);
        assert_eq!(next.state().updated_at, 1_800_000_000_456);
        assert_eq!(
            next.plan_update(1, 1_800_000_000_456, limits(Some(10), None)),
            Err(UserError::RevisionConflict)
        );
        assert_eq!(
            next.plan_update(2, 1_800_000_000_455, limits(None, None)),
            Err(UserError::InvalidState)
        );
    }
    #[test]
    fn admission_rejects_invalid_state_and_checked_revision_overflow() {
        for invalid in [limits(Some(0), None), limits(None, Some(-1))] {
            assert!(UserAdmissionPolicy::create(9, 123, invalid).is_err());
        }
        let policy = UserAdmissionPolicy::from_state(UserAdmissionPolicyState {
            user_id: 9,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
            revision: i64::MAX,
            created_at: 123,
            updated_at: 123,
        })
        .unwrap();
        assert_eq!(
            policy.plan_update(i64::MAX, 124, limits(Some(1), None)),
            Err(UserError::Overflow)
        );
        assert_eq!(
            policy.plan_update(i64::MAX, 124, limits(None, None)),
            Ok(UserAdmissionPolicyPlan::Noop)
        );
        assert!(UserAdmissionPolicy::create(9, -1, limits(None, None)).is_err());
        assert!(UserAdmissionPolicy::create(0, 123, limits(None, None)).is_err());
    }
    #[test]
    fn governance_revision_requires_both_owners_for_freshness() {
        let current = UserGovernanceRevision::try_new(3, 8).unwrap();
        assert!(current.covers(UserGovernanceRevision::try_new(2, 8).unwrap()));
        assert!(!current.covers(UserGovernanceRevision::try_new(4, 8).unwrap()));
        assert!(!current.covers(UserGovernanceRevision::try_new(3, 9).unwrap()));
        assert!(UserGovernanceRevision::try_new(-1, 0).is_err());
    }
}
