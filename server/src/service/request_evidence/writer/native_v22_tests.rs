use super::*;
use crate::service::runtime::credit::{
    CreditRuntimeService, CreditRuntimeStore, MemoryCreditRuntimeStore,
};
use cyder_database::{
    TestDatabase,
    credit_account::v2::WalletRepositoryV2 as Wallets,
    test_support::phase2_terminal::{input, seed},
};
use cyder_domain::cost::accounting::AccountingMode;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

struct LoseFirstCommittedReply {
    inner: RepositoryEvidencePersister,
    lost: AtomicBool,
    attempts: AtomicUsize,
}
#[async_trait::async_trait]
impl EvidencePersister for LoseFirstCommittedReply {
    async fn persist(
        &self,
        input: &TerminalRequestInput,
    ) -> Result<TerminalPersistOutcome, TerminalPersistenceError> {
        self.attempts.fetch_add(1, Ordering::SeqCst);
        let outcome = self.inner.persist(input).await?;
        if !self.lost.swap(true, Ordering::SeqCst) {
            assert!(matches!(
                outcome,
                TerminalPersistOutcome::NativeCommitted {
                    already_persisted: false,
                    ..
                }
            ));
            return Err(TerminalPersistenceError {
                category: EvidenceErrorCategory::ResultChannelClosed,
                transient: true,
            });
        }
        Ok(outcome)
    }
}
#[tokio::test]
async fn native_writer_duplicates_commit_one_debit_and_publish_native_wallet_without_a_retiring_user_join()
 {
    let db = TestDatabase::new_sqlite_default("native-writer-duplicate.sqlite").await;
    seed(&db, AccountingMode::WalletAndCost, true).await;
    let memory = Arc::new(MemoryCreditRuntimeStore::default());
    let credit = Arc::new(CreditRuntimeService::new(db.runtime(), memory.clone()));
    let writer =
        EvidenceWriter::with_config_and_sink(db.runtime(), Default::default(), credit.clone());
    let value = input(9200, AccountingMode::WalletAndCost, None);
    for _ in 0..8 {
        assert!(writer.admit_input(value.clone()).await.accepted());
    }
    let report = writer.close_and_drain().await;
    assert!(report.completed);
    assert_eq!(report.inserted, 1);
    assert_eq!(report.already_persisted, 7);
    assert_eq!(report.gaps, 0);
    assert_eq!(report.notification_completed, 8);
    assert_eq!(writer.snapshot().buffered_bytes, 0);
    let wallet = Wallets::get(&db, 7).await.unwrap();
    assert_eq!(wallet.amounts().available(), -5);
    assert_eq!(wallet.amounts().consumed(), 10);
    assert_eq!(wallet.revision(), 1);
    let cached = memory
        .snapshot(7, chrono::Utc::now().timestamp_millis())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(cached.facts.available_amount_picos, -5);
    assert_eq!(cached.facts.revision, 1);
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn native_writer_committed_reply_loss_refreshes_wallet_on_existing_and_releases_the_original_lease()
 {
    let db = TestDatabase::new_sqlite_default("native-writer-reply-loss.sqlite").await;
    seed(&db, AccountingMode::WalletOnly, true).await;
    let memory = Arc::new(MemoryCreditRuntimeStore::default());
    let credit = Arc::new(CreditRuntimeService::new(db.runtime(), memory.clone()));
    let lease = credit.admit(7).await.unwrap();
    assert_eq!(credit.in_flight_count(7).await.unwrap(), 1);
    let persister = Arc::new(LoseFirstCommittedReply {
        inner: RepositoryEvidencePersister {
            database: db.runtime(),
            performance: None,
        },
        lost: AtomicBool::new(false),
        attempts: AtomicUsize::new(0),
    });
    let writer = EvidenceWriter::with_test_dependencies_and_sink(
        db.runtime(),
        EvidenceWriterConfig {
            retry_initial_backoff_ms: 1,
            retry_max_backoff_ms: 1,
            ..Default::default()
        },
        persister.clone(),
        Arc::new(TokioRetrySleeper),
        credit.clone(),
    );
    let sequence = writer.allocate_submission_sequence();
    assert!(
        writer
            .admit_submission(EvidenceSubmission::with_resources(
                sequence,
                input(9201, AccountingMode::WalletOnly, None),
                vec![],
                Some(lease),
                None
            ))
            .await
            .accepted()
    );
    let report = writer.close_and_drain().await;
    assert!(report.completed);
    assert_eq!(report.inserted, 0);
    assert_eq!(report.already_persisted, 1);
    assert_eq!(writer.snapshot().retry_attempts, 1);
    assert_eq!(report.notification_completed, 1);
    assert_eq!(report.gaps, 0);
    assert_eq!(persister.attempts.load(Ordering::SeqCst), 2);
    assert_eq!(credit.in_flight_count(7).await.unwrap(), 0);
    assert_eq!(writer.snapshot().buffered_bytes, 0);
    let wallet = Wallets::get(&db, 7).await.unwrap();
    assert_eq!(wallet.revision(), 1);
    assert_eq!(wallet.amounts().available(), -5);
    let cached = memory
        .snapshot(7, chrono::Utc::now().timestamp_millis())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(cached.facts.revision, 1);
    assert_eq!(cached.facts.available_amount_picos, -5);
    db.runtime().close_and_drain().await;
}
