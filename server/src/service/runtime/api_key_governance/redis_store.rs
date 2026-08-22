use async_trait::async_trait;
use bb8_redis::redis::{Cmd, cmd};
use chrono::Utc;
use std::collections::{BTreeSet, HashMap};
use std::fmt::Display;
use std::time::Duration;
use uuid::Uuid;

use crate::service::app_state::AppStoreError;
use crate::service::cache::types::CacheApiKey;
use crate::service::redis::RedisPool;

use super::types::{
    ApiKeyCompletionDelta, ApiKeyGovernanceAdmissionError, ApiKeyGovernanceSnapshot,
    ApiKeyRequestLease, ApiKeyRollupBaseline, ApiKeyRuntimeStore, minute_bucket_start,
    retry_after_to_next_day, retry_after_to_next_minute, retry_after_to_next_month,
};

const API_KEY_RUNTIME_NAMESPACE: &str = "api_key:v3";
const RETIRED_API_KEY_RUNTIME_NAMESPACE: &str = "api_key:v2";
const V2_CUTOVER_COMPLETED_MARKER: &str = "api_key:v3:cutover:v2-completed";

const V2_CUTOVER_SCRIPT: &str = r#"
local old_state_key = KEYS[1]
local old_leases_key = KEYS[2]
local new_state_key = KEYS[3]
local new_leases_key = KEYS[4]
local new_active_key = KEYS[5]

local api_key_id = ARGV[1]
local now_ms = tonumber(ARGV[2])
local state_ttl_seconds = tonumber(ARGV[3])
local fields = {
    'minute_bucket',
    'minute_request_count',
    'day_bucket',
    'daily_request_count',
    'daily_token_count',
    'month_bucket',
    'monthly_token_count',
    'updated_at_ms'
}

if redis.call('EXISTS', new_state_key) == 0 then
    for _, field in ipairs(fields) do
        local value = redis.call('HGET', old_state_key, field)
        if value then
            redis.call('HSET', new_state_key, field, value)
        end
    end
end

redis.call('ZREMRANGEBYSCORE', old_leases_key, '-inf', now_ms)
local leases = redis.call('ZRANGE', old_leases_key, 0, -1, 'WITHSCORES')
for idx = 1, #leases, 2 do
    redis.call('ZADD', new_leases_key, leases[idx + 1], leases[idx])
end

local active = tonumber(redis.call('ZCARD', new_leases_key)) or 0
for _, field in ipairs({'minute_request_count', 'daily_request_count', 'daily_token_count', 'monthly_token_count'}) do
    local value = tonumber(redis.call('HGET', new_state_key, field)) or 0
    if value > 0 then
        active = 1
    end
end
if active > 0 then
    redis.call('SADD', new_active_key, api_key_id)
end

if redis.call('EXISTS', new_state_key) == 1 then
    redis.call('EXPIRE', new_state_key, state_ttl_seconds)
end
if redis.call('EXISTS', new_leases_key) == 1 then
    redis.call('EXPIRE', new_leases_key, state_ttl_seconds)
end
redis.call('DEL', old_state_key, old_leases_key)
return 1
"#;

const ADMISSION_SCRIPT: &str = r#"
local state_key = KEYS[1]
local leases_key = KEYS[2]
local active_key = KEYS[3]

local api_key_id = ARGV[1]
local now_ms = tonumber(ARGV[2])
local lease_now_ms = tonumber(ARGV[3])
local lease_ttl_ms = tonumber(ARGV[4])
local state_ttl_seconds = tonumber(ARGV[5])
local minute_bucket = ARGV[6]
local day_bucket = ARGV[7]
local baseline_daily_request_count = tonumber(ARGV[8])
local baseline_daily_token_count = tonumber(ARGV[9])
local month_bucket = ARGV[10]
local baseline_monthly_token_count = tonumber(ARGV[11])
local rate_limit_rpm = ARGV[12]
local max_concurrent_requests = ARGV[13]
local quota_daily_requests = ARGV[14]
local quota_daily_tokens = ARGV[15]
local quota_monthly_tokens = ARGV[16]
local lease_id = ARGV[17]

local function hnum(field)
    local value = redis.call('HGET', state_key, field)
    if not value then
        return 0
    end
    return tonumber(value) or 0
end

redis.call('ZREMRANGEBYSCORE', leases_key, '-inf', lease_now_ms)
local current_concurrency = tonumber(redis.call('ZCARD', leases_key)) or 0

if redis.call('HGET', state_key, 'minute_bucket') ~= minute_bucket then
    redis.call('HSET', state_key, 'minute_bucket', minute_bucket, 'minute_request_count', 0)
end

if redis.call('HGET', state_key, 'day_bucket') ~= day_bucket then
    redis.call(
        'HSET',
        state_key,
        'day_bucket',
        day_bucket,
        'daily_request_count',
        baseline_daily_request_count,
        'daily_token_count',
        baseline_daily_token_count
    )
end

if redis.call('HGET', state_key, 'month_bucket') ~= month_bucket then
    redis.call(
        'HSET',
        state_key,
        'month_bucket',
        month_bucket,
        'monthly_token_count',
        baseline_monthly_token_count
    )
end

