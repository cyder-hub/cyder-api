//! User-owned model access. Group rules are the only current model grants;
//! historical API-key ACLs do not participate in these decisions.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GroupAction {
    Allow,
    Deny,
}

impl GroupAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "ALLOW",
            Self::Deny => "DENY",
        }
    }

    pub fn parse(value: &str) -> Result<Self, UserGroupError> {
        match value {
            "ALLOW" => Ok(Self::Allow),
            "DENY" => Ok(Self::Deny),
            _ => Err(UserGroupError::InvalidState),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(
    tag = "target_kind",
    content = "target_id",
    rename_all = "SCREAMING_SNAKE_CASE"
)]
pub enum GroupRuleTarget {
    Provider(i64),
    Model(i64),
    LogicalModel(i64),
}

impl GroupRuleTarget {
    pub fn try_new(self) -> Result<Self, UserGroupError> {
        let id = match self {
            Self::Provider(id) | Self::Model(id) | Self::LogicalModel(id) => id,
        };
        if id <= 0 {
            return Err(UserGroupError::InvalidId);
        }
        Ok(self)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupModelRule {
    pub effect: GroupAction,
    pub target: GroupRuleTarget,
}

impl GroupModelRule {
    pub fn try_new(effect: GroupAction, target: GroupRuleTarget) -> Result<Self, UserGroupError> {
        Ok(Self {
            effect,
            target: target.try_new()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserGroupState {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub default_action: GroupAction,
    pub is_enabled: bool,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub deleted_at: Option<i64>,
}

impl UserGroupState {
    pub fn validate(&self) -> Result<(), UserGroupError> {
        if self.id <= 0 {
            return Err(UserGroupError::InvalidId);
        }
        if self.name.trim().is_empty() || self.name != self.name.trim() {
            return Err(UserGroupError::InvalidName);
        }
        if self.revision < 0
            || self.created_at < 0
            || self.updated_at < self.created_at
            || self
                .deleted_at
                .is_some_and(|deleted_at| deleted_at < self.created_at)
        {
            return Err(UserGroupError::InvalidState);
        }
        Ok(())
    }

    pub const fn is_active(&self) -> bool {
        self.is_enabled && self.deleted_at.is_none()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserGroup {
    pub state: UserGroupState,
    pub rules: Vec<GroupModelRule>,
}

impl UserGroup {
    pub fn try_new(
        state: UserGroupState,
        rules: Vec<GroupModelRule>,
    ) -> Result<Self, UserGroupError> {
        state.validate()?;
        let mut seen = HashSet::new();
        for rule in &rules {
            rule.target.try_new()?;
            if !seen.insert((rule.effect, rule.target)) {
                return Err(UserGroupError::DuplicateRule);
            }
        }
        Ok(Self { state, rules })
    }
}

/// An incremental current membership command, with no authorization version.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MembershipDelta {
    pub add_group_ids: Vec<i64>,
    pub remove_group_ids: Vec<i64>,
}

impl MembershipDelta {
    pub fn validate(&self) -> Result<(), UserGroupError> {
        if self
            .add_group_ids
            .iter()
            .chain(&self.remove_group_ids)
            .any(|id| *id <= 0)
        {
            return Err(UserGroupError::InvalidId);
        }
        let add: HashSet<_> = self.add_group_ids.iter().collect();
        if self.remove_group_ids.iter().any(|id| add.contains(id)) {
            return Err(UserGroupError::OverlappingMembershipDelta);
        }
        Ok(())
    }
    pub fn apply_to(&self, current: &[i64]) -> Result<Vec<i64>, UserGroupError> {
        self.validate()?;
        let mut result: std::collections::BTreeSet<i64> = current.iter().copied().collect();
        for id in &self.remove_group_ids {
            result.remove(id);
        }
        result.extend(self.add_group_ids.iter().copied());
        Ok(result.into_iter().collect())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UserGroupMember {
    pub user_id: i64,
    pub group_id: i64,
}

impl UserGroupMember {
    pub fn try_new(user_id: i64, group_id: i64) -> Result<Self, UserGroupError> {
        if user_id <= 0 || group_id <= 0 {
            return Err(UserGroupError::InvalidId);
        }
        Ok(Self { user_id, group_id })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PhysicalModelIdentity {
    pub provider_id: i64,
    pub model_id: i64,
}

impl PhysicalModelIdentity {
    pub fn try_new(provider_id: i64, model_id: i64) -> Result<Self, UserGroupError> {
        if provider_id <= 0 || model_id <= 0 {
            return Err(UserGroupError::InvalidId);
        }
        Ok(Self {
            provider_id,
            model_id,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelAccessTarget {
    Direct(PhysicalModelIdentity),
    Logical {
        logical_model_id: i64,
        physical: PhysicalModelIdentity,
    },
}

impl ModelAccessTarget {
    pub fn logical(
        logical_model_id: i64,
        physical: PhysicalModelIdentity,
    ) -> Result<Self, UserGroupError> {
        if logical_model_id <= 0 {
            return Err(UserGroupError::InvalidId);
        }
        Ok(Self::Logical {
            logical_model_id,
            physical,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerDecision {
    ExplicitDeny,
    ExplicitAllow,
    DefaultAllow,
    Deny,
}

impl LayerDecision {
    pub const fn is_allowed(self) -> bool {
        matches!(self, Self::ExplicitAllow | Self::DefaultAllow)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelAccessDecision {
    pub physical: LayerDecision,
    pub logical: Option<LayerDecision>,
}

impl ModelAccessDecision {
    pub fn is_allowed(self) -> bool {
        match self.logical {
            Some(logical) => logical.is_allowed() && self.physical != LayerDecision::ExplicitDeny,
            None => self.physical.is_allowed(),
        }
    }
}

/// Evaluate an already identified User against one consistent group/member snapshot.
/// Provider and physical Model matches share one precedence decision; a logical
/// entry must be independently granted and then passes through a target's silent
/// denial. Explicit Provider/Model denial still blocks it; direct access and
/// independently selected tools receive no grant from a Logical entry.
pub fn evaluate_user_model_access(
    user_id: i64,
    members: &[UserGroupMember],
    groups: &[UserGroup],
    target: ModelAccessTarget,
) -> ModelAccessDecision {
    let (physical, logical_id) = match target {
        ModelAccessTarget::Direct(physical) => (physical, None),
        ModelAccessTarget::Logical {
            logical_model_id,
            physical,
        } => (physical, Some(logical_model_id)),
    };
    let active_groups = groups.iter().filter(|group| {
        group.state.is_active()
            && members
                .iter()
                .any(|member| member.user_id == user_id && member.group_id == group.state.id)
    });
    let mut physical_matches = LayerMatches::default();
    let mut logical_matches = LayerMatches::default();
    for group in active_groups {
        physical_matches.observe_default(group.state.default_action);
        logical_matches.observe_default(group.state.default_action);
        for rule in &group.rules {
            match rule.target {
                GroupRuleTarget::Provider(id) if id == physical.provider_id => {
                    physical_matches.observe_rule(rule.effect);
                }
                GroupRuleTarget::Model(id) if id == physical.model_id => {
                    physical_matches.observe_rule(rule.effect);
                }
                GroupRuleTarget::LogicalModel(id) if Some(id) == logical_id => {
                    logical_matches.observe_rule(rule.effect);
                }
                _ => {}
            }
        }
    }
    ModelAccessDecision {
        physical: physical_matches.decision(),
        logical: logical_id.map(|_| logical_matches.decision()),
    }
}

#[derive(Default)]
struct LayerMatches {
    explicit_deny: bool,
    explicit_allow: bool,
    default_allow: bool,
}

impl LayerMatches {
    fn observe_default(&mut self, action: GroupAction) {
        self.default_allow |= action == GroupAction::Allow;
    }

    fn observe_rule(&mut self, action: GroupAction) {
        match action {
            GroupAction::Allow => self.explicit_allow = true,
            GroupAction::Deny => self.explicit_deny = true,
        }
    }

    fn decision(&self) -> LayerDecision {
        if self.explicit_deny {
            LayerDecision::ExplicitDeny
        } else if self.explicit_allow {
            LayerDecision::ExplicitAllow
        } else if self.default_allow {
            LayerDecision::DefaultAllow
        } else {
            LayerDecision::Deny
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum UserGroupError {
    #[error("User group, member, or model target ID is invalid")]
    InvalidId,
    #[error("User group name must contain text without outer whitespace")]
    InvalidName,
    #[error("User group state or revision is invalid")]
    InvalidState,
    #[error("User group has a duplicate effect and model target")]
    DuplicateRule,
    #[error("membership additions and removals overlap")]
    OverlappingMembershipDelta,
}

#[cfg(test)]
mod tests;
