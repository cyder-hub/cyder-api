#![allow(dead_code)]
#[path = "../operations_statistics/mod.rs"]
mod previous;

use cyder_database::{TestDatabase, operations::*, runtime::DatabaseBackendKind};
use cyder_domain::{
    channel::ChannelApiId,
    enums::{ActualResponseMode, RequestOperation},
    operation_audit::*,
    operations::*,
    user::{UserIdentity, UserRole},
};
pub use previous::baseline::accounting::snapshot::rows;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub fn assert_source27(db: &TestDatabase) {
    let versions = rows(
        db,
        "SELECT version AS value FROM __diesel_schema_migrations ORDER BY version",
    );
    assert_eq!(versions.len(), 27);
    assert_eq!(versions.last().unwrap(), "20261012090000");
    let graph = previous::login::source_graph(db);
    assert_eq!(graph.len(), 85);
    assert_eq!(graph.values().map(|v| v.0.len()).sum::<usize>(), 766);
    assert_eq!(graph.values().map(|v| v.0.len()).max(), Some(28));
}

/// Digests only: authentication material and payloads never enter evidence.
pub fn source_fingerprints(db: &TestDatabase) -> BTreeMap<String, Value> {
    previous::login::source_graph(db)
        .into_iter()
        .map(|(table, contents)| {
            let digest = format!(
                "{:x}",
                Sha256::digest(serde_json::to_vec(&contents).unwrap())
            );
            (
                table,
                json!({"columns":contents.0,"rows":contents.1.len(),"sha256":digest}),
            )
        })
        .collect()
}

pub fn export_source_fingerprints(db: &TestDatabase) {
    if let Ok(destination) = std::env::var("CYDER_PHASE1_SOURCE_FINGERPRINTS") {
        let ids = [
            "users",
            "api_key",
            "api_key_credential",
            "user_group",
            "provider",
            "provider_credential",
            "model",
            "rate_card",
            "rate_card_version",
            "pricing_schedule",
            "pricing_schedule_version",
            "credit_account",
            "credit_replenishment_plan",
            "credit_replenishment_plan_version",
            "operation_audit",
            "operations_event",
            "operations_notification_outbox",
        ]
        .into_iter()
        .map(|t| {
            (
                t,
                rows(
                    db,
                    &format!("SELECT CAST(id AS TEXT) AS value FROM {t} ORDER BY id"),
                ),
            )
        })
        .collect::<BTreeMap<_, _>>();
        let report = json!({"source_version":"20261012090000","backend":format!("{:?}",db.backend()),"tables":source_fingerprints(db),"ids":ids,"million_scale":"SKIPPED_NOT_REQUIRED"});
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(destination);
        assert!(
            path.to_string_lossy()
                .contains("task/evidence/database-refactor-phase1/")
        );
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
    }
}

