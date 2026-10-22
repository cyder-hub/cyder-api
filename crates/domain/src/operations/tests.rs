use super::*;
use crate::{
    channel::ChannelApiId,
    enums::{ActualResponseMode, RequestOperation},
    user::{UserOperation, UserRole},
};

fn service_scope() -> EventScope {
    EventScope::Service {
        provider_id: 7,
        channel_api: ChannelApiId::ChatCompletions,
        operation: RequestOperation::Conversation,
        response_mode: ActualResponseMode::NonStreaming,
    }
}
fn rate_rule() -> RuleConfig {
    RuleConfig::default_for(RuleKind::UpstreamAvailability, service_scope()).unwrap()
}
fn evidence(now: i64) -> EventEvidence {
    EventEvidence {
        affected_count: 3,
        window_start_ms: 0,
        window_end_ms: now,
        sample_requests: vec![],
    }
}
fn active_event(permanent: bool) -> OperationsEvent {
    OperationsEvent::active(
        EventId::new(1).unwrap(),
        rate_rule().key(),
        evidence(0),
        permanent,
        0,
    )
    .unwrap()
}
fn fresh(verdict: RuleVerdict, hold: i64) -> RuleEvaluation {
    RuleEvaluation {
        observation: ObservationState::Fresh,
        verdict,
        trigger_hold_ms: hold,
        recovery_hold_ms: hold,
        permanent_gap: false,
    }
}
fn context() -> DispatchContext {
    DispatchContext {
        settings_revision: SettingsRevision::new(1).unwrap(),
        channel_enabled: true,
        event: Some((EventVersion::new(1).unwrap(), EventLifecycle::Active)),
        silenced: false,
    }
}
fn job() -> DeliveryJob {
    DeliveryJob::new(
        NotificationId::new(2).unwrap(),
        NotificationDedupKey {
            subject: NotificationSubject::Event {
                id: EventId::new(1).unwrap(),
                version: EventVersion::new(1).unwrap(),
            },
            phase: NotificationPhase::First,
            destination: NotificationDestination::Webhook {},
            settings_revision: SettingsRevision::new(1).unwrap(),
            sequence: NotificationSequence::new(1).unwrap(),
        },
        0,
    )
    .unwrap()
}

#[test]
fn identities_reject_invalid_wire_values_and_overflow() {
    assert!(serde_json::from_str::<EventId>("0").is_err());
    assert!(serde_json::from_str::<NotificationId>("-1").is_err());
    assert!(serde_json::from_str::<AttemptId>("0").is_err());
    assert!(serde_json::from_str::<SettingsRevision>("0").is_err());
    assert_eq!(SettingsRevision::new(1).unwrap().next().unwrap().get(), 2);
    assert_eq!(
        SettingsRevision::new(i64::MAX).unwrap().next(),
        Err(OperationsError::Overflow)
    );
    assert_eq!(
        EventVersion::new(i64::MAX).unwrap().next(),
        Err(OperationsError::Overflow)
    );
}

