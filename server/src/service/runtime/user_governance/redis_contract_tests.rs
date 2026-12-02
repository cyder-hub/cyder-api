use std::{env, sync::Arc, time::Duration};

use bb8::Pool;
use bb8_redis::{RedisConnectionManager, redis::cmd};
use cyder_domain::user::{UserGovernanceAdmissionError, UserGovernancePolicy};
use uuid::Uuid;

use crate::service::redis::RedisPool;

use super::{
    redis_store::RedisUserRuntimeStore,
    types::{UserRuntimePolicy, UserRuntimeStore},
};

fn rev(value: i64) -> cyder_domain::user::UserGovernanceRevision {
    cyder_domain::user::UserGovernanceRevision::try_new(value, value).unwrap()
}

#[tokio::test]
#[ignore = "requires dedicated loopback Redis DB 15 CYDER_TEST_REDIS_URL"]
async fn redis_separate_owner_revisions_preserve_counts_leases_and_large_revisions() {
    let prefix = format!("native-admission:test:{}:", Uuid::new_v4());
    super::contract_tests::separate_revisions_preserve_counts_and_leases(store(
        dedicated_pool().await,
        &prefix,
        Duration::from_secs(30),
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback Redis DB 15 CYDER_TEST_REDIS_URL"]
async fn redis_existing_state_missing_either_revision_is_rejected_without_counter_or_lease_reset() {
    use cyder_domain::user::UserGovernanceRevision;
    let pool = dedicated_pool().await;
    for missing in ["revision", "policy_revision", "both"] {
        let prefix = format!("user-admission:test:{}:", Uuid::new_v4());
        let state_key = format!("{prefix}user_governance:89:state");
        let leases_key = format!("{prefix}user_governance:89:leases");
        let now = 1_744_000_000_000;
        let retained_id = Uuid::new_v4().to_string();
        let mut conn = pool.get().await.unwrap();
        let _: i64 = cmd("HSET")
            .arg(&state_key)
            .arg("enabled")
            .arg("1")
            .arg("rpm")
            .arg(4)
            .arg("concurrency")
            .arg(2)
            .arg("minute_bucket")
            .arg(super::types::minute_bucket_start(now))
            .arg("minute_count")
            .arg(3)
            .query_async(&mut *conn)
            .await
            .unwrap();
        for field in ["revision", "policy_revision"] {
            if missing != field && missing != "both" {
                let _: i64 = cmd("HSET")
                    .arg(&state_key)
                    .arg(field)
                    .arg(12)
                    .query_async(&mut *conn)
                    .await
                    .unwrap();
            }
        }
        let _: i64 = cmd("ZADD")
            .arg(&leases_key)
            .arg(chrono::Utc::now().timestamp_millis() + 30_000)
            .arg(&retained_id)
            .query_async(&mut *conn)
            .await
            .unwrap();
        let before: std::collections::HashMap<String, String> = cmd("HGETALL")
            .arg(&state_key)
            .query_async(&mut *conn)
            .await
            .unwrap();
        let runtime = store(pool.clone(), &prefix, Duration::from_secs(30));
        let revision = UserGovernanceRevision::try_new(12, 12).unwrap();
        assert!(
            runtime
                .publish_policy(UserRuntimePolicy {
                    user_id: 89,
                    revision,
                    is_enabled: true,
                    governance: UserGovernancePolicy::try_new(89, Some(4), Some(2)).unwrap(),
                })
                .await
                .is_err()
        );
        assert!(matches!(
            runtime.try_begin(89, revision, now).await,
            Err(UserGovernanceAdmissionError::PolicyStale {
                cached_revision: None,
                ..
            })
        ));
        let after: std::collections::HashMap<String, String> = cmd("HGETALL")
            .arg(&state_key)
            .query_async(&mut *conn)
            .await
            .unwrap();
        assert_eq!(after, before, "missing {missing}");
        let members: Vec<String> = cmd("ZRANGE")
            .arg(&leases_key)
            .arg(0)
            .arg(-1)
            .query_async(&mut *conn)
            .await
            .unwrap();
        assert_eq!(members, vec![retained_id]);
    }
}

#[tokio::test]
#[ignore = "requires dedicated loopback Redis DB 15 CYDER_TEST_REDIS_URL"]
async fn redis_service_publication_and_database_load_failures_preserve_state() {
    let prefix = format!("native-service:test:{}:", Uuid::new_v4());
    super::service_contract_tests::publication_and_load_failures_preserve_state(store(
        dedicated_pool().await,
        &prefix,
        Duration::from_secs(30),
    ))
    .await;
}

fn policy(
    user_id: i64,
    revision: i64,
    enabled: bool,
    rpm: Option<i32>,
    concurrency: Option<i32>,
) -> UserRuntimePolicy {
    UserRuntimePolicy {
        user_id,
        revision: rev(revision),
        is_enabled: enabled,
        governance: UserGovernancePolicy::try_new(user_id, rpm, concurrency).unwrap(),
    }
}

async fn dedicated_pool() -> RedisPool {
    let url = env::var("CYDER_TEST_REDIS_URL").expect("dedicated Redis test URL is required");
    assert!(
        url.starts_with("redis://127.0.0.1:") && url.ends_with("/15"),
        "User governance tests require dedicated loopback Redis DB 15"
    );
    let manager = RedisConnectionManager::new(url.as_str()).unwrap();
    Pool::builder().max_size(8).build(manager).await.unwrap()
}

fn store(pool: RedisPool, prefix: &str, lease_ttl: Duration) -> Arc<dyn UserRuntimeStore> {
    Arc::new(RedisUserRuntimeStore::new(
        pool,
        prefix.to_owned(),
        lease_ttl,
        Duration::from_secs(60),
    ))
}

#[tokio::test]
#[ignore = "requires dedicated loopback Redis DB 15 CYDER_TEST_REDIS_URL"]
async fn redis_atomic_multi_key_contention_and_namespace_isolation() {
    let pool = dedicated_pool().await;
    let prefix = format!("user-admission:test:{}:", Uuid::new_v4());
    let runtime = store(pool.clone(), &prefix, Duration::from_secs(30));
    let now = 1_744_000_000_000;
    {
        let mut conn = pool.get().await.unwrap();
        let old_key = format!("{prefix}api_key:v5:7:state");
        let _: i64 = cmd("HSET")
            .arg(&old_key)
            .arg("minute_request_count")
            .arg(999)
            .query_async(&mut *conn)
            .await
            .unwrap();
        let _: i64 = cmd("EXPIRE")
            .arg(old_key)
            .arg(60)
            .query_async(&mut *conn)
            .await
            .unwrap();
    }
    runtime
        .publish_policy(policy(7, 0, true, Some(100), Some(3)))
        .await
        .unwrap();
    runtime
        .publish_policy(policy(8, 0, true, Some(100), Some(3)))
        .await
        .unwrap();
    let mut set = tokio::task::JoinSet::new();
    for _ in 0..20 {
        let runtime = Arc::clone(&runtime);
        set.spawn(async move { runtime.try_begin(7, rev(0), now).await });
    }
    let mut admitted = Vec::new();
    let mut limited = 0;
    while let Some(result) = set.join_next().await {
        match result.unwrap() {
            Ok(lease) => admitted.push(lease),
            Err(UserGovernanceAdmissionError::ConcurrencyLimited { limit: 3, .. }) => limited += 1,
            other => panic!("unexpected User admission: {other:?}"),
        }
    }
    assert_eq!(admitted.len(), 3);
    assert_eq!(limited, 17);
    assert_eq!(runtime.snapshot(7).await.unwrap().minute_request_count, 3);
    assert_eq!(runtime.snapshot(7).await.unwrap().current_concurrency, 3);
    assert_eq!(runtime.snapshot(8).await.unwrap().minute_request_count, 0);
    let other_user = runtime.try_begin(8, rev(0), now).await.unwrap();
    runtime.release(&admitted[0]).await.unwrap();
    runtime.release(&admitted[0]).await.unwrap();
    assert_eq!(runtime.snapshot(7).await.unwrap().current_concurrency, 2);
    let new_key = runtime.try_begin(7, rev(0), now).await.unwrap();
    assert_eq!(runtime.snapshot(7).await.unwrap().minute_request_count, 4);
    for lease in admitted.iter().skip(1) {
        runtime.release(lease).await.unwrap();
    }
    runtime.release(&new_key).await.unwrap();
    runtime.release(&other_user).await.unwrap();
}

#[tokio::test]
#[ignore = "requires dedicated loopback Redis DB 15 CYDER_TEST_REDIS_URL"]
async fn redis_revision_fence_disabled_state_and_unlimited_lease_tracking() {
    let pool = dedicated_pool().await;
    let prefix = format!("user-admission:test:{}:", Uuid::new_v4());
    let runtime = store(pool, &prefix, Duration::from_secs(30));
    let now = 1_744_000_000_000;
    runtime
        .publish_policy(policy(9, 0, true, None, None))
        .await
        .unwrap();
    let first = runtime.try_begin(9, rev(0), now).await.unwrap();
    let second = runtime.try_begin(9, rev(0), now).await.unwrap();
    assert_eq!(runtime.snapshot(9).await.unwrap().current_concurrency, 2);
    runtime
        .publish_policy(policy(9, 1, true, Some(3), Some(1)))
        .await
        .unwrap();
    runtime
        .publish_policy(policy(9, 0, false, None, None))
        .await
        .unwrap();
    assert_eq!(runtime.snapshot(9).await.unwrap().policy_revision, Some(1));
    assert_eq!(
        runtime.try_begin(9, rev(0), now).await.unwrap_err(),
        UserGovernanceAdmissionError::PolicyStale {
            expected_revision: rev(0),
            cached_revision: Some(rev(1))
        }
    );
    assert_eq!(
        runtime.try_begin(9, rev(1), now).await.unwrap_err(),
        UserGovernanceAdmissionError::ConcurrencyLimited {
            limit: 1,
            current: 2
        }
    );
    runtime
        .publish_policy(policy(9, 2, false, Some(3), Some(1)))
        .await
        .unwrap();
    assert_eq!(
        runtime.try_begin(9, rev(2), now).await.unwrap_err(),
        UserGovernanceAdmissionError::Disabled
    );
    runtime
        .publish_policy(policy(9, 3, true, Some(3), Some(1)))
        .await
        .unwrap();
    assert!(
        runtime
            .publish_policy(policy(9, 3, false, Some(3), Some(1)))
            .await
            .is_err()
    );
    runtime.release(&first).await.unwrap();
    runtime.release(&second).await.unwrap();
    let third = runtime.try_begin(9, rev(3), now).await.unwrap();
    runtime.release(&third).await.unwrap();
}

#[tokio::test]
#[ignore = "requires dedicated loopback Redis DB 15 CYDER_TEST_REDIS_URL"]
async fn redis_expired_lease_frees_slot_without_refunding_rpm() {
    let pool = dedicated_pool().await;
    let prefix = format!("user-admission:test:{}:", Uuid::new_v4());
    let runtime = store(pool, &prefix, Duration::from_millis(30));
    let now = 1_744_000_000_000;
    runtime
        .publish_policy(policy(10, 0, true, Some(2), Some(1)))
        .await
        .unwrap();
    let _first = runtime.try_begin(10, rev(0), now).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(runtime.snapshot(10).await.unwrap().current_concurrency, 0);
    let second = runtime.try_begin(10, rev(0), now).await.unwrap();
    assert_eq!(runtime.snapshot(10).await.unwrap().minute_request_count, 2);
    runtime.release(&second).await.unwrap();
    assert!(matches!(
        runtime.try_begin(10, rev(0), now).await,
        Err(UserGovernanceAdmissionError::RateLimited {
            limit: 2,
            current: 2,
            ..
        })
    ));
}

#[tokio::test]
#[ignore = "requires dedicated loopback Redis DB 15 CYDER_TEST_REDIS_URL"]
async fn redis_renewal_keeps_stream_slot_past_original_ttl() {
    let pool = dedicated_pool().await;
    let prefix = format!("user-admission:test:{}:", Uuid::new_v4());
    let runtime = store(pool, &prefix, Duration::from_millis(300));
    let now = 1_744_000_000_000;
    runtime
        .publish_policy(policy(12, 0, true, None, Some(1)))
        .await
        .unwrap();
    let lease = runtime.try_begin(12, rev(0), now).await.unwrap();
    tokio::time::sleep(Duration::from_millis(180)).await;
    assert!(runtime.renew(&lease).await.unwrap());
    tokio::time::sleep(Duration::from_millis(180)).await;
    assert_eq!(runtime.snapshot(12).await.unwrap().current_concurrency, 1);
    assert_eq!(
        runtime.try_begin(12, rev(0), now).await.unwrap_err(),
        UserGovernanceAdmissionError::ConcurrencyLimited {
            limit: 1,
            current: 1
        }
    );
    runtime.release(&lease).await.unwrap();
    assert!(!runtime.renew(&lease).await.unwrap());
    assert_eq!(runtime.snapshot(12).await.unwrap().current_concurrency, 0);
}
