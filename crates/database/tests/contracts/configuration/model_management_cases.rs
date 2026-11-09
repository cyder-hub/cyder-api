use cyder_database::TestDatabase;
pub async fn import_atomic_matrix(database: &TestDatabase) {
    use cyder_database::catalog::CatalogRepository;
    use cyder_domain::{cost::accounting::AccountingMode, model::*};
    let runtime = database.runtime();
    let config = cyder_domain::channel::ChannelConfig::Openai(
        cyder_domain::channel::KnownApiRootConfig::default(),
    )
    .to_json()
    .unwrap()
    .replace(char::from(39), "''");
    database.execute_batch(format!("BEGIN; INSERT INTO provider(id,current_version_id,provider_key,name,revision,created_at,updated_at) VALUES(1,2,'atomic','Atomic',0,1,1),(3,4,'other','Other',0,1,1); INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_json) VALUES(2,1,TRUE,'QUEUE',1,'OPENAI','{config}'),(4,3,TRUE,'QUEUE',1,'OPENAI','{config}'); COMMIT;")).await.unwrap();
    let graph = |id: i64, profile_id: i64, provider_id: i64, public: &str, upstream: &str| {
        let version_id = id + 1000;
        (
            VersionedCapabilityModel {
                root: CapabilityModelRoot {
                    id,
                    provider_id,
                    current_version_id: version_id,
                    current_public_name: public.into(),
                    revision: 0,
                    deleted_at: None,
                    created_at: 1,
                    updated_at: 1,
                },
                current: CapabilityModelVersion {
                    id: version_id,
                    model_id: id,
                    provider_id,
                    public_name: public.into(),
                    upstream_model_name: upstream.into(),
                    is_enabled: true,
                    direct_access_enabled: true,
                    capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
                    default_image_tool_model_id: None,
                    created_at: 1,
                },
            },
            vec![VersionedModelAccountingProfile {
                root: ModelAccountingProfileRoot {
                    id: profile_id,
                    model_id: id,
                    scene: BillingScene::Conversation,
                    current_version_id: id + 2000,
                    revision: 0,
                    created_at: 1,
                    updated_at: 1,
                },
                current: ModelAccountingProfileVersion {
                    id: id + 2000,
                    profile_id,
                    model_id: id,
                    accounting_mode: AccountingMode::CostOnly,
                    rate_card_id: None,
                    created_at: 1,
                },
            }],
        )
    };
    let (first, profiles) = graph(100, 200, 1, "atomic", "atomic");
    first.validate().unwrap();
    profiles[0].validate().unwrap();
    CatalogRepository::insert_model_with_accounting_profiles(
        &runtime,
        first.clone(),
        profiles.clone(),
    )
    .await
    .unwrap();
    assert_eq!(
        CatalogRepository::get_model(&runtime, 100).await.unwrap(),
        first
    );
    assert_eq!(
        CatalogRepository::list_accounting_profiles(&runtime, Some(100))
            .await
            .unwrap(),
        profiles
    );
    // The duplicate child root fails only after the new model graph has been
    // inserted inside the transaction. Both databases must roll it back.
    let (second, collision) = graph(101, 200, 1, "rolled-back", "rolled-back");
    assert!(
        CatalogRepository::insert_model_with_accounting_profiles(&runtime, second, collision)
            .await
            .is_err()
    );
    assert!(CatalogRepository::get_model(&runtime, 101).await.is_err());
    assert!(
        CatalogRepository::list_accounting_profiles(&runtime, Some(101))
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        CatalogRepository::list_models(&runtime, false)
            .await
            .unwrap()
            .len(),
        1
    );
    // Command deduplication does not impose global or Provider-wide upstream
    // uniqueness on deliberate manual aliases or other Providers.
    for (id, pid, provider, public) in [(102, 202, 1, "manual-alias"), (103, 203, 3, "atomic")] {
        let (model, profile) = graph(id, pid, provider, public, "atomic");
        CatalogRepository::insert_model_with_accounting_profiles(&runtime, model, profile)
            .await
            .unwrap();
    }
    assert_eq!(
        CatalogRepository::list_models(&runtime, false)
            .await
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        CatalogRepository::list_accounting_profiles(&runtime, None)
            .await
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        CatalogRepository::current_model_directory_names(&runtime, 1)
            .await
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        CatalogRepository::current_model_directory_names(&runtime, 3)
            .await
            .unwrap()
            .len(),
        1
    );
}