pub async fn seed_source27(db: &TestDatabase) {
    previous::install_21(db).await;
    db.upgrade_to_facts_only27_boundary_for_test().unwrap();
    let sql = r#"
BEGIN;
INSERT INTO user_group(id,name,default_action,is_enabled,revision,created_at,updated_at)
VALUES(9500,'phase1 synthetic group','DENY',TRUE,3,1000,2000);
INSERT INTO user_group_member(user_id,group_id,created_at)
SELECT id,9500,2000 FROM users WHERE role='admin';
INSERT INTO user_group_model_rule(id,group_id,effect,target_kind,model_id)
VALUES(9501,9500,'ALLOW','MODEL',10);
UPDATE user_model_access_policy SET default_group_id=9500,access_revision=7,updated_at=2000 WHERE id=1;
UPDATE user_key_policy SET max_keys_per_user=8,revision=4,updated_at=2000 WHERE id=1;
INSERT INTO user_auth_session(id,user_id,current_refresh_jti,refresh_generation,session_version,signing_key_id,credential_epoch,created_at,last_rotated_at,idle_expires_at,absolute_expires_at,revoked_at,revoked_reason)
SELECT 9502,id,'phase1-active-refresh',2,3,'synthetic-signing-key',credential_epoch,1700000000,1700000100,1900000000,1950000000,NULL,NULL FROM users WHERE role='admin';
INSERT INTO user_auth_session(id,user_id,current_refresh_jti,refresh_generation,session_version,signing_key_id,credential_epoch,created_at,last_rotated_at,idle_expires_at,absolute_expires_at,revoked_at,revoked_reason)
SELECT 9503,id,'phase1-revoked-refresh',1,2,'synthetic-signing-key',credential_epoch,1700000000,1700000100,1900000000,1950000000,1750000000,'operator-revoked' FROM users WHERE role='admin';
INSERT INTO user_totp(user_id,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,last_accepted_step,enabled_at,binding_version)
SELECT id,X'010203',X'000102030405060708090a0b0c0d0e0f1011121314151617',1,'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',123456,1600000000,'USER_V1' FROM users WHERE role='admin';
INSERT INTO user_totp_recovery_code(user_id,code_id,code_verifier,created_at)
SELECT id,'AB10','synthetic-recovery-verifier',1600000000 FROM users WHERE role='admin';
COMMIT;
"#;
    let sql = if db.backend() == DatabaseBackendKind::Postgres {
        sql.replace("X'", "'\\x")
    } else {
        sql.into()
    };
    db.execute_batch(sql).await.unwrap();
    seed_notifications(db).await;
}

