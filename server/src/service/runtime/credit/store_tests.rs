use super::*;
use bb8_redis::redis::cmd;
use std::sync::Arc;
const NOW: i64 = 1_900_000_000_000;
fn facts(user_id: i64, revision: i64, balance: i64) -> CreditRuntimeFacts {
    CreditRuntimeFacts {
        user_id,
        currency: cyder_domain::credit::AccountCurrency::Cny,
        revision,
        available_amount_picos: balance,
        consumed_amount_picos: 7,
        unknown_exposure_count: 2,
        updated_at: NOW,
    }
}
pub(super) async fn contract(store: Arc<dyn CreditRuntimeStore>) {
    assert!(store.snapshot(7, NOW).await.unwrap().is_none());
    let initial = facts(7, 1, 10);
    assert_eq!(
        store.replace_if_newer(initial.clone(), NOW).await.unwrap(),
        CreditRuntimeReplaceOutcome::Inserted
    );
    assert_eq!(
        store
            .replace_if_newer(initial.clone(), NOW + 1)
            .await
            .unwrap(),
        CreditRuntimeReplaceOutcome::Refreshed
    );
    assert_eq!(
        store
            .snapshot(7, NOW + 1)
            .await
            .unwrap()
            .unwrap()
            .verified_at,
        NOW + 1
    );
    assert_eq!(
        store
            .replace_if_newer(facts(7, 0, 999), NOW + 2)
            .await
            .unwrap(),
        CreditRuntimeReplaceOutcome::StaleIgnored
    );
    for changed in [
        CreditRuntimeFacts {
            currency: cyder_domain::credit::AccountCurrency::Usd,
            ..initial.clone()
        },
        CreditRuntimeFacts {
            available_amount_picos: 11,
            ..initial.clone()
        },
        CreditRuntimeFacts {
            consumed_amount_picos: 8,
            ..initial.clone()
        },
        CreditRuntimeFacts {
            unknown_exposure_count: 3,
            ..initial.clone()
        },
        CreditRuntimeFacts {
            updated_at: NOW + 1,
            ..initial.clone()
        },
    ] {
        assert!(matches!(
            store.replace_if_newer(changed, NOW + 2).await,
            Err(CreditRuntimeStoreError::Integrity(_))
        ));
        assert_eq!(
            store.snapshot(7, NOW + 2).await.unwrap().unwrap().facts,
            initial
        );
    }
    assert!(matches!(
        store
            .replace_if_newer(
                CreditRuntimeFacts {
                    revision: 2,
                    currency: cyder_domain::credit::AccountCurrency::Usd,
                    ..initial.clone()
                },
                NOW + 2
            )
            .await,
        Err(CreditRuntimeStoreError::Integrity(_))
    ));
    assert_eq!(
        store.snapshot(7, NOW + 2).await.unwrap().unwrap().facts,
        initial
    );
    assert!(matches!(
        store.admit(7, "a", NOW + 2).await.unwrap(),
        CreditRuntimeAdmissionOutcome::Admitted(_)
    ));
    store.admit(7, "a", NOW + 2).await.unwrap();
    assert_eq!(
        store
            .snapshot(7, NOW + 2)
            .await
            .unwrap()
            .unwrap()
            .in_flight_count,
        1
    );
    let negative = facts(7, 2, -17);
    store
        .replace_if_newer(negative.clone(), NOW + 3)
        .await
        .unwrap();
    assert_eq!(
        store
            .snapshot(7, NOW + 3)
            .await
            .unwrap()
            .unwrap()
            .in_flight_count,
        1
    );
    assert!(matches!(
        store.begin_mutation(7, "m", NOW + 3).await.unwrap(),
        CreditRuntimeMutationOutcome::InFlight(_)
    ));
    store.release(7, "someone-else", NOW + 3).await.unwrap();
    assert_eq!(
        store
            .snapshot(7, NOW + 3)
            .await
            .unwrap()
            .unwrap()
            .in_flight_count,
        1
    );
    store.release(7, "a", NOW + 3).await.unwrap();
    assert!(matches!(
        store.admit(7, "b", NOW + 3).await.unwrap(),
        CreditRuntimeAdmissionOutcome::Exhausted(_)
    ));
    // Unknown exposure records uncertainty; a positive balance still admits.
    let funded = CreditRuntimeFacts {
        unknown_exposure_count: 99,
        ..facts(7, 3, 1)
    };
    store
        .replace_if_newer(funded.clone(), NOW + 4)
        .await
        .unwrap();
    assert!(matches!(
        store.admit(7, "c", NOW + 4).await.unwrap(),
        CreditRuntimeAdmissionOutcome::Admitted(_)
    ));
    store.release(7, "c", NOW + 4).await.unwrap();
    assert!(matches!(
        store.begin_mutation(7, "owner", NOW + 4).await.unwrap(),
        CreditRuntimeMutationOutcome::Acquired(_)
    ));
    assert!(matches!(
        store.begin_mutation(7, "other", NOW + 4).await.unwrap(),
        CreditRuntimeMutationOutcome::Busy(_)
    ));
    store.end_mutation(7, "other").await.unwrap();
    assert!(matches!(
        store.admit(7, "blocked", NOW + 4).await.unwrap(),
        CreditRuntimeAdmissionOutcome::MutationBlocked(_)
    ));
    let newest = facts(7, 4, 2);
    store
        .replace_if_newer(newest.clone(), NOW + 5)
        .await
        .unwrap();
    assert!(matches!(
        store.admit(7, "still-blocked", NOW + 5).await.unwrap(),
        CreditRuntimeAdmissionOutcome::MutationBlocked(_)
    ));
    store.end_mutation(7, "owner").await.unwrap();
    let (mutation, admission) = tokio::join!(
        store.begin_mutation(7, "race-owner", NOW + 5),
        store.admit(7, "race-request", NOW + 5)
    );
    assert!(matches!(
        (mutation.unwrap(), admission.unwrap()),
        (
            CreditRuntimeMutationOutcome::Acquired(_),
            CreditRuntimeAdmissionOutcome::MutationBlocked(_)
        ) | (
            CreditRuntimeMutationOutcome::InFlight(_),
            CreditRuntimeAdmissionOutcome::Admitted(_)
        )
    ));
    store.end_mutation(7, "race-owner").await.unwrap();
    store.release(7, "race-request", NOW + 5).await.unwrap();
    let late = NOW + 5 + CREDIT_RUNTIME_TRUST_WINDOW_MS + 1;
    assert!(matches!(
        store.admit(7, "untrusted", late).await.unwrap(),
        CreditRuntimeAdmissionOutcome::Untrusted(_)
    ));
    store.replace_if_newer(newest.clone(), late).await.unwrap();
    assert!(matches!(
        store.admit(7, "reverified", late).await.unwrap(),
        CreditRuntimeAdmissionOutcome::Admitted(_)
    ));
    store.release(7, "reverified", late).await.unwrap();
    // Exact revision ordering and money are above Lua's integer precision.
    let huge = facts(9, i64::MAX - 1, i64::MAX);
    store.replace_if_newer(huge.clone(), late).await.unwrap();
    let final_fact = CreditRuntimeFacts {
        revision: i64::MAX,
        available_amount_picos: i64::MIN,
        consumed_amount_picos: i64::MAX,
        unknown_exposure_count: i64::MAX,
        ..huge.clone()
    };
    store
        .replace_if_newer(final_fact.clone(), late)
        .await
        .unwrap();
    assert_eq!(
        store.replace_if_newer(huge, late).await.unwrap(),
        CreditRuntimeReplaceOutcome::StaleIgnored
    );
    assert_eq!(
        store.snapshot(9, late).await.unwrap().unwrap().facts,
        final_fact
    );
    store.replace_if_newer(facts(10, 0, 1), late).await.unwrap();
    assert_eq!(
        store
            .list(None, 2, late)
            .await
            .unwrap()
            .iter()
            .map(|v| v.facts.user_id)
            .collect::<Vec<_>>(),
        vec![7, 9]
    );
    assert_eq!(
        store.list(Some(9), 2, late).await.unwrap()[0].facts.user_id,
        10
    );
    assert!(store.list(None, 501, late).await.is_err());
    assert!(
        store
            .replace_if_newer(
                CreditRuntimeFacts {
                    revision: -1,
                    ..initial
                },
                late
            )
            .await
            .is_err()
    );
    assert!(store.snapshot(7, -1).await.is_err());
}
#[tokio::test]
async fn memory_v3_single_revision_owner_and_admission_contract() {
    contract(Arc::new(MemoryCreditRuntimeStore::default())).await;
}
#[tokio::test]
async fn memory_v3_ttl_and_restart_drop_only_local_state() {
    let store = MemoryCreditRuntimeStore::default();
    store.replace_if_newer(facts(7, 1, 1), NOW).await.unwrap();
    store.admit(7, "active", NOW).await.unwrap();
    assert!(
        store
            .snapshot(7, NOW + CREDIT_RUNTIME_KEY_TTL_MS)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        store
            .replace_if_newer(facts(7, 1, 1), NOW + CREDIT_RUNTIME_KEY_TTL_MS)
            .await
            .unwrap(),
        CreditRuntimeReplaceOutcome::Inserted
    );
    let restarted = MemoryCreditRuntimeStore::default();
    assert!(restarted.snapshot(7, NOW).await.unwrap().is_none());
}
pub(super) async fn redis() -> (crate::service::redis::RedisPool, String) {
    let url = std::env::var("CYDER_TEST_REDIS_URL").expect("explicit isolated phase2 Redis URL");
    assert_eq!(
        url, "redis://127.0.0.1:55444/0",
        "only the dedicated phase2 fixture"
    );
    let pool = bb8::Pool::builder()
        .max_size(5)
        .build(bb8_redis::RedisConnectionManager::new(url).unwrap())
        .await
        .unwrap();
    let mut c = pool.get().await.unwrap();
    let info: String = cmd("INFO")
        .arg("server")
        .query_async(&mut *c)
        .await
        .unwrap();
    assert!(info.contains("redis_version:7."));
    drop(c);
    (
        pool,
        format!("cyder:phase2:task14:{}:", uuid::Uuid::new_v4()),
    )
}
#[tokio::test]
#[ignore = "requires explicit dedicated phase2 Redis7"]
async fn redis_v3_single_revision_owner_and_admission_contract() {
    let (pool, prefix) = redis().await;
    contract(Arc::new(RedisCreditRuntimeStore::new(pool, prefix))).await;
}
#[tokio::test]
#[ignore = "requires explicit dedicated phase2 Redis7"]
async fn redis_v3_never_reads_mutates_or_imports_any_v2_key() {
    let (pool, prefix) = redis().await;
    let old = format!("{prefix}credit_balance:v2");
    let store = RedisCreditRuntimeStore::new(pool.clone(), prefix.clone());
    let mut c = pool.get().await.unwrap();
    let _: usize = cmd("HSET")
        .arg(format!("{old}:7:state"))
        .arg("account_id")
        .arg(7)
        .arg("user_id")
        .arg(999)
        .arg("projection_revision")
        .arg(i64::MAX.to_string())
        .arg("account_revision")
        .arg(i64::MAX.to_string())
        .arg("available_amount_picos")
        .arg(i64::MAX.to_string())
        .arg("status")
        .arg("CLOSED")
        .query_async(&mut *c)
        .await
        .unwrap();
    let _: usize = cmd("ZADD")
        .arg(format!("{old}:7:leases"))
        .arg(NOW + CREDIT_RUNTIME_KEY_TTL_MS)
        .arg("legacy-lease")
        .query_async(&mut *c)
        .await
        .unwrap();
    let _: String = cmd("SET")
        .arg(format!("{old}:7:mutation"))
        .arg("legacy-owner")
        .query_async(&mut *c)
        .await
        .unwrap();
    let _: usize = cmd("ZADD")
        .arg(format!("{old}:accounts"))
        .arg(0)
        .arg(format!("{:020}", 7))
        .query_async(&mut *c)
        .await
        .unwrap();
    let keys = [
        format!("{old}:7:state"),
        format!("{old}:7:leases"),
        format!("{old}:7:mutation"),
        format!("{old}:accounts"),
    ];
    let mut originals = Vec::new();
    for key in &keys {
        let _: bool = cmd("EXPIRE")
            .arg(key)
            .arg(45)
            .query_async(&mut *c)
            .await
            .unwrap();
        let dump: Vec<u8> = cmd("DUMP").arg(key).query_async(&mut *c).await.unwrap();
        let ttl: i64 = cmd("PTTL").arg(key).query_async(&mut *c).await.unwrap();
        originals.push((dump, ttl));
    }
    drop(c);
    assert!(store.snapshot(7, NOW).await.unwrap().is_none());
    assert!(store.list(None, 10, NOW).await.unwrap().is_empty());
    store.replace_if_newer(facts(7, 0, 1), NOW).await.unwrap();
    let admission = store.admit(7, "new-owner", NOW).await.unwrap();
    assert!(matches!(
        admission,
        CreditRuntimeAdmissionOutcome::Admitted(_)
    ));
    assert_eq!(
        store
            .snapshot(7, NOW)
            .await
            .unwrap()
            .unwrap()
            .in_flight_count,
        1
    );
    store.release(7, "new-owner", NOW).await.unwrap();
    assert!(matches!(
        store.begin_mutation(7, "new-mutation", NOW).await.unwrap(),
        CreditRuntimeMutationOutcome::Acquired(_)
    ));
    store.end_mutation(7, "new-mutation").await.unwrap();
    let mut c = pool.get().await.unwrap();
    for (key, (dump, ttl)) in keys.iter().zip(originals) {
        let actual: Vec<u8> = cmd("DUMP").arg(key).query_async(&mut *c).await.unwrap();
        assert_eq!(actual, dump);
        let remaining: i64 = cmd("PTTL").arg(key).query_async(&mut *c).await.unwrap();
        assert!(remaining > 0 && remaining <= ttl);
    }
    let new_key = format!("{prefix}credit_balance:v3:7:state");
    let fields: std::collections::HashMap<String, String> = cmd("HGETALL")
        .arg(&new_key)
        .query_async(&mut *c)
        .await
        .unwrap();
    assert_eq!(fields.len(), 9);
    for retired in [
        "account_id",
        "account_revision",
        "projection_revision",
        "status",
    ] {
        assert!(!fields.contains_key(retired));
    }
    let ttl: i64 = cmd("TTL").arg(new_key).query_async(&mut *c).await.unwrap();
    assert!((590..=600).contains(&ttl));
}

