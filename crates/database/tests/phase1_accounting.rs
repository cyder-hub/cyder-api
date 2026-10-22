#[path = "fixtures/database_refactor_phase1/mod.rs"]
mod fixture;
use cyder_database::{
    TestDatabase,
    catalog_v2::{CatalogV2PersistenceError as Error, CatalogV2Repository as Repo},
    provider::{NewProvider, ProviderRepository},
    runtime::DatabaseBackendKind,
};
use cyder_domain::{
    channel::{CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelConfig, ChannelType, KnownApiRootConfig},
    cost::{
        accounting::AccountingMode,
        rate_card::{
            ChargeTrigger, CurrencyCode,
            v2::{PriceBandV2, PriceItemV2, PriceSelectorV2, UnitPriceV2},
            v4::*,
        },
    },
    enums::ProviderApiKeyMode,
    model::*,
};
const NOW: i64 = 1_700_000_000_000;
async fn provider(db: &TestDatabase) {
    ProviderRepository::create(
        &db.runtime(),
        &NewProvider {
            id: 1,
            provider_key: "accounting".into(),
            name: "Accounting".into(),
            is_enabled: true,
            created_at: NOW,
            updated_at: NOW,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig::default()),
        },
    )
    .await
    .unwrap();
}
fn model(id: i64) -> VersionedCapabilityModel {
    VersionedCapabilityModel {
        root: CapabilityModelRoot {
            id,
            provider_id: 1,
            current_version_id: id + 1000,
            current_public_name: format!("Model {id}"),
            revision: 0,
            deleted_at: None,
            created_at: NOW,
            updated_at: NOW,
        },
        current: CapabilityModelVersion {
            id: id + 1000,
            model_id: id,
            provider_id: 1,
            public_name: format!("Model {id}"),
            upstream_model_name: format!("upstream-{id}"),
            is_enabled: true,
            direct_access_enabled: true,
            capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
            default_image_tool_model_id: None,
            created_at: NOW,
        },
    }
}
fn profile(id: i64, mid: i64, vid: i64) -> VersionedModelAccountingProfile {
    VersionedModelAccountingProfile {
        root: ModelAccountingProfileRoot {
            id,
            model_id: mid,
            scene: BillingScene::Conversation,
            current_version_id: vid,
            revision: 0,
            created_at: NOW,
            updated_at: NOW,
        },
        current: ModelAccountingProfileVersion {
            id: vid,
            profile_id: id,
            model_id: mid,
            accounting_mode: AccountingMode::default(),
            rate_card_id: None,
            created_at: NOW,
        },
    }
}
async fn setup(db: &TestDatabase) {
    provider(db).await;
    Repo::insert_model_with_accounting_profiles(
        &db.runtime(),
        model(10),
        vec![profile(30, 10, 9000)],
    )
    .await
    .unwrap();
}
async fn card(db: &TestDatabase, id: i64, scene: BillingScene) {
    let pricing = ValidatedPricingPayloadV4::try_new(
        scene,
        None,
        PricingPayloadV4 {
            standard: Some(PriceProfileV4 {
                tier_mode: TierModeV4::None,
                base: PriceBandV2 {
                    min_basis_quantity: 0,
                    items: vec![PriceItemV2 {
                        selector: PriceSelectorV2::RequestCount,
                        unit_price: UnitPriceV2::Flat {
                            amount_picos: 1,
                            pricing_quantity: 1,
                        },
                        charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
                    }],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    cyder_database::catalog_v2::rate_card_json::RateCardJsonRepository::insert_with_initial_version(&db.runtime(),RateCardAggregateV4{root:RateCardRootV4{id,name_key:format!("card {id}"),name:format!("Card {id}"),description:None,scene,currency_code:CurrencyCode::parse("USD").unwrap(),revision:0,archived_at:None,created_at:NOW,updated_at:NOW},versions:vec![RateCardVersionV4{id:id+1,rate_card_id:id,effective_from:NOW,pricing_schema_version:4,schedule_id:None,pricing_payload:pricing.canonical().into(),payload_hash:pricing.digest(),cancelled_at:None,cancellation_reason:None,created_at:NOW}]},NOW).await.unwrap();
}
macro_rules! paired {
    ($sq:ident,$pg:ident,$case:ident) => {
        #[tokio::test]
        async fn $sq() {
            $case(
                TestDatabase::new_sqlite_phase1_for_test(concat!(stringify!($sq), ".sqlite"), NOW)
                    .await,
            )
            .await;
        }
        #[tokio::test]
        #[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase1_test"]
        async fn $pg() {
            let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
            $case(TestDatabase::new_postgres_phase1_for_test(&url, NOW).await).await;
        }
    };
}
async fn modes_history_noop(db: TestDatabase) {
    setup(&db).await;
    card(&db, 400, BillingScene::Conversation).await;
    let rt = db.runtime();
    let first = Repo::get_accounting_profile(&rt, 30).await.unwrap();
    assert_eq!(first.current.accounting_mode, AccountingMode::CostOnly);
    let noop = first
        .plan_update(0, 0, NOW + 1, ModelAccountingProfileDraft::default())
        .unwrap();
    assert_eq!(
        Repo::commit_accounting_profile(&rt, noop.clone(), NOW + 1)
            .await
            .unwrap(),
        None
    );
    assert_eq!(Repo::get_accounting_profile(&rt, 30).await.unwrap(), first);
    for (i, mode) in AccountingMode::ALL.into_iter().enumerate() {
        let current = Repo::get_accounting_profile(&rt, 30).await.unwrap();
        let plan = current
            .plan_update(
                current.root.revision,
                100 + i as i64,
                NOW + 2 + i as i64,
                ModelAccountingProfileDraft {
                    accounting_mode: mode,
                    rate_card_id: Some(400),
                },
            )
            .unwrap();
        assert_eq!(
            Repo::commit_accounting_profile(&rt, plan.clone(), NOW + 2 + i as i64)
                .await
                .unwrap(),
            Some(100 + i as i64)
        );
        assert!(matches!(
            Repo::commit_accounting_profile(&rt, plan, NOW + 2 + i as i64).await,
            Err(Error::RevisionConflict)
        ));
        let saved = Repo::get_accounting_profile(&rt, 30).await.unwrap();
        assert_eq!(saved.current.accounting_mode, mode);
        assert_eq!(saved.root.revision, i as i64 + 1);
        assert_eq!(saved.current.id, 100 + i as i64);
        assert_eq!(
            serde_json::to_value(&saved.current)
                .unwrap()
                .as_object()
                .unwrap()
                .len(),
            6
        );
    }
    assert!(matches!(
        Repo::commit_accounting_profile(&rt, noop, NOW + 10).await,
        Err(Error::RevisionConflict)
    ));
    assert_eq!(
        Repo::get_accounting_profile_version(&rt, 30, 9000)
            .await
            .unwrap(),
        first.current
    );
    assert!(
        Repo::get_accounting_profile_version(&rt, 31, 9000)
            .await
            .is_err()
    );
    let sql = match db.backend() {
        DatabaseBackendKind::Sqlite => {
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM pragma_table_info('model_billing_profile_version')"
        }
        DatabaseBackendKind::Postgres => {
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM information_schema.columns WHERE table_schema=current_schema() AND table_name='model_billing_profile_version'"
        }
    };
    assert_eq!(fixture::rows(&db, sql), vec!["6"]);
    rt.close_and_drain().await;
}
paired!(
    sqlite_phase1_accounting_modes,
    postgres17_phase1_accounting_modes,
    modes_history_noop
);
async fn binding_and_archive(db: TestDatabase) {
    setup(&db).await;
    card(&db, 400, BillingScene::Conversation).await;
    card(&db, 500, BillingScene::ImageGeneration).await;
    let rt = db.runtime();
    let first = Repo::get_accounting_profile(&rt, 30).await.unwrap();
    for id in [500, 999] {
        let plan = first
            .plan_update(
                0,
                100,
                NOW + 1,
                ModelAccountingProfileDraft {
                    accounting_mode: AccountingMode::WalletAndCost,
                    rate_card_id: Some(id),
                },
            )
            .unwrap();
        assert!(matches!(
            Repo::commit_accounting_profile(&rt, plan, NOW + 1).await,
            Err(Error::InvalidBinding)
        ));
        assert_eq!(Repo::get_accounting_profile(&rt, 30).await.unwrap(), first);
    }
    for mode in [AccountingMode::WalletOnly, AccountingMode::WalletAndCost] {
        assert!(
            first
                .plan_update(
                    0,
                    100,
                    NOW + 1,
                    ModelAccountingProfileDraft {
                        accounting_mode: mode,
                        rate_card_id: None
                    }
                )
                .is_err()
        );
    }
    let plan = first
        .plan_update(
            0,
            100,
            NOW + 1,
            ModelAccountingProfileDraft {
                accounting_mode: AccountingMode::CostOnly,
                rate_card_id: Some(400),
            },
        )
        .unwrap();
    Repo::commit_accounting_profile(&rt, plan, NOW + 1)
        .await
        .unwrap();
    use cyder_database::catalog_v2::rate_card_json::RateCardJsonRepository as Cards;
    let mut root = Cards::get(&rt, 400, NOW + 2).await.unwrap().root;
    root.revision = 1;
    root.updated_at = NOW + 2;
    root.archived_at = Some(NOW + 2);
    Cards::update_root(&rt, root, 0, NOW + 2).await.unwrap();
    let current = Repo::get_accounting_profile(&rt, 30).await.unwrap();
    let plan = current
        .plan_update(
            1,
            101,
            NOW + 3,
            ModelAccountingProfileDraft {
                accounting_mode: AccountingMode::ValuationOnly,
                rate_card_id: Some(400),
            },
        )
        .unwrap();
    Repo::commit_accounting_profile(&rt, plan, NOW + 3)
        .await
        .unwrap();
    let current = Repo::get_accounting_profile(&rt, 30).await.unwrap();
    let plan = current
        .plan_update(
            2,
            102,
            NOW + 4,
            ModelAccountingProfileDraft {
                accounting_mode: AccountingMode::ValuationOnly,
                rate_card_id: None,
            },
        )
        .unwrap();
    Repo::commit_accounting_profile(&rt, plan, NOW + 4)
        .await
        .unwrap();
    let before = Repo::get_accounting_profile(&rt, 30).await.unwrap();
    let plan = before
        .plan_update(
            3,
            103,
            NOW + 5,
            ModelAccountingProfileDraft {
                accounting_mode: AccountingMode::CostOnly,
                rate_card_id: Some(400),
            },
        )
        .unwrap();
    assert!(matches!(
        Repo::commit_accounting_profile(&rt, plan, NOW + 5).await,
        Err(Error::InvalidBinding)
    ));
    assert_eq!(Repo::get_accounting_profile(&rt, 30).await.unwrap(), before);
    rt.close_and_drain().await;
}
paired!(
    sqlite_phase1_accounting_binding,
    postgres17_phase1_accounting_binding,
    binding_and_archive
);
async fn concurrency(db: TestDatabase) {
    setup(&db).await;
    let rt = db.runtime();
    let first = Repo::get_accounting_profile(&rt, 30).await.unwrap();
    let a = first
        .plan_update(
            0,
            100,
            NOW + 1,
            ModelAccountingProfileDraft {
                accounting_mode: AccountingMode::ValuationOnly,
                rate_card_id: None,
            },
        )
        .unwrap();
    let b = first
        .plan_update(
            0,
            200,
            NOW + 1,
            ModelAccountingProfileDraft {
                accounting_mode: AccountingMode::ValuationOnly,
                rate_card_id: None,
            },
        )
        .unwrap();
    let (a, b) = tokio::join!(
        Repo::commit_accounting_profile(&rt, a, NOW + 1),
        Repo::commit_accounting_profile(&rt, b, NOW + 1)
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    let loser = if a.is_ok() {
        b.unwrap_err()
    } else {
        a.unwrap_err()
    };
    assert!(matches!(loser, Error::RevisionConflict), "{loser:?}");
    let current = Repo::get_accounting_profile(&rt, 30).await.unwrap();
    assert_eq!(current.root.revision, 1);
    assert!(matches!(current.current.id, 100 | 200));
    db.execute_batch("UPDATE model_billing_profile SET revision=9223372036854775806 WHERE id=30")
        .await
        .unwrap();
    let current = Repo::get_accounting_profile(&rt, 30).await.unwrap();
    let plan = current
        .plan_update(
            i64::MAX - 1,
            300,
            NOW + 2,
            ModelAccountingProfileDraft::default(),
        )
        .unwrap();
    Repo::commit_accounting_profile(&rt, plan, NOW + 2)
        .await
        .unwrap();
    let current = Repo::get_accounting_profile(&rt, 30).await.unwrap();
    assert_eq!(current.root.revision, i64::MAX);
    assert!(
        current
            .plan_update(
                i64::MAX,
                301,
                NOW + 3,
                ModelAccountingProfileDraft {
                    accounting_mode: AccountingMode::ValuationOnly,
                    rate_card_id: None
                }
            )
            .is_err()
    );
    let noop = current
        .plan_update(i64::MAX, 0, NOW + 3, ModelAccountingProfileDraft::default())
        .unwrap();
    assert_eq!(
        Repo::commit_accounting_profile(&rt, noop, NOW + 3)
            .await
            .unwrap(),
        None
    );
    rt.close_and_drain().await;
}
paired!(
    sqlite_phase1_accounting_cas,
    postgres17_phase1_accounting_cas,
    concurrency
);
async fn immutable_identity(db: TestDatabase) {
    setup(&db).await;
    let rt = db.runtime();
    let before = Repo::get_accounting_profile(&rt, 30).await.unwrap();
    for sql in [
        "UPDATE model_billing_profile_version SET accounting_mode='VALUATION_ONLY' WHERE id=9000",
        "DELETE FROM model_billing_profile_version WHERE id=9000",
        "UPDATE model_billing_profile SET billing_scene='IMAGE_GENERATION' WHERE id=30",
        "UPDATE model_billing_profile SET created_at=created_at-1 WHERE id=30",
    ] {
        assert!(
            db.execute_batch(sql).await.is_err(),
            "immutable accounting identity accepted: {sql}"
        );
    }
    assert_eq!(Repo::get_accounting_profile(&rt, 30).await.unwrap(), before);
    rt.close_and_drain().await;
}
paired!(
    sqlite_phase1_accounting_identity,
    postgres17_phase1_accounting_identity,
    immutable_identity
);

async fn upgrade_and_defaults(db: TestDatabase) {
    fixture::seed_source27(&db).await;
    let mut expected = fixture::rows(
        &db,
        "SELECT CAST(m.id AS TEXT)||':'||c.capability AS value FROM model m JOIN model_version_capability c ON c.model_version_id=m.current_version_id WHERE c.capability IN ('CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING','RERANK','COUNT_TOKENS','HOSTED_IMAGE_TOOL') ORDER BY m.id,c.capability",
    );
    let roots = fixture::rows(
        &db,
        "SELECT CAST(id AS TEXT)||':'||CAST(model_id AS TEXT)||':'||billing_scene AS value FROM model_billing_profile ORDER BY id",
    );
    expected.extend(fixture::rows(
        &db,
        "SELECT CAST(model_id AS TEXT)||':'||billing_scene AS value FROM model_billing_profile",
    ));
    expected.sort();
    expected.dedup();
    match db.backend() {
        DatabaseBackendKind::Sqlite => db
            .apply_phase1_sqlite_for_test(
                1_800_000_000_000,
                cyder_database::Phase1MigrationFailure::None,
            )
            .unwrap(),
        DatabaseBackendKind::Postgres => db
            .apply_phase1_postgres_for_test(
                1_800_000_000_000,
                cyder_database::Phase1MigrationFailure::None,
            )
            .unwrap(),
    };
    let rt = db.runtime();
    let profiles = Repo::list_accounting_profiles(&rt, None).await.unwrap();
    assert!(profiles.iter().all(
        |p| p.current.accounting_mode == AccountingMode::ValuationOnly
            && p.current.rate_card_id.is_none()
    ));
    let mut actual = fixture::rows(
        &db,
        "SELECT CAST(model_id AS TEXT)||':'||billing_scene AS value FROM model_billing_profile ORDER BY model_id,billing_scene",
    );
    actual.sort();
    assert_eq!(actual, expected);
    let after = fixture::rows(
        &db,
        "SELECT CAST(id AS TEXT)||':'||CAST(model_id AS TEXT)||':'||billing_scene AS value FROM model_billing_profile ORDER BY id",
    );
    for root in roots {
        assert!(after.contains(&root));
    }
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM model_billing_profile p JOIN model_billing_profile_version v ON v.profile_id=p.id WHERE p.current_version_id=v.id AND v.created_at=1800000000000"
        )[0],
        profiles.len().to_string()
    );
    Repo::insert_model_with_accounting_profiles(&rt, model(999), vec![profile(995, 999, 9990)])
        .await
        .unwrap();
    let fresh = Repo::get_accounting_profile(&rt, 995).await.unwrap();
    assert_eq!(fresh.current.accounting_mode, AccountingMode::CostOnly);
    assert!(fresh.current.rate_card_id.is_none());
    let cost_columns = match db.backend() {
        DatabaseBackendKind::Sqlite => {
            "SELECT name AS value FROM pragma_table_info('cost_component') WHERE name IN ('billing_mode','accounting_mode')"
        }
        DatabaseBackendKind::Postgres => {
            "SELECT column_name AS value FROM information_schema.columns WHERE table_schema=current_schema() AND table_name='cost_component' AND column_name IN ('billing_mode','accounting_mode')"
        }
    };
    assert_eq!(fixture::rows(&db, cost_columns), vec!["billing_mode"]);
    rt.close_and_drain().await;
}
#[tokio::test]
async fn sqlite_phase1_accounting_upgrade() {
    upgrade_and_defaults(
        TestDatabase::new_sqlite_source16_default("accounting-reset-source.sqlite").await,
    )
    .await;
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase1_test"]
async fn postgres17_phase1_accounting_upgrade() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    TestDatabase::validate_phase1_postgres_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        "cyder_database_refactor_phase1_test",
        "postgres",
    );
    upgrade_and_defaults(TestDatabase::new_postgres_source16(&url).await).await;
}
async fn audit_atomic_noop(db: TestDatabase) {
    use cyder_database::operation_audit::DatabaseMutationAudit;
    use cyder_domain::operation_audit::*;
    setup(&db).await;
    let rt = db.runtime();
    let first = Repo::get_accounting_profile(&rt, 30).await.unwrap();
    let audit = |id, revision| {
        DatabaseMutationAudit::new(
            AuditedOperation::new(
                OperationId::new(id).unwrap(),
                OperationActor::from_verified_identity(
                    cyder_domain::user::UserIdentity::try_new(91, "synthetic_manager").unwrap(),
                    cyder_domain::user::UserRole::Manager,
                )
                .unwrap(),
                OperationKind::ModelBillingUpdate,
                OperationTarget::PhysicalModel {
                    provider_id: 1,
                    id: 10,
                },
                AuditSummary::Model {
                    is_enabled: None,
                    billing_changed: true,
                    public_names_changed: false,
                    billing_scene: Some(BillingScene::Conversation),
                    billing_profile_id: Some(OperationId::new(30).unwrap()),
                },
                NOW,
                Some(revision),
                OperationLinks::default(),
            )
            .unwrap(),
        )
        .unwrap()
    };
    let fault = match db.backend() {
        DatabaseBackendKind::Sqlite => {
            "CREATE TRIGGER accounting_audit_fault BEFORE INSERT ON operation_audit_stage BEGIN SELECT RAISE(ABORT,'synthetic audit failure'); END;"
        }
        DatabaseBackendKind::Postgres => {
            "CREATE FUNCTION accounting_audit_fault_fn() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic audit failure'; END $$; CREATE TRIGGER accounting_audit_fault BEFORE INSERT ON operation_audit_stage FOR EACH ROW EXECUTE FUNCTION accounting_audit_fault_fn();"
        }
    };
    db.execute_batch(fault).await.unwrap();
    let plan = first
        .plan_update(
            0,
            100,
            NOW + 1,
            ModelAccountingProfileDraft {
                accounting_mode: AccountingMode::ValuationOnly,
                rate_card_id: None,
            },
        )
        .unwrap();
    assert!(
        Repo::commit_accounting_profile_audited(&rt, plan.clone(), NOW + 1, audit(9900, 1))
            .await
            .is_err()
    );
    assert_eq!(Repo::get_accounting_profile(&rt, 30).await.unwrap(), first);
    assert!(
        fixture::rows(
            &db,
            "SELECT CAST(id AS TEXT) AS value FROM model_billing_profile_version WHERE id=100"
        )
        .is_empty()
    );
    assert!(
        fixture::rows(
            &db,
            "SELECT CAST(id AS TEXT) AS value FROM operation_audit WHERE id=9900"
        )
        .is_empty()
    );
    let noop = first
        .plan_update(0, 0, NOW + 1, ModelAccountingProfileDraft::default())
        .unwrap();
    assert_eq!(
        Repo::commit_accounting_profile_audited(&rt, noop, NOW + 1, audit(9901, 0))
            .await
            .unwrap(),
        None
    );
    assert!(
        fixture::rows(
            &db,
            "SELECT CAST(id AS TEXT) AS value FROM operation_audit WHERE id=9901"
        )
        .is_empty()
    );
    let drop = match db.backend() {
        DatabaseBackendKind::Sqlite => "DROP TRIGGER accounting_audit_fault;",
        DatabaseBackendKind::Postgres => {
            "DROP TRIGGER accounting_audit_fault ON operation_audit_stage; DROP FUNCTION accounting_audit_fault_fn();"
        }
    };
    db.execute_batch(drop).await.unwrap();
    assert!(
        Repo::commit_accounting_profile_audited(&rt, plan.clone(), NOW + 1, audit(9900, 2))
            .await
            .is_err()
    );
    assert_eq!(Repo::get_accounting_profile(&rt, 30).await.unwrap(), first);
    Repo::commit_accounting_profile_audited(&rt, plan, NOW + 1, audit(9900, 1))
        .await
        .unwrap();
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit_stage WHERE operation_id=9900"
        ),
        vec!["1"]
    );
    rt.close_and_drain().await;
}
paired!(
    sqlite_phase1_accounting_audit,
    postgres17_phase1_accounting_audit,
    audit_atomic_noop
);
