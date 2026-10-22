use super::*;

#[test]
fn first_creation_matrix_executes_both_modes_only_when_user_and_plan_enabled() {
    for mode in [Mode::FixedGrant, Mode::TopUpTo] {
        for user_enabled in [false, true] {
            for enabled in [false, true] {
                let v = version(
                    1,
                    rules(mode, 10, None, Interval::Daily, chrono_tz::UTC),
                    now(),
                );
                let p = CreditPlanStateV2::create(v, enabled, user_enabled, now()).unwrap();
                assert_eq!(p.plan.enabled(), enabled);
                assert_eq!(p.plan.revision(), 0);
                assert_eq!(p.execution.is_some(), enabled && user_enabled);
                assert_eq!(
                    p.plan.next_scheduled_at().is_some(),
                    enabled && user_enabled
                );
                if let Some(e) = p.execution {
                    assert_eq!(e.reason(), CreditCycleReasonV2::PlanEnabled);
                    assert_eq!(e.key().to_string(), "DAILY:2026-10-20");
                    let post = e.post(&wallet(0, 0, 0, 0), Some(1)).unwrap();
                    assert_eq!(post.wallet.amounts().available(), 10); // No fractional-day proration.
                    assert_eq!(post.transaction.unwrap().amount_picos(), 10);
                } else {
                    assert!(p.plan.last_processed_cycle_key().is_none());
                }
            }
        }
    }
}

#[test]
fn amount_cap_and_mode_edits_keep_schedule_and_key_then_due_execution_uses_new_current() {
    let old = fixed();
    let due = now() - 3_600_000;
    for terms in [
        CreditTermsV2::try_new(Mode::FixedGrant, 40, None).unwrap(),
        CreditTermsV2::try_new(Mode::FixedGrant, 40, Some(5)).unwrap(),
        CreditTermsV2::try_new(Mode::TopUpTo, 21, None).unwrap(),
    ] {
        let p = state(&old, true, Some("DAILY:2026-10-19"), Some(due), 7);
        let target = version(
            2,
            CreditPlanRulesV2::new(terms, Interval::Daily, chrono_tz::UTC),
            now() + 1,
        );
        let edit = p
            .edit_rules(&old, target.clone(), 7, true, now() + 1)
            .unwrap();
        assert!(edit.execution.is_none());
        assert_eq!(edit.plan.revision(), 8);
        assert_eq!(edit.plan.next_scheduled_at(), Some(due));
        assert_eq!(
            edit.plan.last_processed_cycle_key(),
            p.last_processed_cycle_key()
        );
        assert_eq!(edit.plan.current_version_id(), 2);
        assert!(edit.plan.enabled());
        let run = edit.plan.run_due(&target, true, now() + 2).unwrap();
        assert!(edit.plan.run_due(&old, true, now() + 2).is_err());
        let exec = run.execution.unwrap();
        assert_eq!(exec.version().id(), 2);
        let posted = exec.post(&wallet(0, 0, 0, 0), Some(3)).unwrap();
        assert_eq!(
            posted.transaction.unwrap().amount_picos(),
            terms.apply(0).unwrap().0
        );
        assert_eq!(run.plan.revision(), 8);
    }
}

#[test]
fn unchanged_rules_and_toggle_reuse_current_version_and_keep_noop_metadata() {
    let v = fixed();
    let p = state(&v, true, Some("DAILY:2026-10-20"), Some(now() + 1_000), 5);
    let candidate = version(999, v.rules().clone(), now() + 1);
    let no = p.edit_rules(&v, candidate, 5, true, now() + 1).unwrap();
    assert_eq!(no.plan, p);
    assert!(no.new_version.is_none());
    assert!(no.execution.is_none());
    let no = p.set_enabled(&v, 5, true, true, now() + 1).unwrap();
    assert_eq!(no.plan, p);
    let off = p.set_enabled(&v, 5, false, true, now() + 1).unwrap();
    assert!(off.new_version.is_none());
    assert!(off.execution.is_none());
    assert_eq!(off.plan.current_version_id(), 1);
    assert_eq!(off.plan.revision(), 6);
    assert_eq!(off.plan.next_scheduled_at(), None);
    assert_eq!(
        off.plan.last_processed_cycle_key(),
        p.last_processed_cycle_key()
    );
    let on = off.plan.set_enabled(&v, 6, true, true, now() + 2).unwrap();
    assert!(on.execution.is_none());
    assert_eq!(on.plan.revision(), 7);
    assert_eq!(
        on.plan.next_scheduled_at(),
        Some(at("2026-10-21T00:00:00Z"))
    );
}