pub async fn batch_cas_matrix(database: &TestDatabase) {
    use cyder_database::catalog::{CatalogPersistenceError, CatalogRepository};
    use cyder_domain::{
        cost::{accounting::AccountingMode, rate_card::CurrencyCode},
        model::*,
    };
    import_atomic_matrix(database).await;
    let runtime = database.runtime();
    let original = CatalogRepository::get_model(&runtime, 100).await.unwrap();
    let profiles = CatalogRepository::list_accounting_profiles(&runtime, None)
        .await
        .unwrap();
    let draft = CapabilityModelDraft {
        public_name: original.current.public_name.clone(),
        upstream_model_name: original.current.upstream_model_name.clone(),
        is_enabled: false,
        direct_access_enabled: false,
        capabilities: original.current.capabilities.clone(),
        default_image_tool_model_id: original.current.default_image_tool_model_id,
    };
    let plan = original.plan_update(0, 1200, 2, draft).unwrap();
    CatalogRepository::commit_model_with_accounting_profiles(
        &runtime,
        100,
        plan.clone(),
        vec![],
        2,
    )
    .await
    .unwrap();
    assert!(matches!(
        CatalogRepository::commit_model_with_accounting_profiles(&runtime, 100, plan, vec![], 2)
            .await,
        Err(CatalogPersistenceError::RevisionConflict)
    ));
    let saved = CatalogRepository::get_model(&runtime, 100).await.unwrap();
    assert_eq!(saved.root.revision, 1);
    assert!(!saved.current.is_enabled && !saved.current.direct_access_enabled);
    assert_eq!(saved.current.public_name, original.current.public_name);
    assert_eq!(
        saved.current.upstream_model_name,
        original.current.upstream_model_name
    );
    assert_eq!(saved.current.capabilities, original.current.capabilities);
    assert_eq!(
        CatalogRepository::list_accounting_profiles(&runtime, None)
            .await
            .unwrap(),
        profiles
    );
    let noop = saved
        .plan_update(
            1,
            1201,
            3,
            CapabilityModelDraft {
                public_name: saved.current.public_name.clone(),
                upstream_model_name: saved.current.upstream_model_name.clone(),
                is_enabled: false,
                direct_access_enabled: false,
                capabilities: saved.current.capabilities.clone(),
                default_image_tool_model_id: saved.current.default_image_tool_model_id,
            },
        )
        .unwrap();
    assert!(matches!(noop, CapabilityModelMutationPlan::Noop));
    assert_eq!(
        CatalogRepository::commit_model_with_accounting_profiles(&runtime, 100, noop, vec![], 3)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        CatalogRepository::get_model(&runtime, 100).await.unwrap(),
        saved
    );
    use cyder_domain::cost::rate_card::*;
    let payload=ValidatedPricingPayload::try_new(BillingScene::Conversation,None,serde_json::from_value(serde_json::json!({"standard":{"tier_mode":"NONE","base":{"min_basis_quantity":0,"items":[{"selector":{"kind":"REQUEST_COUNT"},"unit_price":{"mode":"FLAT","amount_picos":5},"charge_trigger":"UPSTREAM_DISPATCHED"}]},"tiers":[]},"scheduled":null})).unwrap()).unwrap();
    cyder_database::catalog::rate_card::RateCardPricingRepository::insert_with_initial_version(
        &runtime,
        RateCardAggregate {
            root: RateCardRoot {
                id: 3000,
                name_key: "batch".into(),
                name: "Batch".into(),
                description: None,
                scene: BillingScene::Conversation,
                currency_code: CurrencyCode::parse("USD").unwrap(),

                revision: 0,
                created_at: 1,
                updated_at: 1,
            },
            versions: vec![RateCardVersion {
                id: 3001,
                rate_card_id: 3000,
                effective_from: 1,

                pricing_payload: payload.canonical().into(),
                schedule_id: None,

                cancelled_at: None,
                cancellation_reason: None,
                created_at: 1,
            }],
        },
        2,
    )
    .await
    .unwrap();
    let first = profiles
        .iter()
        .find(|profile| profile.root.model_id == 100)
        .unwrap();
    // A collision in version insertion occurs after the root CAS; the transaction
    // must restore the root on both SQL backends.
    let collision = first
        .plan_update(
            0,
            2102,
            2,
            ModelAccountingProfileDraft {
                accounting_mode: AccountingMode::ValuationOnly,
                rate_card_id: None,
            },
        )
        .unwrap();
    assert!(
        CatalogRepository::commit_accounting_profile(&runtime, collision, 2)
            .await
            .is_err()
    );
    assert_eq!(
        CatalogRepository::list_accounting_profiles(&runtime, Some(100))
            .await
            .unwrap()[0],
        *first
    );
    let mut current = first.clone();
    for (index, mode) in AccountingMode::ALL.into_iter().enumerate() {
        let now = 3 + index as i64;
        let draft = ModelAccountingProfileDraft {
            accounting_mode: mode,
            rate_card_id: Some(3000),
        };
        draft.validate_admin_binding().unwrap();
        let plan = current
            .plan_update(current.root.revision, 2200 + index as i64, now, draft)
            .unwrap();
        CatalogRepository::commit_accounting_profile(&runtime, plan.clone(), now)
            .await
            .unwrap();
        assert!(matches!(
            CatalogRepository::commit_accounting_profile(&runtime, plan, now).await,
            Err(CatalogPersistenceError::RevisionConflict)
        ));
        current = CatalogRepository::list_accounting_profiles(&runtime, Some(100))
            .await
            .unwrap()
            .remove(0);
        assert_eq!(current.current.accounting_mode, mode);
        assert_eq!(current.current.rate_card_id, Some(3000));
        assert_eq!(current.root.revision, index as i64 + 1);
        assert_eq!(current.current.id, 2200 + index as i64);
        assert_eq!(
            CatalogRepository::get_model(&runtime, 100).await.unwrap(),
            saved
        );
    }
    let noop = current
        .plan_update(
            current.root.revision,
            2300,
            10,
            ModelAccountingProfileDraft {
                accounting_mode: current.current.accounting_mode,
                rate_card_id: current.current.rate_card_id,
            },
        )
        .unwrap();
    assert_eq!(
        CatalogRepository::commit_accounting_profile(&runtime, noop, 10)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        CatalogRepository::list_accounting_profiles(&runtime, Some(100))
            .await
            .unwrap()[0],
        current
    );
    for model_id in [102, 103] {
        assert_eq!(
            CatalogRepository::list_accounting_profiles(&runtime, Some(model_id))
                .await
                .unwrap()[0],
            *profiles
                .iter()
                .find(|profile| profile.root.model_id == model_id)
                .unwrap()
        );
    }
}