local current_minute_request_count = hnum('minute_request_count')
local current_daily_request_count = hnum('daily_request_count')
local current_daily_token_count = hnum('daily_token_count')
local current_monthly_token_count = hnum('monthly_token_count')

if rate_limit_rpm ~= '' and current_minute_request_count >= tonumber(rate_limit_rpm) then
    return {0, 'rate', tonumber(rate_limit_rpm), current_minute_request_count, ''}
end
if quota_daily_requests ~= '' and current_daily_request_count >= tonumber(quota_daily_requests) then
    return {0, 'daily_request', tonumber(quota_daily_requests), current_daily_request_count, ''}
end
if quota_daily_tokens ~= '' and current_daily_token_count >= tonumber(quota_daily_tokens) then
    return {0, 'daily_token', tonumber(quota_daily_tokens), current_daily_token_count, ''}
end
if quota_monthly_tokens ~= '' and current_monthly_token_count >= tonumber(quota_monthly_tokens) then
    return {0, 'monthly_token', tonumber(quota_monthly_tokens), current_monthly_token_count, ''}
end
if max_concurrent_requests ~= '' and current_concurrency >= tonumber(max_concurrent_requests) then
    return {0, 'concurrency', tonumber(max_concurrent_requests), current_concurrency, ''}
end

local admitted_lease_id = ''
if max_concurrent_requests ~= '' then
    admitted_lease_id = lease_id
    redis.call('ZADD', leases_key, lease_now_ms + lease_ttl_ms, lease_id)
end

redis.call('HINCRBY', state_key, 'minute_request_count', 1)
redis.call('HINCRBY', state_key, 'daily_request_count', 1)
redis.call('HSET', state_key, 'updated_at_ms', lease_now_ms)
redis.call('SADD', active_key, api_key_id)
redis.call('EXPIRE', state_key, state_ttl_seconds)
redis.call('EXPIRE', leases_key, state_ttl_seconds)
redis.call('EXPIRE', active_key, state_ttl_seconds)

return {1, admitted_lease_id, 0, 0, ''}
"#;

const COMPLETION_SCRIPT: &str = r#"
local state_key = KEYS[1]
local active_key = KEYS[2]

local api_key_id = ARGV[1]
local occurred_at = tonumber(ARGV[2])
local state_ttl_seconds = tonumber(ARGV[3])
local day_bucket = ARGV[4]
local baseline_daily_request_count = tonumber(ARGV[5])
local baseline_daily_token_count = tonumber(ARGV[6])
local month_bucket = ARGV[7]
local baseline_monthly_token_count = tonumber(ARGV[8])
local total_tokens = tonumber(ARGV[9])

if redis.call('HGET', state_key, 'day_bucket') ~= day_bucket then
    redis.call(
        'HSET',
        state_key,
        'day_bucket',
        day_bucket,
        'daily_request_count',
        baseline_daily_request_count,
        'daily_token_count',
        baseline_daily_token_count
    )
end

if redis.call('HGET', state_key, 'month_bucket') ~= month_bucket then
    redis.call(
        'HSET',
        state_key,
        'month_bucket',
        month_bucket,
        'monthly_token_count',
        baseline_monthly_token_count
    )
end

redis.call('HINCRBY', state_key, 'daily_token_count', total_tokens)
redis.call('HINCRBY', state_key, 'monthly_token_count', total_tokens)
redis.call('HSET', state_key, 'updated_at_ms', occurred_at)
redis.call('SADD', active_key, api_key_id)
redis.call('EXPIRE', state_key, state_ttl_seconds)
redis.call('EXPIRE', active_key, state_ttl_seconds)

return 1
"#;

#[derive(Clone)]
pub struct RedisApiKeyRuntimeStore {
    pool: RedisPool,
    key_prefix: String,
    request_lease_ttl: Duration,
    state_ttl: Duration,
}

impl RedisApiKeyRuntimeStore {
    pub fn new(
        pool: RedisPool,
        key_prefix: impl Into<String>,
        request_lease_ttl: Duration,
        state_ttl: Duration,
    ) -> Self {
        Self {
            pool,
            key_prefix: key_prefix.into(),
            request_lease_ttl,
            state_ttl,
        }
    }

    fn state_key(&self, api_key_id: i64) -> String {
        format!(
            "{}{API_KEY_RUNTIME_NAMESPACE}:{}:state",
            self.key_prefix, api_key_id
        )
    }

    fn leases_key(&self, api_key_id: i64) -> String {
        format!(
            "{}{API_KEY_RUNTIME_NAMESPACE}:{}:leases",
            self.key_prefix, api_key_id
        )
    }

    fn active_key(&self) -> String {
        format!("{}{API_KEY_RUNTIME_NAMESPACE}:active", self.key_prefix)
    }

    fn retired_namespace_prefix(&self) -> String {
        format!("{}{RETIRED_API_KEY_RUNTIME_NAMESPACE}:", self.key_prefix)
    }

    fn retired_cutover_completed_key(&self) -> String {
        format!("{}{V2_CUTOVER_COMPLETED_MARKER}", self.key_prefix)
    }

    fn retired_state_key(&self, api_key_id: i64) -> String {
        format!(
            "{}{RETIRED_API_KEY_RUNTIME_NAMESPACE}:{}:state",
            self.key_prefix, api_key_id
        )
    }