#[test]
fn restoring_user_processes_only_unprocessed_current_period_without_changing_plan_cas() {
    let v = fixed();
    let p = state(&v, true, Some("DAILY:2026-10-19"), Some(now() + 1_000), 9);
    let disabled = p.user_state_changed(&v, false, now() + 1).unwrap();
    assert!(disabled.plan.enabled());
    assert_eq!(disabled.plan.revision(), 9);
    assert_eq!(disabled.plan.next_scheduled_at(), None);
    assert_eq!(
        disabled.plan.last_processed_cycle_key(),
        p.last_processed_cycle_key()
    );
    let restored = disabled
        .plan
        .user_state_changed(&v, true, now() + 2)
        .unwrap();
    assert_eq!(
        restored.execution.as_ref().unwrap().reason(),
        CreditCycleReasonV2::UserEnabled
    );
    assert_eq!(restored.plan.revision(), 9);
    let repeat = restored
        .plan
        .user_state_changed(&v, true, now() + 3)
        .unwrap();
    assert!(repeat.execution.is_none());
    assert_eq!(repeat.plan, restored.plan);
    let off = state(&v, false, None, None, 9)
        .user_state_changed(&v, true, now() + 1)
        .unwrap();
    assert!(off.execution.is_none());
    assert_eq!(off.plan.next_scheduled_at(), None);
}

#[test]
fn restoring_plan_while_user_disabled_preserves_intent_without_a_grant_or_schedule() {
    let v = fixed();
    let p = state(&v, false, Some("DAILY:2026-10-19"), None, 2);
    let enabled = p.set_enabled(&v, 2, true, false, now() + 1).unwrap();
    assert!(enabled.plan.enabled());
    assert_eq!(enabled.plan.next_scheduled_at(), None);
    assert!(enabled.execution.is_none());
    let restored = enabled
        .plan
        .user_state_changed(&v, true, now() + 2)
        .unwrap();
    assert!(restored.execution.is_some());
    assert_eq!(restored.plan.revision(), 3);
}

#[test]
fn startup_delays_execute_only_current_cycle_in_both_modes_and_leave_future_jobs_untouched() {
    for mode in [Mode::FixedGrant, Mode::TopUpTo] {
        let v = version(
            1,
            rules(mode, 10, None, Interval::Daily, chrono_tz::UTC),
            now(),
        );
        let p = state(
            &v,
            true,
            Some("DAILY:2026-09-01"),
            Some(at("2026-09-02T00:00:00Z")),
            12,
        );
        let run = p.run_due(&v, true, now() + 1).unwrap();
        let e = run.execution.unwrap();
        assert_eq!(e.key().to_string(), "DAILY:2026-10-20");
        assert_eq!(e.reason(), CreditCycleReasonV2::Scheduled);
        assert_eq!(
            e.post(&wallet(0, 0, 0, 0), Some(1))
                .unwrap()
                .transaction
                .unwrap()
                .amount_picos(),
            10
        );
        assert_eq!(run.plan.revision(), 12);
        assert_eq!(
            run.plan.next_scheduled_at(),
            Some(at("2026-10-21T00:00:00Z"))
        );
        let future = state(&v, true, Some("DAILY:2026-10-19"), Some(now() + 1_000), 12);
        assert_eq!(future.run_due(&v, true, now() + 1).unwrap().plan, future);
        let no_due = state(&v, true, None, None, 12)
            .run_due(&v, true, now() + 1)
            .unwrap();
        assert!(no_due.execution.is_none());
    }
}

