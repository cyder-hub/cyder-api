use crate::support::rows;
use cyder_database::{
    TestDatabase,
    user::{UserRepository, UserRepositoryError, UserWalletAdjustmentInput, UserWalletRepository},
    user_auth::{CreateAuthenticatedUserInput as Input, UserAuthRepository as Users},
};
use cyder_domain::credit::{AccountCurrency, CreditAdjustmentOperation, ManagerAmountMicros};
use uuid::Uuid;
const VERIFIER: &str = "$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture";

async fn owned_adjustments(database: TestDatabase) {
    let database = &database;
    let first = Users::create_user(
        database,
        Input {
            username: "wallet_owner".into(),
            nickname: "Wallet Owner".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(7).unwrap(),
            now_ms: 1_700_000_000_000,
            password_verifier: VERIFIER.into(),
            credential_epoch: Uuid::new_v4().to_string(),
        },
    )
    .await
    .unwrap();
    let second = Users::create_user(
        database,
        Input {
            username: "other_wallet".into(),
            nickname: "Other Wallet".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            now_ms: 1_700_000_000_000,
            password_verifier: VERIFIER.into(),
            credential_epoch: Uuid::new_v4().to_string(),
        },
    )
    .await
    .unwrap();
    let add = UserWalletAdjustmentInput {
        user_id: first.user.id(),
        operation_id: Uuid::parse_str("018f4f52-b6a1-7b5d-b5a1-010203040711").unwrap(),
        operation: CreditAdjustmentOperation::Add,
        amount: ManagerAmountMicros::try_new(3).unwrap(),
        reason: "first add".into(),
        created_at: 1_700_000_000_001,
    };
    let result = UserWalletRepository::adjust(database, add.clone())
        .await
        .unwrap();
    assert!(result.created);
    assert_eq!(
        result.receipt.resulting_available_amount_picos(),
        10_000_000
    );
    assert!(
        !UserWalletRepository::adjust(database, add.clone())
            .await
            .unwrap()
            .created
    );
    assert!(matches!(
        UserWalletRepository::adjust(
            database,
            UserWalletAdjustmentInput {
                user_id: second.user.id(),
                ..add.clone()
            }
        )
        .await,
        Err(UserRepositoryError::AdjustmentConflict)
    ));
    assert!(matches!(
        UserWalletRepository::adjust(
            database,
            UserWalletAdjustmentInput {
                amount: ManagerAmountMicros::try_new(4).unwrap(),
                ..add
            }
        )
        .await,
        Err(UserRepositoryError::AdjustmentConflict)
    ));
    let deduct = UserWalletRepository::adjust(
        database,
        UserWalletAdjustmentInput {
            user_id: first.user.id(),
            operation_id: Uuid::parse_str("018f4f52-b6a1-7b5d-b5a1-010203040712").unwrap(),
            operation: CreditAdjustmentOperation::Deduct,
            amount: ManagerAmountMicros::try_new(12).unwrap(),
            reason: "can go negative".into(),
            created_at: 1_700_000_000_002,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        deduct.receipt.resulting_available_amount_picos(),
        -2_000_000
    );
    let set = UserWalletRepository::adjust(
        database,
        UserWalletAdjustmentInput {
            user_id: first.user.id(),
            operation_id: Uuid::parse_str("018f4f52-b6a1-7b5d-b5a1-010203040713").unwrap(),
            operation: CreditAdjustmentOperation::SetTo,
            amount: ManagerAmountMicros::try_new(0).unwrap(),
            reason: "set zero".into(),
            created_at: 1_700_000_000_003,
        },
    )
    .await
    .unwrap();
    assert_eq!(set.receipt.resulting_available_amount_picos(), 0);
    let no_delta = UserWalletRepository::adjust(
        database,
        UserWalletAdjustmentInput {
            user_id: first.user.id(),
            operation_id: Uuid::parse_str("018f4f52-b6a1-7b5d-b5a1-010203040714").unwrap(),
            operation: CreditAdjustmentOperation::SetTo,
            amount: ManagerAmountMicros::try_new(0).unwrap(),
            reason: "already zero".into(),
            created_at: 1_700_000_000_004,
        },
    )
    .await
    .unwrap();
    assert_eq!(no_delta.applied_delta_picos, 0);
    assert_eq!(
        UserRepository::get(database, first.user.id())
            .await
            .unwrap()
            .wallet
            .revision(),
        4
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction"
        ),
        ["4"]
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_adjustment_receipt"
        ),
        ["4"]
    );
    database.runtime().close_and_drain().await;
}

async fn concurrent_writers(database: TestDatabase) {
    let created_at = 1_700_000_000_000;
    let user = Users::create_user(
        &database,
        Input {
            username: "concurrent_wallet_owner".into(),
            nickname: "Concurrent Wallet Owner".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            now_ms: created_at,
            password_verifier: VERIFIER.into(),
            credential_epoch: Uuid::new_v4().to_string(),
        },
    )
    .await
    .unwrap();
    for turn in 0..20_u128 {
        let adjustment = |worker: u128| UserWalletAdjustmentInput {
            user_id: user.user.id(),
            operation_id: Uuid::from_u128(0x018f4f52b6a17b5db5a1010203041000 + turn * 2 + worker),
            operation: CreditAdjustmentOperation::Add,
            amount: ManagerAmountMicros::try_new(1).unwrap(),
            reason: "concurrent add".into(),
            created_at: created_at + 1 + turn as i64,
        };
        let (first, second) = tokio::join!(
            UserWalletRepository::adjust(&database, adjustment(0)),
            UserWalletRepository::adjust(&database, adjustment(1)),
        );
        assert!(first.unwrap().created, "first writer failed on turn {turn}");
        assert!(
            second.unwrap().created,
            "second writer failed on turn {turn}"
        );
    }
    let wallet = UserRepository::get(&database, user.user.id())
        .await
        .unwrap();
    assert_eq!(wallet.wallet.amounts().available(), 40_000_000);
    assert_eq!(wallet.wallet.revision(), 40);
    database.runtime().close_and_drain().await;
}

both!(
    sqlite_owned_adjustments,
    postgres_owned_adjustments,
    owned_adjustments
);
both!(
    sqlite_concurrent_facade_writers,
    postgres_concurrent_facade_writers,
    concurrent_writers
);
