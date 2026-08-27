use crate::schema::enum_def::ModelKind;

use super::{CardState, CurrencyCode};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RateCardVersionFeature {
    HasDraft,
    HasCurrent,
    HasFuture,
    HasHistory,
    NoPublished,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RateCardBindingState {
    Bound,
    Unbound,
}

#[derive(Clone, Debug, Default)]
pub struct RateCardListFilter {
    pub name: Option<String>,
    pub model_kind: Option<ModelKind>,
    pub currency: Option<CurrencyCode>,
    pub state: Option<CardState>,
    pub version_features: Vec<RateCardVersionFeature>,
    pub binding_state: Option<RateCardBindingState>,
    pub model_id: Option<i64>,
    pub offset: i64,
    pub limit: i64,
}