#[tokio::test]
async fn sqlite_default_import_model_and_profile_are_atomic_without_upstream_unique_constraints() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    let database = resource.repository().await;
    import_atomic_matrix(&database).await;
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_batch_model_and_profile_cas_preserve_unselected_fields_and_rollback() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    let database = resource.repository().await;
    batch_cas_matrix(&database).await;
    database.runtime().close_and_drain().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sqlite_profile_commit_waits_for_an_independent_writer_before_reading_its_snapshot() {
    use cyder_database::catalog::CatalogRepository;
    use cyder_domain::{cost::accounting::AccountingMode, model::ModelAccountingProfileDraft};
    use diesel::Connection;
    use diesel::connection::SimpleConnection;
    let mut resource = crate::bootstrap::Fixture::new(false);
    let database = resource.repository().await;
    import_atomic_matrix(&database).await;
    database
        .execute_batch("CREATE TABLE pre1_competing_writer (id INTEGER PRIMARY KEY);")
        .await
        .unwrap();
    let profile = CatalogRepository::list_accounting_profiles(&database.runtime(), Some(100))
        .await
        .unwrap()
        .remove(0);
    let plan = profile
        .plan_update(
            0,
            2400,
            10,
            ModelAccountingProfileDraft {
                accounting_mode: AccountingMode::ValuationOnly,
                rate_card_id: None,
            },
        )
        .unwrap();
    let (held_tx, held_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let path = database.database_url().to_string();
    let writer = std::thread::spawn(move || {
        let mut connection = diesel::SqliteConnection::establish(&path).unwrap();
        connection.batch_execute("PRAGMA busy_timeout=5000; BEGIN IMMEDIATE; INSERT INTO pre1_competing_writer VALUES(1);").unwrap();
        held_tx.send(()).unwrap();
        release_rx.recv().unwrap();
        connection.batch_execute("COMMIT;").unwrap();
    });
    held_rx.await.unwrap();
    let runtime = database.runtime();
    let update = tokio::spawn(async move {
        CatalogRepository::commit_accounting_profile(&runtime, plan, 10).await
    });
    // A deferred read-then-write transaction fails its lock upgrade here.
    // The existing immediate-write entry waits before taking its read snapshot.
    tokio::time::sleep(std::time::Duration::from_millis(75)).await;
    let pending = !update.is_finished();
    release_tx.send(()).unwrap();
    let outcome = update.await.unwrap();
    writer.join().unwrap();
    assert!(
        pending,
        "profile transaction must wait for the independent writer"
    );
    assert_eq!(outcome.unwrap(), Some(2400));
    let saved = CatalogRepository::list_accounting_profiles(&database.runtime(), Some(100))
        .await
        .unwrap();
    assert_eq!(saved[0].root.revision, 1);
    assert_eq!(
        saved[0].current.accounting_mode,
        AccountingMode::ValuationOnly
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_default_import_model_and_profile_are_atomic_without_upstream_unique_constraints()
 {
    let mut resource = crate::bootstrap::Fixture::new(true);
    let database = resource.repository().await;
    import_atomic_matrix(&database).await;
    database.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_batch_model_and_profile_cas_preserve_unselected_fields_and_rollback() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    let database = resource.repository().await;
    batch_cas_matrix(&database).await;
    database.runtime().close_and_drain().await;
}
