//! Request-local upstream snapshots. Identity evidence never crosses the DTO boundary.
use std::{cmp::Ordering, collections::BTreeMap};

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::{ProviderBalanceAmount, ProviderBalanceAmountError};
use crate::cost::rate_card::CurrencyCode;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AllowanceStatus {
    Success,
    Partial,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AllowanceErrorCode {
    CredentialUnavailable,
    ProxyNotConfigured,
    AuthFailed,
    QueryPermissionDenied,
    RateLimited,
    ContextChanged,
    ProviderDisabled,
    NoEnabledCredentials,
    UnsupportedChannel,
    Timeout,
    ConnectError,
    UpstreamHttpError,
    ResponseTooLarge,
    UnsupportedEncoding,
    InvalidJson,
    InvalidResponse,
    UpstreamBusinessError,
    Cancelled,
    InternalError,
    SumOverflow,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AllowanceError {
    pub code: AllowanceErrorCode,
    message: &'static str,
    pub http_status: Option<u16>,
}

impl AllowanceError {
    pub const fn new(code: AllowanceErrorCode) -> Self {
        Self {
            code,
            message: match code {
                AllowanceErrorCode::CredentialUnavailable => "credential is unavailable",
                AllowanceErrorCode::ProxyNotConfigured => "network proxy is not configured",
                AllowanceErrorCode::AuthFailed => "upstream authentication failed",
                AllowanceErrorCode::QueryPermissionDenied => "upstream query permission denied",
                AllowanceErrorCode::RateLimited => "upstream rate limit reached",
                AllowanceErrorCode::ContextChanged => "query configuration changed",
                AllowanceErrorCode::ProviderDisabled => "provider is disabled",
                AllowanceErrorCode::NoEnabledCredentials => "no enabled credentials",
                AllowanceErrorCode::UnsupportedChannel => {
                    "channel does not support allowance queries"
                }
                AllowanceErrorCode::Timeout => "allowance query timed out",
                AllowanceErrorCode::ConnectError => "upstream connection failed",
                AllowanceErrorCode::UpstreamHttpError => "upstream returned a non-success status",
                AllowanceErrorCode::ResponseTooLarge => "upstream response is too large",
                AllowanceErrorCode::UnsupportedEncoding => {
                    "upstream response encoding is unsupported"
                }
                AllowanceErrorCode::InvalidJson => "upstream response is not valid JSON",
                AllowanceErrorCode::InvalidResponse => {
                    "upstream response does not match the contract"
                }
                AllowanceErrorCode::UpstreamBusinessError => "upstream operation failed",
                AllowanceErrorCode::Cancelled => "allowance query was cancelled",
                AllowanceErrorCode::InternalError => "allowance query failed",
                AllowanceErrorCode::SumOverflow => "allowance sum cannot be represented exactly",
            },
            http_status: None,
        }
    }

    pub const fn upstream_status(status: u16) -> Self {
        let mut error = Self::new(match status {
            401 => AllowanceErrorCode::AuthFailed,
            403 => AllowanceErrorCode::QueryPermissionDenied,
            429 => AllowanceErrorCode::RateLimited,
            _ => AllowanceErrorCode::UpstreamHttpError,
        });
        error.http_status = Some(status);
        error
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AllowanceScope {
    Account,
    Key,
    Subscription,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AllowanceKind {
    Money,
    Points,
    Window,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AllowanceState {
    Available,
    Unlimited,
    NotSubscribed,
    Unknown,
    Failed,
}

impl AllowanceState {
    pub const fn is_known(self) -> bool {
        matches!(
            self,
            Self::Available | Self::Unlimited | Self::NotSubscribed
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllowanceCategory {
    pub category_id: String,
    pub amount: ProviderBalanceAmount,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllowanceMoney {
    pub currency: CurrencyCode,
    pub remaining: ProviderBalanceAmount,
    pub categories: Vec<AllowanceCategory>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AllowancePointUnit {
    ClineCredits,
    NewApiQuota,
    CommandCredits,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllowancePoints {
    pub unit_code: AllowancePointUnit,
    pub pool_code: String,
    pub remaining: ProviderBalanceAmount,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AllowanceResetState {
    Known,
    NotProvided,
    Invalid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AllowanceReset {
    pub resets_at: Option<i64>,
    pub reset_state: AllowanceResetState,
}

impl AllowanceReset {
    pub const NOT_PROVIDED: Self = Self {
        resets_at: None,
        reset_state: AllowanceResetState::NotProvided,
    };
    pub const INVALID: Self = Self {
        resets_at: None,
        reset_state: AllowanceResetState::Invalid,
    };

    pub fn from_epoch_millis(value: Option<i64>) -> Self {
        match value {
            None | Some(0) => Self::NOT_PROVIDED,
            Some(value) if value > 0 && DateTime::<Utc>::from_timestamp_millis(value).is_some() => {
                Self {
                    resets_at: Some(value),
                    reset_state: AllowanceResetState::Known,
                }
            }
            _ => Self::INVALID,
        }
    }

    pub fn from_rfc3339(value: Option<&str>) -> Self {
        match value {
            None => Self::NOT_PROVIDED,
            Some(value) => match DateTime::parse_from_rfc3339(value) {
                Ok(value) if value.timestamp_millis() > 0 => {
                    Self::from_epoch_millis(Some(value.timestamp_millis()))
                }
                _ => Self::INVALID,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AllowanceWindow {
    pub window_code: String,
    pub remaining_percent: ProviderBalanceAmount,
    pub resets_at: Option<i64>,
    pub reset_state: AllowanceResetState,
    pub upstream_limited: Option<bool>,
}

impl AllowanceWindow {
    pub fn reset_has_passed(&self, now_ms: i64) -> bool {
        self.reset_state == AllowanceResetState::Known
            && self.resets_at.is_some_and(|reset| reset <= now_ms)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "data", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AllowanceData {
    Money(Option<AllowanceMoney>),
    Points(Option<AllowancePoints>),
    Window(Option<AllowanceWindow>),
}

impl AllowanceData {
    pub const fn kind(&self) -> AllowanceKind {
        match self {
            Self::Money(_) => AllowanceKind::Money,
            Self::Points(_) => AllowanceKind::Points,
            Self::Window(_) => AllowanceKind::Window,
        }
    }

    fn has_value(&self) -> bool {
        match self {
            Self::Money(value) => value.is_some(),
            Self::Points(value) => value.is_some(),
            Self::Window(value) => value.is_some(),
        }
    }
}

fn valid_scope(kind: AllowanceKind, scope: AllowanceScope) -> bool {
    matches!(
        (kind, scope),
        (
            AllowanceKind::Money | AllowanceKind::Points,
            AllowanceScope::Account | AllowanceScope::Key
        ) | (AllowanceKind::Window, AllowanceScope::Subscription)
    )
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AllowanceMetric {
    pub metric_id: String,
    scope: AllowanceScope,
    state: AllowanceState,
    #[serde(flatten)]
    data: AllowanceData,
    pub error: Option<AllowanceError>,
}

impl AllowanceMetric {
    pub fn available(
        metric_id: &str,
        scope: AllowanceScope,
        mut data: AllowanceData,
    ) -> Result<Self, AllowanceError> {
        if !data.has_value() || !valid_scope(data.kind(), scope) || metric_id.is_empty() {
            return Err(AllowanceError::new(AllowanceErrorCode::InvalidResponse));
        }
        if let AllowanceData::Money(Some(money)) = &data {
            let mut category_ids: Vec<_> = money
                .categories
                .iter()
                .map(|category| &category.category_id)
                .collect();
            category_ids.sort_unstable();
            if category_ids.windows(2).any(|pair| pair[0] == pair[1])
                || (scope == AllowanceScope::Key && !money.categories.is_empty())
            {
                return Err(AllowanceError::new(AllowanceErrorCode::InvalidResponse));
            }
        }
        if let AllowanceData::Window(Some(window)) = &mut data {
            if window.remaining_percent < ProviderBalanceAmount::ZERO
                || window.remaining_percent.as_decimal() > Decimal::from(100)
                || (window.reset_state == AllowanceResetState::Known) != window.resets_at.is_some()
                || window.resets_at.is_some_and(|value| {
                    AllowanceReset::from_epoch_millis(Some(value)).reset_state
                        != AllowanceResetState::Known
                })
            {
                return Err(AllowanceError::new(AllowanceErrorCode::InvalidResponse));
            }
            window.remaining_percent = ProviderBalanceAmount::from_decimal(
                window
                    .remaining_percent
                    .as_decimal()
                    .round_dp_with_strategy(
                        3,
                        rust_decimal::RoundingStrategy::MidpointAwayFromZero,
                    ),
            );
        }
        let error = match &data {
            AllowanceData::Window(Some(window))
                if window.reset_state == AllowanceResetState::Invalid =>
            {
                Some(AllowanceError::new(AllowanceErrorCode::InvalidResponse))
            }
            _ => None,
        };
        Ok(Self {
            metric_id: metric_id.into(),
            scope,
            state: AllowanceState::Available,
            data,
            error,
        })
    }

    pub fn unavailable(
        metric_id: &str,
        scope: AllowanceScope,
        kind: AllowanceKind,
        state: AllowanceState,
    ) -> Result<Self, AllowanceError> {
        if !valid_scope(kind, scope)
            || metric_id.is_empty()
            || state == AllowanceState::Available
            || (state == AllowanceState::Unlimited
                && (scope != AllowanceScope::Key || kind == AllowanceKind::Window))
            || (state == AllowanceState::NotSubscribed && scope != AllowanceScope::Subscription)
        {
            return Err(AllowanceError::new(AllowanceErrorCode::InvalidResponse));
        }
        let data = match kind {
            AllowanceKind::Money => AllowanceData::Money(None),
            AllowanceKind::Points => AllowanceData::Points(None),
            AllowanceKind::Window => AllowanceData::Window(None),
        };
        Ok(Self {
            metric_id: metric_id.into(),
            scope,
            state,
            data,
            error: None,
        })
    }

    pub fn with_error(mut self, error: AllowanceError) -> Self {
        self.error = Some(error);
        self
    }

    pub const fn state(&self) -> AllowanceState {
        self.state
    }
    pub const fn scope(&self) -> AllowanceScope {
        self.scope
    }
    pub const fn data(&self) -> &AllowanceData {
        &self.data
    }
}

/// Exact division by a power of ten, e.g. Cline's native balance / 10,000.
pub fn scale_allowance_units(
    value: ProviderBalanceAmount,
    decimal_places: u32,
) -> Result<ProviderBalanceAmount, ProviderBalanceAmountError> {
    ProviderBalanceAmount::parse_exact(&format!("{}e-{decimal_places}", value.normalized_string()))
}

/// None means an unknown denominator; invalid negative usage is an error.
pub fn allowance_remaining_percent(
    used: ProviderBalanceAmount,
    cap: ProviderBalanceAmount,
) -> Result<Option<ProviderBalanceAmount>, AllowanceError> {
    if used < ProviderBalanceAmount::ZERO || cap < ProviderBalanceAmount::ZERO {
        return Err(AllowanceError::new(AllowanceErrorCode::InvalidResponse));
    }
    if cap == ProviderBalanceAmount::ZERO {
        return Ok(None);
    }
    if used >= cap {
        return Ok(Some(ProviderBalanceAmount::ZERO));
    }
    // Compare exact rational thresholds before rounding, including sub-1e-28 ratios.
    // Products fit u128: a 96-bit coefficient multiplied by at most 200,000.
    let (mut low, mut high) = (0_u32, 100_000_u32);
    while low < high {
        let middle = low + (high - low) / 2;
        if compare_scaled_products(cap, 199_999 - 2 * middle, used, 200_000) != Ordering::Less {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    Ok(Some(ProviderBalanceAmount::from_decimal(
        Decimal::from_i128_with_scale(i128::from(low), 3),
    )))
}

pub fn allowance_remaining_from_used_percent(
    used: ProviderBalanceAmount,
) -> Result<ProviderBalanceAmount, AllowanceError> {
    allowance_remaining_percent(
        used,
        ProviderBalanceAmount::from_decimal(Decimal::from(100)),
    )?
    .ok_or_else(|| AllowanceError::new(AllowanceErrorCode::InvalidResponse))
}

fn compare_scaled_products(
    left: ProviderBalanceAmount,
    left_factor: u32,
    right: ProviderBalanceAmount,
    right_factor: u32,
) -> Ordering {
    let left = left.as_decimal();
    let right = right.as_decimal();
    let scale = left.scale().max(right.scale());
    let mut left_digits = (left.mantissa().unsigned_abs() * u128::from(left_factor)).to_string();
    let mut right_digits = (right.mantissa().unsigned_abs() * u128::from(right_factor)).to_string();
    if left_digits != "0" {
        left_digits.extend(std::iter::repeat_n('0', (scale - left.scale()) as usize));
    }
    if right_digits != "0" {
        right_digits.extend(std::iter::repeat_n('0', (scale - right.scale()) as usize));
    }
    left_digits
        .len()
        .cmp(&right_digits.len())
        .then_with(|| left_digits.cmp(&right_digits))
}

// Deliberately neither Debug nor Serialize: upstream identities and HMACs stay internal.
#[derive(Clone)]
pub struct AllowanceIdentity {
    pub origin: String,
    pub owner_id: Option<String>,
    pub pool: String,
    pub secret_hmac: Option<String>,
}

#[derive(Clone)]
pub struct AllowanceObservation {
    pub metric: AllowanceMetric,
    pub identity: AllowanceIdentity,
}

#[derive(Clone)]
pub struct AllowanceKeyInput {
    pub provider_id: i64,
    pub credential_id: i64,
    pub description: Option<String>,
    pub key_mask: String,
    pub attempted_at: i64,
    pub completed_at: i64,
    pub duration_ms: i64,
    pub observations: Vec<AllowanceObservation>,
    pub error: Option<AllowanceError>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AllowanceKeyResult {
    pub credential_id: i64,
    pub description: Option<String>,
    pub key_mask: String,
    pub attempted_at: i64,
    pub completed_at: i64,
    pub duration_ms: i64,
    pub status: AllowanceStatus,
    pub metrics: Vec<AllowanceMetric>,
    pub error: Option<AllowanceError>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AllowanceAggregation {
    Single,
    Deduplicated,
    Summed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AllowanceDisplayGroup {
    pub group_id: String,
    pub credential_ids: Vec<i64>,
    pub aggregation: AllowanceAggregation,
    pub metric: AllowanceMetric,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AllowanceItemResult {
    pub provider_id: i64,
    pub provider_revision: i64,
    pub status: AllowanceStatus,
    pub success_count: usize,
    pub partial_count: usize,
    pub failure_count: usize,
    pub keys: Vec<AllowanceKeyResult>,
    pub groups: Vec<AllowanceDisplayGroup>,
    pub error: Option<AllowanceError>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AllowanceBatchResult {
    pub started_at: i64,
    pub completed_at: i64,
    pub items: Vec<AllowanceItemResult>,
}

pub fn allowance_key_status(
    metrics: &[AllowanceMetric],
    error: Option<&AllowanceError>,
) -> AllowanceStatus {
    if error.is_some_and(|error| {
        matches!(
            error.code,
            AllowanceErrorCode::AuthFailed | AllowanceErrorCode::ContextChanged
        )
    }) || !metrics.iter().any(|metric| metric.state.is_known())
    {
        AllowanceStatus::Failed
    } else if error.is_some()
        || metrics
            .iter()
            .any(|metric| !metric.state.is_known() || metric.error.is_some())
    {
        AllowanceStatus::Partial
    } else {
        AllowanceStatus::Success
    }
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum GroupOwner {
    Proven(String),
    Secret(String),
    Credential(i64),
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct GroupKey {
    origin: String,
    pool: String,
    scope: AllowanceScope,
    metric_id: String,
    kind: AllowanceKind,
    unit: String,
    owner: GroupOwner,
}

fn group_key(key: &AllowanceKeyInput, observation: &AllowanceObservation) -> GroupKey {
    let metric = &observation.metric;
    let identity = &observation.identity;
    let unit = match &metric.data {
        AllowanceData::Money(Some(money)) => money.currency.to_string(),
        AllowanceData::Points(Some(points)) => {
            format!("{:?}:{}", points.unit_code, points.pool_code)
        }
        AllowanceData::Window(Some(window)) => window.window_code.clone(),
        _ => String::new(),
    };
    GroupKey {
        origin: identity.origin.clone(),
        pool: identity.pool.clone(),
        scope: metric.scope,
        metric_id: metric.metric_id.clone(),
        kind: metric.data.kind(),
        unit,
        // Account identity cannot establish that two Key budgets are one budget.
        owner: match (
            identity.owner_id.as_ref().filter(|owner| !owner.is_empty()),
            identity
                .secret_hmac
                .as_ref()
                .filter(|secret| !secret.is_empty()),
        ) {
            _ if identity.origin.is_empty() || identity.pool.is_empty() => {
                GroupOwner::Credential(key.credential_id)
            }
            (Some(owner), _) if metric.scope != AllowanceScope::Key => {
                GroupOwner::Proven(owner.clone())
            }
            (_, Some(secret)) => GroupOwner::Secret(secret.clone()),
            _ => GroupOwner::Credential(key.credential_id),
        },
    }
}

pub fn summarize_allowances(
    provider_id: i64,
    provider_revision: i64,
    mut inputs: Vec<AllowanceKeyInput>,
) -> Result<AllowanceItemResult, AllowanceError> {
    if inputs.iter().any(|key| key.provider_id != provider_id) {
        return Err(AllowanceError::new(AllowanceErrorCode::ContextChanged));
    }
    normalize_observations(&mut inputs);
    let mut buckets = BTreeMap::<GroupKey, Vec<(&AllowanceKeyInput, &AllowanceObservation)>>::new();
    for key in &inputs {
        for observation in &key.observations {
            buckets
                .entry(group_key(key, observation))
                .or_default()
                .push((key, observation));
        }
    }
    let mut groups = Vec::new();
    for (identity, observations) in buckets {
        let best = observations
            .iter()
            .max_by_key(|(key, observation)| {
                (
                    observation.metric.state.is_known()
                        && observation.metric.error.is_none()
                        && key.error.is_none(),
                    key.completed_at,
                    std::cmp::Reverse(key.credential_id),
                )
            })
            .expect("nonempty observation group");
        let mut credential_ids: Vec<_> = observations
            .iter()
            .map(|(key, _)| key.credential_id)
            .collect();
        credential_ids.sort_unstable();
        credential_ids.dedup();
        let mut metric = best.1.metric.clone();
        if metric.error.is_none() {
            metric.error = best.0.error.clone();
        }
        groups.push((
            identity,
            AllowanceDisplayGroup {
                group_id: String::new(),
                aggregation: if credential_ids.len() > 1 {
                    AllowanceAggregation::Deduplicated
                } else {
                    AllowanceAggregation::Single
                },
                credential_ids,
                metric,
            },
        ));
    }
    let mut sum_buckets = BTreeMap::<GroupKey, Vec<AllowanceDisplayGroup>>::new();
    let mut final_groups = Vec::new();
    for (mut identity, group) in groups {
        if matches!(identity.owner, GroupOwner::Proven(_))
            && identity.scope == AllowanceScope::Account
            && matches!(group.metric.data, AllowanceData::Money(Some(_)))
            && group.metric.error.is_none()
        {
            identity.owner = GroupOwner::Credential(0);
            sum_buckets.entry(identity).or_default().push(group);
        } else {
            final_groups.push(group);
        }
    }
    let mut error = None;
    for (_, groups) in sum_buckets {
        if groups.len() == 1 {
            final_groups.extend(groups);
            continue;
        }
        match sum_wallets(&groups) {
            Ok(group) => final_groups.push(group),
            Err(_) => {
                error = Some(AllowanceError::new(AllowanceErrorCode::SumOverflow));
                final_groups.extend(groups);
            }
        }
    }
    final_groups.sort_by(|left, right| {
        (&left.credential_ids, &left.metric.metric_id)
            .cmp(&(&right.credential_ids, &right.metric.metric_id))
    });
    for (index, group) in final_groups.iter_mut().enumerate() {
        group.group_id = format!("group-{}", index + 1);
    }
    let keys: Vec<_> = inputs
        .into_iter()
        .map(|key| {
            let metrics: Vec<_> = key
                .observations
                .into_iter()
                .map(|observation| observation.metric)
                .collect();
            AllowanceKeyResult {
                credential_id: key.credential_id,
                description: key.description,
                key_mask: key.key_mask,
                attempted_at: key.attempted_at,
                completed_at: key.completed_at,
                duration_ms: key.duration_ms,
                status: allowance_key_status(&metrics, key.error.as_ref()),
                metrics,
                error: key.error,
            }
        })
        .collect();
    let success_count = keys
        .iter()
        .filter(|key| key.status == AllowanceStatus::Success)
        .count();
    let partial_count = keys
        .iter()
        .filter(|key| key.status == AllowanceStatus::Partial)
        .count();
    let failure_count = keys.len() - success_count - partial_count;
    let status = if success_count + partial_count == 0 {
        AllowanceStatus::Failed
    } else if failure_count + partial_count == 0 && error.is_none() {
        AllowanceStatus::Success
    } else {
        AllowanceStatus::Partial
    };
    Ok(AllowanceItemResult {
        provider_id,
        provider_revision,
        status,
        success_count,
        partial_count,
        failure_count,
        keys,
        groups: final_groups,
        error,
    })
}

fn secret_group_key(
    key: &AllowanceKeyInput,
    observation: &AllowanceObservation,
) -> Option<GroupKey> {
    let identity = &observation.identity;
    if identity.origin.is_empty()
        || identity.pool.is_empty()
        || observation.metric.scope == AllowanceScope::Key
    {
        return None;
    }
    let secret = identity
        .secret_hmac
        .as_ref()
        .filter(|secret| !secret.is_empty())?;
    let mut group = group_key(key, observation);
    group.owner = GroupOwner::Secret(secret.clone());
    Some(group)
}

fn normalize_observations(inputs: &mut [AllowanceKeyInput]) {
    let mut owners = BTreeMap::<GroupKey, Option<String>>::new();
    for key in inputs.iter() {
        for observation in &key.observations {
            if let (Some(group), Some(owner)) = (
                secret_group_key(key, observation),
                observation
                    .identity
                    .owner_id
                    .as_ref()
                    .filter(|owner| !owner.is_empty()),
            ) {
                owners
                    .entry(group)
                    .and_modify(|existing| {
                        if existing.as_ref() != Some(owner) {
                            *existing = None;
                        }
                    })
                    .or_insert_with(|| Some(owner.clone()));
            }
        }
    }
    for key in inputs.iter_mut() {
        let window_counts = key
            .observations
            .iter()
            .filter_map(|observation| match observation.metric.data() {
                AllowanceData::Window(Some(window)) => {
                    Some((observation.metric.scope, window.window_code.clone()))
                }
                _ => None,
            })
            .fold(BTreeMap::<_, usize>::new(), |mut counts, window| {
                *counts.entry(window).or_default() += 1;
                counts
            });
        // Resolve evidence before mutating observations so the matching scope/unit is unchanged.
        let proofs: Vec<_> = key
            .observations
            .iter()
            .map(|observation| {
                secret_group_key(key, observation).and_then(|group| owners.get(&group).cloned())
            })
            .collect();
        for (observation, proof) in key.observations.iter_mut().zip(proofs) {
            match proof {
                Some(Some(owner)) => observation.identity.owner_id = Some(owner),
                Some(None) => {
                    observation.metric.error =
                        Some(AllowanceError::new(AllowanceErrorCode::ContextChanged))
                }
                None => (),
            }
            if let AllowanceData::Window(Some(window)) = observation.metric.data()
                && window_counts
                    .get(&(observation.metric.scope, window.window_code.clone()))
                    .is_some_and(|count| *count > 1)
            {
                observation.metric.state = AllowanceState::Failed;
                observation.metric.data = AllowanceData::Window(None);
                observation.metric.error =
                    Some(AllowanceError::new(AllowanceErrorCode::InvalidResponse));
            }
        }
    }
}

fn sum_wallets(
    groups: &[AllowanceDisplayGroup],
) -> Result<AllowanceDisplayGroup, ProviderBalanceAmountError> {
    let mut result = groups[0].clone();
    result.aggregation = AllowanceAggregation::Summed;
    let AllowanceData::Money(Some(total)) = &mut result.metric.data else {
        unreachable!("wallet-only sum")
    };
    total
        .categories
        .sort_by(|a, b| a.category_id.cmp(&b.category_id));
    for group in &groups[1..] {
        let AllowanceData::Money(Some(money)) = &group.metric.data else {
            unreachable!("wallet-only sum")
        };
        total.remaining = total.remaining.checked_add_exact(money.remaining)?;
        let mut categories = money.categories.clone();
        categories.sort_by(|a, b| a.category_id.cmp(&b.category_id));
        if total
            .categories
            .iter()
            .map(|category| &category.category_id)
            .eq(categories.iter().map(|category| &category.category_id))
        {
            for (sum, category) in total.categories.iter_mut().zip(categories) {
                sum.amount = sum.amount.checked_add_exact(category.amount)?;
            }
        } else {
            total.categories.clear();
        }
        result.credential_ids.extend(&group.credential_ids);
    }
    result.credential_ids.sort_unstable();
    result.credential_ids.dedup();
    Ok(result)
}

#[cfg(test)]
#[path = "allowance_tests.rs"]
mod tests;
