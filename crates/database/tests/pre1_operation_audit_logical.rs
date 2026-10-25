use super::*;
use cyder_database::catalog_v2::{CatalogV2PersistenceError as Error, CatalogV2Repository as Repo};
use cyder_database::provider::ProviderRepository;
use cyder_domain::{
    logical_model::capability::{
        CapabilityLogicalModelDraft, CapabilityLogicalModelMutationPlan,
        CapabilityLogicalModelRoot, CapabilityLogicalModelVersion, VersionedCapabilityLogicalModel,
    },
    model::LogicalCapabilityPolicy,
};
use provider::{count, fail_audit};

pub(super) async fn fail_business(db: &TestDatabase, version: bool, enabled: bool) {
    let (table, event) = if version {
        ("logical_model_version", "INSERT")
    } else {
        ("logical_model", "UPDATE")
    };
    let sql = match (db.backend(), enabled) {
        (DatabaseBackendKind::Sqlite, true) => format!(
            "CREATE TRIGGER logical_business_fault BEFORE {event} ON {table} BEGIN SELECT RAISE(ABORT, 'synthetic logical failure'); END;"
        ),
        (DatabaseBackendKind::Sqlite, false) => "DROP TRIGGER logical_business_fault;".into(),
        (DatabaseBackendKind::Postgres, true) => format!(
            "CREATE FUNCTION logical_business_fault() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic logical failure'; END $$; CREATE TRIGGER logical_business_fault BEFORE {event} ON {table} FOR EACH ROW EXECUTE FUNCTION logical_business_fault();"
        ),
        (DatabaseBackendKind::Postgres, false) => format!(
            "DROP TRIGGER logical_business_fault ON {table}; DROP FUNCTION logical_business_fault();"
        ),
    };
    db.execute_batch(sql).await.unwrap();
}

