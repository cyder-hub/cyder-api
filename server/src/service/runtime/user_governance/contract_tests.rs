use std::{sync::Arc, time::Duration};

use cyder_domain::user::{UserGovernanceAdmissionError, UserGovernancePolicy};

use super::{
    memory_store::MemoryUserRuntimeStore,
    types::{UserRuntimePolicy, UserRuntimeStore},
};

fn rev(value: i64) -> cyder_domain::user::UserGovernanceRevision {
    cyder_domain::user::UserGovernanceRevision::try_new(value, value).unwrap()
}

pub(super) async fn separate_revisions_preserve_counts_and_leases(
    store: Arc<dyn UserRuntimeStore>,
) {
    use cyder_domain::user::UserGovernanceRevision;
    let pair = |user, policy| UserGovernanceRevision::try_new(user, policy).unwrap();
    let configuration = |user, admission, enabled, rpm, concurrency| UserRuntimePolicy {
        user_id: 88,
        revision: pair(user, admission),
        is_enabled: enabled,
        governance: UserGovernancePolicy::try_new(88, rpm, concurrency).unwrap(),
    };
    let now = 1_744_000_000_000;
    store
        .publish_policy(configuration(0, 1, true, None, None))
        .await
        .unwrap();
    let first = store.try_begin(88, pair(0, 1), now).await.unwrap();
    let second = store.try_begin(88, pair(0, 1), now).await.unwrap();
    store
        .publish_policy(configuration(0, 2, true, Some(3), Some(1)))
        .await
        .unwrap();
    assert!(matches!(
        store.try_begin(88, pair(0, 2), now).await,
        Err(UserGovernanceAdmissionError::ConcurrencyLimited {
            limit: 1,
            current: 2
        })
    ));
    store.release(&first).await.unwrap();
    store.release(&first).await.unwrap();
    assert_eq!(store.snapshot(88).await.unwrap().current_concurrency, 1);
    store.release(&second).await.unwrap();
    let third = store.try_begin(88, pair(0, 2), now).await.unwrap();
    store
        .publish_policy(configuration(0, 3, true, Some(2), None))
        .await
        .unwrap();
    assert!(matches!(
        store.try_begin(88, pair(0, 3), now).await,
        Err(UserGovernanceAdmissionError::RateLimited {
            limit: 2,
            current: 3,
            ..
        })
    ));
    store
        .publish_policy(configuration(0, 4, true, None, None))
        .await
        .unwrap();
    let fourth = store.try_begin(88, pair(0, 4), now).await.unwrap();
    store
        .publish_policy(configuration(1, 4, false, None, None))
        .await
        .unwrap();
    assert_eq!(
        store.try_begin(88, pair(1, 4), now).await,
        Err(UserGovernanceAdmissionError::Disabled)
    );
    store
        .publish_policy(configuration(0, 4, true, None, None))
        .await
        .unwrap();
    assert_eq!(
        store.try_begin(88, pair(1, 4), now).await,
        Err(UserGovernanceAdmissionError::Disabled)
    );
    assert!(
        store
            .publish_policy(configuration(2, 3, true, None, None))
            .await
            .is_err()
    );
    assert_eq!(store.snapshot(88).await.unwrap().minute_request_count, 4);
    assert_eq!(store.snapshot(88).await.unwrap().current_concurrency, 2);
    store
        .publish_policy(configuration(2, 4, true, None, None))
        .await
        .unwrap();
    let large = 9_007_199_254_740_992;
    store
        .publish_policy(configuration(2, large, true, Some(1), None))
        .await
        .unwrap();
    store
        .publish_policy(configuration(2, large + 1, true, None, None))
        .await
        .unwrap();
    store
        .publish_policy(configuration(2, large, true, Some(1), None))
        .await
        .unwrap();
    assert_eq!(
        store.snapshot(88).await.unwrap().revision(),
        Some(pair(2, large + 1))
    );
    let fifth = store.try_begin(88, pair(2, large + 1), now).await.unwrap();
    for lease in [third, fourth, fifth] {
        store.release(&lease).await.unwrap();
    }
    assert_eq!(store.snapshot(88).await.unwrap().minute_request_count, 5);
    assert_eq!(store.snapshot(88).await.unwrap().current_concurrency, 0);
}