    fn retired_leases_key(&self, api_key_id: i64) -> String {
        format!(
            "{}{RETIRED_API_KEY_RUNTIME_NAMESPACE}:{}:leases",
            self.key_prefix, api_key_id
        )
    }

    fn retired_active_key(&self) -> String {
        format!(
            "{}{RETIRED_API_KEY_RUNTIME_NAMESPACE}:active",
            self.key_prefix
        )
    }

    fn state_ttl_seconds(&self) -> u64 {
        self.state_ttl.as_secs().max(1)
    }

    fn lease_ttl_ms(&self) -> i64 {
        i64::try_from(self.request_lease_ttl.as_millis()).unwrap_or(i64::MAX)
    }

    fn redis_cache_error(context: &str, err: impl Display) -> AppStoreError {
        AppStoreError::CacheError(format!("{context}: {err}"))
    }

    fn redis_admission_error(context: &str, err: impl Display) -> ApiKeyGovernanceAdmissionError {
        ApiKeyGovernanceAdmissionError::Internal(format!("{context}: {err}"))
    }

    pub async fn cutover_retired_v2_namespace(&self) -> Result<(), AppStoreError> {
        let retired_prefix = self.retired_namespace_prefix();
        let retired_active_key = self.retired_active_key();
        let cutover_completed_key = self.retired_cutover_completed_key();
        let mut conn = self
            .pool
            .get()
            .await
            .map_err(|err| Self::redis_cache_error("failed to get redis connection", err))?;
        let cutover_completed: bool = cmd("EXISTS")
            .arg(&cutover_completed_key)
            .query_async(&mut *conn)
            .await
            .map_err(|err| {
                Self::redis_cache_error("failed to check retired api key cutover state", err)
            })?;
        if cutover_completed {
            return Ok(());
        }

        let active_ids: Vec<String> = cmd("SMEMBERS")
            .arg(&retired_active_key)
            .query_async(&mut *conn)
            .await
            .map_err(|err| Self::redis_cache_error("failed to list retired api key state", err))?;

        let mut retired_keys = BTreeSet::from([retired_active_key.clone()]);
        let mut cursor = 0_u64;
        loop {
            let (next_cursor, keys): (u64, Vec<String>) = cmd("SCAN")
                .arg(cursor)
                .arg("MATCH")
                .arg(format!("{retired_prefix}*"))
                .arg("COUNT")
                .arg(200)
                .query_async(&mut *conn)
                .await
                .map_err(|err| {
                    Self::redis_cache_error("failed to scan retired api key state", err)
                })?;
            retired_keys.extend(
                keys.into_iter()
                    .filter(|key| key.starts_with(&retired_prefix)),
            );
            cursor = next_cursor;
            if cursor == 0 {
                break;
            }
        }

        let mut api_key_ids = active_ids
            .into_iter()
            .filter_map(|raw_id| raw_id.parse::<i64>().ok())
            .collect::<BTreeSet<_>>();
        for key in &retired_keys {
            let Some(suffix) = key.strip_prefix(&retired_prefix) else {
                continue;
            };
            let Some((raw_id, kind)) = suffix.rsplit_once(':') else {
                continue;
            };
            if matches!(kind, "state" | "leases") {
                if let Ok(api_key_id) = raw_id.parse::<i64>() {
                    api_key_ids.insert(api_key_id);
                }
            }
        }

        let now_ms = Utc::now().timestamp_millis();
        for api_key_id in api_key_ids {
            let _: i64 = cmd("EVAL")
                .arg(V2_CUTOVER_SCRIPT)
                .arg(5)
                .arg(self.retired_state_key(api_key_id))
                .arg(self.retired_leases_key(api_key_id))
                .arg(self.state_key(api_key_id))
                .arg(self.leases_key(api_key_id))
                .arg(self.active_key())
                .arg(api_key_id)
                .arg(now_ms)
                .arg(self.state_ttl_seconds())
                .query_async(&mut *conn)
                .await
                .map_err(|err| {
                    Self::redis_cache_error("failed to cut over retired api key state", err)
                })?;
        }

        if !retired_keys.is_empty() {
            let mut command = cmd("DEL");
            for key in retired_keys {
                command.arg(key);
            }
            let _: i64 = command.query_async(&mut *conn).await.map_err(|err| {
                Self::redis_cache_error("failed to delete retired api key state", err)
            })?;
        }
        cmd("SET")
            .arg(&cutover_completed_key)
            .arg("1")
            .query_async::<()>(&mut *conn)
            .await
            .map_err(|err| {
                Self::redis_cache_error("failed to persist retired api key cutover state", err)
            })?;
        Ok(())
    }