pub async fn seed_conversion_timeline(db: &TestDatabase) {
    use cyder_domain::cost::pricing_schedule::*;
    let calendar = ValidatedPricingScheduleV1::try_new(PricingSchedulePayloadV1 {
        timezone: "America/New_York".into(),
        rules: vec![
            BaseRuleV1 {
                rule_key: "weekday".into(),
                name: "Weekday".into(),
                day_kind: BaseDayKindV1::MondayToFriday,
                intervals: vec![MinuteIntervalV1 {
                    start_minute: 0,
                    end_minute: 1440,
                }],
            },
            BaseRuleV1 {
                rule_key: "weekend".into(),
                name: "Weekend".into(),
                day_kind: BaseDayKindV1::SaturdayAndSunday,
                intervals: vec![MinuteIntervalV1 {
                    start_minute: 60,
                    end_minute: 120,
                }],
            },
            BaseRuleV1 {
                rule_key: "special".into(),
                name: "Specific date".into(),
                day_kind: BaseDayKindV1::EveryDay,
                intervals: vec![MinuteIntervalV1 {
                    start_minute: 600,
                    end_minute: 720,
                }],
            },
        ],
        include_dates: vec![
            IncludedDateV1 {
                date: "2026-10-14".into(),
                rule_key: "special".into(),
            },
            IncludedDateV1 {
                date: "2026-11-01".into(),
                rule_key: "weekend".into(),
            },
        ],
        exclude_dates: vec!["2026-10-15".into()],
    })
    .unwrap();
    cyder_database::pricing_schedule::historical::PricingScheduleRepository::insert_with_initial_version(
        &db.runtime(),
        PricingScheduleAggregateV1 {
            root: PricingScheduleRootV1 {
                id: 10000,
                name_key: "phase1-overrides".into(),
                name: "Synthetic overrides calendar".into(),
                description: Some("three rule kinds and date precedence".into()),
                current_version_id: Some(10001),
                revision: 0,
                created_at: 1,
                updated_at: 1,
                archived_at: None,
            },
            versions: vec![PricingScheduleVersionV1 {
                id: 10001,
                schedule_id: 10000,
                version_no: 1,
                effective_from: 1,
                created_at: 1,
                cancelled_at: None,
                cancellation_reason: None,
                schema_version: 1,
                canonical_payload: calendar.canonical().into(),
                payload_digest: calendar.digest(),
            }],
        },
        1,
    )
    .await
    .unwrap();
    use cyder_domain::{
        cost::rate_card::{
            CurrencyCode,
            v2::{
                PriceBandV2, PriceItemV2, PriceProfileV2, PriceSelectorV2, RateCardRootV2,
                UnitPriceV2,
            },
            v3::*,
        },
        model::BillingScene,
        usage::v2::{TOKEN_INPUT_TOTAL, TOKEN_OUTPUT_STANDARD},
    };
    let now = 1_800_000_000_000;
    let profile = |basis: Option<cyder_domain::usage::v2::UsageQuantityKey>| PriceProfileV2 {
        tier_basis: basis,
        base: PriceBandV2 {
            min_basis_quantity: 0,
            items: vec![PriceItemV2 {
                selector: PriceSelectorV2::Usage {
                    key: cyder_domain::usage::v2::TOKEN_INPUT_STANDARD,
                },
                unit_price: UnitPriceV2::Flat {
                    amount_picos: 9_007_199_254_740_993,
                    pricing_quantity: 1_000_000,
                },
                charge_trigger: None,
            }],
        },
        tiers: if basis.is_some() {
            vec![PriceBandV2 {
                min_basis_quantity: 100,
                items: vec![PriceItemV2 {
                    selector: PriceSelectorV2::Usage {
                        key: cyder_domain::usage::v2::TOKEN_INPUT_STANDARD,
                    },
                    unit_price: UnitPriceV2::Flat {
                        amount_picos: 80,
                        pricing_quantity: 1_000_000,
                    },
                    charge_trigger: None,
                }],
            }]
        } else {
            vec![]
        },
    };
    for (root_id, states) in [
        (
            9800,
            vec![
                (9801, None, 100, None),
                (9802, Some(TOKEN_OUTPUT_STANDARD), 200, None),
                (9803, Some(TOKEN_INPUT_TOTAL), 300, Some(20)),
                (9804, Some(TOKEN_INPUT_TOTAL), now + 1000, None),
            ],
        ),
        (9900, vec![(9901, None, now + 1000, None)]),
    ] {
        let versions = states
            .into_iter()
            .enumerate()
            .map(|(no, (id, basis, effective_from, cancelled_at))| {
                let p = ValidatedPricingPayloadV3::try_new(
                    BillingScene::Conversation,
                    PricingPayloadV3 {
                        standard: Some(profile(basis)),
                        scheduled: None,
                    },
                )
                .unwrap();
                RateCardVersionAny::V3(RateCardVersionV3 {
                    id,
                    rate_card_id: root_id,
                    version_no: no as i64 + 1,
                    effective_from,
                    pricing_schema_version: 3,
                    pricing_payload: p.canonical().into(),
                    payload_hash: p.digest(),
                    cancelled_at,
                    cancellation_reason: cancelled_at.map(|_| "synthetic cancelled version".into()),
                    created_at: 1,
                })
            })
            .collect::<Vec<_>>();
        cyder_database::catalog_v2::CatalogV2Repository::insert_rate_card_v3(
            &db.runtime(),
            RateCardAggregateMixed {
                current_version_id: versions.last().unwrap().id(),
                root: RateCardRootV2 {
                    id: root_id,
                    name_key: format!("phase1-timeline-{root_id}"),
                    name: format!("Synthetic timeline {root_id}"),
                    description: Some("retained root description".into()),
                    scene: BillingScene::Conversation,
                    currency_code: CurrencyCode::parse("USD").unwrap(),
                    archived_at: None,
                    revision: 3,
                    created_at: 1,
                    updated_at: 1,
                },
                versions,
            },
            now,
        )
        .await
        .unwrap();
    }
}

