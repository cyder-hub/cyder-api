use std::{collections::HashMap, sync::Arc, time::Duration};

use bb8_redis::{RedisConnectionManager, redis::cmd};
use cyder_api::service::{
    cache::{CacheBackend, redis::RedisCacheBackend, types::*},
    redis::RedisPool,
    runtime::{
        ProviderKeyCursorStore, RedisProviderKeyCursorStore,
        user_governance::{RedisUserRuntimeStore, UserRuntimePolicy, UserRuntimeStore},
    },
};
use cyder_domain::user::{
    UserGovernanceAdmissionError, UserGovernancePolicy, UserGovernanceRevision,
};
use serde::{Serialize, de::DeserializeOwned};
use uuid::Uuid;

async fn pool() -> RedisPool {
    let value = std::env::var("CYDER_TEST_REDIS_URL").expect("dedicated Redis test URL required");
    let url = url::Url::parse(&value).unwrap();
    assert_eq!(url.scheme(), "redis");
    assert_eq!(url.host_str(), Some("127.0.0.1"));
    assert_eq!(url.path(), "/15", "dedicated loopback test DB 15 required");
    bb8::Pool::builder()
        .connection_timeout(Duration::from_secs(2))
        .build(RedisConnectionManager::new(value).unwrap())
        .await
        .expect("selected Redis group requires a reachable dedicated instance")
}

fn prefix() -> String {
    format!("cyder-runtime-test:{}:", Uuid::new_v4())
}

fn policy(user: i64, identity: i64, admission: i64, rpm: Option<i32>) -> UserRuntimePolicy {
    UserRuntimePolicy {
        user_id: user,
        revision: UserGovernanceRevision::try_new(identity, admission).unwrap(),
        is_enabled: true,
        governance: UserGovernancePolicy::try_new(user, rpm, None).unwrap(),
    }
}

async fn cache_roundtrip<T>(pool: RedisPool, prefix: &str, key: &str, value: T)
where
    T: Clone
        + Serialize
        + DeserializeOwned
        + Send
        + Sync
        + bincode::Encode
        + bincode::Decode<()>
        + 'static,
{
    let cache = RedisCacheBackend::new(pool.clone(), prefix.to_string());
    let entry = Arc::new(CacheEntry::Positive(Arc::new(value)));
    cache
        .set(key, entry.clone(), Some(Duration::from_secs(60)))
        .await
        .unwrap();
    let decoded = cache.get(key).await.unwrap().unwrap();
    assert_eq!(
        serde_json::to_value(&*entry).unwrap(),
        serde_json::to_value(&*decoded).unwrap()
    );
    let mut conn = pool.get().await.unwrap();
    let wire: Vec<u8> = cmd("GET")
        .arg(format!("{prefix}{key}"))
        .query_async(&mut *conn)
        .await
        .unwrap();
    assert!(wire.starts_with(b"cyder-cache\0"));
    cache
        .set(key, Arc::new(CacheEntry::Negative), None)
        .await
        .unwrap();
    assert!(matches!(
        &*cache.get(key).await.unwrap().unwrap(),
        CacheEntry::Negative
    ));
    cache.delete(key).await.unwrap();
    assert!(cache.get(key).await.unwrap().is_none());
}

#[tokio::test]
#[ignore = "requires CYDER_TEST_REDIS_URL dedicated loopback DB 15"]
async fn four_current_catalog_payloads_roundtrip_positive_negative_and_exact_envelope() {
    let pool = pool().await;
    let prefix = prefix();
    cache_roundtrip(
        pool.clone(),
        &prefix,
        "api_key:hash:synthetic",
        CacheApiKey {
            id: 1,
            user_id: 7,
            credential_id: 2,
            revision: 3,
            api_key_hash: "synthetic".into(),
            key_mask: "sk-***1234".into(),
            name: "current".into(),
            description: Some("credential".into()),
            is_enabled: true,
            expires_at: Some(1_900_000_000_000),
        },
    )
    .await;
    cache_roundtrip(
        pool.clone(),
        &prefix,
        "pricing_adjustment:timeline:4",
        CachePricingAdjustmentTimeline {
            model_id: 4,
            entries: vec![CachePricingAdjustmentEntry {
                id: 5,
                model_id: 4,
                name: "discount".into(),
                description: None,
                factor_permille: 750,
                starts_at: 10,
                ends_at: 100,
                stopped_at: Some(80),
                created_at: 1,
            }],
        },
    )
    .await;
    cache_roundtrip(
        pool.clone(),
        &prefix,
        "rate_card:timeline:6",
        CacheRateCardTimeline {
            rate_card_id: 6,
            billing_scene: "CONVERSATION".into(),
            currency_code: "USD".into(),
            versions: vec![CachePublishedVersionRef {
                version_id: 8,
                revision: 2,
                effective_from: 10,
            }],
        },
    )
    .await;
    cache_roundtrip(pool, &prefix, "rate_card:version:8", CachePublishedVersionSnapshot {
        rate_card_id: 6, version_id: 8, billing_scene: "CONVERSATION".into(), currency_code: "USD".into(),
        effective_from: 10, schedule_id: None,
        pricing_payload: r#"{"standard":{"tier_mode":"NONE","base":{"min_basis_quantity":0,"items":[{"selector":{"kind":"REQUEST_COUNT"},"unit_price":{"mode":"FLAT","amount_picos":25},"charge_trigger":"UPSTREAM_DISPATCHED"}]},"tiers":[]}}"#.into(),
    }).await;
}

