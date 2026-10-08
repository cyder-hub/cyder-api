//! Evidence-only operator projections. One REQUEST owns all effective leaves;
//! COMPONENT owns only matching components, with distinct parent-request counts.
//! No current catalog lookup, pricing, ledger mutation, or tool timing inference.

mod money;
mod projection;
mod usage;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::{
    StatisticsArithmeticError, TokenTotals,
    self_statistics::{
        SelfStatisticsError, SelfStatisticsFrozenModel, SelfStatisticsGroup,
        SelfStatisticsGrouping, SelfStatisticsLabel, SelfStatisticsUsageQuantity,
        SelfStatisticsWalletObservation, self_token_totals,
    },
};
use crate::{
    channel::ChannelApiId,
    enums::{ActualResponseMode, DownstreamProtocol, RequestOperation, RequestRecordStatus},
    usage::v2::{MAX_QUANTITIES_PER_COMPONENT, MAX_USAGE_COMPONENTS, UsageComponentRole},
};

pub use money::*;
pub use projection::*;
pub use usage::*;
pub type OperationsGrouping = SelfStatisticsGrouping;
pub type OperationsGroup = SelfStatisticsGroup;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OperationsView {
    #[default]
    Request,
    Component,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OperationsMoneyMetric {
    #[default]
    Valuation,
    Cost,
    WalletDebit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OperationsTrafficSource {
    Traffic,
    FormalDiagnostic,
    Unknown,
}

/// Stable identities and optional names from the source snapshot. Missing old
/// labels stay missing; removal or a rename in today's catalog has no effect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationsFrozenIdentity {
    pub id: i64,
    pub name: Option<String>,
}

impl OperationsFrozenIdentity {
    pub fn validate(&self) -> Result<(), OperationsError> {
        if self.id <= 0
            || self
                .name
                .as_ref()
                // Provider/Key limits count characters; valid Unicode names
                // can exceed 256 UTF-8 bytes. The shared label bound also
                // covers retained model names without changing their text.
                .is_some_and(|n| n.is_empty() || n.chars().nth(256).is_some())
        {
            return Err(OperationsError::InvalidIdentity);
        }
        Ok(())
    }
    fn label(&self, dimensions: &OperationsDimensions) -> Option<SelfStatisticsLabel> {
        self.name.as_ref().map(|name| SelfStatisticsLabel {
            received_at: dimensions.received_at,
            request_record_id: dimensions.request_record_id,
            name: name.clone(),
        })
    }
    pub fn from_personal(model: &SelfStatisticsFrozenModel) -> Self {
        Self {
            id: model.id,
            name: Some(model.name.clone()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationsDimensions {
    pub request_record_id: i64,
    pub received_at: i64,
    pub user: Option<OperationsFrozenIdentity>,
    pub api_key: Option<OperationsFrozenIdentity>,
    pub logical_model: Option<OperationsFrozenIdentity>,
    pub protocol: DownstreamProtocol,
    pub operation: RequestOperation,
    pub status: RequestRecordStatus,
    pub response_mode: Option<ActualResponseMode>,
    pub source: OperationsTrafficSource,
    pub failure_category: Option<super::quality::QualityFailureCategory>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationsComponentInput {
    pub ordinal: u16,
    pub role: UsageComponentRole,
    pub model: Option<OperationsFrozenIdentity>,
    pub provider: Option<OperationsFrozenIdentity>,
    pub channel_api: Option<ChannelApiId>,
    pub quantities: Vec<SelfStatisticsUsageQuantity>,
    pub valuation: OperationsMoneyObservation,
    pub cost: OperationsMoneyObservation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationsComponent {
    pub(super) input: OperationsComponentInput,
    pub(super) tokens: TokenTotals,
    pub(super) usage: OperationsUsageTotals,
}

impl OperationsComponent {
    pub fn try_new(input: OperationsComponentInput) -> Result<Self, OperationsError> {
        if input.quantities.len() > MAX_QUANTITIES_PER_COMPONENT {
            return Err(OperationsError::InvalidUsage);
        }
        for identity in input.model.iter().chain(&input.provider) {
            identity.validate()?;
        }
        for quantity in &input.quantities {
            if quantity.component_ordinal != input.ordinal || quantity.key.validate().is_err() {
                return Err(OperationsError::InvalidUsage);
            }
        }
        input.valuation.validate()?;
        input.cost.validate()?;
        let tokens = self_token_totals(input.quantities.iter().copied())?;
        let usage = OperationsUsageTotals::from_quantities(&input.quantities)?;
        Ok(Self {
            input,
            tokens,
            usage,
        })
    }
    pub fn identity(&self) -> &OperationsComponentInput {
        &self.input
    }
    pub const fn tokens(&self) -> TokenTotals {
        self.tokens
    }
    pub fn usage(&self) -> &OperationsUsageTotals {
        &self.usage
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationsRequest {
    pub(super) dimensions: OperationsDimensions,
    pub(super) components: Vec<OperationsComponent>,
    pub(super) wallet: SelfStatisticsWalletObservation,
}

impl OperationsRequest {
    pub fn try_new(
        dimensions: OperationsDimensions,
        mut components: Vec<OperationsComponent>,
        wallet: SelfStatisticsWalletObservation,
    ) -> Result<Self, OperationsError> {
        if dimensions.request_record_id <= 0 || dimensions.received_at < 0 {
            return Err(OperationsError::InvalidIdentity);
        }
        for identity in dimensions
            .user
            .iter()
            .chain(&dimensions.api_key)
            .chain(&dimensions.logical_model)
        {
            identity.validate()?;
        }
        if components.len() > MAX_USAGE_COMPONENTS {
            return Err(OperationsError::InvalidComponents);
        }
        components.sort_by_key(|c| c.input.ordinal);
        if components
            .windows(2)
            .any(|pair| pair[0].input.ordinal == pair[1].input.ordinal)
            || components
                .iter()
                .filter(|c| c.input.role == UsageComponentRole::Primary)
                .count()
                > 1
        {
            return Err(OperationsError::InvalidComponents);
        }
        if dimensions.user.is_none() && matches!(wallet, SelfStatisticsWalletObservation::Debit(_))
        {
            return Err(OperationsError::UntrustedWalletOwner);
        }
        Ok(Self {
            dimensions,
            components,
            wallet,
        })
    }
    pub fn dimensions(&self) -> &OperationsDimensions {
        &self.dimensions
    }
    pub fn components(&self) -> &[OperationsComponent] {
        &self.components
    }
    pub fn primary(&self) -> Option<&OperationsComponent> {
        self.components
            .iter()
            .find(|c| c.input.role == UsageComponentRole::Primary)
    }
}

/// Physical model, Provider and API apply to PRIMARY in REQUEST and to the
/// matched component in COMPONENT. Parent PRIMARY/Logical and User/Key filters
/// remain conjunctive in both views; none is silently dropped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OperationsFilters {
    pub user_id: Option<i64>,
    pub api_key_id: Option<i64>,
    pub physical_model_id: Option<i64>,
    pub primary_model_id: Option<i64>,
    pub logical_model_id: Option<i64>,
    pub provider_id: Option<i64>,
    pub channel_api: Option<ChannelApiId>,
    pub protocol: Option<DownstreamProtocol>,
    pub operation: Option<RequestOperation>,
    pub status: Option<RequestRecordStatus>,
    pub response_mode: Option<ActualResponseMode>,
    pub source: Option<OperationsTrafficSource>,
    pub failure_category: Option<super::quality::QualityFailureCategory>,
}

impl OperationsFilters {
    pub fn validate(self) -> Result<Self, OperationsError> {
        if [
            self.user_id,
            self.api_key_id,
            self.physical_model_id,
            self.primary_model_id,
            self.logical_model_id,
            self.provider_id,
        ]
        .into_iter()
        .flatten()
        .any(|id| id <= 0)
        {
            return Err(OperationsError::InvalidIdentity);
        }
        Ok(self)
    }
    pub fn matches_request(self, request: &OperationsRequest) -> bool {
        let d = &request.dimensions;
        let identity = |filter: Option<i64>, actual: Option<&OperationsFrozenIdentity>| {
            filter.is_none_or(|id| actual.is_some_and(|v| v.id == id))
        };
        identity(self.user_id, d.user.as_ref())
            && identity(self.api_key_id, d.api_key.as_ref())
            && identity(self.logical_model_id, d.logical_model.as_ref())
            && identity(
                self.primary_model_id,
                request.primary().and_then(|c| c.input.model.as_ref()),
            )
            && self.protocol.is_none_or(|v| v == d.protocol)
            && self.operation.is_none_or(|v| v == d.operation)
            && self.status.is_none_or(|v| v == d.status)
            && self
                .response_mode
                .is_none_or(|v| Some(v) == d.response_mode)
            && self.source.is_none_or(|v| v == d.source)
            && self
                .failure_category
                .is_none_or(|v| Some(v) == d.failure_category)
    }
    pub fn matches_component(self, component: Option<&OperationsComponent>) -> bool {
        let identity = |filter: Option<i64>, actual: Option<&OperationsFrozenIdentity>| {
            filter.is_none_or(|id| actual.is_some_and(|v| v.id == id))
        };
        identity(
            self.physical_model_id,
            component.and_then(|c| c.input.model.as_ref()),
        ) && identity(
            self.provider_id,
            component.and_then(|c| c.input.provider.as_ref()),
        ) && self
            .channel_api
            .is_none_or(|id| component.and_then(|c| c.input.channel_api) == Some(id))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OperationsSelection {
    pub view: OperationsView,
    pub grouping: OperationsGrouping,
    pub money_metric: OperationsMoneyMetric,
    pub filters: OperationsFilters,
}
impl OperationsSelection {
    pub fn validate(self) -> Result<Self, OperationsError> {
        self.filters.validate()?;
        if self.view == OperationsView::Component
            && self.money_metric == OperationsMoneyMetric::WalletDebit
        {
            return Err(OperationsError::ComponentWalletDebit);
        }
        Ok(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum OperationsError {
    #[error("invalid frozen operations identity")]
    InvalidIdentity,
    #[error("component identities must be bounded and unique with at most one PRIMARY")]
    InvalidComponents,
    #[error("usage must be valid and belong to the frozen component")]
    InvalidUsage,
    #[error("invalid source monetary observation or FX coverage")]
    InvalidMoney,
    #[error("verified wallet debit requires a persisted User owner")]
    UntrustedWalletOwner,
    #[error("WALLET_DEBIT is available only in REQUEST view")]
    ComponentWalletDebit,
    #[error(transparent)]
    Arithmetic(#[from] StatisticsArithmeticError),
    #[error(transparent)]
    Personal(#[from] SelfStatisticsError),
}

#[cfg(test)]
mod tests;