async fn contract(db: &TestDatabase) {
    current(db).await;
    ProviderRepository::create(db, &provider::provider(10001))
        .await
        .unwrap();
    let target = model::model();
    Repo::insert_model(db, target.clone()).await.unwrap();
    let original = VersionedCapabilityLogicalModel {
        root: CapabilityLogicalModelRoot {
            id: 40001,
            current_version_id: 40002,
            current_public_name: "IndependentLogical".into(),
            description: None,
            revision: 0,
            deleted_at: None,
            created_at: 100,
            updated_at: 100,
        },
        current: CapabilityLogicalModelVersion {
            id: 40002,
            logical_model_id: 40001,
            public_name: "IndependentLogical".into(),
            target_model_id: target.root.id,
            is_enabled: false,
            capability_policy: LogicalCapabilityPolicy::FollowTarget,
            created_at: 100,
        },
    };
    let draft = |name: &str, note: Option<&str>| CapabilityLogicalModelDraft {
        public_name: name.into(),
        target_model_id: target.root.id,
        is_enabled: false,
        capability_policy: LogicalCapabilityPolicy::FollowTarget,
        description: note.map(str::to_owned),
    };
    let financial_before = count(db, "request_record", "1=1");
    fail_audit(db, true).await;
    fail_business(db, true, true).await;
    assert!(
        Repo::insert_logical_model(db, original.clone(), &target)
            .await
            .is_err()
    );
    assert_eq!(count(db, "logical_model", "id=40001"), 0);
    assert_eq!(
        count(db, "logical_model_version", "logical_model_id=40001"),
        0
    );
    fail_business(db, true, false).await;
    Repo::insert_logical_model(db, original.clone(), &target)
        .await
        .unwrap();
    assert_eq!(Repo::get_logical_model(db, 40001).await.unwrap(), original);

    let noop = original
        .plan_update(
            0,
            40003,
            101,
            draft("IndependentLogical", None),
            &target,
            &target,
        )
        .unwrap();
    assert!(matches!(noop, CapabilityLogicalModelMutationPlan::Noop));
    assert_eq!(
        Repo::commit_logical_model(db, 40001, noop, 101)
            .await
            .unwrap(),
        None
    );
    assert_eq!(Repo::get_logical_model(db, 40001).await.unwrap(), original);
    let note = original
        .plan_update(
            0,
            40003,
            101,
            draft("IndependentLogical", Some("Note")),
            &target,
            &target,
        )
        .unwrap();
    fail_business(db, false, true).await;
    assert!(
        Repo::commit_logical_model(db, 40001, note.clone(), 101)
            .await
            .is_err()
    );
    assert_eq!(Repo::get_logical_model(db, 40001).await.unwrap(), original);
    fail_business(db, false, false).await;
    assert_eq!(
        Repo::commit_logical_model(db, 40001, note.clone(), 101)
            .await
            .unwrap(),
        None
    );
    assert!(matches!(
        Repo::commit_logical_model(db, 40001, note, 101).await,
        Err(Error::RevisionConflict)
    ));
    let noted = Repo::get_logical_model(db, 40001).await.unwrap();
    assert_eq!(noted.root.revision, 1);
    assert_eq!(noted.current, original.current);
    assert_eq!(
        count(db, "logical_model_version", "logical_model_id=40001"),
        1
    );

    let rename = noted
        .plan_update(
            1,
            40004,
            102,
            draft("RenamedLogical", Some("Note")),
            &target,
            &target,
        )
        .unwrap();
    fail_business(db, true, true).await;
    assert!(
        Repo::commit_logical_model(db, 40001, rename.clone(), 102)
            .await
            .is_err()
    );
    assert_eq!(Repo::get_logical_model(db, 40001).await.unwrap(), noted);
    assert_eq!(count(db, "logical_model_version", "id=40004"), 0);
    fail_business(db, true, false).await;
    assert_eq!(
        Repo::commit_logical_model(db, 40001, rename.clone(), 102)
            .await
            .unwrap(),
        Some(40004)
    );
    assert!(matches!(
        Repo::commit_logical_model(db, 40001, rename, 102).await,
        Err(Error::RevisionConflict)
    ));
    let renamed = Repo::get_logical_model(db, 40001).await.unwrap();
    assert_eq!(renamed.root.revision, 2);
    assert_eq!(renamed.current.public_name, "RenamedLogical");
    assert_eq!(
        count(db, "logical_model_version", "logical_model_id=40001"),
        2
    );
    assert_eq!(
        count(
            db,
            "logical_model_version",
            "id=40002 AND public_name='IndependentLogical'"
        ),
        1
    );
    let mut duplicate = original.clone();
    duplicate.root.id = 41001;
    duplicate.root.current_version_id = 41002;
    duplicate.root.current_public_name = "RenamedLogical".into();
    duplicate.current.id = 41002;
    duplicate.current.logical_model_id = 41001;
    duplicate.current.public_name = "RenamedLogical".into();
    assert!(
        Repo::insert_logical_model(db, duplicate, &target)
            .await
            .is_err()
    );
    assert_eq!(count(db, "logical_model", "id=41001"), 0);
    assert_eq!(Repo::get_logical_model(db, 40001).await.unwrap(), renamed);

    fail_business(db, false, true).await;
    assert!(Repo::delete_logical_model(db, 40001, 2, 103).await.is_err());
    assert_eq!(Repo::get_logical_model(db, 40001).await.unwrap(), renamed);
    fail_business(db, false, false).await;
    assert!(matches!(
        Repo::delete_logical_model(db, 40001, 1, 103).await,
        Err(Error::RevisionConflict)
    ));
    assert!(Repo::delete_logical_model(db, 40001, 2, 103).await.unwrap());
    let deleted = Repo::get_logical_model(db, 40001).await.unwrap();
    assert_eq!(deleted.root.deleted_at, Some(103));
    assert_eq!(deleted.root.revision, 3);
    assert_eq!(deleted.current, renamed.current);
    assert_eq!(
        count(db, "logical_model_version", "logical_model_id=40001"),
        2
    );
    assert_eq!(count(db, "request_record", "1=1"), financial_before);
    assert_eq!(count(db, "operation_audit", "1=1"), 0);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_logical_writes_ignore_log_failure_and_preserve_atomic_cas() {
    contract(&TestDatabase::new_sqlite_source16_default("logical-independent.sqlite").await).await;
}
#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL17 phase2 database"]
async fn postgres17_logical_writes_ignore_log_failure_and_preserve_atomic_cas() {
    contract(&TestDatabase::new_postgres_source16(&pg_url()).await).await;
}