#[test]
fn already_processed_including_future_key_skips_without_reverting_key_or_config_revision() {
    let v = fixed();
    for key in ["DAILY:2026-10-20", "DAILY:2026-10-21"] {
        let p = state(&v, true, Some(key), Some(now() - 1), 3);
        let run = p.run_due(&v, true, now() + 1).unwrap();
        assert!(run.execution.is_none());
        assert_eq!(run.plan.revision(), 3);
        assert_eq!(
            run.plan.last_processed_cycle_key().unwrap().to_string(),
            key
        );
        assert_eq!(
            run.plan.next_scheduled_at(),
            Some(at("2026-10-21T00:00:00Z"))
        );
    }
}

#[test]
fn zero_grant_marks_processed_but_creates_no_cycle_ledger_or_wallet_change_and_no_later_topup() {
    for mode in [Mode::FixedGrant, Mode::TopUpTo] {
        let cap = (mode == Mode::FixedGrant).then_some(10);
        let v = version(
            1,
            rules(mode, 10, cap, Interval::Daily, chrono_tz::UTC),
            now(),
        );
        let p = CreditPlanStateV2::create(v.clone(), true, true, now()).unwrap();
        let w = wallet(12, 5, 1, i64::MAX);
        let result = p.execution.unwrap().post(&w, None).unwrap();
        assert_eq!(result.wallet, w);
        assert!(result.cycle.is_none());
        assert!(result.transaction.is_none());
        assert_eq!(
            p.plan.last_processed_cycle_key().unwrap().to_string(),
            "DAILY:2026-10-20"
        );
        let disabled = p.plan.set_enabled(&v, 0, false, true, now() + 1).unwrap();
        let enabled = disabled
            .plan
            .set_enabled(&v, 1, true, true, now() + 2)
            .unwrap();
        assert!(enabled.execution.is_none()); // A lower wallet later in this period cannot top up again.
        let tomorrow = at("2026-10-21T03:00:00Z");
        let next = enabled.plan.run_due(&v, true, tomorrow).unwrap();
        let posted = next
            .execution
            .unwrap()
            .post(&wallet(-2, 5, 1, 4), Some(7))
            .unwrap();
        assert!(posted.transaction.unwrap().amount_picos() > 0);
    }
}

#[test]
fn interval_changes_mark_new_current_period_skipped_and_schedule_next_boundary_only() {
    let old = fixed();
    for enabled in [false, true] {
        for user_enabled in [false, true] {
            let p = state(
                &old,
                enabled,
                Some("DAILY:2026-10-20"),
                if enabled && user_enabled {
                    Some(now() + 1_000)
                } else {
                    None
                },
                4,
            );
            let target = version(
                2,
                rules(Mode::FixedGrant, 11, None, Interval::Weekly, chrono_tz::UTC),
                now() + 1,
            );
            let edit = p
                .edit_rules(&old, target.clone(), 4, user_enabled, now() + 1)
                .unwrap();
            assert_eq!(
                edit.plan.last_processed_cycle_key().unwrap().to_string(),
                "WEEKLY:2026-10-19"
            );
            assert_eq!(edit.plan.enabled(), enabled);
            assert_eq!(edit.plan.revision(), 5);
            assert_eq!(
                edit.plan.next_scheduled_at().is_some(),
                enabled && user_enabled
            );
            assert!(edit.execution.is_none());
            if enabled && user_enabled {
                assert_eq!(
                    edit.plan.next_scheduled_at(),
                    Some(at("2026-10-26T00:00:00Z"))
                );
                assert!(
                    edit.plan
                        .run_due(&target, true, now() + 2)
                        .unwrap()
                        .execution
                        .is_none()
                );
            }
        }
    }
}

