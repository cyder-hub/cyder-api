use super::*;
use cyder_database::{
    catalog_v2::{CatalogV2PersistenceError as Error, CatalogV2Repository as Repo},
    provider::ProviderRepository,
};
use cyder_domain::{
    cost::accounting::AccountingMode,
    model::{
        CapabilityModelDraft, CapabilityModelMutationPlan, ModelAccountingProfileDraft,
        ModelAccountingProfileMutationPlan,
    },
};
use provider::count;

pub(super) async fn fail_business(db: &TestDatabase, table: &str, event: &str, enabled: bool) {
    let name = format!("model_business_fault_{table}_{}", event.to_lowercase());
    let sql = match (db.backend(), enabled) {
        (DatabaseBackendKind::Sqlite, true) => format!(
            "CREATE TRIGGER {name} BEFORE {event} ON {table} BEGIN SELECT RAISE(ABORT, 'synthetic model failure'); END;"
        ),
        (DatabaseBackendKind::Sqlite, false) => format!("DROP TRIGGER {name};"),
        (DatabaseBackendKind::Postgres, true) => format!(
            "CREATE FUNCTION {name}() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic model failure'; END $$; CREATE TRIGGER {name} BEFORE {event} ON {table} FOR EACH ROW EXECUTE FUNCTION {name}();"
        ),
        (DatabaseBackendKind::Postgres, false) => {
            format!("DROP TRIGGER {name} ON {table}; DROP FUNCTION {name}();")
        }
    };
    db.execute_batch(sql).await.unwrap();
}

