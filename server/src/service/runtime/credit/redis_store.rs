use std::{collections::HashMap, str::FromStr};

use async_trait::async_trait;
use bb8_redis::redis::{Script, cmd};

use {crate::service::redis::RedisPool, cyder_domain::credit::AccountCurrency};

use super::types::{
    CREDIT_RUNTIME_KEY_TTL_SECONDS, CREDIT_RUNTIME_LEASE_TTL_MS, CREDIT_RUNTIME_MUTATION_TTL_MS,
    CREDIT_RUNTIME_NAMESPACE, CREDIT_RUNTIME_TRUST_WINDOW_MS, CreditRuntimeAdmissionOutcome,
    CreditRuntimeFacts, CreditRuntimeMutationOutcome, CreditRuntimeReplaceOutcome,
    CreditRuntimeRevision, CreditRuntimeSnapshot, CreditRuntimeStore, CreditRuntimeStoreError,
    currency_name, parse_field, parse_status, status_name,
};

const REPLACE_SCRIPT: &str = r#"
local state_key = KEYS[1]
local leases_key = KEYS[2]
local index_key = KEYS[3]

local function trim_decimal(value)
    local trimmed = string.gsub(value, '^0+', '')
    if trimmed == '' then return '0' end
    return trimmed
end

local function compare_decimal(left, right)
    left = trim_decimal(left)
    right = trim_decimal(right)
    if string.len(left) < string.len(right) then return -1 end
    if string.len(left) > string.len(right) then return 1 end
    if left < right then return -1 end
    if left > right then return 1 end
    return 0
end

local function same_field(name, value)
    return redis.call('HGET', state_key, name) == value
end

local current_projection = redis.call('HGET', state_key, 'projection_revision')
local outcome = 1
if current_projection then
    local ordering = compare_decimal(ARGV[5], current_projection)
    if ordering == 0 then
        ordering = compare_decimal(ARGV[6], redis.call('HGET', state_key, 'account_revision'))
    end
    if ordering < 0 then
        return 0
    end
    if ordering == 0 then
        if not same_field('account_id', ARGV[1])
            or not same_field('api_key_id', ARGV[2])
            or not same_field('currency', ARGV[3])
            or not same_field('status', ARGV[4])
            or not same_field('available_amount_picos', ARGV[7])
            or not same_field('available_sign', ARGV[12])
            or not same_field('consumed_amount_picos', ARGV[8])
            or not same_field('unknown_exposure_count', ARGV[9])
            or not same_field('updated_at', ARGV[10]) then
            return -1
        end
        local current_verified_at = tonumber(redis.call('HGET', state_key, 'verified_at')) or 0
        local next_verified_at = math.max(current_verified_at, tonumber(ARGV[11]))
        redis.call('HSET', state_key, 'verified_at', next_verified_at)
        outcome = 3
    else
        outcome = 2
    end
end

if outcome ~= 3 then
    redis.call('HSET', state_key,
        'account_id', ARGV[1],
        'api_key_id', ARGV[2],
        'currency', ARGV[3],
        'status', ARGV[4],
        'projection_revision', ARGV[5],
        'account_revision', ARGV[6],
        'available_amount_picos', ARGV[7],
        'available_sign', ARGV[12],
        'consumed_amount_picos', ARGV[8],
        'unknown_exposure_count', ARGV[9],
        'updated_at', ARGV[10],
        'verified_at', ARGV[11]
    )
end

redis.call('ZADD', index_key, 0, ARGV[14])
redis.call('EXPIRE', state_key, ARGV[13])
if redis.call('EXISTS', leases_key) == 1 then
    redis.call('EXPIRE', leases_key, ARGV[13])
end
redis.call('EXPIRE', index_key, ARGV[13])
return outcome
"#;

const ADMIT_SCRIPT: &str = r#"
local state_key = KEYS[1]
local leases_key = KEYS[2]
local index_key = KEYS[3]
local mutation_key = KEYS[4]
if redis.call('EXISTS', state_key) == 0 then return 0 end

