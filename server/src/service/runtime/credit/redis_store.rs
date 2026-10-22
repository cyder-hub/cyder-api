use std::{collections::HashMap, str::FromStr};

use async_trait::async_trait;
use bb8_redis::redis::{Script, cmd};

use {crate::service::redis::RedisPool, cyder_domain::credit::AccountCurrency};

use super::types::{
    CREDIT_RUNTIME_KEY_TTL_SECONDS, CREDIT_RUNTIME_LEASE_TTL_MS, CREDIT_RUNTIME_MUTATION_TTL_MS,
    CREDIT_RUNTIME_NAMESPACE, CREDIT_RUNTIME_TRUST_WINDOW_MS, CreditRuntimeAdmissionOutcome,
    CreditRuntimeFacts, CreditRuntimeMutationOutcome, CreditRuntimeReplaceOutcome,
    CreditRuntimeSnapshot, CreditRuntimeStore, CreditRuntimeStoreError, currency_name, parse_field,
    query_bounds, runtime_time,
};

const REPLACE_SCRIPT: &str = r#"
local state_key,leases_key,index_key=KEYS[1],KEYS[2],KEYS[3]
local function cmp(a,b)
 if string.len(a)<string.len(b) then return -1 end
 if string.len(a)>string.len(b) then return 1 end
 if a<b then return -1 elseif a>b then return 1 end
 return 0
end
local function same(k,v) return redis.call('HGET',state_key,k)==v end
local current=redis.call('HGET',state_key,'revision')
local outcome=1
if current then
 local ordering=cmp(ARGV[3],current)
 if ordering<0 then return 0 end
 if not same('currency',ARGV[2]) then return -1 end
 if ordering==0 then
  if not same('user_id',ARGV[1]) or not same('currency',ARGV[2])
   or not same('available_amount_picos',ARGV[4]) or not same('consumed_amount_picos',ARGV[5])
   or not same('unknown_exposure_count',ARGV[6]) or not same('updated_at',ARGV[7])
   or not same('available_sign',ARGV[9]) then return -1 end
  local old=redis.call('HGET',state_key,'verified_at')
  if not old then return -1 end
  if cmp(ARGV[8],old)>0 then redis.call('HSET',state_key,'verified_at',ARGV[8]) end
  outcome=3
 else outcome=2 end
end
if outcome~=3 then
 redis.call('HSET',state_key,'user_id',ARGV[1],'currency',ARGV[2],'revision',ARGV[3],
 'available_amount_picos',ARGV[4],'consumed_amount_picos',ARGV[5],'unknown_exposure_count',ARGV[6],
 'updated_at',ARGV[7],'verified_at',ARGV[8],'available_sign',ARGV[9])
