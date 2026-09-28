use std::collections::BTreeMap;

use cyder_domain::{
    enums::RequestRecordStatus,
    statistics::{LatencyRankRow, RequestTotals, TokenTotals, rank_latency},
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};

use super::{PersistenceError, RequestSumRow, StatisticsMoneyTotals, rollup_totals};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsRequestRank {
    pub stable_id: i64,
    pub provider_id: Option<i64>,
    pub provider_name: Option<String>,
    pub name: String,
    pub deleted: bool,
    pub totals: RequestTotals,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatisticsRequestRankLists {
    pub combination_count: Vec<StatisticsRequestRank>,
    pub combination_ttft: Vec<StatisticsRequestRank>,
    pub api_key_count: Vec<StatisticsRequestRank>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsTokenRank {
    pub stable_id: i64,
    pub provider_id: Option<i64>,
    pub provider_name: Option<String>,
    pub name: String,
    pub deleted: bool,
    pub tokens: TokenTotals,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatisticsTokenRankLists {
    pub combination: Vec<StatisticsTokenRank>,
    pub api_key: Vec<StatisticsTokenRank>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StatisticsMoneyRankCoverage {
    pub known_usd_picos: i128,
    pub usd_known_count: u64,
    pub unknown_amount_count: u64,
    pub missing_fx_count: u64,
    pub unclassified_count: u64,
    pub pending_projection_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsMoneyRank {
    pub stable_id: i64,
    pub provider_id: Option<i64>,
    pub provider_name: Option<String>,
    pub name: String,
    pub deleted: bool,
    pub coverage: StatisticsMoneyRankCoverage,
    pub by_currency: BTreeMap<String, StatisticsMoneyTotals>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatisticsMoneyRankLists {
    pub combination: Vec<StatisticsMoneyRank>,
    pub api_key: Vec<StatisticsMoneyRank>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatisticsUserRankLists {
    pub request_count: Vec<StatisticsUserRequestRank>,
    pub token: Vec<StatisticsUserTokenRank>,
    pub money: Vec<StatisticsUserMoneyRank>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsUserRequestRank {
    pub user_id: i64,
    pub nickname: String,
    pub enabled: bool,
    pub totals: RequestTotals,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsUserTokenRank {
    pub user_id: i64,
    pub nickname: String,
    pub enabled: bool,
    pub tokens: TokenTotals,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsUserMoneyRank {
    pub user_id: i64,
    pub nickname: String,
    pub enabled: bool,
    pub coverage: StatisticsMoneyRankCoverage,
    pub by_currency: BTreeMap<String, StatisticsMoneyTotals>,
}

#[derive(QueryableByName)]
pub(super) struct UserRankOwnerRow {
    #[diesel(sql_type = BigInt)]
    pub(super) key_id: i64,
    #[diesel(sql_type = BigInt)]
    pub(super) user_id: i64,
    #[diesel(sql_type = Text)]
    pub(super) nickname: String,
    #[diesel(sql_type = BigInt)]
    pub(super) enabled: i64,
}

pub(super) fn finish_user_ranks(
    request_keys: &BTreeMap<i64, RankAccumulator>,
    token_keys: &BTreeMap<i64, TokenTotals>,
    money_keys: &BTreeMap<i64, BTreeMap<String, StatisticsMoneyTotals>>,
    owners: &[UserRankOwnerRow],
    limit: usize,
) -> Result<StatisticsUserRankLists, PersistenceError> {
    let mut owner_by_key = BTreeMap::new();
    let mut names = BTreeMap::new();
    for owner in owners {
        if owner_by_key.insert(owner.key_id, owner.user_id).is_some() {
            return Err(PersistenceError::DatabaseFatal(Some(
                "duplicate statistics Key owner".into(),
            )));
        }
        names.insert(owner.user_id, (owner.nickname.as_str(), owner.enabled != 0));
    }
    let owner = |key_id: i64| {
        owner_by_key.get(&key_id).copied().ok_or_else(|| {
            PersistenceError::DatabaseFatal(Some("statistics Key has no User owner".into()))
        })
    };
    let mut requests = BTreeMap::<i64, RankAccumulator>::new();
    for (&key_id, group) in request_keys {
        requests
            .entry(owner(key_id)?)
            .or_default()
            .totals
            .merge(group.totals)
            .map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
    }
    let mut tokens = BTreeMap::<i64, TokenTotals>::new();
    for (&key_id, &total) in token_keys {
        tokens
            .entry(owner(key_id)?)
            .or_default()
            .merge(total)
            .map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
    }
    let mut money = BTreeMap::<i64, BTreeMap<String, StatisticsMoneyTotals>>::new();
    for (&key_id, currencies) in money_keys {
        let user = money.entry(owner(key_id)?).or_default();
        for (currency, &total) in currencies {
            user.entry(currency.clone()).or_default().add(total)?;
        }
    }
    let identity = |id: i64| {
        names
            .get(&id)
            .map(|(name, enabled)| ((*name).to_owned(), *enabled))
            .ok_or_else(|| {
                PersistenceError::DatabaseFatal(Some("statistics User rank has no identity".into()))
            })
    };
    let request_count = finish_request_ranks(&BTreeMap::new(), &requests, limit)?
        .api_key_count
        .into_iter()
        .map(|rank| {
            let (nickname, enabled) = identity(rank.stable_id)?;
            Ok(StatisticsUserRequestRank {
                user_id: rank.stable_id,
                nickname,
                enabled,
                totals: rank.totals,
            })
        })
        .collect::<Result<Vec<_>, PersistenceError>>()?;
    let token = finish_token_ranks(&BTreeMap::new(), &tokens, limit)?
        .api_key
        .into_iter()
        .map(|rank| {
            let (nickname, enabled) = identity(rank.stable_id)?;
            Ok(StatisticsUserTokenRank {
                user_id: rank.stable_id,
                nickname,
                enabled,
                tokens: rank.tokens,
            })
        })
        .collect::<Result<Vec<_>, PersistenceError>>()?;
    let money = finish_money_ranks(&BTreeMap::new(), &money, limit)?
        .api_key
        .into_iter()
        .map(|rank| {
            let (nickname, enabled) = identity(rank.stable_id)?;
            Ok(StatisticsUserMoneyRank {
                user_id: rank.stable_id,
                nickname,
                enabled,
                coverage: rank.coverage,
                by_currency: rank.by_currency,
            })
        })
        .collect::<Result<Vec<_>, PersistenceError>>()?;
    Ok(StatisticsUserRankLists {
        request_count,
        token,
        money,
    })
}

#[derive(Clone, QueryableByName)]
pub(super) struct ModelRankNameRow {
    #[diesel(sql_type = BigInt)]
    pub(super) id: i64,
    #[diesel(sql_type = BigInt)]
    provider_id: i64,
    #[diesel(sql_type = Text)]
    model_name: String,
    #[diesel(sql_type = Nullable<Text>)]
    provider_name: Option<String>,
    #[diesel(sql_type = BigInt)]
    deleted: i64,
}

#[derive(Clone, QueryableByName)]
pub(super) struct ApiKeyRankNameRow {
    #[diesel(sql_type = BigInt)]
    pub(super) id: i64,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = BigInt)]
    deleted: i64,
}

#[derive(Clone, QueryableByName)]
pub(super) struct FrozenRankNameRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    name: String,
}

#[derive(QueryableByName)]
pub(super) struct RequestRankRollupRow {
    #[diesel(sql_type = BigInt)]
    group_id: i64,
    #[diesel(sql_type = Text)]
    frozen_name: String,
    #[diesel(sql_type = BigInt)]
    request_count: i64,
    #[diesel(sql_type = BigInt)]
    success_count: i64,
    #[diesel(sql_type = BigInt)]
    error_count: i64,
    #[diesel(sql_type = BigInt)]
    cancelled_count: i64,
    #[diesel(sql_type = BigInt)]
    duration_sum_ms: i64,
    #[diesel(sql_type = BigInt)]
    duration_count: i64,
    #[diesel(sql_type = BigInt)]
    ttft_sum_ms: i64,
    #[diesel(sql_type = BigInt)]
    ttft_count: i64,
}

#[derive(QueryableByName)]
pub(super) struct RequestRankEdgeRow {
    #[diesel(sql_type = BigInt)]
    group_id: i64,
    #[diesel(sql_type = Text)]
    frozen_name: String,
    #[diesel(sql_type = Text)]
    status: String,
    #[diesel(sql_type = BigInt)]
    total_duration_ms: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    first_token_after_ms: Option<i64>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct RankAccumulator {
    pub frozen_name: String,
    pub totals: RequestTotals,
}

pub(super) fn accumulate_request_rollup(
    groups: &mut BTreeMap<i64, RankAccumulator>,
    row: RequestRankRollupRow,
) -> Result<(), PersistenceError> {
    if row.group_id <= 0 {
        return Err(PersistenceError::DatabaseFatal(Some(
            "invalid statistics rank identity".into(),
        )));
    }
    let totals = rollup_totals(RequestSumRow {
        request_count: row.request_count,
        success_count: row.success_count,
        error_count: row.error_count,
        cancelled_count: row.cancelled_count,
        duration_sum_ms: row.duration_sum_ms,
        duration_count: row.duration_count,
        ttft_sum_ms: row.ttft_sum_ms,
        ttft_count: row.ttft_count,
    })?;
    let group = groups.entry(row.group_id).or_default();
    if group.frozen_name.is_empty() {
        group.frozen_name = row.frozen_name;
    }
    group
        .totals
        .merge(totals)
        .map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))
}

pub(super) fn accumulate_request_edge(
    groups: &mut BTreeMap<i64, RankAccumulator>,
    row: RequestRankEdgeRow,
) -> Result<(), PersistenceError> {
    if row.group_id <= 0 {
        return Err(PersistenceError::DatabaseFatal(Some(
            "invalid statistics rank identity".into(),
        )));
    }
    let status = match row.status.as_str() {
        "SUCCESS" => RequestRecordStatus::Success,
        "ERROR" => RequestRecordStatus::Error,
        "CANCELLED" => RequestRecordStatus::Cancelled,
        _ => {
            return Err(PersistenceError::DatabaseFatal(Some(
                "invalid terminal statistics status".into(),
            )));
        }
    };
    let group = groups.entry(row.group_id).or_default();
    if group.frozen_name.is_empty() {
        group.frozen_name = row.frozen_name;
    }
    group
        .totals
        .add(status, row.total_duration_ms, row.first_token_after_ms)
        .map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))
}

fn views(
    groups: &BTreeMap<i64, RankAccumulator>,
    api_key: bool,
) -> Result<Vec<StatisticsRequestRank>, PersistenceError> {
    groups
        .iter()
        .map(|(&stable_id, group)| {
            if group
                .totals
                .total_count()
                .map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?
                == 0
            {
                return Err(PersistenceError::DatabaseFatal(Some(
                    "empty statistics rank group".into(),
                )));
            }
            Ok(StatisticsRequestRank {
                stable_id,
                provider_id: None,
                provider_name: None,
                name: if api_key {
                    format!("API KEY #{stable_id}")
                } else {
                    group.frozen_name.clone()
                },
                deleted: true,
                totals: group.totals,
            })
        })
        .collect()
}

pub(super) fn finish_request_ranks(
    combinations: &BTreeMap<i64, RankAccumulator>,
    api_keys: &BTreeMap<i64, RankAccumulator>,
    limit: usize,
) -> Result<StatisticsRequestRankLists, PersistenceError> {
    if !(1..=10).contains(&limit) {
        return Err(PersistenceError::ParamInvalid(Some(
            "invalid statistics rank limit".into(),
        )));
    }
    let mut combination_count = views(combinations, false)?;
    combination_count.sort_by(|left, right| {
        right
            .totals
            .total_count()
            .unwrap_or(0)
            .cmp(&left.totals.total_count().unwrap_or(0))
            .then_with(|| left.stable_id.cmp(&right.stable_id))
    });
    combination_count.truncate(limit);
    let mut ttft_order = combinations
        .iter()
        .map(|(&stable_id, group)| LatencyRankRow {
            stable_id,
            timing: group.totals.ttft_ms,
        })
        .collect::<Vec<_>>();
    rank_latency(&mut ttft_order);
    let combination_ttft = ttft_order
        .into_iter()
        .take(limit)
        .map(|row| {
            let group = &combinations[&row.stable_id];
            StatisticsRequestRank {
                stable_id: row.stable_id,
                provider_id: None,
                provider_name: None,
                name: group.frozen_name.clone(),
                deleted: true,
                totals: group.totals,
            }
        })
        .collect();
    let mut api_key_count = views(api_keys, true)?;
    api_key_count.sort_by(|left, right| {
        right
            .totals
            .total_count()
            .unwrap_or(0)
            .cmp(&left.totals.total_count().unwrap_or(0))
            .then_with(|| left.stable_id.cmp(&right.stable_id))
    });
    api_key_count.truncate(limit);
    Ok(StatisticsRequestRankLists {
        combination_count,
        combination_ttft,
        api_key_count,
    })
}

pub(super) fn model_name_ids(lists: &StatisticsRequestRankLists) -> Vec<i64> {
    let mut ids = lists
        .combination_count
        .iter()
        .chain(&lists.combination_ttft)
        .map(|row| row.stable_id)
        .collect::<Vec<_>>();
    ids.sort_unstable();
    ids.dedup();
    ids
}

pub(super) fn api_key_name_ids(lists: &StatisticsRequestRankLists) -> Vec<i64> {
    lists
        .api_key_count
        .iter()
        .map(|row| row.stable_id)
        .collect()
}

pub(super) fn apply_current_names(
    lists: &mut StatisticsRequestRankLists,
    models: &[ModelRankNameRow],
    api_keys: &[ApiKeyRankNameRow],
) {
    let models = models
        .iter()
        .map(|row| (row.id, row))
        .collect::<BTreeMap<_, _>>();
    for rank in lists
        .combination_count
        .iter_mut()
        .chain(lists.combination_ttft.iter_mut())
    {
        if let Some(current) = models.get(&rank.stable_id) {
            rank.provider_id = Some(current.provider_id);
            rank.provider_name = current.provider_name.clone();
            rank.name = current.model_name.clone();
            rank.deleted = current.deleted != 0;
        }
    }
    let api_keys = api_keys
        .iter()
        .map(|row| (row.id, row))
        .collect::<BTreeMap<_, _>>();
    for rank in &mut lists.api_key_count {
        if let Some(current) = api_keys.get(&rank.stable_id) {
            rank.name = current.name.clone();
            rank.deleted = current.deleted != 0;
        }
    }
}

pub(super) fn finish_token_ranks(
    combinations: &BTreeMap<i64, TokenTotals>,
    api_keys: &BTreeMap<i64, TokenTotals>,
    limit: usize,
) -> Result<StatisticsTokenRankLists, PersistenceError> {
    if !(1..=10).contains(&limit) {
        return Err(PersistenceError::ParamInvalid(Some(
            "invalid statistics rank limit".into(),
        )));
    }
    let collect = |groups: &BTreeMap<i64, TokenTotals>,
                   api_key: bool|
     -> Result<Vec<StatisticsTokenRank>, PersistenceError> {
        let mut rows = groups
            .iter()
            .map(|(&stable_id, &tokens)| {
                let known = tokens
                    .total_known_lower_bound()
                    .map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
                Ok((
                    known,
                    StatisticsTokenRank {
                        stable_id,
                        provider_id: None,
                        provider_name: None,
                        name: if api_key {
                            format!("API KEY #{stable_id}")
                        } else {
                            format!("Model #{stable_id}")
                        },
                        deleted: true,
                        tokens,
                    },
                ))
            })
            .collect::<Result<Vec<_>, PersistenceError>>()?;
        rows.sort_by(|(left_amount, left), (right_amount, right)| {
            right_amount
                .cmp(left_amount)
                .then_with(|| left.stable_id.cmp(&right.stable_id))
        });
        Ok(rows.into_iter().take(limit).map(|(_, row)| row).collect())
    };
    Ok(StatisticsTokenRankLists {
        combination: collect(combinations, false)?,
        api_key: collect(api_keys, true)?,
    })
}

pub(super) fn token_model_name_ids(lists: &StatisticsTokenRankLists) -> Vec<i64> {
    lists.combination.iter().map(|row| row.stable_id).collect()
}

pub(super) fn token_api_key_name_ids(lists: &StatisticsTokenRankLists) -> Vec<i64> {
    lists.api_key.iter().map(|row| row.stable_id).collect()
}

pub(super) fn apply_token_names(
    lists: &mut StatisticsTokenRankLists,
    models: &[ModelRankNameRow],
    api_keys: &[ApiKeyRankNameRow],
) {
    let models = models
        .iter()
        .map(|row| (row.id, row))
        .collect::<BTreeMap<_, _>>();
    for rank in &mut lists.combination {
        if let Some(current) = models.get(&rank.stable_id) {
            rank.provider_id = Some(current.provider_id);
            rank.provider_name = current.provider_name.clone();
            rank.name = current.model_name.clone();
            rank.deleted = current.deleted != 0;
        }
    }
    let api_keys = api_keys
        .iter()
        .map(|row| (row.id, row))
        .collect::<BTreeMap<_, _>>();
    for rank in &mut lists.api_key {
        if let Some(current) = api_keys.get(&rank.stable_id) {
            rank.name = current.name.clone();
            rank.deleted = current.deleted != 0;
        }
    }
}

fn money_coverage(
    by_currency: &BTreeMap<String, StatisticsMoneyTotals>,
) -> Result<StatisticsMoneyRankCoverage, PersistenceError> {
    let mut coverage = StatisticsMoneyRankCoverage::default();
    for totals in by_currency.values() {
        coverage.known_usd_picos = coverage
            .known_usd_picos
            .checked_add(totals.usd_known_picos)
            .ok_or_else(|| {
                PersistenceError::DatabaseFatal(Some("statistics money rank overflow".into()))
            })?;
        for (target, value) in [
            (&mut coverage.usd_known_count, totals.usd_known_count),
            (
                &mut coverage.unknown_amount_count,
                totals.unknown_amount_count,
            ),
            (&mut coverage.missing_fx_count, totals.missing_fx_count),
            (&mut coverage.unclassified_count, totals.unclassified_count),
            (
                &mut coverage.pending_projection_count,
                totals.pending_projection_count,
            ),
        ] {
            *target = target.checked_add(value).ok_or_else(|| {
                PersistenceError::DatabaseFatal(Some(
                    "statistics money rank coverage overflow".into(),
                ))
            })?;
        }
    }
    Ok(coverage)
}

pub(super) fn finish_money_ranks(
    combinations: &BTreeMap<i64, BTreeMap<String, StatisticsMoneyTotals>>,
    api_keys: &BTreeMap<i64, BTreeMap<String, StatisticsMoneyTotals>>,
    limit: usize,
) -> Result<StatisticsMoneyRankLists, PersistenceError> {
    if !(1..=10).contains(&limit) {
        return Err(PersistenceError::ParamInvalid(Some(
            "invalid statistics rank limit".into(),
        )));
    }
    let collect = |groups: &BTreeMap<i64, BTreeMap<String, StatisticsMoneyTotals>>,
                   api_key: bool|
     -> Result<Vec<StatisticsMoneyRank>, PersistenceError> {
        let mut rows = groups
            .iter()
            .filter_map(|(&stable_id, by_currency)| {
                let coverage = match money_coverage(by_currency) {
                    Ok(coverage) => coverage,
                    Err(error) => return Some(Err(error)),
                };
                if coverage.usd_known_count == 0 {
                    return None;
                }
                Some(Ok(StatisticsMoneyRank {
                    stable_id,
                    provider_id: None,
                    provider_name: None,
                    name: if api_key {
                        format!("API KEY #{stable_id}")
                    } else {
                        format!("Model #{stable_id}")
                    },
                    deleted: true,
                    coverage,
                    by_currency: by_currency.clone(),
                }))
            })
            .collect::<Result<Vec<_>, PersistenceError>>()?;
        rows.sort_by(|left, right| {
            right
                .coverage
                .known_usd_picos
                .cmp(&left.coverage.known_usd_picos)
                .then_with(|| left.stable_id.cmp(&right.stable_id))
        });
        rows.truncate(limit);
        Ok(rows)
    };
    Ok(StatisticsMoneyRankLists {
        combination: collect(combinations, false)?,
        api_key: collect(api_keys, true)?,
    })
}

pub(super) fn money_model_name_ids(lists: &StatisticsMoneyRankLists) -> Vec<i64> {
    lists.combination.iter().map(|row| row.stable_id).collect()
}

pub(super) fn money_api_key_name_ids(lists: &StatisticsMoneyRankLists) -> Vec<i64> {
    lists.api_key.iter().map(|row| row.stable_id).collect()
}

pub(super) fn apply_money_names(
    lists: &mut StatisticsMoneyRankLists,
    models: &[ModelRankNameRow],
    api_keys: &[ApiKeyRankNameRow],
) {
    let models = models
        .iter()
        .map(|row| (row.id, row))
        .collect::<BTreeMap<_, _>>();
    for rank in &mut lists.combination {
        if let Some(current) = models.get(&rank.stable_id) {
            rank.provider_id = Some(current.provider_id);
            rank.provider_name = current.provider_name.clone();
            rank.name = current.model_name.clone();
            rank.deleted = current.deleted != 0;
        }
    }
    let api_keys = api_keys
        .iter()
        .map(|row| (row.id, row))
        .collect::<BTreeMap<_, _>>();
    for rank in &mut lists.api_key {
        if let Some(current) = api_keys.get(&rank.stable_id) {
            rank.name = current.name.clone();
            rank.deleted = current.deleted != 0;
        }
    }
}

pub(super) fn apply_frozen_names(
    request: &mut StatisticsRequestRankLists,
    token: &mut StatisticsTokenRankLists,
    money: &mut StatisticsMoneyRankLists,
    models: &[FrozenRankNameRow],
    api_keys: &[FrozenRankNameRow],
) {
    let models = models
        .iter()
        .map(|row| (row.id, row.name.as_str()))
        .collect::<BTreeMap<_, _>>();
    let api_keys = api_keys
        .iter()
        .map(|row| (row.id, row.name.as_str()))
        .collect::<BTreeMap<_, _>>();
    for row in &mut token.combination {
        if let Some(name) = models.get(&row.stable_id) {
            row.name = (*name).to_owned();
        }
    }
    for row in &mut money.combination {
        if let Some(name) = models.get(&row.stable_id) {
            row.name = (*name).to_owned();
        }
    }
    for row in &mut request.api_key_count {
        if let Some(name) = api_keys.get(&row.stable_id) {
            row.name = (*name).to_owned();
        }
    }
    for row in &mut token.api_key {
        if let Some(name) = api_keys.get(&row.stable_id) {
            row.name = (*name).to_owned();
        }
    }
    for row in &mut money.api_key {
        if let Some(name) = api_keys.get(&row.stable_id) {
            row.name = (*name).to_owned();
        }
    }
}
