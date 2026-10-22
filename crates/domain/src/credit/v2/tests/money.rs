use super::*;

#[test]
fn safe_micros_are_validated_independently_and_exact_picos_are_preserved() {
    let max = input(Op::Add, MAX_MANAGER_AMOUNT_MICROS, "最大值");
    assert_eq!(max.requested_amount_picos(), 9_223_372_036_854_000_000);
    for raw in [-1, MAX_MANAGER_AMOUNT_MICROS + 1, i64::MAX] {
        assert!(
            CreditAdjustmentInputV2::from_micros(Uuid::nil(), USER, Op::SetTo, raw, "reason")
                .is_err()
        );
    }
    for raw in [1, -1, i64::MAX] {
        assert!(
            CreditAdjustmentInputV2::from_picos(Uuid::nil(), USER, Op::Add, raw, "reason").is_err()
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
        CreditAdjustmentInputV2::from_micros(Uuid::nil(), USER, Op::Add, 1, &"调".repeat(500))
            .is_ok()
    );
    for reason in ["".into(), " \n ".into(), "调".repeat(501), "a\0b".into()] {
        assert!(
            CreditAdjustmentInputV2::from_micros(Uuid::nil(), USER, Op::Add, 1, &reason).is_err()
        );
    }
}

#[test]
fn add_and_deduct_require_positive_inputs_set_to_requires_a_nonnegative_target() {
    for op in [Op::Add, Op::Deduct] {
        assert!(CreditAdjustmentInputV2::from_micros(Uuid::nil(), USER, op, 0, "r").is_err());
    }
    let w = wallet(500_001, 11, 2, 7);
    let deduct = w.adjust_new(input(Op::Deduct, 1, "r"), now()).unwrap();
    assert_eq!(deduct.wallet.amounts().available(), -499_999);
    assert_eq!(deduct.wallet.amounts().consumed(), 11);
    assert_eq!(deduct.wallet.amounts().unknown_exposure_count(), 2);
    assert_eq!(deduct.wallet.revision(), 8);
    assert_eq!(
        deduct.transaction.as_ref().unwrap().amount_picos(),
        -1_000_000
    );
    let set = w.adjust_new(input(Op::SetTo, 0, "r"), now()).unwrap();
    assert_eq!(set.wallet.amounts().available(), 0);
    assert_eq!(set.transaction.as_ref().unwrap().amount_picos(), -500_001);
    let add = wallet(-3, 9, 1, 0)
        .adjust_new(input(Op::Add, 1, "r"), now())
        .unwrap();
    assert_eq!(add.wallet.amounts().available(), 999_997);
    assert_eq!(add.wallet.amounts().consumed(), 9);
}

#[test]
fn zero_set_to_has_a_receipt_without_a_ledger_or_wallet_revision_time_change() {
    let w = wallet(1_000_000, 99, 2, i64::MAX);
    let i = input(Op::SetTo, 1, " reason ");
    let p = w.adjust_new(i.clone(), now()).unwrap();
    assert_eq!(p.wallet, w);
    assert!(p.transaction.is_none());
    assert_eq!(p.receipt.created_at(), now());
    assert_eq!(p.receipt.balance_revision(), i64::MAX);
    assert_eq!(p.receipt.resulting_available_amount_picos(), 1_000_000);
    assert_eq!(p.receipt.retry_delta(&i, None), Ok(0));
    let later = wallet(7_000_000, 101, 3, 33);
    assert_eq!(p.receipt.retry_delta(&i, None), Ok(0));
    assert_eq!(p.receipt.resulting_available_amount_picos(), 1_000_000);
    assert_eq!(later.amounts().available(), 7_000_000);
}

#[test]
fn historical_retry_matches_all_input_dimensions_and_reads_the_unique_linked_delta() {
    let i = input(Op::Add, 2, "reason");
    let p = wallet(-11, 7, 2, 4).adjust_new(i.clone(), now()).unwrap();
    let tx = p.transaction.as_ref().unwrap().materialize(1).unwrap();
    assert_eq!(p.receipt.retry_delta(&i, Some(&tx)), Ok(2_000_000));
    assert_eq!(p.receipt.resulting_available_amount_picos(), 1_999_989);
    assert_eq!(p.receipt.balance_revision(), 5);
    assert!(p.receipt.retry_delta(&i, None).is_err());
    let variants = [
        CreditAdjustmentInputV2::from_micros(Uuid::from_u128(2), USER, Op::Add, 2, "reason")
            .unwrap(),
        CreditAdjustmentInputV2::from_micros(i.operation_id(), USER + 1, Op::Add, 2, "reason")
            .unwrap(),
        input(Op::Deduct, 2, "reason"),
        input(Op::Add, 3, "reason"),
        input(Op::Add, 2, "different"),
    ];
    for v in variants {
        assert_eq!(
            p.receipt.retry_delta(&v, Some(&tx)),
            Err(CreditErrorV2::Conflict)
        );
    }
    for draft in [
        CreditTransactionDraftV2::try_new(
            USER + 1,
            Kind::ManualAdd,
            2_000_000,
            CreditSourceV2::Adjustment(i.operation_id()),
            now(),
        )
        .unwrap(),
        CreditTransactionDraftV2::try_new(
            USER,
            Kind::ManualAdd,
            2_000_001,
            CreditSourceV2::Adjustment(i.operation_id()),
            now(),
        )
        .unwrap(),
        CreditTransactionDraftV2::try_new(
            USER,
            Kind::ManualAdd,
            2_000_000,
            CreditSourceV2::Adjustment(Uuid::from_u128(7)),
            now(),
        )
        .unwrap(),
        CreditTransactionDraftV2::try_new(
            USER,
            Kind::ManualAdd,
            2_000_000,
            CreditSourceV2::Adjustment(i.operation_id()),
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
        let p = wallet(before, 0, 0, 5)
            .adjust_new(i.clone(), now())
            .unwrap();
        let tx = p.transaction.unwrap().materialize(1).unwrap();
        assert_eq!(p.receipt.retry_delta(&i, Some(&tx)), Ok(expected));
        assert_eq!(p.receipt.resulting_available_amount_picos(), 1_000_000);
    }
    let i = input(Op::Deduct, 1, "r");
    let p = wallet(0, 0, 0, 0).adjust_new(i.clone(), now()).unwrap();
    assert!(p.receipt.retry_delta(&i, None).is_err());
}

#[test]
fn adjustment_and_wallet_overflows_fail_without_partial_mutations() {
    let cases = [
        (wallet(i64::MAX, 0, 0, 0), input(Op::Add, 1, "r")),
        (wallet(i64::MIN, 0, 0, 0), input(Op::Deduct, 1, "r")),
        (wallet(i64::MIN, 0, 0, 0), input(Op::SetTo, 0, "r")),
        (wallet(0, 0, 0, i64::MAX), input(Op::Add, 1, "r")),
    ];
    for (w, i) in cases {
        let original = w.clone();
        assert!(w.adjust_new(i, now()).is_err());
        assert_eq!(w, original);
    }
    assert!(WalletAmountsV2::try_new(0, -1, 0).is_err());
    assert!(WalletAmountsV2::try_new(0, 0, -1).is_err());
    assert!(
        CreditWalletV2::try_new(
            0,
            AccountCurrency::Usd,
            WalletAmountsV2::try_new(0, 0, 0).unwrap(),
            0,
            now()
        )
        .is_err()
    );
}

#[test]
fn request_debit_and_unknown_exposure_change_one_revision_and_only_real_cost_is_consumed() {
    let w = wallet(3, 10, 7, 4);
    let partial = RequestWalletPostingV2::try_new(USER, 61, Status::PartiallySettled, 5).unwrap();
    let p = w.settle_request(partial, now()).unwrap();
    assert_eq!(
        p.wallet.amounts(),
        WalletAmountsV2::try_new(-2, 15, 8).unwrap()
    );
    assert_eq!(p.wallet.revision(), 5);
    assert_eq!(
        p.transaction.as_ref().unwrap().source(),
        CreditSourceV2::Request(61)
    );
    assert_eq!(p.transaction.as_ref().unwrap().amount_picos(), -5);
    let unresolved = RequestWalletPostingV2::try_new(USER, 62, Status::Unsettled, 0).unwrap();
    let p = w.settle_request(unresolved, now()).unwrap();
    assert!(p.transaction.is_none());
    assert_eq!(
        p.wallet.amounts(),
        WalletAmountsV2::try_new(3, 10, 8).unwrap()
    );
    assert_eq!(p.wallet.revision(), 5);
    for status in [Status::Settled, Status::NotRequired] {
        let p = w
            .settle_request(
                RequestWalletPostingV2::try_new(USER, 63, status, 0).unwrap(),
                now(),
            )
            .unwrap();
        assert_eq!(p.wallet, w);
        assert!(p.transaction.is_none());
    }
    for status in [Status::Unsettled, Status::NotRequired] {
        assert!(RequestWalletPostingV2::try_new(USER, 1, status, 1).is_err());
    }
}

#[test]
fn request_balance_consumed_and_exposure_i64_limits_are_all_checked() {
    let settled = RequestWalletPostingV2::try_new(USER, 1, Status::Settled, 1).unwrap();
    for w in [
        wallet(i64::MIN, 0, 0, 0),
        wallet(0, i64::MAX, 0, 0),
        wallet(0, 0, 0, i64::MAX),
    ] {
        assert!(w.settle_request(settled, now()).is_err());
    }
    let partial = RequestWalletPostingV2::try_new(USER, 1, Status::PartiallySettled, 0).unwrap();
    assert!(
        wallet(0, 0, i64::MAX, 0)
            .settle_request(partial, now())
            .is_err()
    );
    let p = wallet(0, 0, 0, 0)
        .settle_request(
            RequestWalletPostingV2::try_new(USER, 1, Status::Settled, i64::MAX).unwrap(),
            now(),
        )
        .unwrap();
    assert_eq!(
        p.wallet.amounts(),
        WalletAmountsV2::try_new(-i64::MAX, i64::MAX, 0).unwrap()
    );
}

#[test]
fn all_six_ledger_kinds_require_their_only_valid_source_and_nonzero_sign() {
    let op = Uuid::from_u128(1);
    let sources = [
        CreditSourceV2::Opening,
        CreditSourceV2::Cycle(1),
        CreditSourceV2::Adjustment(op),
        CreditSourceV2::Request(1),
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
                CreditTransactionDraftV2::try_new(USER, kind, amount, source, now()).is_ok(),
                source == expected
            );
        }
        assert!(CreditTransactionDraftV2::try_new(USER, kind, 0, expected, now()).is_err());
        if kind != Kind::ManualSet {
            assert!(
                CreditTransactionDraftV2::try_new(USER, kind, -amount, expected, now()).is_err()
            );
        }
    }
    assert_eq!(
        serde_json::to_string(&Kind::ManualSet).unwrap(),
        "\"MANUAL_SET\""
    );
    assert!(
        CreditTransactionDraftV2::try_new(
            USER,
            Kind::CostDebit,
            i64::MIN,
            CreditSourceV2::Request(1),
            now()
        )
        .is_err()
    );
    assert!(
        CreditTransactionDraftV2::try_new(
            USER,
            Kind::PeriodicGrant,
            1,
            CreditSourceV2::Cycle(0),
            now()
        )
        .is_err()
    );
}