#[tokio::test]
#[ignore = "requires CYDER_TEST_REDIS_URL dedicated loopback DB 15"]
async fn corrupt_catalog_values_fail_and_clear_only_removes_the_current_namespace() {
    let pool = pool().await;
    let current = prefix();
    let other = prefix();
    let cache = RedisCacheBackend::<Vec<String>>::new(pool.clone(), current.clone());
    let entry = CacheEntry::Positive(Arc::new(vec!["complete".to_string()]));
    let raw = bincode::encode_to_vec(&entry, bincode::config::standard()).unwrap();
    let mut conn = pool.get().await.unwrap();
    for bytes in [
        raw.clone(),
        [b"cyder-cache-v2\0".as_slice(), &raw].concat(),
        [b"cyder-cache\0".as_slice(), &raw, &[0]].concat(),
    ] {
        let _: () = cmd("SET")
            .arg(format!("{current}broken"))
            .arg(bytes)
            .query_async(&mut *conn)
            .await
            .unwrap();
        assert!(cache.get("broken").await.is_err());
        assert!(cache.mget(&["missing", "broken"]).await.is_err());
    }
    let _: () = cmd("SET")
        .arg(format!("{other}retained"))
        .arg("other instance")
        .query_async(&mut *conn)
        .await
        .unwrap();
    cache
        .mset(
            &[
                ("one", Arc::new(entry.clone())),
                ("two", Arc::new(CacheEntry::Negative)),
            ],
            Some(Duration::from_secs(60)),
        )
        .await
        .unwrap();
    assert_eq!(
        cache.mget(&["one", "two", "missing"]).await.unwrap().len(),
        3
    );
    cache.clear().await.unwrap();
    assert!(cache.get("one").await.unwrap().is_none());
    let retained: String = cmd("GET")
        .arg(format!("{other}retained"))
        .query_async(&mut *conn)
        .await
        .unwrap();
    assert_eq!(retained, "other instance");
    let _: i64 = cmd("DEL")
        .arg(format!("{other}retained"))
        .query_async(&mut *conn)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires CYDER_TEST_REDIS_URL dedicated loopback DB 15"]
async fn existing_state_missing_any_revision_rejects_publication_and_preserves_live_state() {
    let pool = pool().await;
    for missing in ["revision", "policy_revision", "both"] {
        let prefix = prefix();
        let state = format!("{prefix}user_governance:7:state");
        let leases = format!("{prefix}user_governance:7:leases");
        let runtime = RedisUserRuntimeStore::new(
            pool.clone(),
            prefix,
            Duration::from_secs(30),
            Duration::from_secs(60),
        );
        let mut conn = pool.get().await.unwrap();
        let _: i64 = cmd("HSET")
            .arg(&state)
            .arg("enabled")
            .arg(1)
            .arg("rpm")
            .arg(3)
            .arg("concurrency")
            .arg(2)
            .arg("minute_bucket")
            .arg(60_000)
            .arg("minute_count")
            .arg(2)
            .query_async(&mut *conn)
            .await
            .unwrap();
        for field in ["revision", "policy_revision"] {
            if missing != field && missing != "both" {
                let _: i64 = cmd("HSET")
                    .arg(&state)
                    .arg(field)
                    .arg(1)
                    .query_async(&mut *conn)
                    .await
                    .unwrap();
            }
        }
        let lease_id = Uuid::new_v4().to_string();
        let _: i64 = cmd("ZADD")
            .arg(&leases)
            .arg(chrono::Utc::now().timestamp_millis() + 30_000)
            .arg(&lease_id)
            .query_async(&mut *conn)
            .await
            .unwrap();
        let before: HashMap<String, String> = cmd("HGETALL")
            .arg(&state)
            .query_async(&mut *conn)
            .await
            .unwrap();
        let policy = policy(7, 1, 1, Some(3));
        assert!(runtime.publish_policy(policy).await.is_err());
        assert!(matches!(
            runtime.try_begin(7, policy.revision, 60_001).await,
            Err(UserGovernanceAdmissionError::PolicyStale {
                cached_revision: None,
                ..
            })
        ));
        let after: HashMap<String, String> = cmd("HGETALL")
            .arg(&state)
            .query_async(&mut *conn)
            .await
            .unwrap();
        assert_eq!(after, before);
        let members: Vec<String> = cmd("ZRANGE")
            .arg(&leases)
            .arg(0)
            .arg(-1)
            .query_async(&mut *conn)
            .await
            .unwrap();
        assert_eq!(members, vec![lease_id]);
        let _: i64 = cmd("DEL")
            .arg(&state)
            .arg(&leases)
            .query_async(&mut *conn)
            .await
            .unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CYDER_TEST_REDIS_URL dedicated loopback DB 15"]
async fn absent_state_initializes_and_independent_i64_revisions_preserve_rpm_and_leases() {
    let pool = pool().await;
    let prefix = prefix();
    let state = format!("{prefix}user_governance:7:state");
    let leases = format!("{prefix}user_governance:7:leases");
    let runtime = RedisUserRuntimeStore::new(
        pool.clone(),
        prefix,
        Duration::from_secs(30),
        Duration::from_secs(1),
    );
    let first = policy(7, 0, 1, Some(2));
    runtime.publish_policy(first).await.unwrap();
    let one = runtime.try_begin(7, first.revision, 60_001).await.unwrap();
    let two = runtime.try_begin(7, first.revision, 60_002).await.unwrap();
    assert!(matches!(
        runtime.try_begin(7, first.revision, 59_000).await,
        Err(UserGovernanceAdmissionError::RateLimited { current: 2, .. })
    ));
    let large = 9_007_199_254_740_992;
    for revision in [large, large + 1, i64::MAX] {
        runtime
            .publish_policy(policy(7, 1, revision, None))
            .await
            .unwrap();
        assert_eq!(
            runtime.snapshot(7).await.unwrap().policy_revision,
            Some(revision)
        );
    }
    runtime
        .publish_policy(policy(7, 0, 1, Some(2)))
        .await
        .unwrap();
    assert!(
        runtime
            .publish_policy(policy(7, 2, large, None))
            .await
            .is_err()
    );
    let snapshot = runtime.snapshot(7).await.unwrap();
    assert_eq!(snapshot.minute_request_count, 2);
    assert_eq!(snapshot.current_concurrency, 2);
    assert!(runtime.renew(&one).await.unwrap());
    runtime.release(&one).await.unwrap();
    runtime.release(&one).await.unwrap();
    assert!(!runtime.renew(&one).await.unwrap());
    assert_eq!(runtime.snapshot(7).await.unwrap().current_concurrency, 1);
    runtime.release(&two).await.unwrap();
    let mut conn = pool.get().await.unwrap();
    let ttl: i64 = cmd("TTL")
        .arg(&state)
        .query_async(&mut *conn)
        .await
        .unwrap();
    assert!(ttl >= 30, "state TTL must outlast its live leases");
    let _: i64 = cmd("DEL")
        .arg(&state)
        .arg(&leases)
        .query_async(&mut *conn)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires CYDER_TEST_REDIS_URL dedicated loopback DB 15"]
async fn provider_cursor_is_a_string_incr_sequence_with_independent_reset_and_ttl() {
    let pool = pool().await;
    let prefix = prefix();
    let key = format!("{prefix}provider_key_cursor:9");
    let other = format!("{prefix}provider_key_cursor:10");
    let runtime = RedisProviderKeyCursorStore::new(pool.clone(), prefix, Duration::from_secs(60));
    for seq in 0..40 {
        assert_eq!(runtime.next_queue_index(9, 3).await.unwrap(), seq % 3);
    }
    assert!(runtime.next_queue_index(9, 0).await.is_err());
    assert_eq!(runtime.next_queue_index(10, 3).await.unwrap(), 0);
    let mut conn = pool.get().await.unwrap();
    let kind: String = cmd("TYPE").arg(&key).query_async(&mut *conn).await.unwrap();
    assert_eq!(kind, "string");
    let count: i64 = cmd("GET").arg(&key).query_async(&mut *conn).await.unwrap();
    assert_eq!(count, 40);
    let ttl: i64 = cmd("TTL").arg(&key).query_async(&mut *conn).await.unwrap();
    assert!((1..=60).contains(&ttl));
    runtime.reset_provider_cursor(9).await.unwrap();
    assert_eq!(runtime.next_queue_index(9, 3).await.unwrap(), 0);
    assert_eq!(runtime.next_queue_index(10, 3).await.unwrap(), 1);
    let _: i64 = cmd("DEL")
        .arg(&key)
        .arg(&other)
        .query_async(&mut *conn)
        .await
        .unwrap();
}