async fn seed_notifications(db: &TestDatabase) {
    let mut settings = OperationsRepository::settings(&db.runtime()).await.unwrap();
    settings.settings.webhook = WebhookSettings {
        enabled: true,
        endpoint_configured: true,
        signing_key_configured: true,
    };
    let envelope =
        cyder_database::StoredSecretEnvelope::new(vec![7; 32], vec![8; 24], 1, "a".repeat(64));
    settings.secrets.webhook_url = Some(envelope.clone());
    settings.secrets.webhook_signing_key = Some(envelope);
    let root = AuditedOperation::new(
        OperationId::new(9510).unwrap(),
        OperationActor::from_verified_identity(
            UserIdentity::try_new(1, "synthetic_admin").unwrap(),
            UserRole::Admin,
        )
        .unwrap(),
        OperationKind::NotificationSettingsUpdate,
        OperationTarget::NotificationSettings {},
        AuditSummary::NotificationSettings {
            webhook_enabled: true,
            email_enabled: false,
            secret_changed: true,
        },
        0,
        Some(2),
        OperationLinks::default(),
    )
    .unwrap();
    let settings = OperationsRepository::update_settings(
        &db.runtime(),
        settings.settings.revision,
        settings,
        cyder_database::operation_audit::DatabaseMutationAudit::new(root).unwrap(),
    )
    .await
    .unwrap();
    for (id, phase) in [
        (9520, NotificationPhase::First),
        (9521, NotificationPhase::First),
        (9522, NotificationPhase::First),
    ] {
        let event = OperationsEvent::active(
            EventId::new(id).unwrap(),
            EventKey {
                rule: RuleKind::UpstreamAvailability,
                scope: EventScope::Service {
                    provider_id: 1,
                    channel_api: ChannelApiId::ChatCompletions,
                    operation: RequestOperation::Conversation,
                    response_mode: ActualResponseMode::NonStreaming,
                },
            },
            EventEvidence {
                affected_count: 3,
                window_start_ms: 0,
                window_end_ms: 0,
                sample_requests: vec![],
            },
            false,
            0,
        )
        .unwrap();
        // Each event uses a different provider scope so all remain active.
        let mut key = event.key().clone();
        if let EventScope::Service {
            ref mut provider_id,
            ..
        } = key.scope
        {
            *provider_id = id;
        }
        let event =
            OperationsEvent::active(event.id(), key, event.evidence().clone(), false, 0).unwrap();
        let request = NotificationRequest {
            id: NotificationId::new(id + 100).unwrap(),
            key: NotificationDedupKey {
                subject: NotificationSubject::Event {
                    id: event.id(),
                    version: event.version(),
                },
                phase,
                destination: NotificationDestination::Webhook {},
                settings_revision: settings.settings.revision,
                sequence: NotificationSequence::new(1).unwrap(),
            },
        };
        OperationsRepository::apply_event(&db.runtime(), event, None, vec![request], None, 0)
            .await
            .unwrap();
    }
    let accepted = OperationsRepository::claim(&db.runtime(), AttemptId::new(9530).unwrap(), 0)
        .await
        .unwrap()
        .unwrap();
    OperationsRepository::finish(
        &db.runtime(),
        accepted.job.id(),
        accepted.attempt_id,
        DeliveryOutcome::Accepted,
        1,
        0,
        None,
    )
    .await
    .unwrap();
    OperationsRepository::claim(&db.runtime(), AttemptId::new(9531).unwrap(), 1)
        .await
        .unwrap()
        .unwrap();
}