#[test]
fn rebuilding_uses_posted_facts_and_repairs_only_changed_summaries() {
    let tx = [
        CreditTransactionDraftV2::try_new(
            USER,
            Kind::OpeningGrant,
            100,
            CreditSourceV2::Opening,
            now(),
        )
        .unwrap()
        .materialize(1)
        .unwrap(),
        CreditTransactionDraftV2::try_new(
            USER,
            Kind::ManualDeduct,
            -7,
            CreditSourceV2::Adjustment(Uuid::from_u128(1)),
            now(),
        )
        .unwrap()
        .materialize(2)
        .unwrap(),
        CreditTransactionDraftV2::try_new(
            USER,
            Kind::CostDebit,
            -9,
            CreditSourceV2::Request(8),
            now(),
        )
        .unwrap()
        .materialize(3)
        .unwrap(),
    ];
    let requests = [
        RequestWalletPostingV2::try_new(USER, 8, Status::PartiallySettled, 9).unwrap(),
        RequestWalletPostingV2::try_new(USER, 9, Status::Unsettled, 0).unwrap(),
    ];
    let w = wallet(1, 0, 0, 91);
    let rebuilt = rebuild_wallet_v2(&w, &tx, &requests, now()).unwrap();
    assert_eq!(
        rebuilt.amounts(),
        WalletAmountsV2::try_new(84, 9, 2).unwrap()
    );
    assert_eq!(rebuilt.revision(), 92); // Not the three ledger rows.
    assert_eq!(
        rebuild_wallet_v2(&rebuilt, &tx, &requests, now() + 1).unwrap(),
        rebuilt
    );
    assert!(rebuild_wallet_v2(&wallet(0, 0, 0, i64::MAX), &tx, &requests, now()).is_err());
}