#[test]
fn timezone_forward_backward_sync_covers_disabled_plans_and_never_grants_or_regresses_key() {
    let instant = at("2026-10-20T12:30:00Z");
    for (from, to, old_key, expected) in [
        (
            chrono_tz::Pacific::Honolulu,
            chrono_tz::Pacific::Kiritimati,
            "DAILY:2026-10-20",
            "DAILY:2026-10-21",
        ),
        (
            chrono_tz::Pacific::Kiritimati,
            chrono_tz::Pacific::Honolulu,
            "DAILY:2026-10-21",
            "DAILY:2026-10-21",
        ),
    ] {
        for enabled in [false, true] {
            for user_enabled in [false, true] {
                let old = version(
                    1,
                    rules(Mode::FixedGrant, 10, None, Interval::Daily, from),
                    now(),
                );
                let p = state(
                    &old,
                    enabled,
                    Some(old_key),
                    if enabled && user_enabled {
                        Some(now() + 1_000)
                    } else {
                        None
                    },
                    7,
                );
                let sync = p.sync_timezone(&old, 2, to, user_enabled, instant).unwrap();
                assert!(sync.execution.is_none());
                assert_eq!(sync.plan.revision(), 8);
                assert_eq!(sync.plan.enabled(), enabled);
                assert_eq!(
                    sync.plan.last_processed_cycle_key().unwrap().to_string(),
                    expected
                );
                assert_eq!(
                    sync.plan.next_scheduled_at().is_some(),
                    enabled && user_enabled
                );
                let v = sync.new_version.unwrap();
                assert_eq!(v.rules().timezone(), to);
                assert_eq!(v.rules().terms(), old.rules().terms());
                let again = sync
                    .plan
                    .sync_timezone(&v, 3, to, user_enabled, instant + 1)
                    .unwrap();
                assert_eq!(again.plan, sync.plan);
                assert!(again.new_version.is_none());
                if enabled && user_enabled {
                    assert!(
                        sync.plan
                            .run_due(&v, true, instant + 1)
                            .unwrap()
                            .execution
                            .is_none()
                    );
                }
            }
        }
    }
}

#[test]
fn later_cycle_after_timezone_rollback_executes_only_after_the_preserved_key_is_passed() {
    let old = version(
        1,
        rules(
            Mode::FixedGrant,
            10,
            None,
            Interval::Daily,
            chrono_tz::Pacific::Kiritimati,
        ),
        now(),
    );
    let p = state(&old, true, Some("DAILY:2026-10-21"), Some(now() + 1_000), 4);
    let sync = p
        .sync_timezone(&old, 2, chrono_tz::Pacific::Honolulu, true, now() + 1)
        .unwrap();
    let v = sync.new_version.unwrap();
    let today = sync
        .plan
        .run_due(&v, true, at("2026-10-21T11:00:00Z"))
        .unwrap();
    assert!(today.execution.is_none());
    assert_eq!(
        today.plan.last_processed_cycle_key().unwrap().to_string(),
        "DAILY:2026-10-21"
    );
    let later = today
        .plan
        .run_due(&v, true, at("2026-10-22T11:00:00Z"))
        .unwrap();
    assert_eq!(
        later.execution.unwrap().key().to_string(),
        "DAILY:2026-10-22"
    );
}

#[test]
fn grants_have_one_historical_cycle_and_exact_source_ledger_with_no_saved_amount_copy() {
    let v = fixed();
    let created = CreditPlanStateV2::create(v.clone(), true, true, now()).unwrap();
    let posted = created
        .execution
        .unwrap()
        .post(&wallet(-4, 7, 2, 3), Some(71))
        .unwrap();
    assert_eq!(
        posted.wallet.amounts(),
        WalletAmountsV2::try_new(6, 7, 2).unwrap()
    );
    assert_eq!(posted.wallet.revision(), 4);
    let c = posted.cycle.unwrap();
    let t = posted.transaction.unwrap().materialize(81).unwrap();
    assert_eq!(c.user_id(), USER);
    assert_eq!(c.plan_version_id(), 1);
    assert_eq!(c.balance_before_picos(), -4);
    assert_eq!(c.executed_at(), now());
    assert_eq!(c.execution_reason().as_str(), "PLAN_ENABLED");
    assert_eq!(c.posted_amount(&v, &t), Ok(10));
    let foreign = CreditTransactionDraftV2::try_new(
        USER + 1,
        Kind::PeriodicGrant,
        10,
        CreditSourceV2::Cycle(71),
        now(),
    )
    .unwrap()
    .materialize(82)
    .unwrap();
    assert!(c.posted_amount(&v, &foreign).is_err());
    let wrong = CreditTransactionDraftV2::try_new(
        USER,
        Kind::PeriodicGrant,
        11,
        CreditSourceV2::Cycle(71),
        now(),
    )
    .unwrap()
    .materialize(83)
    .unwrap();
    assert!(c.posted_amount(&v, &wrong).is_err());
    let later = version(
        2,
        rules(Mode::FixedGrant, 99, None, Interval::Daily, chrono_tz::UTC),
        now() + 1,
    );
    assert!(c.posted_amount(&later, &t).is_err());
    assert_eq!(c.posted_amount(&v, &t), Ok(10));
}

