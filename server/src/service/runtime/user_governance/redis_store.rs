use std::{collections::HashMap, time::Duration};

use async_trait::async_trait;
use bb8_redis::redis::cmd;
use chrono::Utc;
use cyder_domain::user::{UserGovernanceAdmissionError, UserGovernanceRevision, UserRequestLease};
use uuid::Uuid;

use crate::service::{app_state::AppStoreError, redis::RedisPool};

use super::types::{
    UserRuntimePolicy, UserRuntimeSnapshot, UserRuntimeStore, minute_bucket_start,
    retry_after_to_next_minute,
};

const NAMESPACE: &str = "user_governance:v1";

// Keep the existing state/lease keys: changing limits or tagging the new
// policy revision must preserve the minute count and every active lease.
const PUBLISH_SCRIPT: &str = r#"
local state_key = KEYS[1]
local user_revision = ARGV[1]
local enabled = ARGV[2]
local rpm = ARGV[3]
local concurrency = ARGV[4]
local ttl_seconds = tonumber(ARGV[5])
local policy_revision = ARGV[6]
local function valid(v)
    return v and (v == '0' or v:match('^[1-9][0-9]*$')) and
        (#v < 19 or (#v == 19 and v <= '9223372036854775807'))
end
local function compare(a,b)
    if not valid(a) or not valid(b) then return nil end
    if #a ~= #b then return #a < #b and -1 or 1 end
    if a == b then return 0 end
    return a < b and -1 or 1
end
local current_user = redis.call('HGET', state_key, 'revision')
local current_policy = redis.call('HGET', state_key, 'policy_revision')
if current_user then
    local u = compare(user_revision,current_user)
    if u == nil then return -1 end
    if current_policy then
        local p = compare(policy_revision,current_policy)
        if p == nil then return -1 end
        if u <= 0 and p <= 0 and (u < 0 or p < 0) then return 0 end
        if u < 0 or p < 0 then return -1 end
        if u == 0 and p == 0 then
            if redis.call('HGET', state_key, 'enabled') ~= enabled or
               redis.call('HGET', state_key, 'rpm') ~= rpm or
               redis.call('HGET', state_key, 'concurrency') ~= concurrency then return -1 end
            redis.call('EXPIRE', state_key, ttl_seconds)
            return 0
        end
    elseif u < 0 then
        -- The old cache contains only the real User revision. A fresh DB
        -- snapshot supplies the independent policy revision; no counter reset.
        return 0
    end
elseif current_policy then return -1 end
redis.call('HSET', state_key, 'revision', user_revision, 'policy_revision', policy_revision,
    'enabled', enabled, 'rpm', rpm, 'concurrency', concurrency)
redis.call('EXPIRE', state_key, ttl_seconds)
return 1
"#;

const ADMIT_SCRIPT: &str = r#"
local state_key = KEYS[1]
local leases_key = KEYS[2]
local expected_revision = ARGV[1]
local minute_bucket = ARGV[2]
local wall_now_ms = tonumber(ARGV[3])
local lease_ttl_ms = tonumber(ARGV[4])
local state_ttl_seconds = tonumber(ARGV[5])
local lease_id = ARGV[6]
local cached_revision = redis.call('HGET', state_key, 'revision')
local cached_policy = redis.call('HGET', state_key, 'policy_revision')
if not cached_revision or cached_revision ~= expected_revision or cached_policy ~= ARGV[7] then
    return {0, 'stale', cached_revision or '', cached_policy or ''}
end
if redis.call('HGET', state_key, 'enabled') ~= '1' then
    return {0, 'disabled', '0', '0'}
end
redis.call('ZREMRANGEBYSCORE', leases_key, '-inf', wall_now_ms)
local current_concurrency = tonumber(redis.call('ZCARD', leases_key)) or 0
local stored_bucket = tonumber(redis.call('HGET', state_key, 'minute_bucket'))
if not stored_bucket or tonumber(minute_bucket) > stored_bucket then
    redis.call('HSET', state_key, 'minute_bucket', minute_bucket, 'minute_count', 0)
end
local current_count = tonumber(redis.call('HGET', state_key, 'minute_count')) or 0
local rpm = redis.call('HGET', state_key, 'rpm')
if rpm ~= '' and current_count >= tonumber(rpm) then
    return {0, 'rate', rpm, tostring(current_count)}
end
local concurrency = redis.call('HGET', state_key, 'concurrency')
if concurrency ~= '' and current_concurrency >= tonumber(concurrency) then
    return {0, 'concurrency', concurrency, tostring(current_concurrency)}
end
redis.call('HINCRBY', state_key, 'minute_count', 1)
redis.call('ZADD', leases_key, wall_now_ms + lease_ttl_ms, lease_id)
redis.call('EXPIRE', state_key, state_ttl_seconds)
redis.call('EXPIRE', leases_key, state_ttl_seconds)
return {1, 'ok', '0', '0'}
"#;

const RENEW_SCRIPT: &str = r#"
local state_key = KEYS[1]
local leases_key = KEYS[2]
local lease_id = ARGV[1]
local now_ms = tonumber(ARGV[2])
local ttl_ms = tonumber(ARGV[3])
local state_ttl_seconds = tonumber(ARGV[4])
local expires_at = redis.call('ZSCORE', leases_key, lease_id)
if not expires_at or tonumber(expires_at) <= now_ms or redis.call('EXISTS', state_key) == 0 then
    redis.call('ZREM', leases_key, lease_id)
    return 0
end
redis.call('ZADD', leases_key, 'XX', now_ms + ttl_ms, lease_id)
redis.call('EXPIRE', state_key, state_ttl_seconds)
redis.call('EXPIRE', leases_key, state_ttl_seconds)
return 1
"#;

#[derive(Clone)]
pub struct RedisUserRuntimeStore {
    pool: RedisPool,
    key_prefix: String,
    lease_ttl: Duration,
    state_ttl: Duration,
}

impl RedisUserRuntimeStore {
    pub fn new(
        pool: RedisPool,
        key_prefix: String,
        lease_ttl: Duration,
        state_ttl: Duration,
    ) -> Self {
        Self {
            pool,
            key_prefix,
            lease_ttl,
            state_ttl,
        }
    }

    fn state_key(&self, user_id: i64) -> String {
        format!("{}{NAMESPACE}:{user_id}:state", self.key_prefix)
    }

    fn leases_key(&self, user_id: i64) -> String {
        format!("{}{NAMESPACE}:{user_id}:leases", self.key_prefix)
    }

    fn ttl_seconds(&self) -> u64 {
        self.state_ttl
            .as_secs()
            .max(self.lease_ttl.as_secs().saturating_add(1))
            .max(1)
    }

    fn ttl_ms(&self) -> i64 {
        i64::try_from(self.lease_ttl.as_millis()).unwrap_or(i64::MAX)
    }
}

#[async_trait]
impl UserRuntimeStore for RedisUserRuntimeStore {
    fn lease_renewal_interval(&self) -> Duration {
        (self.lease_ttl / 3).max(Duration::from_millis(10))
    }

    async fn publish_policy(&self, policy: UserRuntimePolicy) -> Result<(), AppStoreError> {
        let state_key = self.state_key(policy.user_id);
        let mut conn = self.pool.get().await.map_err(|error| {
            AppStoreError::CacheError(format!("failed to get User Redis connection: {error}"))
        })?;
        let result: i64 = cmd("EVAL")
            .arg(PUBLISH_SCRIPT)
            .arg(1)
            .arg(&state_key)
            .arg(policy.revision.user_revision())
            .arg(if policy.is_enabled { "1" } else { "0" })
            .arg(
                policy
                    .governance
                    .rate_limit_rpm()
                    .map(|value| value.to_string())
                    .unwrap_or_default(),
            )
            .arg(
                policy
                    .governance
                    .max_concurrent_requests()
                    .map(|value| value.to_string())
                    .unwrap_or_default(),
            )
            .arg(self.ttl_seconds())
            .arg(policy.revision.policy_revision())
            .query_async(&mut *conn)
            .await
            .map_err(|error| {
                AppStoreError::CacheError(format!("failed to publish User policy: {error}"))
            })?;
        if result == -1 {
            return Err(AppStoreError::CacheError(format!(
                "User {} has conflicting policy at revision {}",
                policy.user_id, policy.revision
            )));
        }
        Ok(())
    }

    async fn snapshot(&self, user_id: i64) -> Result<UserRuntimeSnapshot, AppStoreError> {
        let state_key = self.state_key(user_id);
        let leases_key = self.leases_key(user_id);
        let mut conn = self.pool.get().await.map_err(|error| {
            AppStoreError::CacheError(format!("failed to get User Redis connection: {error}"))
        })?;
        let fields: HashMap<String, String> = cmd("HGETALL")
            .arg(&state_key)
            .query_async(&mut *conn)
            .await
            .map_err(|error| {
                AppStoreError::CacheError(format!("failed to read User policy: {error}"))
            })?;
        let _: i64 = cmd("ZREMRANGEBYSCORE")
            .arg(&leases_key)
            .arg("-inf")
            .arg(Utc::now().timestamp_millis())
            .query_async(&mut *conn)
            .await
            .map_err(|error| {
                AppStoreError::CacheError(format!("failed to prune User leases: {error}"))
            })?;
        let current_concurrency: i64 = cmd("ZCARD")
            .arg(&leases_key)
            .query_async(&mut *conn)
            .await
            .map_err(|error| {
                AppStoreError::CacheError(format!("failed to read User leases: {error}"))
            })?;
        let parse_i64 =
            |name: &str| -> Option<i64> { fields.get(name).and_then(|value| value.parse().ok()) };
        let minute_request_count = parse_i64("minute_count").unwrap_or(0).max(0);
        Ok(UserRuntimeSnapshot {
            user_id,
            policy_revision: parse_i64("policy_revision"),
            user_revision: parse_i64("revision"),
            is_enabled: fields.get("enabled").map(|value| value == "1"),
            minute_bucket: parse_i64("minute_bucket"),
            minute_request_count: u32::try_from(minute_request_count).unwrap_or(u32::MAX),
            current_concurrency: u32::try_from(current_concurrency).unwrap_or(u32::MAX),
        })
    }

    async fn try_begin(
        &self,
        user_id: i64,
        expected_revision: UserGovernanceRevision,
        now_ms: i64,
    ) -> Result<UserRequestLease, UserGovernanceAdmissionError> {
        let state_key = self.state_key(user_id);
        let leases_key = self.leases_key(user_id);
        let lease = UserRequestLease::try_new(user_id, Uuid::new_v4().to_string())
            .map_err(|error| UserGovernanceAdmissionError::Internal(error.to_string()))?;
        let mut conn = self.pool.get().await.map_err(|error| {
            UserGovernanceAdmissionError::Internal(format!(
                "failed to get User Redis connection: {error}"
            ))
        })?;
        let response: (i64, String, String, String) = cmd("EVAL")
            .arg(ADMIT_SCRIPT)
            .arg(2)
            .arg(&state_key)
            .arg(&leases_key)
            .arg(expected_revision.user_revision())
            .arg(minute_bucket_start(now_ms))
            .arg(Utc::now().timestamp_millis())
            .arg(self.ttl_ms())
            .arg(self.ttl_seconds())
            .arg(lease.lease_id())
            .arg(expected_revision.policy_revision())
            .query_async(&mut *conn)
            .await
            .map_err(|error| {
                UserGovernanceAdmissionError::Internal(format!(
                    "failed to admit User request: {error}"
                ))
            })?;
        match response {
            (1, _, _, _) => Ok(lease),
            (0, kind, user, policy) if kind == "stale" => {
                let cached_revision = if user.is_empty() || policy.is_empty() {
                    None
                } else {
                    Some(
                        UserGovernanceRevision::try_new(
                            user.parse().map_err(|_| {
                                UserGovernanceAdmissionError::Internal(
                                    "invalid cached User revision".into(),
                                )
                            })?,
                            policy.parse().map_err(|_| {
                                UserGovernanceAdmissionError::Internal(
                                    "invalid cached admission revision".into(),
                                )
                            })?,
                        )
                        .map_err(|error| {
                            UserGovernanceAdmissionError::Internal(error.to_string())
                        })?,
                    )
                };
                Err(UserGovernanceAdmissionError::PolicyStale {
                    expected_revision,
                    cached_revision,
                })
            }
            (0, kind, _, _) if kind == "disabled" => Err(UserGovernanceAdmissionError::Disabled),
            (0, kind, limit, current) if kind == "rate" => {
                Err(UserGovernanceAdmissionError::RateLimited {
                    limit: limit.parse().map_err(|_| {
                        UserGovernanceAdmissionError::Internal(
                            "invalid cached admission limit".into(),
                        )
                    })?,
                    current: current.parse().map_err(|_| {
                        UserGovernanceAdmissionError::Internal(
                            "invalid cached admission count".into(),
                        )
                    })?,
                    retry_after: retry_after_to_next_minute(now_ms),
                })
            }
            (0, kind, limit, current) if kind == "concurrency" => {
                Err(UserGovernanceAdmissionError::ConcurrencyLimited {
                    limit: limit.parse().map_err(|_| {
                        UserGovernanceAdmissionError::Internal(
                            "invalid cached admission limit".into(),
                        )
                    })?,
                    current: current.parse().map_err(|_| {
                        UserGovernanceAdmissionError::Internal(
                            "invalid cached admission count".into(),
                        )
                    })?,
                })
            }
            other => Err(UserGovernanceAdmissionError::Internal(format!(
                "unexpected User Redis admission result: {other:?}"
            ))),
        }
    }

    async fn release(&self, lease: &UserRequestLease) -> Result<(), AppStoreError> {
        let mut conn = self.pool.get().await.map_err(|error| {
            AppStoreError::CacheError(format!("failed to get User Redis connection: {error}"))
        })?;
        let _: i64 = cmd("ZREM")
            .arg(self.leases_key(lease.user_id()))
            .arg(lease.lease_id())
            .query_async(&mut *conn)
            .await
            .map_err(|error| {
                AppStoreError::CacheError(format!("failed to release User lease: {error}"))
            })?;
        Ok(())
    }

    async fn renew(&self, lease: &UserRequestLease) -> Result<bool, AppStoreError> {
        let mut conn = self.pool.get().await.map_err(|error| {
            AppStoreError::CacheError(format!("failed to get User Redis connection: {error}"))
        })?;
        let renewed: i64 = cmd("EVAL")
            .arg(RENEW_SCRIPT)
            .arg(2)
            .arg(self.state_key(lease.user_id()))
            .arg(self.leases_key(lease.user_id()))
            .arg(lease.lease_id())
            .arg(Utc::now().timestamp_millis())
            .arg(self.ttl_ms())
            .arg(self.ttl_seconds())
            .query_async(&mut *conn)
            .await
            .map_err(|error| {
                AppStoreError::CacheError(format!("failed to renew User lease: {error}"))
            })?;
        Ok(renewed == 1)
    }
}