#[test]
fn rebuild_rejects_duplicates_foreign_owners_missing_facts_and_mismatched_postings() {
    let tx = CreditTransactionDraftV2::try_new(
        USER,
        Kind::CostDebit,
        -9,
        CreditSourceV2::Request(8),
        now(),
    )
    .unwrap()
    .materialize(1)
    .unwrap();
    let r = RequestWalletPostingV2::try_new(USER, 8, Status::Settled, 9).unwrap();
    let w = wallet(0, 0, 0, 0);
    assert!(rebuild_wallet_v2(&w, &[tx.clone(), tx.clone()], &[r], now()).is_err());
    assert!(
        rebuild_wallet_v2(
            &w,
            &[tx.clone(), tx.entry().materialize(2).unwrap()],
            &[r],
            now()
        )
        .is_err()
    );
    assert!(rebuild_wallet_v2(&w, &[tx.clone()], &[r, r], now()).is_err());
    assert!(rebuild_wallet_v2(&w, &[tx.clone()], &[], now()).is_err());
    assert!(rebuild_wallet_v2(&w, &[], &[r], now()).is_err());
    assert!(
        rebuild_wallet_v2(
            &w,
            &[tx.clone()],
            &[RequestWalletPostingV2::try_new(USER, 8, Status::Settled, 8).unwrap()],
            now()
        )
        .is_err()
    );
    assert!(
        rebuild_wallet_v2(
            &w,
            &[tx],
            &[RequestWalletPostingV2::try_new(USER + 1, 8, Status::Settled, 9).unwrap()],
            now()
        )
        .is_err()
    );
}

