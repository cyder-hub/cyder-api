use super::*;

#[test]
fn safe_micros_are_validated_independently_and_exact_picos_are_preserved() {
    let max = input(Op::Add, MAX_MANAGER_AMOUNT_MICROS, "最大值");
    assert_eq!(max.requested_amount_picos(), 9_223_372_036_854_000_000);
    for raw in [-1, MAX_MANAGER_AMOUNT_MICROS + 1, i64::MAX] {
        assert!(
            CreditAdjustmentInput::from_micros(Uuid::nil(), USER, Op::SetTo, raw, "reason")
                .is_err()
        );
    }
    for raw in [1, -1, i64::MAX] {
        assert!(
            CreditAdjustmentInput::from_picos(Uuid::nil(), USER, Op::Add, raw, "reason").is_err()
        );
    }
    assert_eq!(
        crate::credit::format_picos_decimal(i64::MAX),
        "9223372.036854775807"
    );
    assert_eq!(
        crate::credit::format_picos_decimal(i64::MIN),
        "-9223372.036854775808"
    );
}

#[test]
fn adjustment_reason_is_canonical_required_and_counts_unicode_not_bytes() {
    assert_eq!(input(Op::Add, 1, "  调整\n原因  ").reason(), "调整\n原因");
    assert!(
        CreditAdjustmentInput::from_micros(Uuid::nil(), USER, Op::Add, 1, &"调".repeat(500))
            .is_ok()
    );
    for reason in ["".into(), " \n ".into(), "调".repeat(501), "a\0b".into()] {
        assert!(
            CreditAdjustmentInput::from_micros(Uuid::nil(), USER, Op::Add, 1, &reason).is_err()
        );
    }
}

#[test]
fn add_and_deduct_require_positive_inputs_set_to_requires_a_nonnegative_target() {
    for op in [Op::Add, Op::Deduct] {
        assert!(CreditAdjustmentInput::from_micros(Uuid::nil(), USER, op, 0, "r").is_err());
    }
    let w = wallet(500_001, 11, 7);
    let deduct = w.adjust_new(input(Op::Deduct, 1, "r"), now()).unwrap();
    assert_eq!(deduct.wallet.amounts().available(), -499_999);
    assert_eq!(deduct.wallet.amounts().consumed(), 11);
    assert_eq!(deduct.wallet.revision(), 8);
    assert_eq!(
        deduct.transaction.as_ref().unwrap().amount_picos(),
        -1_000_000
    );
    let set = w.adjust_new(input(Op::SetTo, 0, "r"), now()).unwrap();
    assert_eq!(set.wallet.amounts().available(), 0);
    assert_eq!(set.transaction.as_ref().unwrap().amount_picos(), -500_001);
    let add = wallet(-3, 9, 0)
        .adjust_new(input(Op::Add, 1, "r"), now())
        .unwrap();
    assert_eq!(add.wallet.amounts().available(), 999_997);
    assert_eq!(add.wallet.amounts().consumed(), 9);
}

#[test]
fn zero_set_to_has_a_receipt_without_a_ledger_or_wallet_revision_time_change() {
    let w = wallet(1_000_000, 99, i64::MAX);
    let i = input(Op::SetTo, 1, " reason ");
    let p = w.adjust_new(i.clone(), now()).unwrap();
    assert_eq!(p.wallet, w);
    assert!(p.transaction.is_none());
    assert_eq!(p.receipt.created_at(), now());
    assert_eq!(p.receipt.balance_revision(), i64::MAX);
    assert_eq!(p.receipt.resulting_available_amount_picos(), 1_000_000);
    assert_eq!(p.receipt.retry_delta(&i, None), Ok(0));
    let later = wallet(7_000_000, 101, 33);
    assert_eq!(p.receipt.retry_delta(&i, None), Ok(0));
    assert_eq!(p.receipt.resulting_available_amount_picos(), 1_000_000);
    assert_eq!(later.amounts().available(), 7_000_000);
}