pub(super) async fn run(db: &TestDatabase) {
    ProviderRepository::create(db, &provider::provider(10001))
        .await
        .unwrap();
    let initial = model::model();
    let profile = model::profile();
    let request_count = count(db, "request_record", "1=1");
    fail_business(db, "operation_audit", "INSERT", true).await;
    fail_business(db, "model_billing_profile_version", "INSERT", true).await;
    assert!(
        Repo::insert_model_with_accounting_profiles(db, initial.clone(), vec![profile.clone()])
            .await
            .is_err()
    );
    for (table, filter) in [
        ("model", "id=30001"),
        ("model_version", "model_id=30001"),
        ("model_billing_profile", "model_id=30001"),
        ("model_billing_profile_version", "model_id=30001"),
    ] {
        assert_eq!(
            count(db, table, filter),
            0,
            "{table} must roll back with the actual profile version failure"
        );
    }
    fail_business(db, "model_billing_profile_version", "INSERT", false).await;
    assert!(matches!(
        Repo::insert_model_with_accounting_profiles(db, initial.clone(), vec![]).await,
        Err(Error::InvalidBinding)
    ));
    let mut wrong = profile.clone();
    wrong.root.model_id = 99999;
    wrong.current.model_id = 99999;
    assert!(matches!(
        Repo::insert_model_with_accounting_profiles(db, initial.clone(), vec![wrong]).await,
        Err(Error::InvalidBinding)
    ));
    Repo::insert_model_with_accounting_profiles(db, initial.clone(), vec![profile.clone()])
        .await
        .unwrap();
    assert_eq!(Repo::get_model(db, 30001).await.unwrap(), initial);
    assert_eq!(
        Repo::get_accounting_profile(db, 32001).await.unwrap(),
        profile
    );
    let plan = initial
        .plan_update(
            0,
            30003,
            101,
            CapabilityModelDraft {
                public_name: initial.current.public_name.clone(),
                upstream_model_name: initial.current.upstream_model_name.clone(),
                is_enabled: false,
                direct_access_enabled: true,
                capabilities: initial.current.capabilities.clone(),
                default_image_tool_model_id: None,
            },
        )
        .unwrap();
    fail_business(db, "model_version", "INSERT", true).await;
    assert!(
        Repo::commit_model_with_accounting_profiles(db, 30001, plan.clone(), vec![], 101)
            .await
            .is_err()
    );
    assert_eq!(Repo::get_model(db, 30001).await.unwrap(), initial);
    assert_eq!(count(db, "model_version", "id=30003"), 0);
    fail_business(db, "model_version", "INSERT", false).await;
    assert_eq!(
        Repo::commit_model_with_accounting_profiles(db, 30001, plan.clone(), vec![], 101)
            .await
            .unwrap(),
        Some(30003)
    );
    assert!(matches!(
        Repo::commit_model_with_accounting_profiles(db, 30001, plan, vec![], 101).await,
        Err(Error::RevisionConflict)
    ));
    let changed = Repo::get_model(db, 30001).await.unwrap();
    assert_eq!(changed.root.revision, 1);
    assert!(!changed.current.is_enabled);
    assert_eq!(
        Repo::commit_model_with_accounting_profiles(
            db,
            30001,
            CapabilityModelMutationPlan::Noop,
            vec![],
            101
        )
        .await
        .unwrap(),
        None
    );
    assert_eq!(Repo::get_model(db, 30001).await.unwrap(), changed);
    assert_eq!(
        count(db, "model_version", "id=30002 AND is_enabled=TRUE"),
        1
    );

    let profile_plan = profile
        .plan_update(
            0,
            32003,
            101,
            ModelAccountingProfileDraft {
                accounting_mode: AccountingMode::ValuationOnly,
                rate_card_id: None,
            },
        )
        .unwrap();
    fail_business(db, "model_billing_profile_version", "INSERT", true).await;
    assert!(
        Repo::commit_accounting_profile(db, profile_plan.clone(), 101)
            .await
            .is_err()
    );
    assert_eq!(
        Repo::get_accounting_profile(db, 32001).await.unwrap(),
        profile
    );
    assert_eq!(count(db, "model_billing_profile_version", "id=32003"), 0);
    fail_business(db, "model_billing_profile_version", "INSERT", false).await;
    let mut forged = profile_plan.clone();
    if let ModelAccountingProfileMutationPlan::AppendVersion {
        ref mut version, ..
    } = forged
    {
        version.model_id = 99999;
    }
    assert!(
        Repo::commit_accounting_profile(db, forged, 101)
            .await
            .is_err()
    );
    assert_eq!(
        Repo::get_accounting_profile(db, 32001).await.unwrap(),
        profile
    );
    assert_eq!(
        Repo::commit_accounting_profile(db, profile_plan.clone(), 101)
            .await
            .unwrap(),
        Some(32003)
    );
    assert!(matches!(
        Repo::commit_accounting_profile(db, profile_plan, 101).await,
        Err(Error::RevisionConflict)
    ));
    let current = Repo::get_accounting_profile(db, 32001).await.unwrap();
    assert_eq!(current.root.revision, 1);
    assert_eq!(
        current.current.accounting_mode,
        AccountingMode::ValuationOnly
    );
    let noop = current
        .plan_update(
            1,
            32004,
            102,
            ModelAccountingProfileDraft {
                accounting_mode: AccountingMode::ValuationOnly,
                rate_card_id: None,
            },
        )
        .unwrap();
    assert_eq!(
        Repo::commit_accounting_profile(db, noop, 102)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        Repo::get_accounting_profile(db, 32001).await.unwrap(),
        current
    );
    assert_eq!(
        count(db, "model_billing_profile_version", "model_id=30001"),
        2
    );
    assert_eq!(count(db, "request_record", "1=1"), request_count);
    assert_eq!(count(db, "operation_audit", "1=1"), 0);
}
async fn contract(db: &TestDatabase) {
    current(db).await;
    run(db).await;
    // Live Logical Model references still prevent physical-model deletion.
    let target = Repo::get_model(db, 30001).await.unwrap();
    let logical = cyder_domain::logical_model::capability::VersionedCapabilityLogicalModel {
        root: cyder_domain::logical_model::capability::CapabilityLogicalModelRoot {
            id: 40001,
            current_version_id: 40002,
            current_public_name: "BoundLogical".into(),
            description: None,
            revision: 0,
            deleted_at: None,
            created_at: 102,
            updated_at: 102,
        },
        current: cyder_domain::logical_model::capability::CapabilityLogicalModelVersion {
            id: 40002,
            logical_model_id: 40001,
            public_name: "BoundLogical".into(),
            target_model_id: 30001,
            is_enabled: false,
            capability_policy: cyder_domain::model::LogicalCapabilityPolicy::FollowTarget,
            created_at: 102,
        },
    };
    Repo::insert_logical_model(db, logical, &target)
        .await
        .unwrap();
    assert!(matches!(
        Repo::delete_model(db, 30001, 1, 103).await,
        Err(Error::InvalidBinding)
    ));
    Repo::delete_logical_model(db, 40001, 0, 103).await.unwrap();
    fail_business(db, "model", "UPDATE", true).await;
    assert!(Repo::delete_model(db, 30001, 1, 104).await.is_err());
    assert_eq!(Repo::get_model(db, 30001).await.unwrap(), target);
    fail_business(db, "model", "UPDATE", false).await;
    assert!(matches!(
        Repo::delete_model(db, 30001, 0, 104).await,
        Err(Error::RevisionConflict)
    ));
    Repo::delete_model(db, 30001, 1, 104).await.unwrap();
    let deleted = Repo::get_model(db, 30001).await.unwrap();
    assert_eq!(deleted.root.deleted_at, Some(104));
    assert_eq!(deleted.root.revision, 2);
    assert_eq!(deleted.current, target.current);
    assert_eq!(
        Repo::list_accounting_profiles(db, Some(30001))
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(count(db, "operation_audit", "1=1"), 0);
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_model_profiles_ignore_log_failure_and_preserve_business_atomicity() {
    contract(&TestDatabase::new_sqlite_source16_default("model-business.sqlite").await).await;
}
#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL17 phase2 database"]
async fn postgres17_model_profiles_ignore_log_failure_and_preserve_business_atomicity() {
    contract(&TestDatabase::new_postgres_source16(&pg_url()).await).await;
}