local now_ms = tonumber(ARGV[1])
local verified_at = tonumber(redis.call('HGET', state_key, 'verified_at'))
if not verified_at or now_ms < verified_at or now_ms - verified_at > tonumber(ARGV[2]) then
    return 1
end
redis.call('ZREMRANGEBYSCORE', leases_key, '-inf', now_ms)
if redis.call('EXISTS', mutation_key) == 1 then return 4 end
if redis.call('HGET', state_key, 'status') ~= 'OPEN' then return 2 end
if redis.call('HGET', state_key, 'available_sign') ~= '1' then return 3 end

redis.call('ZADD', leases_key, 'NX', now_ms + tonumber(ARGV[4]), ARGV[3])
redis.call('EXPIRE', state_key, ARGV[5])
redis.call('EXPIRE', leases_key, ARGV[5])
redis.call('EXPIRE', index_key, ARGV[5])
return 5
"#;

const RELEASE_SCRIPT: &str = r#"
redis.call('ZREMRANGEBYSCORE', KEYS[2], '-inf', tonumber(ARGV[1]))
redis.call('ZREM', KEYS[2], ARGV[2])
if redis.call('EXISTS', KEYS[1]) == 1 then
    redis.call('EXPIRE', KEYS[1], ARGV[3])
end
if redis.call('EXISTS', KEYS[2]) == 1 then
    redis.call('EXPIRE', KEYS[2], ARGV[3])
end
if redis.call('EXISTS', KEYS[3]) == 1 then
    redis.call('EXPIRE', KEYS[3], ARGV[3])
end
return 1
"#;

const BEGIN_MUTATION_SCRIPT: &str = r#"
local state_key = KEYS[1]
local leases_key = KEYS[2]
local mutation_key = KEYS[3]
if redis.call('EXISTS', state_key) == 0 then return 0 end

local now_ms = tonumber(ARGV[1])
local verified_at = tonumber(redis.call('HGET', state_key, 'verified_at'))
if not verified_at or now_ms < verified_at or now_ms - verified_at > tonumber(ARGV[2]) then
    return 1
end
redis.call('ZREMRANGEBYSCORE', leases_key, '-inf', now_ms)
if redis.call('ZCARD', leases_key) > 0 then return 2 end

local owner = redis.call('GET', mutation_key)
if owner and owner ~= ARGV[3] then return 3 end
redis.call('SET', mutation_key, ARGV[3], 'PX', ARGV[4])
return 4
"#;

const END_MUTATION_SCRIPT: &str = r#"
if redis.call('GET', KEYS[1]) == ARGV[1] then
    return redis.call('DEL', KEYS[1])
end
return 0
"#;

#[derive(Clone)]
pub struct RedisCreditRuntimeStore {
    pool: RedisPool,
    key_prefix: String,
}

impl RedisCreditRuntimeStore {
    pub fn new(pool: RedisPool, key_prefix: impl Into<String>) -> Self {
        Self {
            pool,
            key_prefix: key_prefix.into(),
        }
    }

    pub fn namespace_prefix(&self) -> String {
        format!("{}{CREDIT_RUNTIME_NAMESPACE}", self.key_prefix)
    }

    fn state_key(&self, account_id: i64) -> String {
        format!("{}:{account_id}:state", self.namespace_prefix())
    }

    fn leases_key(&self, account_id: i64) -> String {
        format!("{}:{account_id}:leases", self.namespace_prefix())
    }

    fn index_key(&self) -> String {
        format!("{}:accounts", self.namespace_prefix())
    }

    fn mutation_key(&self, account_id: i64) -> String {
        format!("{}:{account_id}:mutation", self.namespace_prefix())
    }

    fn unavailable(context: &str, error: impl std::fmt::Display) -> CreditRuntimeStoreError {
        CreditRuntimeStoreError::Unavailable(format!("{context}: {error}"))
    }