#[tokio::test]
async fn memory_separate_owner_revisions_preserve_counts_leases_and_large_revisions() {
    separate_revisions_preserve_counts_and_leases(Arc::new(MemoryUserRuntimeStore::default()))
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

#[tokio::test]
async fn memory_user_limits_are_shared_across_keys_and_isolated_between_users() {
    let store: Arc<dyn UserRuntimeStore> = Arc::new(MemoryUserRuntimeStore::default());
    store
        .publish_policy(policy(7, 0, true, Some(2), Some(1)))
        .await
        .unwrap();
    store
        .publish_policy(policy(8, 0, true, Some(2), Some(1)))
        .await
        .unwrap();
    let now = 1_744_000_000_000;
    let first_key_lease = store.try_begin(7, rev(0), now).await.unwrap();
    assert_eq!(
        store.try_begin(7, rev(0), now + 1).await.unwrap_err(),
        UserGovernanceAdmissionError::ConcurrencyLimited {
            limit: 1,
            current: 1
        }
    );
    let other_user = store.try_begin(8, rev(0), now).await.unwrap();
    store.release(&first_key_lease).await.unwrap();
    store.release(&first_key_lease).await.unwrap();
    let second_key_lease = store.try_begin(7, rev(0), now + 2).await.unwrap();
    assert_eq!(
        store.try_begin(7, rev(0), now + 3).await.unwrap_err(),
        UserGovernanceAdmissionError::RateLimited {
            limit: 2,
            current: 2,
            retry_after: super::types::retry_after_to_next_minute(now + 3),
        }
    );
    assert_eq!(store.snapshot(7).await.unwrap().minute_request_count, 2);
    assert_eq!(store.snapshot(8).await.unwrap().minute_request_count, 1);
    store.release(&second_key_lease).await.unwrap();
    store.release(&other_user).await.unwrap();
}

#[tokio::test]
async fn memory_tracks_unlimited_in_flight_before_limit_is_tightened() {
    let store: Arc<dyn UserRuntimeStore> = Arc::new(MemoryUserRuntimeStore::default());
    let now = 1_744_000_000_000;
    store
        .publish_policy(policy(9, 0, true, None, None))
        .await
        .unwrap();
    let first = store.try_begin(9, rev(0), now).await.unwrap();
    let second = store.try_begin(9, rev(0), now).await.unwrap();
    assert_eq!(store.snapshot(9).await.unwrap().current_concurrency, 2);
    store
        .publish_policy(policy(9, 1, true, None, Some(1)))
        .await
        .unwrap();
    assert_eq!(
        store.try_begin(9, rev(1), now).await.unwrap_err(),
        UserGovernanceAdmissionError::ConcurrencyLimited {
            limit: 1,
            current: 2
        }
    );
    store.release(&first).await.unwrap();
    assert_eq!(
        store.try_begin(9, rev(1), now).await.unwrap_err(),
        UserGovernanceAdmissionError::ConcurrencyLimited {
            limit: 1,
            current: 1
        }
    );
    store.release(&second).await.unwrap();
    let third = store.try_begin(9, rev(1), now).await.unwrap();
    store.release(&third).await.unwrap();
}

#[tokio::test]
async fn memory_policy_revisions_do_not_allow_stale_backfill_or_disabled_admission() {
    let store: Arc<dyn UserRuntimeStore> = Arc::new(MemoryUserRuntimeStore::default());
    let now = 1_744_000_000_000;
    store
        .publish_policy(policy(10, 2, false, Some(1), Some(1)))
        .await
        .unwrap();
    store
        .publish_policy(policy(10, 1, true, None, None))
        .await
        .unwrap();
    assert_eq!(store.snapshot(10).await.unwrap().policy_revision, Some(2));
    assert_eq!(
        store.try_begin(10, rev(1), now).await.unwrap_err(),
        UserGovernanceAdmissionError::PolicyStale {
            expected_revision: rev(1),
            cached_revision: Some(rev(2))
        }
    );
    assert_eq!(
        store.try_begin(10, rev(2), now).await.unwrap_err(),
        UserGovernanceAdmissionError::Disabled
    );
    store
        .publish_policy(policy(10, 3, true, Some(1), Some(1)))
        .await
        .unwrap();
    assert!(store.try_begin(10, rev(3), now).await.is_ok());
    assert!(
        store
            .publish_policy(policy(10, 3, false, Some(1), Some(1)))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn memory_expired_lease_releases_concurrency_without_refunding_rpm() {
    let store: Arc<dyn UserRuntimeStore> = Arc::new(MemoryUserRuntimeStore::with_lease_ttl(
        Duration::from_millis(30),
    ));
    let now = 1_744_000_000_000;
    store
        .publish_policy(policy(11, 0, true, Some(2), Some(1)))
        .await
        .unwrap();
    let _lease = store.try_begin(11, rev(0), now).await.unwrap();
    tokio::time::sleep(Duration::from_millis(45)).await;
    assert_eq!(store.snapshot(11).await.unwrap().current_concurrency, 0);
    let second = store.try_begin(11, rev(0), now).await.unwrap();
    assert_eq!(store.snapshot(11).await.unwrap().minute_request_count, 2);
    store.release(&second).await.unwrap();
}
