use super::*;
use std::time::Duration;

use cyder_database::{TestDatabase, sensitive_content::SensitivePolicyRepository};
use cyder_domain::{
    credit::{AccountCurrency, ManagerAmountMicros},
    sensitive_content::{
        CompiledPolicy, ExactRuleDraft, PolicyDraft, Replacement, RuleAction, SensitivePolicy,
        TextLimits,
    },
};
use tokio::time::{Instant, timeout};

const KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const OTHER_KEY: &str = "101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f";

fn secrets(key: &str) -> Arc<SecretEncryptionService> {
    let config = serde_yaml::from_str(&format!("encryption_key: '{key}'\n")).unwrap();
    Arc::new(SecretEncryptionService::from_config(&config))
}
async fn database(name: &str) -> TestDatabase {
    let db = TestDatabase::new_sqlite_default(name).await;
    drop(cyder_database::startup::StartupDatabaseConnection::establish_with_id_generator_and_currency(
        db.database_url(), Duration::from_secs(5), db.runtime().id_generator().as_ref(), AccountCurrency::Usd,
    ).unwrap());
    db
}
async fn user(db: &TestDatabase, username: &str) -> i64 {
    let now = chrono::Utc::now();
    cyder_database::user_auth::UserAuthRepository::create_user(
        &db.runtime(),
        cyder_database::user_auth::CreateAuthenticatedUserInput {
            username: username.into(), nickname: username.into(),
            currency: AccountCurrency::Usd, opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            password_verifier: "$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00".into(),
            credential_epoch: uuid::Uuid::new_v4().to_string(),
            now_ms: now.timestamp_millis(), now_sec: now.timestamp(),
        },
    ).await.unwrap().user_id
}
fn service(db: &TestDatabase) -> Arc<SensitiveContentService> {
    Arc::new(SensitiveContentService::new(db.runtime(), secrets(KEY)))
}
fn draft(original: &str) -> PolicyDraft {
    PolicyDraft {
        exact_rules: vec![ExactRuleDraft {
            id: None,
            enabled: true,
            action: RuleAction::Replace,
            original: original.into(),
            replacement: Replacement::default(),
        }],
        ..PolicyDraft::default()
    }
}
fn protected(snapshot: &PolicySnapshot, original: &str) -> Option<String> {
    snapshot
        .compiled
        .protect(
            &[original],
            TextLimits {
                max_input_bytes: 4096,
                max_output_bytes: 4096,
            },
            || false,
        )
        .unwrap()
        .texts[0]
        .as_ref()
        .map(|t| t.expose().to_owned())
}
async fn finish(service: &SensitiveContentService, db: &TestDatabase) {
    assert!(
        service
            .close_and_drain_until(Instant::now() + Duration::from_secs(5))
            .await
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn missing_policy_is_read_only_and_warm_snapshots_decrypt_once() {
    let db = database("sensitive-cache.sqlite").await;
    let id = user(&db, "cache_user").await;
    let other = user(&db, "other_cache_user").await;
    let service = service(&db);
    let empty = service.get_snapshot(id).await.unwrap();
    assert_eq!(empty.revision, 0);
    assert!(!empty.compiled.policy().is_enabled());
    assert!(!empty.compiled.has_exact_matcher());
    assert!(
        SensitivePolicyRepository::load(&db.runtime(), id)
            .await
            .unwrap()
            .is_none()
    );
    let saved = service
        .save(id, 0, draft("synthetic-private-word"))
        .await
        .unwrap();
    let target = protected(&saved.snapshot, "synthetic-private-word").unwrap();
    assert!(Arc::ptr_eq(
        &saved.snapshot,
        &service.get_snapshot(id).await.unwrap()
    ));
    assert_eq!(service.secrets.decrypt_call_count(), 0);
    assert_eq!(service.get_snapshot(other).await.unwrap().revision, 0);
    let row = SensitivePolicyRepository::load(&db.runtime(), id)
        .await
        .unwrap()
        .unwrap();
    for plain in [b"synthetic-private-word".as_slice(), target.as_bytes()] {
        assert!(
            !row.secret
                .ciphertext()
                .windows(plain.len())
                .any(|w| w == plain)
        );
    }
    let reloaded = super::SensitiveContentService::new(db.runtime(), secrets(KEY));
    let first = reloaded.get_snapshot(id).await.unwrap();
    let second = reloaded.get_snapshot(id).await.unwrap();
    assert!(Arc::ptr_eq(&first, &second));
    assert_eq!(reloaded.secrets.decrypt_call_count(), 1);
    assert_eq!(protected(&first, "synthetic-private-word").unwrap(), target);
    assert_eq!(first.compiled.policy(), saved.snapshot.compiled.policy());
    let wrong = super::SensitiveContentService::new(db.runtime(), secrets(OTHER_KEY));
    assert_eq!(
        wrong.get_snapshot(id).await.unwrap_err(),
        SensitiveContentError::Unavailable
    );
    assert_eq!(
        wrong.get_snapshot(id).await.unwrap_err(),
        SensitiveContentError::Unavailable
    );
    assert_eq!(wrong.cache_usage().0, 1);
    assert!(
        reloaded
            .close_and_drain_until(Instant::now() + Duration::from_secs(5))
            .await
    );
    assert!(
        wrong
            .close_and_drain_until(Instant::now() + Duration::from_secs(5))
            .await
    );
    finish(&service, &db).await;
}

#[tokio::test]
async fn concurrent_saves_use_revision_cas_and_old_requests_keep_frozen_policy() {
    let db = database("sensitive-cas.sqlite").await;
    let id = user(&db, "cas_user").await;
    let service = service(&db);
    let old = service
        .save(id, 0, draft("old-synthetic-secret"))
        .await
        .unwrap()
        .snapshot;
    let old_target = protected(&old, "old-synthetic-secret").unwrap();
    let (left, right) = tokio::join!(
        service.save(id, 1, draft("new-left-secret")),
        service.save(id, 1, draft("new-right-secret"))
    );
    let (saved, error) = match (left, right) {
        (Ok(saved), Err(error)) | (Err(error), Ok(saved)) => (saved, error),
        pair => panic!("one save must win: {pair:?}"),
    };
    assert_eq!(error, SensitiveContentError::RevisionConflict);
    assert_eq!(saved.snapshot.revision, 2);
    assert!(Arc::ptr_eq(
        &saved.snapshot,
        &service.get_snapshot(id).await.unwrap()
    ));
    assert_eq!(old.revision, 1);
    assert_eq!(protected(&old, "old-synthetic-secret").unwrap(), old_target);
    assert!(protected(&saved.snapshot, "old-synthetic-secret").is_none());
    let mut edited = saved.snapshot.compiled.policy().draft();
    edited.exact_rules[0].enabled = false;
    let disabled = service.save(id, 2, edited).await.unwrap();
    assert_eq!(disabled.snapshot.revision, 3);
    assert!(!disabled.snapshot.compiled.has_exact_matcher());
    assert!(protected(&disabled.snapshot, "new-left-secret").is_none());
    // UUIDs supplied for new or foreign entries cannot become owned identities.
    let mut foreign = draft("foreign-synthetic-secret");
    foreign.exact_rules[0].id = Some(old.compiled.policy().exact_rules()[0].id.clone());
    assert_eq!(
        service.save(id, 3, foreign).await.unwrap_err(),
        SensitiveContentError::Invalid(PolicyError::InvalidRuleId)
    );
    finish(&service, &db).await;
}

#[tokio::test]
async fn failed_save_does_not_publish_and_post_commit_failure_reloads_committed_revision() {
    let db = database("sensitive-publish.sqlite").await;
    let id = user(&db, "publish_user").await;
    let service = service(&db);
    let old = service
        .save(id, 0, draft("old-publish-secret"))
        .await
        .unwrap()
        .snapshot;
    let before = SensitivePolicyRepository::load(&db.runtime(), id)
        .await
        .unwrap()
        .unwrap();
    service.fail_before_commit.store(true, Ordering::Release);
    assert_eq!(
        service
            .save(id, 1, draft("precommit-secret"))
            .await
            .unwrap_err(),
        SensitiveContentError::Unavailable
    );
    assert!(Arc::ptr_eq(&old, &service.get_snapshot(id).await.unwrap()));
    assert_eq!(
        SensitivePolicyRepository::load(&db.runtime(), id)
            .await
            .unwrap()
            .unwrap(),
        before
    );
    // A real SQL failure exercises rollback and uncertain-outcome invalidation.
    db.execute_batch("CREATE TRIGGER sensitive_test_write_failure BEFORE UPDATE ON user_sensitive_content_policy BEGIN SELECT RAISE(ABORT,'synthetic_failure'); END;").await.unwrap();
    assert_eq!(
        service
            .save(id, 1, draft("sql-failure-secret"))
            .await
            .unwrap_err(),
        SensitiveContentError::Unavailable
    );
    assert_eq!(
        SensitivePolicyRepository::load(&db.runtime(), id)
            .await
            .unwrap()
            .unwrap(),
        before
    );
    let rebuilt_old = service.get_snapshot(id).await.unwrap();
    assert_eq!(rebuilt_old.revision, 1);
    assert_eq!(rebuilt_old.compiled.policy(), old.compiled.policy());
    db.execute_batch("DROP TRIGGER sensitive_test_write_failure;")
        .await
        .unwrap();
    service.fail_after_commit.store(true, Ordering::Release);
    assert_eq!(
        service
            .save(id, 1, draft("committed-secret"))
            .await
            .unwrap_err(),
        SensitiveContentError::Unavailable
    );
    assert_eq!(
        SensitivePolicyRepository::load(&db.runtime(), id)
            .await
            .unwrap()
            .unwrap()
            .policy_revision,
        2
    );
    let current = service.get_snapshot(id).await.unwrap();
    assert_eq!(current.revision, 2);
    assert!(protected(&current, "committed-secret").is_some());
    assert_eq!(old.revision, 1);
    assert!(protected(&old, "old-publish-secret").is_some());
    finish(&service, &db).await;
}

#[tokio::test]
async fn abandoned_save_keeps_publication_lock_until_new_revision_is_visible() {
    let db = database("sensitive-owned-publication.sqlite").await;
    let id = user(&db, "owned_save_user").await;
    let service = service(&db);
    service
        .save(id, 0, draft("before-cancel-secret"))
        .await
        .unwrap();
    let pause = Arc::new(TestPause {
        entered: Notify::new(),
        release: Notify::new(),
    });
    *service.after_commit_pause.lock().unwrap() = Some(Arc::clone(&pause));
    let saving = {
        let service = Arc::clone(&service);
        tokio::spawn(async move { service.save(id, 1, draft("after-cancel-secret")).await })
    };
    timeout(Duration::from_secs(5), pause.entered.notified())
        .await
        .unwrap();
    assert_eq!(
        SensitivePolicyRepository::load(&db.runtime(), id)
            .await
            .unwrap()
            .unwrap()
            .policy_revision,
        2
    );
    saving.abort();
    let mut reading = {
        let service = Arc::clone(&service);
        tokio::spawn(async move { service.get_snapshot(id).await })
    };
    assert!(
        timeout(Duration::from_millis(25), &mut reading)
            .await
            .is_err()
    );
    assert!(service.operations.active.load(Ordering::Acquire) >= 2);
    pause.release.notify_one();
    let current = timeout(Duration::from_secs(5), reading)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(current.revision, 2);
    assert!(protected(&current, "after-cancel-secret").is_some());
    finish(&service, &db).await;
}

fn snapshot(cache: &cache::SnapshotCache, user_id: i64, revision: i64) -> Arc<PolicySnapshot> {
    let policy = SensitivePolicy::empty();
    let memory = cache
        .reserve(CompiledPolicy::compilation_reservation_bytes(&policy).unwrap() + 1024)
        .unwrap();
    let compiled = CompiledPolicy::compile(policy).unwrap();
    Arc::new(PolicySnapshot::new(user_id, revision, compiled, memory).unwrap())
}

#[test]
fn lru_only_evicts_idle_users_and_charges_retired_snapshots_until_last_reference() {
    let cache = cache::SnapshotCache::new(2, 1024 * 1024);
    let slot1 = cache.slot(1).unwrap();
    let old = snapshot(&cache, 1, 1);
    slot1.publish(Arc::clone(&old)).unwrap();
    let slot2 = cache.slot(2).unwrap();
    let pinned = snapshot(&cache, 2, 1);
    slot2.publish(Arc::clone(&pinned)).unwrap();
    drop(slot2);
    assert!(matches!(
        cache.slot(3),
        Err(SensitiveContentError::Unavailable)
    ));
    drop(pinned);
    let third = cache.slot(3).unwrap();
    assert!(third.snapshot().unwrap().is_none());
    assert_eq!(cache.users(), 2);
    let bytes_old = cache.used_bytes();
    let new = snapshot(&cache, 1, 2);
    slot1.publish(Arc::clone(&new)).unwrap();
    let bytes_retired = cache.used_bytes();
    assert!(bytes_retired > bytes_old);
    drop(old);
    assert_eq!(cache.used_bytes(), bytes_old);
    drop(slot1);
    drop(third);
    cache.clear();
    assert_eq!(cache.users(), 0);
    assert!(cache.used_bytes() > 0);
    drop(new);
    assert_eq!(cache.used_bytes(), 0);

    let a = cache.slot(1).unwrap();
    drop(a);
    let b = cache.slot(2).unwrap();
    drop(b);
    drop(cache.slot(1).unwrap()); // Refresh User 1; User 2 is now LRU.
    drop(cache.slot(3).unwrap());
    assert!(cache.slot(1).unwrap().snapshot().unwrap().is_none());
    assert_eq!(cache.users(), 2);
}

#[test]
fn fixed_256_user_and_64_mib_limits_reject_plus_one_and_return_reservations() {
    let cache = cache::SnapshotCache::new(MAX_CACHED_USERS, MAX_SNAPSHOT_BYTES);
    let slots = (1..=MAX_CACHED_USERS)
        .map(|id| cache.slot(id as i64).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(cache.users(), 256);
    assert!(matches!(
        cache.slot(257),
        Err(SensitiveContentError::Unavailable)
    ));
    let before = cache.used_bytes();
    let charge = cache.reserve(MAX_SNAPSHOT_BYTES - before).unwrap();
    assert_eq!(cache.used_bytes(), 64 * 1024 * 1024);
    assert!(matches!(
        cache.reserve(1),
        Err(SensitiveContentError::Unavailable)
    ));
    drop(charge);
    assert_eq!(cache.used_bytes(), before);
    drop(slots);
    cache.clear();
    assert_eq!(cache.used_bytes(), 0);
    assert!(matches!(
        cache.reserve(MAX_SNAPSHOT_BYTES + 1),
        Err(SensitiveContentError::Unavailable)
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cpu_jobs_have_four_immediate_permits_and_shutdown_cancels_and_joins_them() {
    let db = database("sensitive-cpu.sqlite").await;
    let service = service(&db);
    let (entered_tx, mut entered_rx) = tokio::sync::mpsc::unbounded_channel();
    let mut handles = Vec::new();
    for _ in 0..MAX_CPU_JOBS {
        let service = Arc::clone(&service);
        let entered = entered_tx.clone();
        handles.push(tokio::spawn(async move {
            service
                .run_cpu(move |cancel| {
                    entered.send(()).unwrap();
                    while !cancel.is_cancelled() {
                        std::thread::park_timeout(Duration::from_millis(1));
                    }
                    Ok(())
                })
                .await
        }));
    }
    for _ in 0..4 {
        timeout(Duration::from_secs(5), entered_rx.recv())
            .await
            .unwrap()
            .unwrap();
    }
    assert_eq!(
        service
            .run_cpu(|_| -> Result<(), _> { panic!("fifth job must not enter") })
            .await
            .unwrap_err(),
        SensitiveContentError::Busy
    );
    handles.remove(0).abort(); // Abandoned waiter cancels its blocking closure.
    timeout(Duration::from_secs(5), async {
        while service.cpu.available_permits() == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(service.run_cpu(|_| Ok(7)).await.unwrap(), 7);
    assert!(
        service
            .close_and_drain_until(Instant::now() + Duration::from_secs(5))
            .await
    );
    for handle in handles {
        assert_eq!(
            handle.await.unwrap().unwrap_err(),
            SensitiveContentError::Cancelled
        );
    }
    assert_eq!(service.operations.active.load(Ordering::Acquire), 0);
    assert_eq!(
        service.run_cpu(|_| Ok(())).await.unwrap_err(),
        SensitiveContentError::Unavailable
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn cpu_drain_obeys_absolute_deadline_and_tracks_uncooperative_work_until_drop() {
    let db = database("sensitive-cpu-deadline.sqlite").await;
    let service = service(&db);
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let job = {
        let service = Arc::clone(&service);
        tokio::spawn(async move {
            service
                .run_cpu(move |_| {
                    started_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                    Ok(())
                })
                .await
        })
    };
    timeout(Duration::from_secs(5), started_rx)
        .await
        .unwrap()
        .unwrap();
    assert!(
        !service
            .close_and_drain_until(Instant::now() + Duration::from_millis(10))
            .await
    );
    assert_eq!(service.operations.active.load(Ordering::Acquire), 1);
    release_tx.send(()).unwrap();
    assert_eq!(
        job.await.unwrap().unwrap_err(),
        SensitiveContentError::Cancelled
    );
    assert!(
        service
            .close_and_drain_until(Instant::now() + Duration::from_secs(5))
            .await
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn app_state_owns_isolated_services_and_drains_jobs_without_adding_supervised_tasks() {
    use crate::service::app_state::create_test_app_state_with_secret_encryption_key;
    let first_db = database("sensitive-app-state-first.sqlite").await;
    let second_db = database("sensitive-app-state-second.sqlite").await;
    let first_id = user(&first_db, "instance_user").await;
    let second_id = user(&second_db, "instance_user").await;
    let first = create_test_app_state_with_secret_encryption_key(first_db, KEY).await;
    let second = create_test_app_state_with_secret_encryption_key(second_db, KEY).await;
    assert_eq!(
        first.task_supervision_snapshot().tasks.len(),
        crate::service::lifecycle::TASK_COUNT
    );
    assert_eq!(
        second.task_supervision_snapshot().tasks.len(),
        crate::service::lifecycle::TASK_COUNT
    );
    assert!(!Arc::ptr_eq(
        first.sensitive_content(),
        second.sensitive_content()
    ));
    first
        .sensitive_content()
        .save(first_id, 0, draft("instance-owned-secret"))
        .await
        .unwrap();
    assert_eq!(
        second
            .sensitive_content()
            .get_snapshot(second_id)
            .await
            .unwrap()
            .revision,
        0
    );
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let job = {
        let service = Arc::clone(first.sensitive_content());
        tokio::spawn(async move {
            service
                .run_cpu(move |cancel| {
                    started_tx.send(()).unwrap();
                    while !cancel.is_cancelled() {
                        std::thread::park_timeout(Duration::from_millis(1));
                    }
                    Ok(())
                })
                .await
        })
    };
    timeout(Duration::from_secs(5), started_rx)
        .await
        .unwrap()
        .unwrap();
    timeout(Duration::from_secs(5), first.shutdown_persistence())
        .await
        .unwrap();
    assert_eq!(
        job.await.unwrap().unwrap_err(),
        SensitiveContentError::Cancelled
    );
    assert_eq!(
        first
            .sensitive_content()
            .operations
            .active
            .load(Ordering::Acquire),
        0
    );
    assert_eq!(first.sensitive_content().cache_usage(), (0, 0));
    assert_eq!(
        first
            .sensitive_content()
            .get_snapshot(first_id)
            .await
            .unwrap_err(),
        SensitiveContentError::Unavailable
    );
    assert_eq!(
        second
            .sensitive_content()
            .get_snapshot(second_id)
            .await
            .unwrap()
            .revision,
        0
    );
    timeout(Duration::from_secs(5), second.shutdown_persistence())
        .await
        .unwrap();
}
