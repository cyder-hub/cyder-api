use async_trait::async_trait;
use bb8_redis::bb8;
use bb8_redis::redis::{AsyncCommands, FromRedisValue, RedisError, ToRedisArgs, Value, cmd};
use redis::{ParsingError, ToSingleRedisArg};
use serde::{Serialize, de::DeserializeOwned};
use std::marker::PhantomData;
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;

use crate::service::redis::RedisPool;

use super::{CacheBackend, metrics::CacheMetrics, types::CacheEntry};

use bincode::{Decode, Encode};

#[derive(Debug, Error)]
pub enum RedisCacheError {
    #[error("Redis error: {0}")]
    Redis(#[from] RedisError),
    #[error("Encode error: {0}")]
    Encode(#[from] bincode::error::EncodeError),
    #[error("Decode error: {0}")]
    Decode(#[from] bincode::error::DecodeError),
    #[error("Client build error: {0}")]
    ClientBuild(String),
    #[error("Pool error: {0}")]
    Pool(#[from] bb8::RunError<RedisError>),
}

#[derive(Encode, Decode)]
struct CacheValue<T: Clone + Serialize + DeserializeOwned>(Arc<CacheEntry<T>>);

// The fixed envelope and complete consumption check delimit cached values.
const CACHE_WIRE_MAGIC: &[u8] = b"cyder-cache\0";

impl<T: Clone + Serialize + DeserializeOwned + bincode::Encode> ToRedisArgs for CacheValue<T> {
    fn write_redis_args<W>(&self, out: &mut W)
    where
        W: ?Sized + redis::RedisWrite,
    {
        let encoded = bincode::encode_to_vec(&self.0, bincode::config::standard()).unwrap();
        let mut value = Vec::with_capacity(CACHE_WIRE_MAGIC.len() + encoded.len());
        value.extend_from_slice(CACHE_WIRE_MAGIC);
        value.extend_from_slice(&encoded);
        out.write_arg(&value)
    }
}

impl<T: Clone + Serialize + DeserializeOwned + bincode::Encode> ToSingleRedisArg for CacheValue<T> {}

impl<T: Clone + Serialize + DeserializeOwned + bincode::Decode<()>> FromRedisValue
    for CacheValue<T>
{
    fn from_redis_value(v: Value) -> Result<Self, ParsingError> {
        let bytes: Vec<u8> = redis::from_redis_value(v)?;
        let payload = bytes
            .strip_prefix(CACHE_WIRE_MAGIC)
            .ok_or_else(|| ParsingError::from("unsupported cache wire schema"))?;
        let (decoded, consumed) =
            bincode::decode_from_slice::<CacheEntry<T>, _>(payload, bincode::config::standard())
                .map_err(|e| ParsingError::from(format!("bincode deserialize failed: {}", e)))?;
        if consumed != payload.len() {
            return Err(ParsingError::from("cache payload has trailing bytes"));
        }
        Ok(CacheValue(Arc::new(decoded)))
    }
}

/// Redis cache backend
#[derive(Clone)]
pub struct RedisCacheBackend<T>
where
    T: Serialize
        + DeserializeOwned
        + Send
        + Sync
        + 'static
        + Clone
        + bincode::Encode
        + bincode::Decode<()>,
{
    pool: RedisPool,
    metrics: Arc<CacheMetrics>,
    key_prefix: String,
    _phantom: PhantomData<T>,
}

impl<T> RedisCacheBackend<T>
where
    T: Serialize
        + DeserializeOwned
        + Send
        + Sync
        + 'static
        + Clone
        + bincode::Encode
        + bincode::Decode<()>,
{
    pub fn new(pool: RedisPool, key_prefix: String) -> Self {
        Self {
            pool,
            metrics: Arc::new(CacheMetrics::new()),
            key_prefix,
            _phantom: PhantomData,
        }
    }

    fn get_full_key(&self, key: &str) -> String {
        format!("{}{}", self.key_prefix, key)
    }

    pub fn metrics(&self) -> &CacheMetrics {
        &self.metrics
    }
}

#[async_trait]
impl<T> CacheBackend<T> for RedisCacheBackend<T>
where
    T: Serialize
        + DeserializeOwned
        + Send
        + Sync
        + 'static
        + Clone
        + bincode::Encode
        + bincode::Decode<()>,
{
    type Error = RedisCacheError;

    async fn get(&self, key: &str) -> Result<Option<Arc<CacheEntry<T>>>, Self::Error> {
        let mut conn = self.pool.get().await?;
        let full_key = self.get_full_key(key);
        let result: Option<CacheValue<T>> = conn.get(full_key).await?;

        match result {
            Some(value) => {
                self.metrics.record_hit();
                Ok(Some(value.0))
            }
            None => {
                self.metrics.record_miss();
                Ok(None)
            }
        }
    }

    async fn set(
        &self,
        key: &str,
        value: Arc<CacheEntry<T>>,
        ttl: Option<Duration>,
    ) -> Result<(), Self::Error> {
        let mut conn = self.pool.get().await?;
        let full_key = self.get_full_key(key);
        let cache_value = CacheValue(value);

        if let Some(ttl) = ttl {
            let _: () = conn.set_ex(full_key, cache_value, ttl.as_secs()).await?;
        } else {
            let _: () = conn.set(full_key, cache_value).await?;
        }
        self.metrics.record_set();
        Ok(())
    }

    async fn delete(&self, key: &str) -> Result<(), Self::Error> {
        let mut conn = self.pool.get().await?;
        let full_key = self.get_full_key(key);
        conn.del::<_, ()>(full_key).await?;
        self.metrics.record_delete();
        Ok(())
    }

    async fn clear(&self) -> Result<(), Self::Error> {
        let mut conn = self.pool.get().await?;
        let pattern = format!("{}*", self.key_prefix);

        // SCAN logic to find all keys with the prefix
        let mut keys_to_delete: Vec<String> = Vec::new();
        let mut cursor: i64 = 0;

        loop {
            let (next_cursor, keys): (i64, Vec<String>) = cmd("SCAN")
                .arg(cursor)
                .arg("MATCH")
                .arg(&pattern)
                .arg("COUNT")
                .arg(100) // Process 100 keys at a time
                .query_async(&mut *conn)
                .await?;

            keys_to_delete.extend(keys);

            if next_cursor == 0 {
                break;
            }
            cursor = next_cursor;
        }

        // Delete the keys in chunks to avoid blocking the server
        if !keys_to_delete.is_empty() {
            let mut pipe = redis::pipe();
            for key in &keys_to_delete {
                pipe.del(key);
            }
            pipe.query_async::<()>(&mut *conn).await?;
        }

        Ok(())
    }

    async fn mget(&self, keys: &[&str]) -> Result<Vec<Option<Arc<CacheEntry<T>>>>, Self::Error> {
        let mut conn = self.pool.get().await?;
        let full_keys: Vec<String> = keys.iter().map(|k| self.get_full_key(k)).collect();
        let results: Vec<Option<CacheValue<T>>> = conn.mget(full_keys).await?;
        let final_results: Vec<Option<Arc<CacheEntry<T>>>> =
            results.into_iter().map(|opt| opt.map(|cv| cv.0)).collect();

        for res in &final_results {
            if res.is_some() {
                self.metrics.record_hit();
            } else {
                self.metrics.record_miss();
            }
        }

        Ok(final_results)
    }

    async fn mset(
        &self,
        entries: &[(&str, Arc<CacheEntry<T>>)],
        ttl: Option<Duration>,
    ) -> Result<(), Self::Error> {
        let mut conn = self.pool.get().await?;
        let mut pipe = redis::pipe();
        let items: Vec<_> = entries
            .iter()
            .map(|(k, v)| (self.get_full_key(k), CacheValue(v.clone())))
            .collect();

        if let Some(ttl_duration) = ttl {
            for (key, value) in items {
                pipe.set_ex(key, value, ttl_duration.as_secs());
            }
        } else {
            let items_for_mset: Vec<_> = items.iter().map(|(k, v)| (k.as_str(), v)).collect();
            pipe.mset(&items_for_mset);
        }

        pipe.query_async::<()>(&mut *conn).await?;

        for _ in entries {
            self.metrics.record_set();
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redis_cache_rejects_previous_wire_bytes_and_trailing_payload() {
        let entry = Arc::new(CacheEntry::Positive(Arc::new(vec!["current".to_string()])));
        let old = bincode::encode_to_vec(&entry, bincode::config::standard()).unwrap();
        assert!(CacheValue::<Vec<String>>::from_redis_value(Value::BulkString(old)).is_err());

        let wire = CacheValue(entry).to_redis_args().remove(0);
        assert!(wire.starts_with(b"cyder-cache\0"));
        let mut old_magic = b"cyder-cache-v2\0".to_vec();
        old_magic.extend_from_slice(&wire[b"cyder-cache\0".len()..]);
        assert!(CacheValue::<Vec<String>>::from_redis_value(Value::BulkString(old_magic)).is_err());
        let negative = CacheValue::<Vec<String>>(Arc::new(CacheEntry::Negative))
            .to_redis_args()
            .remove(0);
        let decoded_negative =
            CacheValue::<Vec<String>>::from_redis_value(Value::BulkString(negative)).unwrap();
        assert!(matches!(&*decoded_negative.0, CacheEntry::Negative));

        let decoded =
            CacheValue::<Vec<String>>::from_redis_value(Value::BulkString(wire.clone())).unwrap();
        assert!(matches!(&*decoded.0, CacheEntry::Positive(values) if values[0] == "current"));

        let mut trailing = wire;
        trailing.push(0);
        assert!(CacheValue::<Vec<String>>::from_redis_value(Value::BulkString(trailing)).is_err());
    }
}