#[test]
fn failed_posting_leaves_the_original_plan_and_wallet_available_for_retry() {
    let v = fixed();
    let p = state(&v, true, None, Some(now() - 1), 4);
    let run = p.run_due(&v, true, now() + 1).unwrap();
    let w = wallet(i64::MAX, 0, 0, 1);
    assert!(run.execution.as_ref().unwrap().post(&w, Some(1)).is_err());
    assert!(p.last_processed_cycle_key().is_none());
    assert_eq!(p.next_scheduled_at(), Some(now() - 1));
    assert_eq!(p.revision(), 4);
    assert_eq!(w.amounts().available(), i64::MAX);
    let retry = p.run_due(&v, true, now() + 1).unwrap();
    assert_eq!(run, retry);
}

#[test]
fn disabled_recheck_cancels_schedule_without_consuming_configuration_revision() {
    let v = fixed();
    let p = state(&v, true, None, Some(now() - 1), 8);
    let r = p.run_due(&v, false, now() + 1).unwrap();
    assert!(r.plan.enabled());
    assert_eq!(r.plan.next_scheduled_at(), None);
    assert!(r.execution.is_none());
    assert_eq!(r.plan.revision(), 8);
}

#[test]
fn plan_cas_overflow_identity_clock_and_version_ownership_fail_closed() {
    let v = fixed();
    let p = state(&v, true, None, Some(now() + 1_000), i64::MAX);
    assert!(p.set_enabled(&v, i64::MAX, false, true, now() + 1).is_err());
    let target = version(
        2,
        rules(Mode::FixedGrant, 11, None, Interval::Daily, chrono_tz::UTC),
        now() + 1,
    );
    assert!(p.edit_rules(&v, target, i64::MAX, true, now() + 1).is_err());
    assert!(
        p.sync_timezone(&v, 2, chrono_tz::Asia::Shanghai, true, now() + 1)
            .is_err()
    );
    assert_eq!(
        p.set_enabled(&v, 0, true, true, now() + 1),
        Err(CreditErrorV2::Conflict)
    );
    assert_eq!(
        p.set_enabled(&v, i64::MAX, true, true, now() + 1)
            .unwrap()
            .plan,
        p
    );
    let wrong = CreditPlanVersionV2::try_new(1, USER + 1, v.rules().clone(), now()).unwrap();
    assert!(p.run_due(&wrong, true, now() + 1).is_err());
    assert!(p.run_due(&v, true, now() - 1).is_err());
    let mismatch = state(&v, true, Some("WEEKLY:2026-10-19"), Some(now() + 1_000), 1);
    assert!(mismatch.run_due(&v, true, now() + 1).is_err());
    let bad_id = version(
        1,
        rules(Mode::FixedGrant, 11, None, Interval::Daily, chrono_tz::UTC),
        now() + 1,
    );
    assert!(
        state(&v, true, None, Some(now() + 1_000), 1)
            .edit_rules(&v, bad_id, 1, true, now() + 1)
            .is_err()
    );
}

