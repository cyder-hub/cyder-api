use super::*;
use cyder_database::operation_audit::{
    OperationAuditCursor, OperationAuditFilters as Filters, OperationAuditRepository as Read,
    OperationAuditRepositoryError,
};
use cyder_domain::{
    cost::accounting::AccountingMode,
    model::BillingScene,
    operation_audit::{OperationActor, OperationReadScope},
    user::{UserIdentity, UserRole},
};
fn scope(role: UserRole) -> OperationReadScope {
    OperationReadScope::from_verified_actor(
        OperationActor::from_verified_identity(
            UserIdentity::try_new(900, "current-reader").unwrap(),
            role,
        )
        .unwrap(),
    )
}
fn ctx(value: i64, kind: OperationKind, target: Option<i64>) -> RecordContext {
    RecordContext {
        id: id(value),
        occurred_at: 100,
        actor_user_id: id(7),
        operation_kind: kind,
        target: RecordTarget {
            kind: kind.target_kind(),
            id: target.map(id),
        },
    }
}
async fn query_contract(db: TestDatabase) {
    for value in 1000..1105 {
        let batch = ctx(value, OperationKind::ModelBatchUpdate, None)
            .finish_batch(vec![
                BatchItem {
                    target: RecordTarget {
                        kind: TargetKind::PhysicalModel,
                        id: Some(id(10)),
                    },
                    unresolved_public_name: None,
                    outcome: BatchItemOutcome::Noop,
                },
                BatchItem {
                    target: RecordTarget {
                        kind: TargetKind::PhysicalModel,
                        id: Some(id(value)),
                    },
                    unresolved_public_name: None,
                    outcome: BatchItemOutcome::Failed {
                        reason: FailureReason::Conflict,
                    },
                },
            ])
            .unwrap();
        Records::insert(&db, batch).await.unwrap();
    }

    for (record_id, outcome) in [
        (2100, BatchItemOutcome::Noop),
        (
            2101,
            BatchItemOutcome::Applied {
                changes: Changes {
                    fields: vec![FieldChange::PublicName(ValueChange {
                        before: Some("old".into()),
                        after: Some("new".into()),
                    })],
                    ..Default::default()
                },
                post_commit_failure: Some(PostCommitFailure::CacheSynchronizationFailed),
            },
        ),
        (
            2102,
            BatchItemOutcome::Failed {
                reason: FailureReason::DatabaseFailure,
            },
        ),
        (
            2103,
            BatchItemOutcome::Unknown {
                reason: UnknownReason::CommitUnconfirmed,
            },
        ),
    ] {
        Records::insert(
            &db,
            ctx(record_id, OperationKind::ModelBatchUpdate, None)
                .finish_batch(vec![BatchItem {
                    target: RecordTarget {
                        kind: TargetKind::PhysicalModel,
                        id: Some(id(20)),
                    },
                    unresolved_public_name: None,
                    outcome,
                }])
                .unwrap(),
        )
        .await
        .unwrap();
    }
    let cases = Read::list(
        &db,
        scope(UserRole::Manager),
        Filters {
            target: Some(RecordTarget {
                kind: TargetKind::PhysicalModel,
                id: Some(id(20)),
            }),
            ..Default::default()
        },
        None,
        50,
    )
    .await
    .unwrap();
    assert_eq!(cases.total, 4);
    assert_eq!(
        cases.items.iter().map(|v| v.result).collect::<Vec<_>>(),
        [
            OperationResult::Unknown,
            OperationResult::Failed,
            OperationResult::Success,
            OperationResult::Success
        ]
    );
    assert_eq!(cases.items[3].batch_counts.unwrap().modified, 0);
    assert_eq!(cases.items[3].batch_counts.unwrap().noop, 1);
    assert_eq!(cases.items[2].post_commit_failure_count, 1);
    let only_unknown = Read::options(
        &db,
        scope(UserRole::Manager),
        Filters {
            result: Some(OperationResult::Unknown),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(only_unknown.results, [OperationResult::Unknown]);
    assert_eq!(only_unknown.kinds, [OperationKind::ModelBatchUpdate]);
    // Same number as a requested target appears only as an actor/version ID.
    let mut unrelated = ctx(2000, OperationKind::ProviderUpdate, Some(8));
    unrelated.actor_user_id = id(10);
    let unrelated = unrelated
        .finish(SingleOutcome::Applied {
            changes: Changes {
                versions: vec![VersionReference::Advanced {
                    version_kind: VersionKind::Provider,
                    before: None,
                    after: id(10),
                }],
                ..Default::default()
            },
            post_commit_failure: None,
        })
        .unwrap()
        .unwrap();
    Records::insert(&db, unrelated).await.unwrap();
    Records::insert(
        &db,
        ctx(2001, OperationKind::UserWalletAdjust, Some(10))
            .finish(SingleOutcome::Failed(FailureReason::Conflict))
            .unwrap()
            .unwrap(),
    )
    .await
    .unwrap();
    let manager = scope(UserRole::Manager);
    let filters = Filters {
        target: Some(RecordTarget {
            kind: TargetKind::PhysicalModel,
            id: Some(id(10)),
        }),
        ..Default::default()
    };
    let mut seen = std::collections::BTreeSet::new();
    let mut cursor = None;
    loop {
        let page = Read::list(&db, manager.clone(), filters.clone(), cursor, 50)
            .await
            .unwrap();
        assert_eq!(page.total, 105);
        for item in page.items {
            assert!(seen.insert(item.id.get()));
            assert_eq!(item.result, OperationResult::Partial);
            let c = item.batch_counts.unwrap();
            assert_eq!((c.modified, c.noop, c.failed, c.unknown), (0, 1, 1, 0));
        }
        cursor = page
            .next_cursor
            .as_deref()
            .map(OperationAuditCursor::decode)
            .transpose()
            .unwrap();
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(seen.len(), 105);
    let options = Read::options(&db, manager.clone(), filters.clone())
        .await
        .unwrap();
    assert_eq!(options.kinds, [OperationKind::ModelBatchUpdate]);
    assert_eq!(options.results, [OperationResult::Partial]);
    assert_eq!(options.actors.len(), 1);
    assert_eq!(options.actors[0].user_id, id(7));
    assert!(options.actors[0].username.is_none());
    assert!(options.targets_truncated);
    assert_eq!(options.targets.len(), 100);
    let target = options
        .targets
        .iter()
        .find(|v| v.target == filters.target.unwrap())
        .unwrap();
    assert_eq!(
        Filters::decode_target(&target.value).unwrap(),
        target.target
    );
    for role in [UserRole::Admin, UserRole::Manager] {
        let reader = scope(role);
        let count = Read::list(
            &db,
            reader.clone(),
            Filters {
                target: Some(RecordTarget {
                    kind: TargetKind::Provider,
                    id: Some(id(10)),
                }),
                ..Default::default()
            },
            None,
            50,
        )
        .await
        .unwrap();
        assert_eq!(
            count.total, 0,
            "actor/version numbers cannot match a target"
        );
        let count = Read::list(
            &db,
            reader.clone(),
            Filters {
                from_ms: Some(101),
                ..Default::default()
            },
            None,
            50,
        )
        .await
        .unwrap();
        assert_eq!(count.total, 0);
        let count = Read::list(
            &db,
            reader,
            Filters {
                actor_user_id: Some(10),
                ..Default::default()
            },
            None,
            50,
        )
        .await
        .unwrap();
        assert_eq!(count.total, 1);
    }
    assert!(
        Read::detail(&db, manager.clone(), id(2001))
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        Read::detail(&db, scope(UserRole::Admin), id(2001))
            .await
            .unwrap()
            .is_some()
    );
    for kind in [
        OperationKind::UserWalletAdjust,
        OperationKind::UserKeyReveal,
        OperationKind::UserRoleChange,
    ] {
        let f = Filters {
            kind: Some(kind),
            ..Default::default()
        };
        assert_eq!(
            Read::list(&db, manager.clone(), f.clone(), None, 50)
                .await
                .unwrap()
                .total,
            0
        );
        let o = Read::options(&db, manager.clone(), f).await.unwrap();
        assert!(
            o.actors.is_empty()
                && o.targets.is_empty()
                && o.kinds.is_empty()
                && o.results.is_empty()
        );
    }
    assert!(
        OperationActor::from_verified_identity(
            UserIdentity::try_new(900, "ordinary").unwrap(),
            UserRole::User
        )
        .is_err(),
        "ordinary Users cannot construct the verified management read scope"
    );
    db.runtime().close_and_drain().await;
}
async fn association_contract(db: TestDatabase) {
    cyder_database::test_support::terminal::seed(&db, AccountingMode::CostOnly, true).await;
    // The actor is now an ordinary disabled User. Saved history still reads.
    db.execute_batch("UPDATE users SET is_enabled=FALSE,credential_epoch='00000000-0000-4000-8000-000000000002',revision=1,updated_at=2 WHERE id=7")
        .await
        .unwrap();
    let record = ctx(3000, OperationKind::ModelUpdate, Some(10))
        .finish(SingleOutcome::Applied {
            changes: Changes {
                versions: vec![
                    VersionReference::Advanced {
                        version_kind: VersionKind::PhysicalModel,
                        before: Some(id(999)),
                        after: id(11),
                    },
                    VersionReference::Advanced {
                        version_kind: VersionKind::ModelBillingProfile(BillingScene::Conversation),
                        before: None,
                        after: id(31),
                    },
                ],
                ..Default::default()
            },
            post_commit_failure: Some(PostCommitFailure::CacheSynchronizationFailed),
        })
        .unwrap()
        .unwrap();
    let saved = record.input().detail_json.clone();
    Records::insert(&db, record).await.unwrap();
    // Current root label deliberately differs from the immutable version.
    db.execute_batch(
        "UPDATE model SET current_public_name='current renamed model',updated_at=2 WHERE id=10",
    )
    .await
    .unwrap();
    let d = Read::detail(&db, scope(UserRole::Manager), id(3000))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(d.record.detail_json, saved);
    assert_eq!(
        d.record.header.actor_username.as_deref(),
        Some("native-terminal")
    );
    assert_eq!(
        d.record.header.target.name.as_deref(),
        Some("current renamed model")
    );
    assert_eq!(d.record.header.post_commit_failure_count, 1);
    let refs = serde_json::to_value(&d.associations).unwrap();
    assert_eq!(refs[0]["reference"]["id"], "999");
    assert_eq!(refs[0]["available"], false);
    assert!(refs[0]["name"].is_null());
    assert_eq!(refs[1]["reference"]["id"], "11");
    assert_eq!(refs[1]["available"], true);
    assert_eq!(refs[1]["name"], "native-terminal");
    assert_eq!(refs[2]["available"], true);
    assert!(refs[2]["name"].is_null());
    // An exact existing version belonging to another root is unavailable.
    let wrong = ctx(3001, OperationKind::ModelUpdate, Some(999))
        .finish(SingleOutcome::Applied {
            changes: Changes {
                versions: vec![VersionReference::Retained {
                    version_kind: VersionKind::PhysicalModel,
                    id: id(11),
                }],
                lifecycle: vec![LifecycleChange::Deleted],
                ..Default::default()
            },
            post_commit_failure: None,
        })
        .unwrap()
        .unwrap();
    Records::insert(&db, wrong).await.unwrap();
    let d = Read::detail(&db, scope(UserRole::Manager), id(3001))
        .await
        .unwrap()
        .unwrap();
    assert!(!d.record.header.target.available);
    assert!(!d.associations[0].available);
    assert!(d.associations[0].name.is_none());
    let group = ctx(3002, OperationKind::UserGroupMembersReplace, Some(7))
        .finish(SingleOutcome::Applied {
            changes: Changes {
                sets: vec![SetFieldChange::UserGroups(SetChange {
                    added: vec![id(88)],
                    removed: vec![],
                })],
                ..Default::default()
            },
            post_commit_failure: None,
        })
        .unwrap()
        .unwrap();
    Records::insert(&db, group).await.unwrap();
    let d = Read::detail(&db, scope(UserRole::Manager), id(3002))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        d.record.header.target.name.as_deref(),
        Some("native-terminal")
    );
    assert!(d.record.header.target.href.is_none());
    let wire = serde_json::to_string(&d).unwrap();
    for forbidden in [
        "credential_epoch",
        "password_verifier",
        "available_amount_picos",
        "key_mask",
    ] {
        assert!(!wire.contains(forbidden));
    }
    let diagnostic = ctx(3003, OperationKind::DiagnosticSettingsUpdate, None)
        .finish(SingleOutcome::Applied {
            changes: Changes {
                fields: vec![FieldChange::DiagnosticConsumerKey(ValueChange {
                    before: None,
                    after: Some(id(50)),
                })],
                ..Default::default()
            },
            post_commit_failure: None,
        })
        .unwrap()
        .unwrap();
    Records::insert(&db, diagnostic).await.unwrap();
    assert!(
        Read::detail(&db, scope(UserRole::Manager), id(3003))
            .await
            .unwrap()
            .is_none(),
        "diagnostic selection mutation requires the admin write permission"
    );
    let d = Read::detail(&db, scope(UserRole::Admin), id(3003))
        .await
        .unwrap()
        .unwrap();
    assert!(d.record.header.target.available);
    assert!(d.record.header.target.href.is_none());
    assert!(d.associations[0].available);
    assert_eq!(d.associations[0].name.as_deref(), Some("native-terminal"));
    assert_eq!(d.associations[0].href.as_deref(), Some("/app/admin/user/7"));
    // Actual saved financial references retain ownership and exact IDs.
    db.execute_batch("INSERT INTO credit_adjustment_receipt(operation_id,user_id,operation,requested_amount_picos,resulting_available_amount_picos,balance_revision,reason,created_at) VALUES('00000000-0000-4000-8000-000000000111',7,'ADD',2,7,1,'private financial reason',2); INSERT INTO credit_transaction(id,user_id,kind,amount_picos,adjustment_operation_id,created_at) VALUES(502,7,'MANUAL_ADD',2,'00000000-0000-4000-8000-000000000111',2)").await.unwrap();
    for (record_id, user, transaction, available) in [
        (3010, 7, 502, true),
        (3011, 999, 502, false),
        (3012, 7, 501, false),
    ] {
        let value = ctx(record_id, OperationKind::UserWalletAdjust, Some(user))
            .finish(SingleOutcome::Applied {
                changes: Changes {
                    financial: vec![FinancialReference::WalletAdjustment {
                        adjustment_receipt_id: uuid::Uuid::parse_str(
                            "00000000-0000-4000-8000-000000000111",
                        )
                        .unwrap(),
                        transaction_id: Some(id(transaction)),
                    }],
                    ..Default::default()
                },
                post_commit_failure: None,
            })
            .unwrap()
            .unwrap();
        Records::insert(&db, value).await.unwrap();
        let d = Read::detail(&db, scope(UserRole::Admin), id(record_id))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(d.associations[0].available, available);
        assert!(
            !serde_json::to_string(&d)
                .unwrap()
                .contains("private financial reason")
        );
        assert!(
            Read::detail(&db, scope(UserRole::Manager), id(record_id))
                .await
                .unwrap()
                .is_none()
        );
    }

    for (record_id, fact, available) in [(3020, 500, true), (3021, 999, false)] {
        let value = ctx(record_id, OperationKind::FxManualRecord, None)
            .finish(SingleOutcome::Applied {
                changes: Changes {
                    financial: vec![FinancialReference::ManualFx { fact_id: id(fact) }],
                    ..Default::default()
                },
                post_commit_failure: None,
            })
            .unwrap()
            .unwrap();
        Records::insert(&db, value).await.unwrap();
        let d = Read::detail(&db, scope(UserRole::Manager), id(record_id))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(d.associations[0].available, available);
        assert!(d.associations[0].name.is_none());
    }
    db.execute_transactional_fixture_batch("INSERT INTO credit_replenishment_plan_version(id,user_id,mode,amount_picos,interval_kind,timezone,created_at) VALUES(600,7,'FIXED_GRANT',3,'DAILY','UTC',3); INSERT INTO credit_replenishment_plan(user_id,current_version_id,revision,enabled,created_at,updated_at) VALUES(7,600,0,TRUE,3,3); INSERT INTO credit_replenishment_cycle(id,user_id,plan_version_id,local_cycle_key,balance_before_picos,execution_reason,executed_at) VALUES(601,7,600,'DAILY:2026-10-24',7,'PLAN_ENABLED',3); INSERT INTO credit_transaction(id,user_id,kind,amount_picos,replenishment_cycle_id,created_at) VALUES(602,7,'PERIODIC_GRANT',3,601,3)").await.unwrap();
    for (record_id, user, tx, available) in [
        (3030, 7, 602, true),
        (3031, 999, 602, false),
        (3032, 7, 502, false),
    ] {
        let value = ctx(record_id, OperationKind::UserPlanReplace, Some(user))
            .finish(SingleOutcome::Applied {
                changes: Changes {
                    versions: vec![VersionReference::Advanced {
                        version_kind: VersionKind::UserPlan,
                        before: None,
                        after: id(600),
                    }],
                    financial: vec![FinancialReference::PlanGrant {
                        cycle_id: id(601),
                        transaction_id: id(tx),
                    }],
                    ..Default::default()
                },
                post_commit_failure: None,
            })
            .unwrap()
            .unwrap();
        Records::insert(&db, value).await.unwrap();
        let d = Read::detail(&db, scope(UserRole::Admin), id(record_id))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(d.associations[1].available, available);
        assert_eq!(d.associations[0].available, user == 7);
        assert!(
            Read::detail(&db, scope(UserRole::Manager), id(record_id))
                .await
                .unwrap()
                .is_none()
        );
    }
    // Current destinations are a read projection; saved audit JSON never changes.
    cyder_database::request_patch::RequestPatchVariantRepository::create_with_id(
        &db.runtime(),
        700,
        &cyder_domain::request_patch::RequestPatchVariantInput {
            provider_id: 1,
            request_contract: cyder_domain::channel::ApiRequestContractId::ChatCompletions,
            model_id: Some(10),
            suffix: Some("audit-fixed".into()),
            enabled: false,
            expose_in_models: false,
            rules: vec![],
        },
    )
    .await
    .unwrap();
    let mut saved_links = Vec::new();
    for (record_id, kind, target, href) in [
        (
            3040,
            OperationKind::ProviderUpdate,
            1,
            "/app/admin/provider/1",
        ),
        (
            3041,
            OperationKind::ProviderCredentialUpdate,
            3,
            "/app/admin/provider/1#credentials",
        ),
        (
            3042,
            OperationKind::RequestPatchReplace,
            700,
            "/app/admin/provider/1#request-patch",
        ),
    ] {
        let record = ctx(record_id, kind, Some(target))
            .finish(SingleOutcome::Failed(FailureReason::Conflict))
            .unwrap()
            .unwrap();
        let saved = record.input().detail_json.clone();
        Records::insert(&db, record).await.unwrap();
        for role in [UserRole::Admin, UserRole::Manager] {
            let detail = Read::detail(&db, scope(role), id(record_id))
                .await
                .unwrap()
                .unwrap();
            assert!(detail.record.header.target.available);
            assert_eq!(detail.record.header.target.href.as_deref(), Some(href));
            assert_eq!(detail.record.detail_json, saved);
        }
        saved_links.push((record_id, saved));
    }
    db.execute_batch("UPDATE provider_credential SET deleted_at=updated_at+1,is_enabled=FALSE,secret_ciphertext=NULL,secret_nonce=NULL,secret_key_fingerprint=NULL,secret_hmac=NULL,revision=revision+1,updated_at=updated_at+1 WHERE id=3; UPDATE request_patch_variant SET deleted_at=updated_at+1,revision=revision+1,updated_at=updated_at+1 WHERE id=700; UPDATE provider SET deleted_at=updated_at+1,revision=revision+1,updated_at=updated_at+1 WHERE id=1").await.unwrap();
    for (record_id, saved) in saved_links {
        for role in [UserRole::Admin, UserRole::Manager] {
            let detail = Read::detail(&db, scope(role), id(record_id))
                .await
                .unwrap()
                .unwrap();
            assert!(!detail.record.header.target.available);
            assert!(detail.record.header.target.href.is_none());
            assert_eq!(detail.record.detail_json, saved);
        }
    }
    db.runtime().close_and_drain().await;
}
async fn invalid_detail_contract(db: TestDatabase) {
    // Closed content validation rejects unsupported variants before returning a record.
    db.execute_batch("INSERT INTO operation_audit(id,occurred_at,actor_user_id,operation_kind,result,target_kind,target_id,detail_json) VALUES(4000,100,7,'PROVIDER_UPDATE','SUCCESS','PROVIDER',1,'{\"content\":{\"kind\":\"UNEXPECTED\",\"private\":\"SECRET\"}}')").await.unwrap();
    assert!(matches!(
        Read::list(&db, scope(UserRole::Manager), Filters::default(), None, 50).await,
        Err(OperationAuditRepositoryError::InvalidStoredEvidence)
    ));
    assert!(matches!(
        Read::detail(&db, scope(UserRole::Manager), id(4000)).await,
        Err(OperationAuditRepositoryError::InvalidStoredEvidence)
    ));
    // Permission filtering prevents even malformed private content from loading.
    db.execute_batch("INSERT INTO operation_audit(id,occurred_at,actor_user_id,operation_kind,result,target_kind,target_id,detail_json) VALUES(4001,100,7,'USER_WALLET_ADJUST','SUCCESS','USER_WALLET',7,'{\"content\":{\"kind\":\"UNEXPECTED\"}}')").await.unwrap();
    assert!(
        Read::detail(&db, scope(UserRole::Manager), id(4001))
            .await
            .unwrap()
            .is_none()
    );

    db.execute_batch("INSERT INTO operation_audit(id,occurred_at,actor_user_id,operation_kind,result,target_kind,target_id,detail_json) VALUES(4002,100,7,'MODEL_BATCH_UPDATE','SUCCESS','MODEL_BATCH',NULL,'{\"content\":{\"kind\":\"BATCH\",\"items\":[{\"target\":{\"kind\":\"PHYSICAL_MODEL\",\"id\":10},\"outcome\":{\"kind\":\"NOOP\"}}]}}')").await.unwrap();
    let invalid_id = Read::list(
        &db,
        scope(UserRole::Manager),
        Filters {
            target: Some(RecordTarget {
                kind: TargetKind::PhysicalModel,
                id: Some(id(10)),
            }),
            ..Default::default()
        },
        None,
        50,
    )
    .await
    .unwrap();
    assert_eq!(
        invalid_id.total, 0,
        "JSON numeric values are not canonical EntityId strings on either backend"
    );
    let options = Read::options(
        &db,
        scope(UserRole::Manager),
        Filters {
            kind: Some(OperationKind::ModelBatchUpdate),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(
        options
            .targets
            .iter()
            .all(|v| v.target.kind != TargetKind::PhysicalModel)
    );
    assert!(matches!(
        Read::detail(&db, scope(UserRole::Manager), id(4002)).await,
        Err(OperationAuditRepositoryError::InvalidStoredEvidence)
    ));
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_batch_target_filter_precedes_count_cursor_and_options,
    postgres_batch_target_filter_precedes_count_cursor_and_options,
    query_contract
);
paired!(
    sqlite_exact_version_minimal_names_current_permissions_and_financial_ownership,
    postgres_exact_version_minimal_names_current_permissions_and_financial_ownership,
    association_contract
);
paired!(
    sqlite_closed_detail_permissions_and_numeric_id_rejection,
    postgres_closed_detail_permissions_and_numeric_id_rejection,
    invalid_detail_contract
);