#[test]
fn historical_retry_matches_all_input_dimensions_and_reads_the_unique_linked_delta() {
    let i = input(Op::Add, 2, "reason");
    let p = wallet(-11, 7, 4).adjust_new(i.clone(), now()).unwrap();
    let tx = p.transaction.as_ref().unwrap().materialize(1).unwrap();
    assert_eq!(p.receipt.retry_delta(&i, Some(&tx)), Ok(2_000_000));
    assert_eq!(p.receipt.resulting_available_amount_picos(), 1_999_989);
    assert_eq!(p.receipt.balance_revision(), 5);
    assert!(p.receipt.retry_delta(&i, None).is_err());
    let variants = [
        CreditAdjustmentInput::from_micros(Uuid::from_u128(2), USER, Op::Add, 2, "reason").unwrap(),
        CreditAdjustmentInput::from_micros(i.operation_id(), USER + 1, Op::Add, 2, "reason")
            .unwrap(),
        input(Op::Deduct, 2, "reason"),
        input(Op::Add, 3, "reason"),
        input(Op::Add, 2, "different"),
    ];
    for v in variants {
        assert_eq!(
            p.receipt.retry_delta(&v, Some(&tx)),
            Err(CreditError::Conflict)
        );
    }
    for draft in [
        CreditTransactionDraft::try_new(
            USER + 1,
            Kind::ManualAdd,
            2_000_000,
            CreditSource::Adjustment(i.operation_id()),
            now(),
        )
        .unwrap(),
        CreditTransactionDraft::try_new(
            USER,
            Kind::ManualAdd,
            2_000_001,
            CreditSource::Adjustment(i.operation_id()),
            now(),
        )
        .unwrap(),
        CreditTransactionDraft::try_new(
            USER,
            Kind::ManualAdd,
            2_000_000,
            CreditSource::Adjustment(Uuid::from_u128(7)),
            now(),
        )
        .unwrap(),
        CreditTransactionDraft::try_new(
            USER,
            Kind::ManualAdd,
            2_000_000,
            CreditSource::Adjustment(i.operation_id()),
            now() + 1,
        )
        .unwrap(),
    ] {
        assert!(
            p.receipt
                .retry_delta(&i, Some(&draft.materialize(2).unwrap()))
                .is_err()
        );
    }
}

#[test]
fn set_to_retries_use_posted_positive_or_negative_delta_without_a_receipt_copy() {
    for (before, expected) in [(-7, 1_000_007), (3_000_003, -2_000_003)] {
        let i = input(Op::SetTo, 1, "r");
        let p = wallet(before, 0, 5).adjust_new(i.clone(), now()).unwrap();
        let tx = p.transaction.unwrap().materialize(1).unwrap();
        assert_eq!(p.receipt.retry_delta(&i, Some(&tx)), Ok(expected));
        assert_eq!(p.receipt.resulting_available_amount_picos(), 1_000_000);
    }
    let i = input(Op::Deduct, 1, "r");
    let p = wallet(0, 0, 0).adjust_new(i.clone(), now()).unwrap();
    assert!(p.receipt.retry_delta(&i, None).is_err());
}

#[test]
fn adjustment_and_wallet_overflows_fail_without_partial_mutations() {
    let cases = [
        (wallet(i64::MAX, 0, 0), input(Op::Add, 1, "r")),
        (wallet(i64::MIN, 0, 0), input(Op::Deduct, 1, "r")),
        (wallet(i64::MIN, 0, 0), input(Op::SetTo, 0, "r")),
        (wallet(0, 0, i64::MAX), input(Op::Add, 1, "r")),
    ];
    for (w, i) in cases {
        let original = w.clone();
        assert!(w.adjust_new(i, now()).is_err());
        assert_eq!(w, original);
    }
    assert!(WalletAmounts::try_new(0, -1).is_err());
    assert!(
        CreditWallet::try_new(
            0,
            AccountCurrency::Usd,
            WalletAmounts::try_new(0, 0).unwrap(),
            0,
            now()
        )
        .is_err()
    );
}

#[test]
fn request_debit_changes_one_revision_and_only_real_cost_is_consumed() {
    let w = wallet(3, 10, 4);
    let partial = RequestWalletPosting::try_new(USER, 61, Status::PartiallySettled, 5).unwrap();
    let p = w.settle_request(partial, now()).unwrap();
    assert_eq!(p.wallet.amounts(), WalletAmounts::try_new(-2, 15).unwrap());
    assert_eq!(p.wallet.revision(), 5);
    assert_eq!(
        p.transaction.as_ref().unwrap().source(),
        CreditSource::Request(61)
    );
    assert_eq!(p.transaction.as_ref().unwrap().amount_picos(), -5);
    let unresolved = RequestWalletPosting::try_new(USER, 62, Status::Unsettled, 0).unwrap();
    let p = w.settle_request(unresolved, now()).unwrap();
    assert!(p.transaction.is_none());
    assert_eq!(p.wallet.amounts(), WalletAmounts::try_new(3, 10).unwrap());
    assert_eq!(p.wallet, w);
    for status in [
        Status::Settled,
        Status::NotRequired,
        Status::PartiallySettled,
        Status::Unsettled,
    ] {
        let p = w
            .settle_request(
                RequestWalletPosting::try_new(USER, 63, status, 0).unwrap(),
                now(),
            )
            .unwrap();
        assert_eq!(p.wallet, w);
        assert!(p.transaction.is_none());
    }
    for status in [Status::Unsettled, Status::NotRequired] {
        assert!(RequestWalletPosting::try_new(USER, 1, status, 1).is_err());
    }
}