#[test]
fn rebuild_wide_sums_do_not_depend_on_row_order_and_reject_final_overflow() {
    let entries = [
        CreditTransactionDraftV2::try_new(
            USER,
            Kind::OpeningGrant,
            i64::MAX,
            CreditSourceV2::Opening,
            now(),
        )
        .unwrap()
        .materialize(1)
        .unwrap(),
        CreditTransactionDraftV2::try_new(
            USER,
            Kind::OpeningGrant,
            1,
            CreditSourceV2::Opening,
            now(),
        )
        .unwrap()
        .materialize(2)
        .unwrap(),
        CreditTransactionDraftV2::try_new(
            USER,
            Kind::ManualDeduct,
            -1,
            CreditSourceV2::Adjustment(Uuid::nil()),
            now(),
        )
        .unwrap()
        .materialize(3)
        .unwrap(),
    ];
    assert_eq!(
        rebuild_wallet_v2(&wallet(0, 0, 0, 0), &entries, &[], now())
            .unwrap()
            .amounts()
            .available(),
        i64::MAX
    );
    assert!(rebuild_wallet_v2(&wallet(0, 0, 0, 0), &entries[..2], &[], now()).is_err());
    let costs = [
        CreditTransactionDraftV2::try_new(
            USER,
            Kind::CostDebit,
            -i64::MAX,
            CreditSourceV2::Request(1),
            now(),
        )
        .unwrap()
        .materialize(1)
        .unwrap(),
        CreditTransactionDraftV2::try_new(
            USER,
            Kind::CostDebit,
            -1,
            CreditSourceV2::Request(2),
            now(),
        )
        .unwrap()
        .materialize(2)
        .unwrap(),
    ];
    let requests = [
        RequestWalletPostingV2::try_new(USER, 1, Status::Settled, i64::MAX).unwrap(),
        RequestWalletPostingV2::try_new(USER, 2, Status::Settled, 1).unwrap(),
    ];
    assert!(rebuild_wallet_v2(&wallet(0, 0, 0, 0), &costs, &requests, now()).is_err());
}

#[test]
fn wallet_owner_currency_clock_and_receipt_integrity_are_kept_at_the_domain_boundary() {
    let amounts = WalletAmountsV2::try_new(0, 0, 0).unwrap();
    for currency in [AccountCurrency::Usd, AccountCurrency::Cny] {
        let w = CreditWalletV2::try_new(USER, currency, amounts, 0, now()).unwrap();
        let result = w.adjust_new(input(Op::Add, 1, "r"), now() + 1).unwrap();
        assert_eq!(result.wallet.currency(), currency);
        assert_eq!(result.wallet.user_id(), USER);
        let foreign =
            CreditAdjustmentInputV2::from_micros(Uuid::nil(), USER + 1, Op::Add, 1, "r").unwrap();
        assert!(w.adjust_new(foreign, now() + 1).is_err());
        assert!(
            w.settle_request(
                RequestWalletPostingV2::try_new(USER + 1, 1, Status::Settled, 1).unwrap(),
                now() + 1
            )
            .is_err()
        );
        assert!(w.adjust_new(input(Op::Add, 1, "r"), now() - 1).is_err());
    }
    assert!(CreditAdjustmentReceiptV2::try_new(input(Op::SetTo, 1, "r"), 0, 0, now()).is_err());
    assert!(CreditAdjustmentReceiptV2::try_new(input(Op::Add, 1, "r"), 1, -1, now()).is_err());
    assert!(CreditWalletV2::try_new(USER, AccountCurrency::Cny, amounts, 0, i64::MAX).is_err());
}
