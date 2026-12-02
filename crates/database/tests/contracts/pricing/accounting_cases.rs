use crate::support as fixture;
use cyder_database::{
    TestDatabase,
    catalog::{CatalogPersistenceError as Error, CatalogRepository as Repo},
    provider::{NewProvider, ProviderRepository},
    runtime::DatabaseBackendKind,
};
use cyder_domain::{
    channel::{ChannelConfig, ChannelType, KnownApiRootConfig},
    cost::{accounting::AccountingMode, rate_card::*},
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
    let pricing = ValidatedPricingPayload::try_new(
        scene,
        None,
        PricingPayload {
            standard: Some(PriceProfile {
                tier_mode: TierMode::None,
                base: PriceBand {
                    min_basis_quantity: 0,
                    items: vec![PriceItem {
                        selector: PriceSelector::RequestCount,
                        unit_price: UnitPrice::Flat { amount_picos: 1 },
                        charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
                    }],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    cyder_database::catalog::rate_card::RateCardPricingRepository::insert_with_initial_version(
        &db.runtime(),
        RateCardAggregate {
            root: RateCardRoot {
                id,
                name_key: format!("card {id}"),
                name: format!("Card {id}"),
                description: None,
                scene,
                currency_code: CurrencyCode::parse("USD").unwrap(),
                revision: 0,
                created_at: NOW,
                updated_at: NOW,
            },
            versions: vec![RateCardVersion {
                id: id + 1,
                rate_card_id: id,
                effective_from: NOW,
                schedule_id: None,
                pricing_payload: pricing.canonical().into(),
                cancelled_at: None,
                cancellation_reason: None,
                created_at: NOW,
            }],
        },
        NOW,
    )
    .await
    .unwrap();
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
async fn binding_identity_and_rebinding(db: TestDatabase) {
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
    use cyder_database::catalog::rate_card::RateCardPricingRepository as Cards;
    let mut root = Cards::get(&rt, 400, NOW + 2).await.unwrap().root;
    root.revision = 1;
    root.updated_at = NOW + 2;
    root.description = Some("Metadata update".into());
    Cards::update_root(&rt, root, 0, NOW + 2).await.unwrap();
    // The retained nullable storage column has no current binding meaning.
    db.execute_batch(format!(
        "UPDATE rate_card SET archived_at={} WHERE id=400",
        NOW + 2
    ))
    .await
    .unwrap();
    assert!(
        serde_json::to_value(Cards::get(&rt, 400, NOW + 2).await.unwrap().root)
            .unwrap()
            .get("archived_at")
            .is_none()
    );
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
    assert_eq!(
        Repo::commit_accounting_profile(&rt, plan, NOW + 5)
            .await
            .unwrap(),
        Some(103)
    );
    let rebound = Repo::get_accounting_profile(&rt, 30).await.unwrap();
    assert_eq!(rebound.root.revision, before.root.revision + 1);
    assert_eq!(rebound.current.rate_card_id, Some(400));
    assert_eq!(rebound.current.accounting_mode, AccountingMode::CostOnly);
    rt.close_and_drain().await;
}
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
async fn independent_log_atomicity_and_noop(db: TestDatabase) {
    setup(&db).await;
    let rt = db.runtime();
    let first = Repo::get_accounting_profile(&rt, 30).await.unwrap();
    let log_fault = match db.backend() {
        DatabaseBackendKind::Sqlite => {
            "CREATE TRIGGER accounting_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT, 'synthetic log failure'); END;"
        }
        DatabaseBackendKind::Postgres => {
            "CREATE FUNCTION accounting_log_fault() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic log failure'; END $$; CREATE TRIGGER accounting_log_fault BEFORE INSERT ON operation_audit FOR EACH ROW EXECUTE FUNCTION accounting_log_fault();"
        }
    };
    db.execute_batch(log_fault).await.unwrap();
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
    let version_fault = match db.backend() {
        DatabaseBackendKind::Sqlite => {
            "CREATE TRIGGER accounting_version_fault BEFORE INSERT ON model_billing_profile_version BEGIN SELECT RAISE(ABORT, 'synthetic version failure'); END;"
        }
        DatabaseBackendKind::Postgres => {
            "CREATE FUNCTION accounting_version_fault() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic version failure'; END $$; CREATE TRIGGER accounting_version_fault BEFORE INSERT ON model_billing_profile_version FOR EACH ROW EXECUTE FUNCTION accounting_version_fault();"
        }
    };
    db.execute_batch(version_fault).await.unwrap();
    assert!(
        Repo::commit_accounting_profile(&rt, plan.clone(), NOW + 1)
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
    let noop = first
        .plan_update(0, 0, NOW + 1, ModelAccountingProfileDraft::default())
        .unwrap();
    assert_eq!(
        Repo::commit_accounting_profile(&rt, noop.clone(), NOW + 1)
            .await
            .unwrap(),
        None
    );
    let drop_fault = match db.backend() {
        DatabaseBackendKind::Sqlite => "DROP TRIGGER accounting_version_fault;",
        DatabaseBackendKind::Postgres => {
            "DROP TRIGGER accounting_version_fault ON model_billing_profile_version; DROP FUNCTION accounting_version_fault();"
        }
    };
    db.execute_batch(drop_fault).await.unwrap();
    let mut forged = plan.clone();
    if let ModelAccountingProfileMutationPlan::AppendVersion {
        ref mut version, ..
    } = forged
    {
        version.model_id = 99999;
    }
    assert!(
        Repo::commit_accounting_profile(&rt, forged, NOW + 1)
            .await
            .is_err()
    );
    assert_eq!(Repo::get_accounting_profile(&rt, 30).await.unwrap(), first);
    Repo::commit_accounting_profile(&rt, plan, NOW + 1)
        .await
        .unwrap();
    assert!(matches!(
        Repo::commit_accounting_profile(&rt, noop, NOW + 1).await,
        Err(Error::RevisionConflict)
    ));
    let saved = Repo::get_accounting_profile(&rt, 30).await.unwrap();
    assert_eq!(saved.root.revision, 1);
    assert_eq!(saved.current.id, 100);
    assert_eq!(saved.current.accounting_mode, AccountingMode::ValuationOnly);
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit"
        ),
        vec!["0"]
    );
    rt.close_and_drain().await;
}
#[tokio::test]
async fn sqlite_accounting_modes() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    modes_history_noop(resource.repository().await).await;
}
#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_accounting_modes() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    modes_history_noop(resource.repository().await).await;
}
#[tokio::test]
async fn sqlite_accounting_binding() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    binding_identity_and_rebinding(resource.repository().await).await;
}
#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_accounting_binding() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    binding_identity_and_rebinding(resource.repository().await).await;
}
#[tokio::test]
async fn sqlite_accounting_cas() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    concurrency(resource.repository().await).await;
}
#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_accounting_cas() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    concurrency(resource.repository().await).await;
}
#[tokio::test]
async fn sqlite_accounting_identity() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    immutable_identity(resource.repository().await).await;
}
#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_accounting_identity() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    immutable_identity(resource.repository().await).await;
}
#[tokio::test]
async fn sqlite_accounting_logging_failure_and_atomic_noop() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    independent_log_atomicity_and_noop(resource.repository().await).await;
}
#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_accounting_logging_failure_and_atomic_noop() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    independent_log_atomicity_and_noop(resource.repository().await).await;
}
