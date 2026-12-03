use super::*;

async fn verify(db: TestDatabase) {
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    db.execute_transactional_fixture_batch("INSERT INTO api_key(id,user_id,name,is_enabled,revision,created_at,updated_at) VALUES(60,7,'shared-wallet-child',TRUE,0,1,1); INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,created_at) VALUES(62,60,'shared-wallet-child-hash','child-mask',1)").await.unwrap();
    let first = fixture::input(9903, AccountingMode::WalletAndCost, None);
    let original = fixture::input(9904, AccountingMode::WalletAndCost, None);
    let mut graph = original.terminal().input().clone();
    graph.record.api_key_id = Some(FactId::try_new(60).unwrap());
    graph.record.api_key_credential_id = Some(FactId::try_new(62).unwrap());
    let second = TerminalRequestInput::new(
        TerminalRecord::try_new(graph).unwrap(),
        original.rated().clone(),
        original.pricing().cloned().map(Box::new),
        None,
    );
    let before = Wallets::get(&db, 7).await.unwrap();
    let (left, right) = tokio::join!(
        TerminalStore::persist(&db, first.clone()),
        TerminalStore::persist(&db, second.clone()),
    );
    assert!(matches!(left.unwrap(), TerminalPersistOutcome::Inserted(_)));
    assert!(matches!(
        right.unwrap(),
        TerminalPersistOutcome::Inserted(_)
    ));
    let wallet = Wallets::get(&db, 7).await.unwrap();
    assert_eq!(
        wallet.amounts().available(),
        before.amounts().available() - 20
    );
    assert_eq!(
        wallet.amounts().consumed(),
        before.amounts().consumed() + 20
    );
    assert_eq!(wallet.revision(), before.revision() + 2);
    assert_eq!(
        scalar(&db, "SELECT COUNT(*) AS value FROM credit_account"),
        1
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS value FROM credit_transaction WHERE request_record_id IN (9903,9904) AND user_id=7 AND kind='COST_DEBIT' AND amount_picos=-10"
        ),
        2
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS value FROM request_record WHERE record_id=9903 AND user_id=7 AND api_key_id=50 AND api_key_credential_id=52"
        ),
        1
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS value FROM request_record WHERE record_id=9904 AND user_id=7 AND api_key_id=60 AND api_key_credential_id=62"
        ),
        1
    );
    for input in [first, second] {
        assert!(matches!(
            TerminalStore::persist(&db, input).await.unwrap(),
            TerminalPersistOutcome::Existing(_)
        ));
    }
    assert_eq!(Wallets::get(&db, 7).await.unwrap(), wallet);
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS value FROM credit_transaction WHERE kind='COST_DEBIT'"
        ),
        2
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS value FROM api_key WHERE revision=0"
        ),
        2
    );
    assert!(db.runtime().close_and_drain().await.completed);
}

both!(
    sqlite_two_keys_commit_once_each_to_the_same_user_wallet,
    postgres_two_keys_commit_once_each_to_the_same_user_wallet,
    verify
);