    fn append_admission_args(
        &self,
        command: &mut Cmd,
        api_key: &CacheApiKey,
        now_ms: i64,
        baseline: &ApiKeyRollupBaseline,
        lease_now_ms: i64,
        lease_id: &str,
    ) {
        let minute_bucket = minute_bucket_start(now_ms);
        command
            .arg(api_key.id)
            .arg(now_ms)
            .arg(lease_now_ms)
            .arg(self.lease_ttl_ms())
            .arg(self.state_ttl_seconds())
            .arg(minute_bucket)
            .arg(baseline.day_bucket)
            .arg(baseline.daily_request_count)
            .arg(baseline.daily_token_count)
            .arg(baseline.month_bucket)
            .arg(baseline.monthly_token_count)
            .arg(optional_i32(api_key.rate_limit_rpm))
            .arg(optional_i32(api_key.max_concurrent_requests))
            .arg(optional_i64(api_key.quota_daily_requests))
            .arg(optional_i64(api_key.quota_daily_tokens))
            .arg(optional_i64(api_key.quota_monthly_tokens))
            .arg(lease_id);
    }

    fn append_completion_args(
        &self,
        command: &mut Cmd,
        delta: &ApiKeyCompletionDelta,
        baseline: &ApiKeyRollupBaseline,
    ) {
        command
            .arg(delta.api_key_id)
            .arg(delta.occurred_at)
            .arg(self.state_ttl_seconds())
            .arg(baseline.day_bucket)
            .arg(baseline.daily_request_count)
            .arg(baseline.daily_token_count)
            .arg(baseline.month_bucket)
            .arg(baseline.monthly_token_count)
            .arg(delta.total_tokens);
    }

    async fn prune_expired_leases(&self, api_key_id: i64) -> Result<u32, AppStoreError> {
        let mut conn = self
            .pool
            .get()
            .await
            .map_err(|err| Self::redis_cache_error("failed to get redis connection", err))?;
        let leases_key = self.leases_key(api_key_id);
        let now_ms = Utc::now().timestamp_millis();
        let _: i64 = cmd("ZREMRANGEBYSCORE")
            .arg(&leases_key)
            .arg("-inf")
            .arg(now_ms)
            .query_async(&mut *conn)
            .await
            .map_err(|err| Self::redis_cache_error("failed to prune api key leases", err))?;
        let current_concurrency: i64 = cmd("ZCARD")
            .arg(&leases_key)
            .query_async(&mut *conn)
            .await
            .map_err(|err| Self::redis_cache_error("failed to count api key leases", err))?;
        Ok(u32::try_from(current_concurrency).unwrap_or(u32::MAX))
    }

    async fn load_state_hash(
        &self,
        api_key_id: i64,
    ) -> Result<HashMap<String, String>, AppStoreError> {
        let mut conn = self
            .pool
            .get()
            .await
            .map_err(|err| Self::redis_cache_error("failed to get redis connection", err))?;
        cmd("HGETALL")
            .arg(self.state_key(api_key_id))
            .query_async(&mut *conn)
            .await
            .map_err(|err| Self::redis_cache_error("failed to load api key runtime state", err))
    }

    async fn remove_active_ids(&self, ids: &[String]) -> Result<(), AppStoreError> {
        if ids.is_empty() {
            return Ok(());
        }
        let mut conn = self
            .pool
            .get()
            .await
            .map_err(|err| Self::redis_cache_error("failed to get redis connection", err))?;
        let mut command = cmd("SREM");
        command.arg(self.active_key());
        for id in ids {
            command.arg(id);
        }
        let _: i64 = command
            .query_async(&mut *conn)
            .await
            .map_err(|err| Self::redis_cache_error("failed to remove inactive api keys", err))?;
        Ok(())
    }
}

#[async_trait]
impl ApiKeyRuntimeStore for RedisApiKeyRuntimeStore {
    async fn snapshot(&self, api_key_id: i64) -> Result<ApiKeyGovernanceSnapshot, AppStoreError> {
        let current_concurrency = self.prune_expired_leases(api_key_id).await?;
        let state = self.load_state_hash(api_key_id).await?;
        Ok(snapshot_from_hash(api_key_id, current_concurrency, &state))
    }

    async fn snapshots(&self) -> Result<Vec<ApiKeyGovernanceSnapshot>, AppStoreError> {
        let ids: Vec<String> = {
            let mut conn =
                self.pool.get().await.map_err(|err| {
                    Self::redis_cache_error("failed to get redis connection", err)
                })?;
            cmd("SMEMBERS")
                .arg(self.active_key())
                .query_async(&mut *conn)
                .await
                .map_err(|err| Self::redis_cache_error("failed to list active api keys", err))?
        };

        let mut snapshots = Vec::new();
        let mut stale_ids = Vec::new();
        for raw_id in ids {
            let Ok(api_key_id) = raw_id.parse::<i64>() else {
                stale_ids.push(raw_id);
                continue;
            };
            let snapshot = self.snapshot(api_key_id).await?;
            if snapshot_is_active(&snapshot) {
                snapshots.push(snapshot);
            } else {
                stale_ids.push(raw_id);
            }
        }

        self.remove_active_ids(&stale_ids).await?;
        snapshots.sort_by_key(|snapshot| snapshot.api_key_id);
        Ok(snapshots)
    }