#[test]
fn all_six_interval_switches_skip_current_even_when_user_or_plan_is_disabled() {
    let intervals = [Interval::Daily, Interval::Weekly, Interval::Monthly];
    for from in intervals {
        for to in intervals {
            if from == to {
                continue;
            }
            let old = version(
                1,
                rules(Mode::TopUpTo, 10, None, from, chrono_tz::UTC),
                now(),
            );
            let old_key = old.rules().window_at(now()).unwrap().key.to_string();
            let (expected, next) = match to {
                Interval::Daily => ("DAILY:2026-10-20", "2026-10-21T00:00:00Z"),
                Interval::Weekly => ("WEEKLY:2026-10-19", "2026-10-26T00:00:00Z"),
                Interval::Monthly => ("MONTHLY:2026-10-01", "2026-11-01T00:00:00Z"),
            };
            for enabled in [false, true] {
                for user_enabled in [false, true] {
                    let p = state(
                        &old,
                        enabled,
                        Some(&old_key),
                        (enabled && user_enabled).then_some(now() + 1_000),
                        4,
                    );
                    let target = version(
                        2,
                        rules(Mode::TopUpTo, 10, None, to, chrono_tz::UTC),
                        now() + 1,
                    );
                    let edit = p
                        .edit_rules(&old, target, 4, user_enabled, now() + 1)
                        .unwrap();
                    assert_eq!(
                        edit.plan.last_processed_cycle_key().unwrap().to_string(),
                        expected
                    );
                    assert_eq!(
                        edit.plan.next_scheduled_at(),
                        (enabled && user_enabled).then_some(at(next))
                    );
                    assert!(edit.execution.is_none());
                }
            }
        }
    }
}

#[test]
fn weekly_monthly_timezone_sync_preserves_forward_keys_for_both_modes_and_all_enable_states() {
    for (interval, instant, old_key, forward_key) in [
        (
            Interval::Weekly,
            "2026-10-25T12:30:00Z",
            "WEEKLY:2026-10-19",
            "WEEKLY:2026-10-26",
        ),
        (
            Interval::Monthly,
            "2026-10-31T12:30:00Z",
            "MONTHLY:2026-10-01",
            "MONTHLY:2026-11-01",
        ),
    ] {
        let instant = at(instant);
        for mode in [Mode::FixedGrant, Mode::TopUpTo] {
            for enabled in [false, true] {
                for user_enabled in [false, true] {
                    let old = version(
                        1,
                        rules(mode, 10, None, interval, chrono_tz::Pacific::Honolulu),
                        now(),
                    );
                    let p = state(
                        &old,
                        enabled,
                        Some(old_key),
                        (enabled && user_enabled).then_some(instant + 1_000),
                        4,
                    );
                    let forward = p
                        .sync_timezone(
                            &old,
                            2,
                            chrono_tz::Pacific::Kiritimati,
                            user_enabled,
                            instant,
                        )
                        .unwrap();
                    assert_eq!(
                        forward.plan.last_processed_cycle_key().unwrap().to_string(),
                        forward_key
                    );
                    assert!(forward.execution.is_none());
                    let new = forward.new_version.unwrap();
                    let back = forward
                        .plan
                        .sync_timezone(
                            &new,
                            3,
                            chrono_tz::Pacific::Honolulu,
                            user_enabled,
                            instant + 1,
                        )
                        .unwrap();
                    assert_eq!(
                        back.plan.last_processed_cycle_key().unwrap().to_string(),
                        forward_key
                    );
                    assert!(back.execution.is_none());
                    assert_eq!(
                        back.plan.next_scheduled_at().is_some(),
                        enabled && user_enabled
                    );
                    assert_eq!(back.plan.enabled(), enabled);
                }
            }
        }
    }
}

#[test]
fn saving_mode_or_amount_on_disabled_states_keeps_enable_intent_key_and_schedule() {
    let old = fixed();
    for enabled in [false, true] {
        for user_enabled in [false, true] {
            let due = (enabled && user_enabled).then_some(now() - 1);
            let p = state(&old, enabled, Some("DAILY:2026-10-19"), due, 7);
            let target = version(
                2,
                rules(Mode::TopUpTo, 30, None, Interval::Daily, chrono_tz::UTC),
                now() + 1,
            );
            let edited = p
                .edit_rules(&old, target, 7, user_enabled, now() + 1)
                .unwrap();
            assert_eq!(edited.plan.enabled(), enabled);
            assert_eq!(edited.plan.next_scheduled_at(), due);
            assert_eq!(
                edited.plan.last_processed_cycle_key(),
                p.last_processed_cycle_key()
            );
            assert!(edited.execution.is_none());
            assert_eq!(edited.plan.current_version_id(), 2);
        }
    }
}