end
redis.call('ZADD',index_key,0,ARGV[11])
redis.call('EXPIRE',state_key,ARGV[10])
if redis.call('EXISTS',leases_key)==1 then redis.call('EXPIRE',leases_key,ARGV[10]) end
redis.call('EXPIRE',index_key,ARGV[10])
return outcome
"#;
const SNAPSHOT_SCRIPT: &str = r#"
local fields=redis.call('HGETALL',KEYS[1])
if #fields==0 then return {{},0} end
redis.call('ZREMRANGEBYSCORE',KEYS[2],'-inf',ARGV[1])
return {fields,redis.call('ZCARD',KEYS[2])}
"#;
const ADMIT_SCRIPT: &str = r#"
local state_key,leases_key,index_key,mutation_key=KEYS[1],KEYS[2],KEYS[3],KEYS[4]
if redis.call('EXISTS',state_key)==0 then return {0,{},0} end
local now=tonumber(ARGV[1])
redis.call('ZREMRANGEBYSCORE',leases_key,'-inf',now)
local function result(code) return {code,redis.call('HGETALL',state_key),redis.call('ZCARD',leases_key)} end
local verified=tonumber(redis.call('HGET',state_key,'verified_at'))
if not verified or now<verified or now-verified>tonumber(ARGV[2]) then return result(1) end
if redis.call('EXISTS',mutation_key)==1 then return result(4) end
if redis.call('HGET',state_key,'available_sign')~='1' then return result(3) end
redis.call('ZADD',leases_key,'NX',now+tonumber(ARGV[4]),ARGV[3])
redis.call('EXPIRE',state_key,ARGV[5])
redis.call('EXPIRE',leases_key,ARGV[5])
redis.call('EXPIRE',index_key,ARGV[5])
return result(5)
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
local state_key,leases_key,mutation_key=KEYS[1],KEYS[2],KEYS[3]
if redis.call('EXISTS',state_key)==0 then return {0,{},0} end
local now=tonumber(ARGV[1])
redis.call('ZREMRANGEBYSCORE',leases_key,'-inf',now)
local function result(code) return {code,redis.call('HGETALL',state_key),redis.call('ZCARD',leases_key)} end
local verified=tonumber(redis.call('HGET',state_key,'verified_at'))
if not verified or now<verified or now-verified>tonumber(ARGV[2]) then return result(1) end
if redis.call('ZCARD',leases_key)>0 then return result(2) end
local owner=redis.call('GET',mutation_key)
if owner and owner~=ARGV[3] then return result(3) end
redis.call('SET',mutation_key,ARGV[3],'PX',ARGV[4])
return result(4)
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

    fn state_key(&self, user_id: i64) -> String {
        format!("{}:{user_id}:state", self.namespace_prefix())
    }

    fn leases_key(&self, user_id: i64) -> String {
        format!("{}:{user_id}:leases", self.namespace_prefix())
    }

    fn index_key(&self) -> String {
        format!("{}:users", self.namespace_prefix())
    }

    fn mutation_key(&self, user_id: i64) -> String {
        format!("{}:{user_id}:mutation", self.namespace_prefix())
    }

    fn unavailable(context: &str, error: impl std::fmt::Display) -> CreditRuntimeStoreError {
        CreditRuntimeStoreError::Unavailable(format!("{context}: {error}"))
    }

    async fn snapshot_with_connection<C>(
        &self,
        connection: &mut C,
        user_id: i64,
        now_ms: i64,
    ) -> Result<Option<CreditRuntimeSnapshot>, CreditRuntimeStoreError>
    where
        C: bb8_redis::redis::aio::ConnectionLike + Send + Unpin,
    {
        let (fields, in_flight_count): (HashMap<String, String>, u32) =
            Script::new(SNAPSHOT_SCRIPT)
                .key(self.state_key(user_id))
                .key(self.leases_key(user_id))
                .arg(now_ms)
                .invoke_async(connection)
                .await
                .map_err(|error| Self::unavailable("read wallet snapshot", error))?;
        if fields.is_empty() {
            return Ok(None);
        }
        Self::decode_snapshot(user_id, fields, in_flight_count).map(Some)
    }
    fn decode_snapshot(
        user_id: i64,
        fields: HashMap<String, String>,
        in_flight_count: u32,
    ) -> Result<CreditRuntimeSnapshot, CreditRuntimeStoreError> {
        if fields.len() != 9 {
            return Err(CreditRuntimeStoreError::Integrity(
                "invalid V3 wallet fields".into(),
            ));
        }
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
            user_id: parse_field(&fields, "user_id")?,
            currency,
            revision: parse_field(&fields, "revision")?,
            available_amount_picos: parse_field(&fields, "available_amount_picos")?,
            consumed_amount_picos: parse_field(&fields, "consumed_amount_picos")?,
            unknown_exposure_count: parse_field(&fields, "unknown_exposure_count")?,
            updated_at: parse_field(&fields, "updated_at")?,
        };
        facts.validate()?;
        let verified_at = parse_field(&fields, "verified_at")?;
        runtime_time(verified_at)?;
        if facts.user_id != user_id
            || fields.get("available_sign").map(String::as_str)
                != Some(if facts.available_amount_picos > 0 {
                    "1"
                } else {
                    "0"
                })
        {
            return Err(CreditRuntimeStoreError::Integrity(
                "wallet cache identity or sign mismatch".into(),
            ));
        }
        Ok(CreditRuntimeSnapshot {
            facts,
            verified_at,
            in_flight_count,
        })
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
        runtime_time(verified_at)?;
        let available_sign = i8::from(facts.available_amount_picos > 0);
        let mut connection = self
            .pool
            .get()
            .await
            .map_err(|error| Self::unavailable("get credit runtime Redis connection", error))?;
        let outcome: i64 = Script::new(REPLACE_SCRIPT)
            .key(self.state_key(facts.user_id))
            .key(self.leases_key(facts.user_id))
            .key(self.index_key())
            .arg(facts.user_id)
            .arg(currency_name(facts.currency))
            .arg(facts.revision.to_string())
            .arg(facts.available_amount_picos.to_string())
            .arg(facts.consumed_amount_picos.to_string())
            .arg(facts.unknown_exposure_count.to_string())
            .arg(facts.updated_at)
            .arg(verified_at)
            .arg(available_sign)
            .arg(CREDIT_RUNTIME_KEY_TTL_SECONDS)
            .arg(format!("{:020}", facts.user_id))
            .invoke_async(&mut *connection)
            .await
            .map_err(|error| Self::unavailable("replace credit runtime snapshot", error))?;
        match outcome {
            0 => Ok(CreditRuntimeReplaceOutcome::StaleIgnored),
            1 => Ok(CreditRuntimeReplaceOutcome::Inserted),
            2 => Ok(CreditRuntimeReplaceOutcome::Replaced),
            3 => Ok(CreditRuntimeReplaceOutcome::Refreshed),
            -1 => Err(CreditRuntimeStoreError::Integrity(format!(
                "wallet facts conflict with stored identity or revision for User {}",
                facts.user_id
            ))),
            _ => Err(CreditRuntimeStoreError::Integrity(
                "unknown Redis credit replace outcome".to_string(),
            )),
        }
    }

    async fn admit(
        &self,
        user_id: i64,
        lease_id: &str,
        now_ms: i64,
    ) -> Result<CreditRuntimeAdmissionOutcome, CreditRuntimeStoreError> {
        runtime_time(now_ms)?;
        let mut connection = self
            .pool
            .get()
            .await
            .map_err(|error| Self::unavailable("get credit runtime Redis connection", error))?;
        let (outcome, fields, in_flight_count): (i64, HashMap<String, String>, u32) =
            Script::new(ADMIT_SCRIPT)
                .key(self.state_key(user_id))
                .key(self.leases_key(user_id))
                .key(self.index_key())
                .key(self.mutation_key(user_id))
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
        let snapshot = Self::decode_snapshot(user_id, fields, in_flight_count)?;
        match outcome {
            1 => Ok(CreditRuntimeAdmissionOutcome::Untrusted(snapshot)),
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
        user_id: i64,
        lease_id: &str,
        now_ms: i64,
    ) -> Result<(), CreditRuntimeStoreError> {
        runtime_time(now_ms)?;
        let mut connection = self
            .pool
            .get()
            .await
            .map_err(|error| Self::unavailable("get credit runtime Redis connection", error))?;
        Script::new(RELEASE_SCRIPT)
            .key(self.state_key(user_id))
            .key(self.leases_key(user_id))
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
        user_id: i64,
        mutation_id: &str,
        now_ms: i64,
    ) -> Result<CreditRuntimeMutationOutcome, CreditRuntimeStoreError> {
        runtime_time(now_ms)?;
        let mut connection = self
            .pool
            .get()
            .await
            .map_err(|error| Self::unavailable("get credit runtime Redis connection", error))?;
        let (outcome, fields, in_flight_count): (i64, HashMap<String, String>, u32) =
            Script::new(BEGIN_MUTATION_SCRIPT)
                .key(self.state_key(user_id))
                .key(self.leases_key(user_id))
                .key(self.mutation_key(user_id))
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
        let snapshot = Self::decode_snapshot(user_id, fields, in_flight_count)?;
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
        user_id: i64,
        mutation_id: &str,
    ) -> Result<(), CreditRuntimeStoreError> {
        let mut connection = self
            .pool
            .get()
            .await
            .map_err(|error| Self::unavailable("get credit runtime Redis connection", error))?;
        Script::new(END_MUTATION_SCRIPT)
            .key(self.mutation_key(user_id))
            .arg(mutation_id)
            .invoke_async::<i64>(&mut *connection)
            .await
            .map_err(|error| Self::unavailable("end credit runtime mutation", error))?;
        Ok(())
    }

    async fn snapshot(
        &self,
        user_id: i64,
        now_ms: i64,
    ) -> Result<Option<CreditRuntimeSnapshot>, CreditRuntimeStoreError> {
        runtime_time(now_ms)?;
        let mut connection = self
            .pool
            .get()
            .await
            .map_err(|error| Self::unavailable("get credit runtime Redis connection", error))?;
        self.snapshot_with_connection(&mut *connection, user_id, now_ms)
            .await
    }

    async fn list(
        &self,
        after_user_id: Option<i64>,
        limit: usize,
        now_ms: i64,
    ) -> Result<Vec<CreditRuntimeSnapshot>, CreditRuntimeStoreError> {
        query_bounds(after_user_id, limit)?;
        runtime_time(now_ms)?;
        let mut connection = self
            .pool
            .get()
            .await
            .map_err(|error| Self::unavailable("get credit runtime Redis connection", error))?;
        let raw_user_ids: Vec<String> = cmd("ZRANGEBYLEX")
            .arg(self.index_key())
            .arg(format!("({:020}", after_user_id.unwrap_or(0)))
            .arg("+")
            .arg("LIMIT")
            .arg(0)
            .arg(limit)
            .query_async(&mut *connection)
            .await
            .map_err(|error| Self::unavailable("list credit runtime users", error))?;
        let user_ids = raw_user_ids
            .into_iter()
            .map(|value| {
                value.parse::<i64>().map_err(|error| {
                    CreditRuntimeStoreError::Integrity(format!(
                        "invalid credit runtime account index member: {error}"
                    ))
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut snapshots = Vec::with_capacity(user_ids.len());
        for user_id in user_ids {
            if let Some(snapshot) = self
                .snapshot_with_connection(&mut *connection, user_id, now_ms)
                .await?
            {
                snapshots.push(snapshot);
            } else {
                let _: i64 = cmd("ZREM")
                    .arg(self.index_key())
                    .arg(format!("{user_id:020}"))
                    .query_async(&mut *connection)
                    .await
                    .map_err(|error| Self::unavailable("remove expired credit index", error))?;
            }
        }
        Ok(snapshots)
    }
}