    async fn try_begin_request(
        &self,
        api_key: &CacheApiKey,
        now_ms: i64,
        baseline: &ApiKeyRollupBaseline,
    ) -> Result<Option<ApiKeyRequestLease>, ApiKeyGovernanceAdmissionError> {
        let lease_id = Uuid::new_v4().to_string();
        let lease_now_ms = Utc::now().timestamp_millis();
        let mut conn =
            self.pool.get().await.map_err(|err| {
                Self::redis_admission_error("failed to get redis connection", err)
            })?;

        let mut command = cmd("EVAL");
        command
            .arg(ADMISSION_SCRIPT)
            .arg(3)
            .arg(self.state_key(api_key.id))
            .arg(self.leases_key(api_key.id))
            .arg(self.active_key());
        self.append_admission_args(
            &mut command,
            api_key,
            now_ms,
            baseline,
            lease_now_ms,
            &lease_id,
        );

        let result: (i64, String, i64, i64, String) = command
            .query_async(&mut *conn)
            .await
            .map_err(|err| Self::redis_admission_error("api key admission script failed", err))?;

        admission_result_to_domain(api_key.id, now_ms, result)
    }

    async fn release_request_lease(&self, lease: &ApiKeyRequestLease) -> Result<(), AppStoreError> {
        let mut conn = self
            .pool
            .get()
            .await
            .map_err(|err| Self::redis_cache_error("failed to get redis connection", err))?;
        let _: i64 = cmd("ZREM")
            .arg(self.leases_key(lease.api_key_id()))
            .arg(lease.lease_id())
            .query_async(&mut *conn)
            .await
            .map_err(|err| Self::redis_cache_error("failed to release api key lease", err))?;
        Ok(())
    }

    async fn apply_completion(
        &self,
        delta: &ApiKeyCompletionDelta,
        baseline: &ApiKeyRollupBaseline,
    ) -> Result<(), AppStoreError> {
        let mut conn = self
            .pool
            .get()
            .await
            .map_err(|err| Self::redis_cache_error("failed to get redis connection", err))?;
        let mut command = cmd("EVAL");
        command
            .arg(COMPLETION_SCRIPT)
            .arg(2)
            .arg(self.state_key(delta.api_key_id))
            .arg(self.active_key());
        self.append_completion_args(&mut command, delta, baseline);
        let _: i64 = command
            .query_async(&mut *conn)
            .await
            .map_err(|err| Self::redis_cache_error("api key completion script failed", err))?;
        Ok(())
    }
}

fn optional_i32(value: Option<i32>) -> String {
    value.map(|value| value.to_string()).unwrap_or_default()
}

fn optional_i64(value: Option<i64>) -> String {
    value.map(|value| value.to_string()).unwrap_or_default()
}

fn parse_i64_field(state: &HashMap<String, String>, field: &str) -> i64 {
    state
        .get(field)
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or_default()
}

fn parse_u32_field(state: &HashMap<String, String>, field: &str) -> u32 {
    u32::try_from(parse_i64_field(state, field)).unwrap_or(u32::MAX)
}

fn parse_optional_i64_field(state: &HashMap<String, String>, field: &str) -> Option<i64> {
    state.get(field).and_then(|value| value.parse::<i64>().ok())
}

fn snapshot_from_hash(
    api_key_id: i64,
    current_concurrency: u32,
    state: &HashMap<String, String>,
) -> ApiKeyGovernanceSnapshot {
    ApiKeyGovernanceSnapshot {
        api_key_id,
        current_concurrency,
        current_minute_bucket: parse_optional_i64_field(state, "minute_bucket"),
        current_minute_request_count: parse_u32_field(state, "minute_request_count"),
        day_bucket: parse_optional_i64_field(state, "day_bucket"),
        daily_request_count: parse_i64_field(state, "daily_request_count"),
        daily_token_count: parse_i64_field(state, "daily_token_count"),
        month_bucket: parse_optional_i64_field(state, "month_bucket"),
        monthly_token_count: parse_i64_field(state, "monthly_token_count"),
    }
}

fn snapshot_is_active(snapshot: &ApiKeyGovernanceSnapshot) -> bool {
    snapshot.current_concurrency > 0
        || snapshot.current_minute_request_count > 0
        || snapshot.daily_request_count > 0
        || snapshot.daily_token_count > 0
        || snapshot.monthly_token_count > 0
}