#[tokio::test]
#[ignore = "requires explicit dedicated phase2 Redis7"]
async fn redis_v3_rejects_corrupt_identity_sign_and_noncanonical_integers() {
    let (pool, prefix) = redis().await;
    let store = RedisCreditRuntimeStore::new(pool.clone(), prefix.clone());
    store.replace_if_newer(facts(7, 1, 1), NOW).await.unwrap();
    let key = format!("{prefix}credit_balance:v3:7:state");
    let mut c = pool.get().await.unwrap();
    for (field, bad, good) in [
        ("revision", "01".to_string(), "1".to_string()),
        ("available_sign", "0".to_string(), "1".to_string()),
        ("user_id", "999".to_string(), "7".to_string()),
        ("unknown_exposure_count", "-1".to_string(), "2".to_string()),
        ("updated_at", "1e12".to_string(), NOW.to_string()),
    ] {
        let _: usize = cmd("HSET")
            .arg(&key)
            .arg(field)
            .arg(bad)
            .query_async(&mut *c)
            .await
            .unwrap();
        assert!(matches!(
            store.snapshot(7, NOW).await,
            Err(CreditRuntimeStoreError::Integrity(_))
        ));
        let _: usize = cmd("HSET")
            .arg(&key)
            .arg(field)
            .arg(good)
            .query_async(&mut *c)
            .await
            .unwrap();
    }
    assert!(matches!(
        store.admit(7, "valid", NOW).await.unwrap(),
        CreditRuntimeAdmissionOutcome::Admitted(_)
    ));
    store.release(7, "valid", NOW).await.unwrap();
}