#[test]
fn request_balance_and_consumed_i64_limits_are_checked() {
    let settled = RequestWalletPosting::try_new(USER, 1, Status::Settled, 1).unwrap();
    for w in [
        wallet(i64::MIN, 0, 0),
        wallet(0, i64::MAX, 0),
        wallet(0, 0, i64::MAX),
    ] {
        assert!(w.settle_request(settled, now()).is_err());
    }
    let p = wallet(0, 0, 0)
        .settle_request(
            RequestWalletPosting::try_new(USER, 1, Status::Settled, i64::MAX).unwrap(),
            now(),
        )
        .unwrap();
    assert_eq!(
        p.wallet.amounts(),
        WalletAmounts::try_new(-i64::MAX, i64::MAX).unwrap()
    );
}

#[test]
fn all_six_ledger_kinds_require_their_only_valid_source_and_nonzero_sign() {
    let op = Uuid::from_u128(1);
    let sources = [
        CreditSource::Opening,
        CreditSource::Cycle(1),
        CreditSource::Adjustment(op),
        CreditSource::Request(1),
    ];
    for (kind, amount, expected) in [
        (Kind::OpeningGrant, 1, sources[0]),
        (Kind::PeriodicGrant, 1, sources[1]),
        (Kind::ManualAdd, 1, sources[2]),
        (Kind::ManualDeduct, -1, sources[2]),
        (Kind::ManualSet, -1, sources[2]),
        (Kind::CostDebit, -1, sources[3]),
    ] {
        for source in sources {
            assert_eq!(
                CreditTransactionDraft::try_new(USER, kind, amount, source, now()).is_ok(),
                source == expected
            );
        }
        assert!(CreditTransactionDraft::try_new(USER, kind, 0, expected, now()).is_err());
        if kind != Kind::ManualSet {
            assert!(CreditTransactionDraft::try_new(USER, kind, -amount, expected, now()).is_err());
        }
    }
    assert_eq!(
        serde_json::to_string(&Kind::ManualSet).unwrap(),
        "\"MANUAL_SET\""
    );
    assert!(
        CreditTransactionDraft::try_new(
            USER,
            Kind::CostDebit,
            i64::MIN,
            CreditSource::Request(1),
            now()
        )
        .is_err()
    );
    assert!(
        CreditTransactionDraft::try_new(
            USER,
            Kind::PeriodicGrant,
            1,
            CreditSource::Cycle(0),
            now()
        )
        .is_err()
    );
}

#[test]
fn wallet_owner_currency_clock_and_receipt_integrity_are_kept_at_the_domain_boundary() {
    let amounts = WalletAmounts::try_new(0, 0).unwrap();
    for currency in [AccountCurrency::Usd, AccountCurrency::Cny] {
        let w = CreditWallet::try_new(USER, currency, amounts, 0, now()).unwrap();
        let result = w.adjust_new(input(Op::Add, 1, "r"), now() + 1).unwrap();
        assert_eq!(result.wallet.currency(), currency);
        assert_eq!(result.wallet.user_id(), USER);
        let foreign =
            CreditAdjustmentInput::from_micros(Uuid::nil(), USER + 1, Op::Add, 1, "r").unwrap();
        assert!(w.adjust_new(foreign, now() + 1).is_err());
        assert!(
            w.settle_request(
                RequestWalletPosting::try_new(USER + 1, 1, Status::Settled, 1).unwrap(),
                now() + 1
            )
            .is_err()
        );
        assert!(w.adjust_new(input(Op::Add, 1, "r"), now() - 1).is_err());
    }
    assert!(CreditAdjustmentReceipt::try_new(input(Op::SetTo, 1, "r"), 0, 0, now()).is_err());
    assert!(CreditAdjustmentReceipt::try_new(input(Op::Add, 1, "r"), 1, -1, now()).is_err());
    assert!(CreditWallet::try_new(USER, AccountCurrency::Cny, amounts, 0, i64::MAX).is_err());
}