fn admission_result_to_domain(
    api_key_id: i64,
    now_ms: i64,
    result: (i64, String, i64, i64, String),
) -> Result<Option<ApiKeyRequestLease>, ApiKeyGovernanceAdmissionError> {
    let (allowed, marker, limit, current, _) = result;
    if allowed == 1 {
        return if marker.is_empty() {
            Ok(None)
        } else {
            Ok(Some(ApiKeyRequestLease::new(api_key_id, marker)))
        };
    }

    let current_u32 = u32::try_from(current).unwrap_or(u32::MAX);
    match marker.as_str() {
        "rate" => Err(ApiKeyGovernanceAdmissionError::RateLimited {
            limit: i32::try_from(limit).unwrap_or(i32::MAX),
            current: current_u32,
            retry_after: retry_after_to_next_minute(now_ms),
        }),
        "concurrency" => Err(ApiKeyGovernanceAdmissionError::ConcurrencyLimited {
            limit: i32::try_from(limit).unwrap_or(i32::MAX),
            current: current_u32,
        }),
        "daily_request" => Err(ApiKeyGovernanceAdmissionError::DailyRequestQuotaExceeded {
            limit,
            current,
            retry_after: retry_after_to_next_day(now_ms),
        }),
        "daily_token" => Err(ApiKeyGovernanceAdmissionError::DailyTokenQuotaExceeded {
            limit,
            current,
            retry_after: retry_after_to_next_day(now_ms),
        }),
        "monthly_token" => Err(ApiKeyGovernanceAdmissionError::MonthlyTokenQuotaExceeded {
            limit,
            current,
            retry_after: retry_after_to_next_month(now_ms),
        }),
        _ => Err(ApiKeyGovernanceAdmissionError::Internal(format!(
            "api key admission script returned unknown result marker: {marker}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bb8::Pool;
    use bb8_redis::RedisConnectionManager;
    use std::env;
    use std::sync::Arc;

    use super::super::types::{day_bucket_start, month_bucket_start};
    use crate::database::TestDatabase;
    use crate::schema::enum_def::Action;
    use crate::service::runtime::{
        ApiKeyGovernanceService, FixedApiKeyGovernanceClock,
        provider_key_selection::{ProviderKeyCursorStore, RedisProviderKeyCursorStore},
    };

    #[test]
    fn redis_v3_runtime_contract_has_no_monetary_arguments_or_hash_fields() {
        assert_eq!(API_KEY_RUNTIME_NAMESPACE, "api_key:v3");
        assert_eq!(RETIRED_API_KEY_RUNTIME_NAMESPACE, "api_key:v2");
        for script in [ADMISSION_SCRIPT, COMPLETION_SCRIPT] {
            for retired_term in ["budget", "currency", "billed", "amount_nanos"] {
                assert!(
                    !script
                        .split(|character: char| {
                            !character.is_ascii_alphanumeric() && character != '_'
                        })
                        .any(|token| token == retired_term),
                    "active Redis script retained {retired_term}"
                );
            }
        }
    }

    #[test]
    fn redis_admission_result_mapping_preserves_exact_reset_facts_offline() {
        const NOW_MS: i64 = 1_767_225_599_999;
        let cases = [
            (
                "rate",
                ApiKeyGovernanceAdmissionError::RateLimited {
                    limit: 7,
                    current: 8,
                    retry_after: Duration::from_millis(1),
                },
            ),
            (
                "daily_request",
                ApiKeyGovernanceAdmissionError::DailyRequestQuotaExceeded {
                    limit: 7,
                    current: 8,
                    retry_after: Duration::from_millis(1),
                },
            ),
            (
                "daily_token",
                ApiKeyGovernanceAdmissionError::DailyTokenQuotaExceeded {
                    limit: 7,
                    current: 8,
                    retry_after: Duration::from_millis(1),
                },
            ),
            (
                "monthly_token",
                ApiKeyGovernanceAdmissionError::MonthlyTokenQuotaExceeded {
                    limit: 7,
                    current: 8,
                    retry_after: Duration::from_millis(1),
                },
            ),
        ];

        for (marker, expected) in cases {
            let actual = admission_result_to_domain(
                42,
                NOW_MS,
                (0, marker.to_string(), 7, 8, String::new()),
            )
            .expect_err("rejection marker should map to a domain error");
            assert_eq!(actual, expected, "marker={marker}");
        }

        assert_eq!(
            admission_result_to_domain(
                42,
                NOW_MS,
                (0, "concurrency".to_string(), 7, 8, String::new()),
            )
            .expect_err("concurrency marker should reject")
            .retry_after(),
            None
        );
    }

    fn cache_api_key(id: i64) -> CacheApiKey {
        CacheApiKey {
            id,
            api_key_hash: format!("hash-{id}"),
            key_prefix: "cyder-prefix".to_string(),
            key_last4: "1234".to_string(),
            name: format!("redis-runtime-{id}"),
            description: None,
            default_action: Action::Allow,
            is_enabled: true,
            expires_at: None,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
            quota_daily_requests: None,
            quota_daily_tokens: None,
            quota_monthly_tokens: None,
            acl_rules: vec![],
        }
    }

    async fn redis_pool_or_skip() -> Option<RedisPool> {
        let Ok(url) = env::var("CYDER_TEST_REDIS_URL") else {
            println!("skipping redis api key runtime tests: CYDER_TEST_REDIS_URL is not set");
            return None;
        };
        let manager = RedisConnectionManager::new(url.as_str())
            .expect("CYDER_TEST_REDIS_URL should be a valid Redis URL");
        Some(
            Pool::builder()
                .max_size(4)
                .build(manager)
                .await
                .expect("test Redis pool should connect"),
        )
    }

    fn redis_store(pool: RedisPool, key_prefix: &str) -> RedisApiKeyRuntimeStore {
        RedisApiKeyRuntimeStore::new(
            pool,
            key_prefix.to_string(),
            Duration::from_secs(60),
            Duration::from_secs(3600),
        )
    }

    #[tokio::test]
    async fn redis_v3_cutover_whitelists_non_monetary_v2_state_and_preserves_provider_cursor() {
        let Some(pool) = redis_pool_or_skip().await else {
            return;
        };
        let prefix = format!("runtime:test:{}:", Uuid::new_v4());
        let api_key = cache_api_key(710_000);
        let now_ms = Utc::now().timestamp_millis();
        let baseline = ApiKeyRollupBaseline {
            day_bucket: day_bucket_start(now_ms),
            month_bucket: month_bucket_start(now_ms),
            ..ApiKeyRollupBaseline::default()
        };
        let cursor = RedisProviderKeyCursorStore::new(
            pool.clone(),
            prefix.clone(),
            Duration::from_secs(3_600),
        );
        assert_eq!(cursor.next_queue_index(810_000, 3).await.unwrap(), 0);
        assert_eq!(cursor.next_queue_index(810_000, 3).await.unwrap(), 1);

        let mut connection = pool.get().await.expect("Redis test connection");
        let old_state_key = format!("{}api_key:v2:{}:state", prefix, api_key.id);
        let old_leases_key = format!("{}api_key:v2:{}:leases", prefix, api_key.id);
        let old_active_key = format!("{}api_key:v2:active", prefix);
        let _: i64 = cmd("HSET")
            .arg(&old_state_key)
            .arg("minute_bucket")
            .arg(minute_bucket_start(now_ms))
            .arg("minute_request_count")
            .arg(4)
            .arg("day_bucket")
            .arg(day_bucket_start(now_ms))
            .arg("daily_request_count")
            .arg(5)
            .arg("daily_token_count")
            .arg(6)
            .arg("month_bucket")
            .arg(month_bucket_start(now_ms))
            .arg("monthly_token_count")
            .arg(7)
            .arg("updated_at_ms")
            .arg(now_ms)
            .arg("daily_budget:USD")
            .arg(999)
            .arg("monthly_budget:USD")
            .arg(999)
            .query_async(&mut *connection)
            .await
            .expect("v2 API key namespace state should seed");
        let _: i64 = cmd("ZADD")
            .arg(&old_leases_key)
            .arg(now_ms.saturating_sub(1))
            .arg("expired")
            .arg(now_ms.saturating_add(60_000))
            .arg("active")
            .query_async(&mut *connection)
            .await
            .expect("v2 request leases should seed");
        let _: i64 = cmd("SADD")
            .arg(&old_active_key)
            .arg(api_key.id)
            .query_async(&mut *connection)
            .await
            .expect("v2 API key namespace active set should seed");
        drop(connection);

        let store = redis_store(pool.clone(), &prefix);
        store
            .cutover_retired_v2_namespace()
            .await
            .expect("v2 API key runtime state should cut over");
        let snapshot = store
            .snapshot(api_key.id)
            .await
            .expect("v3 snapshot should load");
        assert_eq!(snapshot.current_minute_request_count, 4);
        assert_eq!(snapshot.daily_request_count, 5);
        assert_eq!(snapshot.daily_token_count, 6);
        assert_eq!(snapshot.monthly_token_count, 7);
        assert_eq!(snapshot.current_concurrency, 1);

        let mut connection = pool.get().await.expect("Redis test connection");
        let old_keys: Vec<String> = cmd("KEYS")
            .arg(format!("{}api_key:v2:*", prefix))
            .query_async(&mut *connection)
            .await
            .expect("retired namespace should be queryable");
        assert!(old_keys.is_empty());
        let fields: Vec<String> = cmd("HKEYS")
            .arg(store.state_key(api_key.id))
            .query_async(&mut *connection)
            .await
            .expect("v3 state fields should load");
        assert!(fields.iter().all(|field| {
            !field.contains("budget") && !field.contains("currency") && !field.contains("billed")
        }));
        assert_eq!(cursor.next_queue_index(810_000, 3).await.unwrap(), 2);

        let cutover_completed: bool = cmd("EXISTS")
            .arg(store.retired_cutover_completed_key())
            .query_async(&mut *connection)
            .await
            .expect("v2 cutover completion marker should be queryable");
        assert!(cutover_completed);
        cmd("SET")
            .arg(&old_active_key)
            .arg("wrong-type-after-cutover")
            .query_async::<()>(&mut *connection)
            .await
            .expect("retired active key should be made invalid for the fast-path check");
        drop(connection);

        store
            .cutover_retired_v2_namespace()
            .await
            .expect("completed v2 cutover should not inspect the retired namespace again");
    }

    #[tokio::test]
    async fn redis_store_shared_services_enforce_concurrency_limit() {
        let Some(pool) = redis_pool_or_skip().await else {
            return;
        };
        let prefix = format!("runtime:test:{}:", Uuid::new_v4());
        let test_db_context =
            TestDatabase::new_sqlite_default("redis-api-key-concurrency-contract.sqlite").await;
        let database = test_db_context.runtime();
        let service_a = ApiKeyGovernanceService::new(
            Arc::clone(&database),
            Arc::new(redis_store(pool.clone(), &prefix)),
        );
        let service_b =
            ApiKeyGovernanceService::new(database, Arc::new(redis_store(pool.clone(), &prefix)));
        let api_key = CacheApiKey {
            max_concurrent_requests: Some(1),
            ..cache_api_key(710_001)
        };
        (async {
            let lease = service_a
                .try_begin_api_key_request(&api_key)
                .await
                .expect("first request should be admitted")
                .expect("concurrency limit should create lease");

            let err = service_b
                .try_begin_api_key_request(&api_key)
                .await
                .expect_err("second service should see shared concurrency");
            assert_eq!(
                err,
                ApiKeyGovernanceAdmissionError::ConcurrencyLimited {
                    limit: 1,
                    current: 1,
                }
            );

            service_a
                .release_api_key_request_lease(lease)
                .await
                .expect("release should succeed");

            service_b
                .try_begin_api_key_request(&api_key)
                .await
                .expect("second service should admit after release");
        })
        .await;
    }

    #[tokio::test]
    async fn redis_store_shared_services_enforce_rate_limit() {
        let Some(pool) = redis_pool_or_skip().await else {
            return;
        };
        let prefix = format!("runtime:test:{}:", Uuid::new_v4());
        let clock = Arc::new(FixedApiKeyGovernanceClock::new(1_785_760_499_999));
        let test_db_context =
            TestDatabase::new_sqlite_default("redis-api-key-rpm-contract.sqlite").await;
        let database = test_db_context.runtime();
        let service_a = ApiKeyGovernanceService::new_with_clock(
            Arc::clone(&database),
            Arc::new(redis_store(pool.clone(), &prefix)),
            clock.clone(),
        );
        let service_b = ApiKeyGovernanceService::new_with_clock(
            database,
            Arc::new(redis_store(pool.clone(), &prefix)),
            clock,
        );
        let api_key = CacheApiKey {
            rate_limit_rpm: Some(1),
            ..cache_api_key(710_002)
        };
        (async {
            service_a
                .try_begin_api_key_request(&api_key)
                .await
                .expect("first request should be admitted");

            let err = service_b
                .try_begin_api_key_request(&api_key)
                .await
                .expect_err("second service should share rpm bucket");
            assert_eq!(
                err,
                ApiKeyGovernanceAdmissionError::RateLimited {
                    limit: 1,
                    current: 1,
                    retry_after: Duration::from_millis(1),
                }
            );
        })
        .await;
    }

    #[tokio::test]
    async fn redis_store_completion_written_by_one_service_is_visible_to_another() {
        let Some(pool) = redis_pool_or_skip().await else {
            return;
        };
        let prefix = format!("runtime:test:{}:", Uuid::new_v4());
        let test_db_context =
            TestDatabase::new_sqlite_default("redis-api-key-completion-contract.sqlite").await;
        let database = test_db_context.runtime();
        let service_a = ApiKeyGovernanceService::new(
            Arc::clone(&database),
            Arc::new(redis_store(pool.clone(), &prefix)),
        );
        let service_b =
            ApiKeyGovernanceService::new(database, Arc::new(redis_store(pool.clone(), &prefix)));
        let api_key = cache_api_key(710_003);
        (async {
            service_a
                .try_begin_api_key_request(&api_key)
                .await
                .expect("request should be admitted");
            service_a
                .record_api_key_completion(&ApiKeyCompletionDelta {
                    api_key_id: api_key.id,
                    occurred_at: Utc::now().timestamp_millis(),
                    total_tokens: 17,
                })
                .await
                .expect("completion should be recorded");

            let snapshot = service_b
                .get_api_key_governance_snapshot(api_key.id)
                .await
                .expect("snapshot should load from shared Redis state");
            assert_eq!(snapshot.daily_request_count, 1);
            assert_eq!(snapshot.daily_token_count, 17);
            assert_eq!(snapshot.monthly_token_count, 17);
            assert_eq!(
                service_b
                    .list_api_key_governance_snapshots()
                    .await
                    .expect("active snapshots should load")
                    .len(),
                1
            );
        })
        .await;
    }

    #[tokio::test]
    async fn redis_store_same_bucket_baseline_does_not_overwrite_live_counters() {
        let Some(pool) = redis_pool_or_skip().await else {
            return;
        };
        let prefix = format!("runtime:test:{}:", Uuid::new_v4());
        let store_a = redis_store(pool.clone(), &prefix);
        let store_b = redis_store(pool.clone(), &prefix);
        let api_key = cache_api_key(710_004);
        let now_ms = Utc::now().timestamp_millis();
        let baseline = ApiKeyRollupBaseline {
            day_bucket: day_bucket_start(now_ms),
            daily_request_count: 10,
            daily_token_count: 20,
            month_bucket: month_bucket_start(now_ms),
            monthly_token_count: 40,
        };

        store_a
            .try_begin_request(&api_key, now_ms, &baseline)
            .await
            .expect("request should be admitted");
        store_a
            .apply_completion(
                &ApiKeyCompletionDelta {
                    api_key_id: api_key.id,
                    occurred_at: now_ms,
                    total_tokens: 5,
                },
                &baseline,
            )
            .await
            .expect("completion should apply");

        let conflicting_baseline = ApiKeyRollupBaseline {
            daily_request_count: 999,
            daily_token_count: 999,
            monthly_token_count: 999,
            ..baseline.clone()
        };
        store_b
            .try_begin_request(&api_key, now_ms + 1_000, &conflicting_baseline)
            .await
            .expect("same bucket request should be admitted");

        let snapshot = store_b
            .snapshot(api_key.id)
            .await
            .expect("snapshot should load");
        assert_eq!(snapshot.daily_request_count, 12);
        assert_eq!(snapshot.daily_token_count, 25);
        assert_eq!(snapshot.monthly_token_count, 45);
    }
}