    async fn snapshot_with_connection<C>(
        &self,
        connection: &mut C,
        account_id: i64,
        now_ms: i64,
    ) -> Result<Option<CreditRuntimeSnapshot>, CreditRuntimeStoreError>
    where
        C: bb8_redis::redis::aio::ConnectionLike + Send + Unpin,
    {
        let fields: HashMap<String, String> = cmd("HGETALL")
            .arg(self.state_key(account_id))
            .query_async(connection)
            .await
            .map_err(|error| Self::unavailable("read credit runtime snapshot", error))?;
        if fields.is_empty() {
            return Ok(None);
        }
        let _: i64 = cmd("ZREMRANGEBYSCORE")
            .arg(self.leases_key(account_id))
            .arg("-inf")
            .arg(now_ms)
            .query_async(connection)
            .await
            .map_err(|error| Self::unavailable("prune credit runtime leases", error))?;
        let in_flight_count: u32 = cmd("ZCARD")
            .arg(self.leases_key(account_id))
            .query_async(connection)
            .await
            .map_err(|error| Self::unavailable("count credit runtime leases", error))?;
        let currency_raw = fields.get("currency").ok_or_else(|| {
            CreditRuntimeStoreError::Integrity("missing Redis field currency".to_string())
        })?;
        let currency = AccountCurrency::from_str(currency_raw).map_err(|error| {
            CreditRuntimeStoreError::Integrity(format!("invalid Redis field currency: {error}"))
        })?;
        if currency_raw != currency_name(currency) {
            return Err(CreditRuntimeStoreError::Integrity(
                "non-canonical Redis field currency".to_string(),
            ));
        }
        let facts = CreditRuntimeFacts {
            account_id: parse_field(&fields, "account_id")?,
            api_key_id: parse_field(&fields, "api_key_id")?,
            currency,
            status: parse_status(fields.get("status").ok_or_else(|| {
                CreditRuntimeStoreError::Integrity("missing Redis field status".to_string())
            })?)?,
            revision: CreditRuntimeRevision {
                projection: parse_field(&fields, "projection_revision")?,
                account: parse_field(&fields, "account_revision")?,
            },
            available_amount_picos: parse_field(&fields, "available_amount_picos")?,
            consumed_amount_picos: parse_field(&fields, "consumed_amount_picos")?,
            unknown_exposure_count: parse_field(&fields, "unknown_exposure_count")?,
            updated_at: parse_field(&fields, "updated_at")?,
        };
        facts.validate()?;
        Ok(Some(CreditRuntimeSnapshot {
            facts,
            verified_at: parse_field(&fields, "verified_at")?,
            in_flight_count,
        }))
    }
}