pub fn assert_seed_coverage(db: &TestDatabase) {
    let graph = source_fingerprints(db);
    for name in [
        "users",
        "api_key",
        "api_key_credential",
        "user_group",
        "user_group_member",
        "user_group_model_rule",
        "user_auth_session",
        "user_totp",
        "user_totp_recovery_code",
        "provider",
        "provider_credential",
        "model",
        "rate_card",
        "rate_card_version",
        "pricing_schedule",
        "pricing_schedule_version",
        "request_record",
        "request_usage_fact",
        "cost_fact",
        "cost_usd_fact",
        "credit_transaction",
        "credit_replenishment_plan",
        "credit_replenishment_cycle",
        "operation_audit",
        "operation_audit_stage",
        "operations_event",
        "operations_event_stage",
        "operations_notification_admission",
        "operations_notification_outbox",
        "operations_notification_attempt",
        "fx_rate_fact",
        "fx_rate_observation",
    ] {
        assert!(
            graph[name]["rows"].as_u64().unwrap() > 0,
            "missing synthetic coverage: {name}"
        );
    }
    for query in [
        "SELECT CAST(COUNT(*) AS TEXT) AS value FROM api_key_credential WHERE revoked_at IS NOT NULL",
        "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_balance_projection WHERE available_amount_picos<>0",
        "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_replenishment_plan WHERE enabled",
        "SELECT CAST(COUNT(*) AS TEXT) AS value FROM rate_card_version WHERE pricing_schema_version=2",
        "SELECT CAST(COUNT(*) AS TEXT) AS value FROM rate_card_version WHERE pricing_schema_version=3",
    ] {
        assert!(rows(db, query)[0].parse::<u64>().unwrap() > 0, "{query}");
    }
    assert_eq!(
        rows(
            db,
            "SELECT state AS value FROM operations_notification_outbox ORDER BY state"
        ),
        ["ACCEPTED", "DISPATCHING", "PENDING"]
    );
}

pub fn export_source_catalog(db: &TestDatabase) {
    if let Ok(destination) = std::env::var("CYDER_PHASE1_SOURCE_CATALOG") {
        assert_eq!(db.backend(), DatabaseBackendKind::Sqlite);
        let queries = [
            (
                "objects",
                "SELECT json_object('type',type,'name',name,'table',tbl_name,'sql',sql) AS value FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' AND tbl_name<>'__diesel_schema_migrations' ORDER BY type,name",
            ),
            (
                "columns",
                "SELECT json_object('table',m.name,'name',p.name,'type',p.type,'nullable',p.\"notnull\"=0 AND p.pk=0,'pk',p.pk,'default',p.dflt_value) AS value FROM sqlite_master m JOIN pragma_table_info(m.name) p WHERE m.type='table' AND m.name NOT LIKE 'sqlite_%' AND m.name<>'__diesel_schema_migrations' ORDER BY m.name,p.cid",
            ),
            (
                "fks",
                "SELECT json_object('table',m.name,'id',p.id,'seq',p.seq,'target',p.\"table\",'from',p.\"from\",'to',p.\"to\",'on_update',p.on_update,'on_delete',p.on_delete) AS value FROM sqlite_master m JOIN pragma_foreign_key_list(m.name) p WHERE m.type='table' ORDER BY m.name,p.id,p.seq",
            ),
            (
                "indexes",
                "SELECT json_object('table',m.name,'name',i.name,'unique',i.\"unique\",'origin',i.origin,'partial',i.partial,'column',x.name,'position',x.seqno,'desc',x.desc) AS value FROM sqlite_master m JOIN pragma_index_list(m.name) i JOIN pragma_index_xinfo(i.name) x WHERE m.type='table' AND x.key=1 AND m.name<>'__diesel_schema_migrations' ORDER BY m.name,i.name,x.seqno",
            ),
        ];
        let catalog = queries
            .into_iter()
            .map(|(name, sql)| {
                (
                    name,
                    rows(db, sql)
                        .iter()
                        .map(|row| serde_json::from_str::<Value>(row).unwrap())
                        .collect::<Vec<_>>(),
                )
            })
            .collect::<BTreeMap<_, _>>();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(destination);
        assert!(
            path.to_string_lossy()
                .contains("task/evidence/database-refactor-phase1/")
        );
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, serde_json::to_vec_pretty(&catalog).unwrap()).unwrap();
    }
}

pub fn export_conversion_report(report: &Value) {
    if let Ok(destination) = std::env::var("CYDER_PHASE1_CONVERSION_REPORT") {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(destination);
        assert!(
            path.to_string_lossy()
                .contains("task/evidence/database-refactor-phase1/")
        );
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, serde_json::to_vec_pretty(report).unwrap()).unwrap();
    }
}