#[test]
fn settings_are_disabled_by_default_and_require_complete_single_channels() {
    let mut settings = NotificationSettings::default();
    settings.validate().unwrap();
    assert!(!settings.webhook.enabled);
    assert!(settings.smtp.is_none());
    settings.webhook.enabled = true;
    assert_eq!(
        settings.validate(),
        Err(OperationsError::IncompleteSettings)
    );
    settings.webhook.endpoint_configured = true;
    settings.webhook.signing_key_configured = true;
    settings.validate().unwrap();
    assert!(serde_json::from_str::<NotificationSettings>(r#"{"revision":1,"webhook":{"enabled":false,"endpoint_configured":false,"signing_key_configured":false},"smtp":null,"rules":[],"headers":{"Authorization":"secret"}}"#).is_err());
}

#[test]
fn mailbox_header_injection_duplicates_and_recipient_caps_are_rejected() {
    for value in [
        "",
        "a@b@c",
        "Display <a@example.com>",
        "a@example.com\r\nBcc:x@evil.invalid",
        "a,b@example.com",
        ".a@example.com",
        "a..b@example.com",
        "a@-example.com",
    ] {
        assert!(OperationsMailbox::parse(value).is_err(), "{value:?}");
    }
    let mut smtp = SmtpSettings {
        enabled: true,
        host: "relay.internal".into(),
        port: 465,
        security: SmtpSecurity::Smtps,
        username_configured: true,
        password_configured: true,
        sender: OperationsMailbox::parse("ops@example.com").unwrap(),
        recipients: (0..20)
            .map(|i| OperationsMailbox::parse(&format!("ops{i}@example.com")).unwrap())
            .collect(),
    };
    smtp.validate().unwrap();
    let mut settings = NotificationSettings::default();
    settings.webhook = WebhookSettings {
        enabled: true,
        endpoint_configured: true,
        signing_key_configured: true,
    };
    settings.smtp = Some(smtp.clone());
    let destinations = settings.destinations().unwrap();
    assert_eq!(destinations.len(), 21);
    assert_eq!(
        destinations
            .iter()
            .filter(|d| matches!(d, NotificationDestination::Smtp { .. }))
            .count(),
        20
    );
    smtp.recipients
        .push(OperationsMailbox::parse("extra@example.com").unwrap());
    assert_eq!(smtp.validate(), Err(OperationsError::InvalidDestination));
    smtp.recipients.pop();
    smtp.recipients[1] = OperationsMailbox::parse("ops0@EXAMPLE.COM").unwrap();
    assert_eq!(smtp.validate(), Err(OperationsError::InvalidDestination));
    assert!(serde_json::from_str::<SmtpSecurity>("\"PLAINTEXT\"").is_err());
}

#[test]
fn webhook_requires_https_and_redacts_secret_query_in_debug() {
    let value = WebhookEndpoint::parse("https://127.0.0.1:9443/hook?token=secret").unwrap();
    assert_eq!(format!("{value:?}"), "WebhookEndpoint([REDACTED])");
    for value in [
        "http://localhost/hook",
        "https://user:pass@example.com",
        "https://example.com/#fragment",
        "https://example.com/\nsecret",
        "https://example.com/hook extra",
    ] {
        assert!(WebhookEndpoint::parse(value).is_err(), "{value:?}");
    }
}

#[test]
fn rule_defaults_are_fixed_bounded_and_scoped() {
    let rate = rate_rule();
    assert_eq!(rate.repeat_interval_ms, 1_800_000);
    assert_eq!(
        rate.parameters,
        RuleParameters::Rate {
            window_ms: 300_000,
            min_samples: 10,
            trigger_bps: 2000,
            recovery_bps: 1000,
            hold_ms: 120_000
        }
    );
    let slow = RuleConfig::default_for(RuleKind::SlowResponse, service_scope()).unwrap();
    assert!(!slow.enabled);
    let mut enabled = slow;
    enabled.enabled = true;
    assert!(
        enabled.validate().is_err(),
        "enabling latency requires an explicit scoped threshold"
    );
    assert!(RuleConfig::default_for(RuleKind::CredentialAuthentication, service_scope()).is_err());
    assert!(
        RuleConfig::default_for(
            RuleKind::CredentialAuthentication,
            EventScope::Credential { credential_id: 0 }
        )
        .is_err()
    );
    let bad = RuleParameters::Rate {
        window_ms: 300_000,
        min_samples: 0,
        trigger_bps: 2000,
        recovery_bps: 2000,
        hold_ms: 120_000,
    };
    assert!(bad.validate(RuleKind::UpstreamAvailability).is_err());
    for params in [
        RuleParameters::Rate {
            window_ms: 300_000,
            min_samples: 10,
            trigger_bps: 2000,
            recovery_bps: 0,
            hold_ms: 0,
        },
        RuleParameters::Rate {
            window_ms: 86_400_001,
            min_samples: 10,
            trigger_bps: 2000,
            recovery_bps: 1000,
            hold_ms: 120_000,
        },
        RuleParameters::Rate {
            window_ms: 300_000,
            min_samples: 10,
            trigger_bps: 10001,
            recovery_bps: 1000,
            hold_ms: 120_000,
        },
        RuleParameters::Rate {
            window_ms: 300_000,
            min_samples: 10,
            trigger_bps: 2000,
            recovery_bps: 2000,
            hold_ms: 120_000,
        },
    ] {
        assert!(params.validate(RuleKind::UpstreamAvailability).is_err());
    }
    let mut settings = NotificationSettings::default();
    settings.rules = vec![rate.clone(), rate];
    assert_eq!(settings.validate(), Err(OperationsError::InvalidScope));
}

#[test]
fn rate_thresholds_use_exact_ratio_and_hysteresis_without_empty_sample_health() {
    let rule = rate_rule();
    assert_eq!(
        rule.evaluate(
            RuleObservation::Rate {
                samples: 9,
                failures: 9
            },
            0
        )
        .unwrap()
        .observation,
        ObservationState::NoSamples
    );
    assert_eq!(
        rule.evaluate(
            RuleObservation::Rate {
                samples: 10,
                failures: 2
            },
            0
        )
        .unwrap()
        .verdict,
        RuleVerdict::Fault
    );
    assert_eq!(
        rule.evaluate(
            RuleObservation::Rate {
                samples: 10,
                failures: 1
            },
            0
        )
        .unwrap()
        .verdict,
        RuleVerdict::Observe
    );
    assert_eq!(
        rule.evaluate(
            RuleObservation::Rate {
                samples: 10,
                failures: 0
            },
            0
        )
        .unwrap()
        .verdict,
        RuleVerdict::Healthy
    );
    assert_eq!(
        rule.evaluate(
            RuleObservation::Rate {
                samples: u64::MAX,
                failures: u64::MAX
            },
            0
        )
        .unwrap()
        .verdict,
        RuleVerdict::Fault
    );
    assert!(
        rule.evaluate(
            RuleObservation::Rate {
                samples: 10,
                failures: 11
            },
            0
        )
        .is_err()
    );
}

#[test]
fn p95_straddling_or_equal_bucket_edges_do_not_fabricate_trigger_or_recovery() {
    let mut rule = RuleConfig::default_for(RuleKind::SlowResponse, service_scope()).unwrap();
    rule.parameters = RuleParameters::Latency {
        window_ms: 300_000,
        min_samples: 20,
        p95_threshold_ms: Some(1000),
        hold_ms: 120_000,
    };
    for (lower, upper, expected) in [
        (900, Some(1100), RuleVerdict::Observe),
        (1000, Some(1100), RuleVerdict::Observe),
        (1001, Some(1200), RuleVerdict::Fault),
        (700, Some(800), RuleVerdict::Observe),
        (700, Some(799), RuleVerdict::Healthy),
        (700, None, RuleVerdict::Observe),
    ] {
        assert_eq!(
            rule.evaluate(
                RuleObservation::Latency {
                    samples: 20,
                    p95_lower_ms: lower,
                    p95_upper_ms: upper
                },
                0
            )
            .unwrap()
            .verdict,
            expected
        );
    }
    assert_eq!(
        rule.evaluate(
            RuleObservation::Latency {
                samples: 19,
                p95_lower_ms: 1001,
                p95_upper_ms: None
            },
            0
        )
        .unwrap()
        .observation,
        ObservationState::NoSamples
    );
}

#[test]
fn credential_recovery_requires_a_new_success_then_a_failure_free_window() {
    let rule = RuleConfig::default_for(
        RuleKind::CredentialAuthentication,
        EventScope::Credential { credential_id: 7 },
    )
    .unwrap();
    let observe = |failures, success, last, now| {
        rule.evaluate(
            RuleObservation::Authentication {
                failures,
                new_success_at_ms: success,
                last_failure_at_ms: last,
            },
            now,
        )
        .unwrap()
        .verdict
    };
    assert_eq!(observe(3, None, Some(0), 0), RuleVerdict::Fault);
    assert_eq!(observe(0, None, None, 600_000), RuleVerdict::Observe);
    assert_eq!(
        observe(0, Some(300_000), Some(100_000), 599_999),
        RuleVerdict::Observe
    );
    assert_eq!(
        observe(0, Some(300_000), Some(100_000), 600_000),
        RuleVerdict::Healthy
    );
    assert_eq!(
        observe(0, Some(300_000), Some(400_000), 700_000),
        RuleVerdict::Observe
    );
}

#[test]
fn continuous_holds_reset_for_missing_samples_delayed_rounds_and_restart() {
    let mut tracker = RuleTracker::default();
    for now in [0, 30_000, 60_000, 90_000] {
        assert_eq!(
            tracker
                .advance(fresh(RuleVerdict::Fault, 120_000), false, now)
                .unwrap(),
            RuleTransition::None
        );
    }
    assert_eq!(
        tracker
            .advance(fresh(RuleVerdict::Fault, 120_000), false, 120_000)
            .unwrap(),
        RuleTransition::Activate
    );
    tracker
        .advance(
            RuleEvaluation::unknown(ObservationState::NoSamples),
            false,
            150_000,
        )
        .unwrap();
    assert_eq!(
        tracker
            .advance(fresh(RuleVerdict::Fault, 120_000), false, 180_000)
            .unwrap(),
        RuleTransition::None
    );
    assert_eq!(
        tracker
            .advance(fresh(RuleVerdict::Fault, 120_000), false, 500_000)
            .unwrap(),
        RuleTransition::None
    );
    tracker.after_restart();
    assert_eq!(
        tracker
            .advance(fresh(RuleVerdict::Healthy, 120_000), true, 700_000)
            .unwrap(),
        RuleTransition::None
    );
}

#[test]
fn active_events_merge_and_unknown_observations_cannot_recover() {
    let mut event = active_event(false);
    event
        .observe(
            fresh(RuleVerdict::Fault, 120_000),
            Some(evidence(30_000)),
            30_000,
        )
        .unwrap();
    assert_eq!(event.id().get(), 1);
    assert_eq!(event.occurrences(), 2);
    assert_eq!(event.last_seen_ms(), 30_000);
    for (index, state) in [
        ObservationState::NoSamples,
        ObservationState::Unavailable,
        ObservationState::Building,
    ]
    .into_iter()
    .enumerate()
    {
        event
            .observe(
                RuleEvaluation::unknown(state),
                None,
                60_000 + index as i64 * 30_000,
            )
            .unwrap();
        assert_eq!(event.lifecycle(), EventLifecycle::Active);
        assert_eq!(event.observation(), state);
    }
    for now in [150_000, 180_000, 210_000, 240_000] {
        assert_eq!(
            event
                .observe(
                    fresh(RuleVerdict::Healthy, 120_000),
                    Some(evidence(now)),
                    now
                )
                .unwrap(),
            RuleTransition::None
        );
    }
    assert_eq!(
        event
            .observe(
                fresh(RuleVerdict::Healthy, 120_000),
                Some(evidence(270_000)),
                270_000
            )
            .unwrap(),
        RuleTransition::Recover
    );
    assert_eq!(event.lifecycle(), EventLifecycle::Recovered);
    assert_eq!(event.version().get(), 2);
    assert!(!event.retention_due(270_000 + EVENT_RETENTION_MS, true));
    assert!(event.retention_due(270_000 + EVENT_RETENTION_MS, false));
}

#[test]
fn permanent_gap_survives_restart_and_configuration_close_is_distinct() {
    let mut event = active_event(true);
    event.after_restart();
    for now in [0, 30_000, 60_000, 90_000, 120_000] {
        event
            .observe(
                fresh(RuleVerdict::Healthy, 120_000),
                Some(evidence(now)),
                now,
            )
            .unwrap();
    }
    assert_eq!(event.lifecycle(), EventLifecycle::Active);
    event.close_by_configuration(120_000).unwrap();
    assert_eq!(event.lifecycle(), EventLifecycle::ClosedByConfiguration);
    assert!(
        event
            .observe(
                fresh(RuleVerdict::Fault, 0),
                Some(evidence(150_000)),
                150_000
            )
            .is_err()
    );
    assert_eq!(event.console_path(), "/app/operations/events/1");
}

#[test]
fn silence_has_fixed_reasons_and_24_hour_limit_without_changing_lifecycle() {
    let mut event = active_event(false);
    assert!(
        event
            .silence(0, MAX_SILENCE_MS + 1, OperationsReason::Investigation)
            .is_err()
    );
    event
        .silence(0, MAX_SILENCE_MS, OperationsReason::PlannedMaintenance)
        .unwrap();
    assert!(event.is_silenced(MAX_SILENCE_MS - 1));
    assert!(!event.is_silenced(MAX_SILENCE_MS));
    assert_eq!(event.lifecycle(), EventLifecycle::Active);
    event
        .silence(
            30_000,
            MAX_SILENCE_MS + 30_000,
            OperationsReason::ReceiverRepair,
        )
        .unwrap();
    event.unsilence();
    assert!(!event.is_silenced(30_000));
    assert!(serde_json::from_str::<OperationsReason>("\"secret free text\"").is_err());
}

#[test]
fn costs_recover_only_from_completed_current_scan_of_empty_unresolved_set() {
    let rule = RuleConfig::default_for(
        RuleKind::CostCompleteness,
        EventScope::CostGap {
            category: CostGapKind::UnknownUsage,
        },
    )
    .unwrap();
    for (count, oldest, complete, expected) in [
        (1, Some(0), true, RuleVerdict::Fault),
        (1, Some(899_999), true, RuleVerdict::Observe),
        (0, None, true, RuleVerdict::Healthy),
        (0, None, false, RuleVerdict::Observe),
    ] {
        assert_eq!(
            rule.evaluate(
                RuleObservation::Cost {
                    unresolved_requests: count,
                    oldest_unresolved_ms: oldest,
                    current_scan_complete: complete
                },
                900_000
            )
            .unwrap()
            .verdict,
            expected
        );
    }
}

#[test]
fn backlog_and_owner_defaults_need_real_work_and_capacity() {
    let scope = EventScope::Owner {
        owner: OperationsOwner::RequestEvidencePersistence,
    };
    let owner = RuleConfig::default_for(RuleKind::OwnerFailure, scope).unwrap();
    let failed = owner
        .evaluate(
            RuleObservation::Owner {
                failed: true,
                degraded: false,
                permanent_gap: false,
                new_successful_work: false,
            },
            0,
        )
        .unwrap();
    assert_eq!(
        (failed.verdict, failed.trigger_hold_ms),
        (RuleVerdict::Fault, 0)
    );
    assert_eq!(
        owner
            .evaluate(
                RuleObservation::Owner {
                    failed: false,
                    degraded: false,
                    permanent_gap: false,
                    new_successful_work: false
                },
                0
            )
            .unwrap()
            .verdict,
        RuleVerdict::Observe
    );
    let queue = RuleConfig::default_for(RuleKind::PersistentBacklog, scope).unwrap();
    assert_eq!(
        queue
            .evaluate(
                RuleObservation::Backlog {
                    pending: 8,
                    capacity: Some(10),
                    oldest_pending_ms: Some(0)
                },
                0
            )
            .unwrap()
            .trigger_hold_ms,
        300_000
    );
    let aged = queue
        .evaluate(
            RuleObservation::Backlog {
                pending: 1,
                capacity: None,
                oldest_pending_ms: Some(0),
            },
            300_001,
        )
        .unwrap();
    assert_eq!(
        (aged.verdict, aged.trigger_hold_ms),
        (RuleVerdict::Fault, 0)
    );
    assert_eq!(
        queue
            .evaluate(
                RuleObservation::Backlog {
                    pending: 5,
                    capacity: Some(10),
                    oldest_pending_ms: Some(0)
                },
                0
            )
            .unwrap()
            .verdict,
        RuleVerdict::Observe
    );
}

#[test]
fn admission_counts_actual_destinations_and_avoids_recursive_delivery_events() {
    assert_eq!(
        notification_admission(true, true, false, 9999, true),
        Ok(())
    );
    assert_eq!(
        notification_admission(true, true, false, 10000, true),
        Err(SuppressionReason::Backpressure)
    );
    assert_eq!(
        notification_admission(true, true, true, 0, true),
        Err(SuppressionReason::Silenced)
    );
    assert_eq!(
        notification_admission(false, false, false, 0, true),
        Err(SuppressionReason::Unconfigured)
    );
    let key = EventKey {
        rule: RuleKind::OwnerFailure,
        scope: EventScope::Owner {
            owner: OperationsOwner::OpsNotificationDelivery,
        },
    };
    assert!(!key.permits_notification());
    assert_eq!(
        notification_admission(true, true, false, 0, key.permits_notification()),
        Err(SuppressionReason::RecursiveDeliveryFailure)
    );
}

#[test]
fn webhook_and_smtp_retry_classification_is_closed() {
    for (status, expected) in [
        (200, DeliveryOutcome::Accepted),
        (299, DeliveryOutcome::Accepted),
        (301, DeliveryOutcome::PermanentFailure),
        (400, DeliveryOutcome::PermanentFailure),
        (401, DeliveryOutcome::PermanentFailure),
        (403, DeliveryOutcome::PermanentFailure),
        (408, DeliveryOutcome::Retryable),
        (429, DeliveryOutcome::Retryable),
        (500, DeliveryOutcome::Retryable),
        (599, DeliveryOutcome::Retryable),
    ] {
        assert_eq!(DeliveryOutcome::webhook_status(status).unwrap(), expected);
    }
    for (status, expected) in [
        (250, DeliveryOutcome::Accepted),
        (421, DeliveryOutcome::Retryable),
        (450, DeliveryOutcome::Retryable),
        (550, DeliveryOutcome::PermanentFailure),
    ] {
        assert_eq!(DeliveryOutcome::smtp_status(status).unwrap(), expected);
    }
    assert!(DeliveryOutcome::webhook_status(600).is_err());
}

#[test]
fn five_attempts_keep_notification_and_message_ids_and_finish_finitely() {
    let mut job = job();
    let message = job.message_id();
    let id = job.id();
    let mut now = 0;
    for attempt in 1..=5 {
        let attempt_id = AttemptId::new(attempt).unwrap();
        assert_eq!(
            job.begin_attempt(context(), attempt_id, now).unwrap(),
            DispatchDecision::Started
        );
        assert_eq!(job.current_attempt(), Some(attempt_id));
        assert_eq!(job.attempt_deadline_ms(), Some(now + ATTEMPT_DEADLINE_MS));
        job.finish_attempt(attempt_id, DeliveryOutcome::Unknown, now, 0, None)
            .unwrap();
        assert_eq!(job.id(), id);
        assert_eq!(job.message_id(), message);
        assert_eq!(job.attempt_count(), attempt as u8);
        now = job.next_attempt_ms();
    }
    assert_eq!(job.state(), DeliveryState::Failed);
    assert_eq!(job.last_outcome(), Some(DeliveryOutcome::Unknown));
    assert!(job.attempt_retention_due(now + ATTEMPT_RETENTION_MS,));
    assert_eq!(
        job.begin_attempt(context(), AttemptId::new(6).unwrap(), now)
            .unwrap(),
        DispatchDecision::Terminal
    );
}

#[test]
fn retry_after_and_jitter_cannot_extend_lifetime_or_unbound_attempts() {
    let mut job = job();
    let id = AttemptId::new(1).unwrap();
    job.begin_attempt(context(), id, 0).unwrap();
    assert!(
        job.finish_attempt(id, DeliveryOutcome::Retryable, 0, 12_001, None)
            .is_err()
    );
    assert_eq!(job.state(), DeliveryState::Dispatching);
    job.finish_attempt(id, DeliveryOutcome::Retryable, 0, 0, Some(i64::MAX))
        .unwrap();
    assert_eq!(job.next_attempt_ms(), NOTIFICATION_LIFETIME_MS);
    assert_eq!(
        job.begin_attempt(
            context(),
            AttemptId::new(2).unwrap(),
            NOTIFICATION_LIFETIME_MS
        )
        .unwrap(),
        DispatchDecision::Terminal
    );
    assert_eq!(job.state(), DeliveryState::Expired);
}

#[test]
fn silence_configuration_and_recovery_are_checked_before_dispatch() {
    let mut paused = job();
    assert_eq!(
        paused
            .begin_attempt(
                DispatchContext {
                    silenced: true,
                    ..context()
                },
                AttemptId::new(1).unwrap(),
                0
            )
            .unwrap(),
        DispatchDecision::Paused
    );
    assert_eq!(paused.attempt_count(), 0);
    assert_eq!(
        paused
            .begin_attempt(
                DispatchContext {
                    settings_revision: SettingsRevision::new(2).unwrap(),
                    ..context()
                },
                AttemptId::new(1).unwrap(),
                1
            )
            .unwrap(),
        DispatchDecision::Terminal
    );
    assert_eq!(paused.state(), DeliveryState::Superseded);
    let mut recovered = job();
    recovered
        .begin_attempt(
            DispatchContext {
                event: Some((EventVersion::new(2).unwrap(), EventLifecycle::Recovered)),
                ..context()
            },
            AttemptId::new(1).unwrap(),
            0,
        )
        .unwrap();
    assert_eq!(recovered.state(), DeliveryState::Cancelled);
}

#[test]
fn admitted_inflight_io_preserves_result_and_restart_consumes_uncertain_attempt() {
    let mut inflight = job();
    let id = AttemptId::new(1).unwrap();
    inflight.begin_attempt(context(), id, 0).unwrap();
    assert!(
        inflight
            .begin_attempt(
                DispatchContext {
                    channel_enabled: false,
                    ..context()
                },
                AttemptId::new(2).unwrap(),
                1
            )
            .is_err()
    );
    inflight
        .finish_attempt(id, DeliveryOutcome::Accepted, 2, 0, None)
        .unwrap();
    assert_eq!(inflight.state(), DeliveryState::Accepted);
    let mut interrupted = job();
    interrupted.begin_attempt(context(), id, 0).unwrap();
    interrupted.reclaim_expired_lease(15_000).unwrap();
    assert_eq!(interrupted.attempt_count(), 1);
    assert_eq!(interrupted.state(), DeliveryState::RetryPending);
    assert!(
        interrupted
            .begin_attempt(context(), id, interrupted.next_attempt_ms())
            .is_err()
    );
}

#[test]
fn manager_event_permission_does_not_grant_settings_tests_or_arbitrary_destinations() {
    assert!(UserRole::Manager.allows(UserOperation::OperationsEventManage));
    assert!(!UserRole::Manager.allows(UserOperation::SystemGovernance));
    assert!(!UserRole::User.allows(UserOperation::OperationsEventManage));
    assert!(UserRole::Admin.allows(UserOperation::SystemGovernance));
    assert!(
        serde_json::from_str::<NotificationDestination>(
            r#"{"type":"WEBHOOK","url":"https://arbitrary.example"}"#
        )
        .is_err()
    );
}

#[test]
fn settings_cas_and_invalid_replacement_preserve_previous_configuration() {
    let mut current = NotificationSettings::default();
    let original = current.clone();
    let mut invalid = original.clone();
    invalid.webhook.enabled = true;
    assert_eq!(
        current.apply_update(original.revision, invalid),
        Err(OperationsError::IncompleteSettings)
    );
    assert_eq!(current, original);
    current
        .apply_update(original.revision, original.clone())
        .unwrap();
    assert_eq!(current.revision.get(), 2);
    let before_conflict = current.clone();
    assert_eq!(
        current.apply_update(original.revision, original),
        Err(OperationsError::RevisionConflict)
    );
    assert_eq!(current, before_conflict);
}

#[test]
fn terminal_configuration_close_rejects_backwards_time_after_fresh_healthy_observation() {
    let mut event = active_event(false);
    event
        .observe(
            fresh(RuleVerdict::Healthy, 120_000),
            Some(evidence(30_000)),
            30_000,
        )
        .unwrap();
    assert_eq!(
        event.close_by_configuration(29_999),
        Err(OperationsError::InvalidTime)
    );
    assert_eq!(event.lifecycle(), EventLifecycle::Active);
    event.close_by_configuration(30_000).unwrap();
}

#[test]
fn resend_command_never_accepts_destination_body_or_silence_override() {
    let valid = r#"{"event_id":1,"reason":"INVESTIGATION"}"#;
    assert!(serde_json::from_str::<EventResendCommand>(valid).is_ok());
    for extra in ["url", "recipient", "body", "ignore_silence"] {
        let value = format!(r#"{{"event_id":1,"reason":"INVESTIGATION","{extra}":"arbitrary"}}"#);
        assert!(serde_json::from_str::<EventResendCommand>(&value).is_err());
    }
    for kind in [
        crate::operation_audit::OperationKind::NotificationSettingsUpdate,
        crate::operation_audit::OperationKind::NotificationTest,
    ] {
        assert!(!UserRole::Manager.allows(kind.permission()));
        assert!(!UserRole::User.allows(kind.permission()));
    }
}

#[test]
fn repeat_sequence_distinguishes_reminders_without_changing_event_identity() {
    let mut first = job().key().clone();
    first.phase = NotificationPhase::Repeat;
    let mut second = first.clone();
    second.sequence = NotificationSequence::new(2).unwrap();
    first.validate().unwrap();
    second.validate().unwrap();
    assert_eq!(first.subject, second.subject);
    assert_ne!(first, second);
    second.phase = NotificationPhase::First;
    assert!(second.validate().is_err());
}

#[test]
fn missing_backlog_age_cannot_prove_recovery_for_a_nonempty_queue() {
    let rule = RuleConfig::default_for(
        RuleKind::PersistentBacklog,
        EventScope::Owner {
            owner: OperationsOwner::RequestEvidencePersistence,
        },
    )
    .unwrap();
    let evaluation = rule
        .evaluate(
            RuleObservation::Backlog {
                pending: 1,
                capacity: Some(100),
                oldest_pending_ms: None,
            },
            0,
        )
        .unwrap();
    assert_eq!(evaluation.verdict, RuleVerdict::Observe);
}

#[test]
fn persistence_round_trips_reject_invalid_event_and_delivery_state() {
    let event = active_event(false);
    let encoded = serde_json::to_value(&event).unwrap();
    assert_eq!(
        serde_json::from_value::<OperationsEvent>(encoded.clone()).unwrap(),
        event
    );
    for (field, value) in [
        ("occurrences", serde_json::json!(0)),
        ("lifecycle", serde_json::json!("RECOVERED")),
        ("last_seen_ms", serde_json::json!(-1)),
    ] {
        let mut malformed = encoded.clone();
        malformed[field] = value;
        assert!(serde_json::from_value::<OperationsEvent>(malformed).is_err());
    }
    let mut job = job();
    let id = AttemptId::new(1).unwrap();
    job.begin_attempt(context(), id, 0).unwrap();
    assert_eq!(
        serde_json::from_value::<DeliveryJob>(serde_json::to_value(&job).unwrap()).unwrap(),
        job
    );
    let mut malformed = serde_json::to_value(&job).unwrap();
    malformed["current_attempt"] = serde_json::json!(99);
    assert!(serde_json::from_value::<DeliveryJob>(malformed).is_err());
    let mut malformed = serde_json::to_value(super::tests::job()).unwrap();
    malformed["state"] = serde_json::json!("RETRY_PENDING");
    assert!(serde_json::from_value::<DeliveryJob>(malformed).is_err());
}

#[test]
fn restart_keeps_evidence_time_without_restoring_recovery_hold_credit() {
    let mut event = active_event(false);
    event
        .observe(
            fresh(RuleVerdict::Healthy, 120_000),
            Some(evidence(30_000)),
            30_000,
        )
        .unwrap();
    event.after_restart();
    let mut restored: OperationsEvent =
        serde_json::from_value(serde_json::to_value(&event).unwrap()).unwrap();
    assert_eq!(
        restored
            .observe(
                fresh(RuleVerdict::Healthy, 120_000),
                Some(evidence(60_000)),
                60_000
            )
            .unwrap(),
        RuleTransition::None
    );
    restored.close_by_configuration(60_000).unwrap();
    assert_eq!(
        serde_json::from_value::<OperationsEvent>(serde_json::to_value(&restored).unwrap())
            .unwrap(),
        restored
    );
}

#[test]
fn delivery_result_preserves_channel_status_and_closed_safe_details() {
    let webhook = NotificationDestination::Webhook {};
    let smtp = NotificationDestination::Smtp {
        recipient: OperationsMailbox::parse("ops@example.invalid").unwrap(),
    };
    let mut result = DeliveryResult {
        outcome: DeliveryOutcome::Retryable,
        code: DeliveryCode::HttpRetryable,
        http_status: Some(429),
        smtp_status: None,
        retry_after_ms: Some(NOTIFICATION_LIFETIME_MS),
    };
    result.validate(&webhook).unwrap();
    assert!(result.validate(&smtp).is_err());
    result.retry_after_ms = Some(NOTIFICATION_LIFETIME_MS + 1);
    assert!(result.validate(&webhook).is_err());
    result.retry_after_ms = Some(1);
    result.http_status = Some(503);
    assert!(result.validate(&webhook).is_err());
    result.retry_after_ms = None;
    result.outcome = DeliveryOutcome::Accepted;
    assert!(result.validate(&webhook).is_err());
    result.http_status = None;
    result.smtp_status = Some(250);
    result.code = DeliveryCode::Accepted;
    result.validate(&smtp).unwrap();
    assert!(serde_json::from_value::<DeliveryResult>(serde_json::json!({"outcome":"UNKNOWN","code":"REMOTE_PRIVATE_ERROR","http_status":null,"smtp_status":null,"retry_after_ms":null})).is_err());
    assert!(serde_json::from_value::<DeliveryResult>(serde_json::json!({"outcome":"UNKNOWN","code":"DEADLINE","http_status":null,"smtp_status":null,"retry_after_ms":null,"remote_body":"unsafe"})).is_err());
}

#[test]
fn retired_rule_keys_remain_decodable_but_cannot_be_added_or_reenabled() {
    let mut retired = vec![];
    for owner in [
        OperationsOwner::MetricsReconciliation,
        OperationsOwner::CostAnalysisReconciliation,
    ] {
        for kind in [RuleKind::OwnerFailure, RuleKind::PersistentBacklog] {
            retired.push(RuleConfig::default_for(kind, EventScope::Owner { owner }).unwrap());
        }
    }
    retired.push(
        RuleConfig::default_for(
            RuleKind::CostCompleteness,
            EventScope::CostGap {
                category: CostGapKind::PendingProjection,
            },
        )
        .unwrap(),
    );
    retired.push(
        RuleConfig::default_for(
            RuleKind::CostCompleteness,
            EventScope::CostGap {
                category: CostGapKind::MissingFx,
            },
        )
        .unwrap(),
    );
    assert_eq!(retired.len(), 6);
    let mut settings = NotificationSettings::default();
    settings.rules = retired.clone();
    settings.validate().unwrap();
    let decoded: NotificationSettings =
        serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
    assert_eq!(decoded, settings);
    assert!(preserves_retired_rules(&retired, &decoded.rules));
    assert!(preserves_retired_rules(&retired, &[]));
    for rule in retired {
        assert!(rule.key().is_retired());
        assert!(!rule.key().permits_notification());
        assert!(!preserves_retired_rules(&[], &[rule.clone()]));
        let mut disabled = rule.clone();
        disabled.enabled = false;
        assert!(!preserves_retired_rules(&[], &[disabled.clone()]));
        assert!(preserves_retired_rules(
            &[rule.clone()],
            &[disabled.clone()]
        ));
        assert!(!preserves_retired_rules(
            &[disabled.clone()],
            &[rule.clone()]
        ));
        assert!(preserves_retired_rules(&[disabled.clone()], &[disabled]));
    }
    for owner in [
        OperationsOwner::RequestEvidencePostCommit,
        OperationsOwner::FxRateRefresh,
        OperationsOwner::DatabaseRuntime,
    ] {
        for kind in [RuleKind::OwnerFailure, RuleKind::PersistentBacklog] {
            let rule = RuleConfig::default_for(kind, EventScope::Owner { owner }).unwrap();
            assert!(!rule.key().is_retired());
            assert!(rule.key().permits_notification());
            assert!(preserves_retired_rules(&[], &[rule]));
        }
    }
    for category in [
        CostGapKind::MissingPrice,
        CostGapKind::UnknownUsage,
        CostGapKind::PendingSettlement,
    ] {
        let rule =
            RuleConfig::default_for(RuleKind::CostCompleteness, EventScope::CostGap { category })
                .unwrap();
        assert!(!rule.key().is_retired());
        assert!(rule.key().permits_notification());
    }
}