#[async_trait]
impl CreditRuntimeStore for RedisCreditRuntimeStore {
    fn backend_name(&self) -> &'static str {
        "redis"
    }

    async fn replace_if_newer(
        &self,
        facts: CreditRuntimeFacts,
        verified_at: i64,
    ) -> Result<CreditRuntimeReplaceOutcome, CreditRuntimeStoreError> {
        facts.validate()?;
        if verified_at < 0 {
            return Err(CreditRuntimeStoreError::Integrity(
                "negative credit runtime verification timestamp".to_string(),
            ));
        }
        let available_sign = i8::from(facts.available_amount_picos > 0);
        let mut connection = self
            .pool
            .get()
            .await
            .map_err(|error| Self::unavailable("get credit runtime Redis connection", error))?;
        let outcome: i64 = Script::new(REPLACE_SCRIPT)
            .key(self.state_key(facts.account_id))
            .key(self.leases_key(facts.account_id))
            .key(self.index_key())
            .arg(facts.account_id)
            .arg(facts.api_key_id)
            .arg(currency_name(facts.currency))
            .arg(status_name(facts.status))
            .arg(facts.revision.projection.to_string())
            .arg(facts.revision.account.to_string())
            .arg(facts.available_amount_picos.to_string())
            .arg(facts.consumed_amount_picos.to_string())
            .arg(facts.unknown_exposure_count.to_string())
            .arg(facts.updated_at)
            .arg(verified_at)
            .arg(available_sign)
            .arg(CREDIT_RUNTIME_KEY_TTL_SECONDS)
            .arg(format!("{:020}", facts.account_id))
            .invoke_async(&mut *connection)
            .await
            .map_err(|error| Self::unavailable("replace credit runtime snapshot", error))?;
        match outcome {
            0 => Ok(CreditRuntimeReplaceOutcome::StaleIgnored),
            1 => Ok(CreditRuntimeReplaceOutcome::Inserted),
            2 => Ok(CreditRuntimeReplaceOutcome::Replaced),
            3 => Ok(CreditRuntimeReplaceOutcome::Refreshed),
            -1 => Err(CreditRuntimeStoreError::Integrity(format!(
                "same revision has different facts for credit account {}",
                facts.account_id
            ))),
            _ => Err(CreditRuntimeStoreError::Integrity(
                "unknown Redis credit replace outcome".to_string(),
            )),
        }
    }

    async fn admit(
        &self,
        account_id: i64,
        lease_id: &str,
        now_ms: i64,
    ) -> Result<CreditRuntimeAdmissionOutcome, CreditRuntimeStoreError> {
        let mut connection = self
            .pool
            .get()
            .await
            .map_err(|error| Self::unavailable("get credit runtime Redis connection", error))?;
        let outcome: i64 = Script::new(ADMIT_SCRIPT)
            .key(self.state_key(account_id))
            .key(self.leases_key(account_id))
            .key(self.index_key())
            .key(self.mutation_key(account_id))
            .arg(now_ms)
            .arg(CREDIT_RUNTIME_TRUST_WINDOW_MS)
            .arg(lease_id)
            .arg(CREDIT_RUNTIME_LEASE_TTL_MS)
            .arg(CREDIT_RUNTIME_KEY_TTL_SECONDS)
            .invoke_async(&mut *connection)
            .await
            .map_err(|error| Self::unavailable("admit credit runtime lease", error))?;
        if outcome == 0 {
            return Ok(CreditRuntimeAdmissionOutcome::Missing);
        }
        let snapshot = self
            .snapshot_with_connection(&mut *connection, account_id, now_ms)
            .await?
            .ok_or_else(|| {
                CreditRuntimeStoreError::Unavailable(
                    "credit runtime snapshot expired during admission".to_string(),
                )
            })?;
        if snapshot.facts.account_id != account_id {
            return Err(CreditRuntimeStoreError::Integrity(
                "Redis credit snapshot account identity mismatch".to_string(),
            ));
        }
        match outcome {
            1 => Ok(CreditRuntimeAdmissionOutcome::Untrusted(snapshot)),
            2 => Ok(CreditRuntimeAdmissionOutcome::Closed(snapshot)),
            3 => Ok(CreditRuntimeAdmissionOutcome::Exhausted(snapshot)),
            4 => Ok(CreditRuntimeAdmissionOutcome::MutationBlocked(snapshot)),
            5 => Ok(CreditRuntimeAdmissionOutcome::Admitted(snapshot)),
            _ => Err(CreditRuntimeStoreError::Integrity(
                "unknown Redis credit admission outcome".to_string(),
            )),
        }
    }

    async fn release(
        &self,
        account_id: i64,
        lease_id: &str,
        now_ms: i64,
    ) -> Result<(), CreditRuntimeStoreError> {
        let mut connection = self
            .pool
            .get()
            .await
            .map_err(|error| Self::unavailable("get credit runtime Redis connection", error))?;
        Script::new(RELEASE_SCRIPT)
            .key(self.state_key(account_id))
            .key(self.leases_key(account_id))
            .key(self.index_key())
            .arg(now_ms)
            .arg(lease_id)
            .arg(CREDIT_RUNTIME_KEY_TTL_SECONDS)
            .invoke_async::<i64>(&mut *connection)
            .await
            .map_err(|error| Self::unavailable("release credit runtime lease", error))?;
        Ok(())
    }

    async fn begin_mutation(
        &self,
        account_id: i64,
        mutation_id: &str,
        now_ms: i64,
    ) -> Result<CreditRuntimeMutationOutcome, CreditRuntimeStoreError> {
        let mut connection = self
            .pool
            .get()
            .await
            .map_err(|error| Self::unavailable("get credit runtime Redis connection", error))?;
        let outcome: i64 = Script::new(BEGIN_MUTATION_SCRIPT)
            .key(self.state_key(account_id))
            .key(self.leases_key(account_id))
            .key(self.mutation_key(account_id))
            .arg(now_ms)
            .arg(CREDIT_RUNTIME_TRUST_WINDOW_MS)
            .arg(mutation_id)
            .arg(CREDIT_RUNTIME_MUTATION_TTL_MS)
            .invoke_async(&mut *connection)
            .await
            .map_err(|error| Self::unavailable("begin credit runtime mutation", error))?;
        if outcome == 0 {
            return Ok(CreditRuntimeMutationOutcome::Missing);
        }
        let snapshot = self
            .snapshot_with_connection(&mut *connection, account_id, now_ms)
            .await?
            .ok_or_else(|| {
                CreditRuntimeStoreError::Unavailable(
                    "credit runtime snapshot expired during mutation admission".to_string(),
                )
            })?;
        match outcome {
            1 => Ok(CreditRuntimeMutationOutcome::Untrusted(snapshot)),
            2 => Ok(CreditRuntimeMutationOutcome::InFlight(snapshot)),
            3 => Ok(CreditRuntimeMutationOutcome::Busy(snapshot)),
            4 => Ok(CreditRuntimeMutationOutcome::Acquired(snapshot)),
            _ => Err(CreditRuntimeStoreError::Integrity(
                "unknown Redis credit mutation outcome".to_string(),
            )),
        }
    }

    async fn end_mutation(
        &self,
        account_id: i64,
        mutation_id: &str,
    ) -> Result<(), CreditRuntimeStoreError> {
        let mut connection = self
            .pool
            .get()
            .await
            .map_err(|error| Self::unavailable("get credit runtime Redis connection", error))?;
        Script::new(END_MUTATION_SCRIPT)
            .key(self.mutation_key(account_id))
            .arg(mutation_id)
            .invoke_async::<i64>(&mut *connection)
            .await
            .map_err(|error| Self::unavailable("end credit runtime mutation", error))?;
        Ok(())
    }

    async fn snapshot(
        &self,
        account_id: i64,
        now_ms: i64,
    ) -> Result<Option<CreditRuntimeSnapshot>, CreditRuntimeStoreError> {
        let mut connection = self
            .pool
            .get()
            .await
            .map_err(|error| Self::unavailable("get credit runtime Redis connection", error))?;
        self.snapshot_with_connection(&mut *connection, account_id, now_ms)
            .await
    }

    async fn list(
        &self,
        after_account_id: Option<i64>,
        limit: usize,
        now_ms: i64,
    ) -> Result<Vec<CreditRuntimeSnapshot>, CreditRuntimeStoreError> {
        let mut connection = self
            .pool
            .get()
            .await
            .map_err(|error| Self::unavailable("get credit runtime Redis connection", error))?;
        let raw_account_ids: Vec<String> = cmd("ZRANGEBYLEX")
            .arg(self.index_key())
            .arg(format!("({:020}", after_account_id.unwrap_or(0)))
            .arg("+")
            .arg("LIMIT")
            .arg(0)
            .arg(limit)
            .query_async(&mut *connection)
            .await
            .map_err(|error| Self::unavailable("list credit runtime accounts", error))?;
        let account_ids = raw_account_ids
            .into_iter()
            .map(|value| {
                value.parse::<i64>().map_err(|error| {
                    CreditRuntimeStoreError::Integrity(format!(
                        "invalid credit runtime account index member: {error}"
                    ))
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut snapshots = Vec::with_capacity(account_ids.len());
        for account_id in account_ids {
            if let Some(snapshot) = self
                .snapshot_with_connection(&mut *connection, account_id, now_ms)
                .await?
            {
                snapshots.push(snapshot);
            } else {
                let _: i64 = cmd("ZREM")
                    .arg(self.index_key())
                    .arg(format!("{account_id:020}"))
                    .query_async(&mut *connection)
                    .await
                    .map_err(|error| Self::unavailable("remove expired credit index", error))?;
            }
        }
        Ok(snapshots)
    }
}
