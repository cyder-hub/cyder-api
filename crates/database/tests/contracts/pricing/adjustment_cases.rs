use crate::support as fixture;
use cyder_database::{
    TestDatabase,
    catalog::{CatalogPersistenceError as Error, CatalogRepository as Repo},
    runtime::DatabaseBackendKind,
};
use cyder_domain::cost::pricing_adjustment::PricingAdjustment;
const NOW: i64 = 1_800_000_000_000;
const AT: i64 = NOW + 1000;
pub(super) async fn seed(db: &TestDatabase) {
    use cyder_database::provider::{NewProvider, ProviderRepository};
    use cyder_domain::{
        channel::{ChannelConfig, ChannelType, KnownApiRootConfig},
        enums::ProviderApiKeyMode,
        model::*,
    };
    ProviderRepository::create(
        db,
        &NewProvider {
            id: 1,
            provider_key: "adjustments".into(),
            name: "Adjustments".into(),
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
    Repo::insert_model(
        db,
        VersionedCapabilityModel {
            root: CapabilityModelRoot {
                id: 22,
                provider_id: 1,
                current_version_id: 23,
                current_public_name: "adjustment-model".into(),
                revision: 0,
                deleted_at: None,
                created_at: NOW,
                updated_at: NOW,
            },
            current: CapabilityModelVersion {
                id: 23,
                model_id: 22,
                provider_id: 1,
                public_name: "adjustment-model".into(),
                upstream_model_name: "upstream".into(),
                is_enabled: true,
                direct_access_enabled: true,
                capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
                default_image_tool_model_id: None,
                created_at: NOW,
            },
        },
    )
    .await
    .unwrap();
}
async fn reference(db: &TestDatabase, adjustment: i64, tool: bool) {
    db.execute_transactional_fixture_batch(format!("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch) VALUES(1,'adjustment_owner','Owner',TRUE,0,1,1,'user','$argon2id$synthetic-verifier','11111111-1111-4111-8111-111111111111');
        INSERT INTO api_key(id,user_id,name,is_enabled,revision,created_at,updated_at) VALUES(10,1,'Key',TRUE,0,1,1);
        INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,created_at) VALUES(11,10,'synthetic-hash','mask',1);
        INSERT INTO request_record(record_id,request_id,user_id,api_key_id,api_key_credential_id,operation,downstream_protocol,status,visibility,upstream_outcome,actual_response_mode,received_at,persisted_at,total_duration_ms,request_source)
        VALUES(1000,'aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa',1,10,11,'CONVERSATION','OPENAI','ERROR','not_visible','NOT_DISPATCHED','NOT_FORMED',{AT},{AT}+1,1,'STANDARD');
        INSERT INTO request_record_data(request_record_id,primary_pricing_status,primary_cost_status,primary_wallet_settlement_status,request_transform_status,response_transform_status,detail_json,billing_json,pricing_adjustment_id)
        VALUES(1000,'NOT_BILLABLE','NOT_BILLABLE','NOT_REQUIRED','NOT_EXECUTED','NOT_EXECUTED','{{}}','{{}}',{})",if tool {"NULL".into()} else {adjustment.to_string()})).await.unwrap();
    if tool {
        for ordinal in 0..8 {
            db.execute_batch(format!("INSERT INTO request_record_tool(request_record_id,tool_ordinal,tool_kind,pricing_status,cost_status,wallet_settlement_status,detail_json,billing_json,pricing_adjustment_id)
                VALUES(1000,{ordinal},'SEARCH','NOT_BILLABLE','NOT_BILLABLE','NOT_REQUIRED','{{}}','{{}}',{})",if ordinal==7 {adjustment.to_string()} else {"NULL".into()})).await.unwrap();
        }
    }
}
async fn raw_overlap(db: TestDatabase) {
    seed(&db).await;
    db.execute_batch(format!("INSERT INTO pricing_adjustment(id,model_id,name,factor_permille,starts_at,ends_at,created_at) VALUES(24000,22,'First',0,{NOW}+100,{NOW}+200,{NOW})")).await.unwrap();
    let overlap=db.execute_batch(format!("INSERT INTO pricing_adjustment(id,model_id,name,factor_permille,starts_at,ends_at,created_at) VALUES(24001,22,'Overlap',1000,{NOW}+150,{NOW}+250,{NOW})")).await;
    assert!(
        overlap.is_err(),
        "Current database must reject overlapping intervals through raw SQL"
    );
    let make = |id| PricingAdjustment {
        id,
        model_id: 22,
        name: format!("Concurrent {id}"),
        description: None,
        factor_permille: 1000,
        starts_at: NOW + 300,
        ends_at: NOW + 500,
        stopped_at: None,
        created_at: NOW,
    };
    let (a, b) = tokio::join!(
        cyder_database::catalog::CatalogRepository::insert_adjustment(&db, make(24002)),
        cyder_database::catalog::CatalogRepository::insert_adjustment(&db, make(24003))
    );
    let results = [a, b];
    assert_eq!(
        results.iter().filter(|r| r.is_ok()).count(),
        1,
        "{results:?}"
    );
    assert_eq!(
        results
            .iter()
            .filter(|r| matches!(
                r,
                Err(cyder_database::catalog::CatalogPersistenceError::InvalidBinding)
            ))
            .count(),
        1,
        "{results:?}"
    );
    db.runtime().close_and_drain().await;
}
fn adjustment(id: i64, start: i64, end: i64) -> PricingAdjustment {
    PricingAdjustment {
        id,
        model_id: 22,
        name: format!("Adjustment {id}"),
        description: Some("Synthetic".into()),
        factor_permille: 500,
        starts_at: start,
        ends_at: end,
        stopped_at: None,
        created_at: NOW,
    }
}
async fn lifecycle(db: TestDatabase) {
    seed(&db).await;
    let original_revision = fixture::rows(
        &db,
        "SELECT CAST(revision AS TEXT) AS value FROM model WHERE id=22",
    );
    Repo::insert_adjustment(&db, adjustment(24100, NOW + 100, NOW + 200))
        .await
        .unwrap();
    for at in [NOW + 99, NOW + 200, NOW + 201] {
        assert!(matches!(
            Repo::stop_adjustment(&db, 24100, at).await,
            Err(Error::InvalidBinding)
        ));
    }
    assert!(matches!(
        Repo::delete_adjustment(&db, 24100, NOW + 100).await,
        Err(Error::InvalidBinding)
    ));
    for update in [
        "id=24101",
        "model_id=999999",
        "name='Changed'",
        "description='Changed'",
        "factor_permille=0",
        "starts_at=starts_at+1",
        "ends_at=ends_at+1",
        "created_at=created_at-1",
    ] {
        assert!(
            db.execute_batch(format!(
                "UPDATE pricing_adjustment SET {update} WHERE id=24100"
            ))
            .await
            .is_err(),
            "{update}"
        );
    }
    Repo::stop_adjustment(&db, 24100, NOW + 100).await.unwrap();
    assert!(matches!(
        Repo::stop_adjustment(&db, 24100, NOW + 101).await,
        Err(Error::InvalidBinding)
    ));
    // Even a clock rollback cannot erase a stopped historical configuration.
    assert!(matches!(
        Repo::delete_adjustment(&db, 24100, NOW).await,
        Err(Error::InvalidBinding)
    ));
    for update in ["stopped_at=NULL", "stopped_at=stopped_at+1"] {
        assert!(
            db.execute_batch(format!(
                "UPDATE pricing_adjustment SET {update} WHERE id=24100"
            ))
            .await
            .is_err()
        );
    }
    Repo::insert_adjustment(&db, adjustment(24102, NOW + 300, NOW + 400))
        .await
        .unwrap();
    Repo::delete_adjustment(&db, 24102, NOW + 299)
        .await
        .unwrap();
    for (id, factor, start, end, stopped) in [
        (24110, -1, NOW + 500, NOW + 600, "NULL"),
        (24111, 1_000_001, NOW + 500, NOW + 600, "NULL"),
        (24112, 1000, NOW - 1, NOW + 600, "NULL"),
        (24113, 1000, NOW + 500, NOW + 500, "NULL"),
        (24114, 1000, NOW + 500, NOW + 600, "1800000000500"),
    ] {
        assert!(db.execute_batch(format!("INSERT INTO pricing_adjustment(id,model_id,name,factor_permille,starts_at,ends_at,stopped_at,created_at) VALUES({id},22,'Invalid {id}',{factor},{start},{end},{stopped},{NOW})")).await.is_err(),"{id}");
    }
    Repo::insert_adjustment(&db, adjustment(24120, NOW + 700, NOW + 800))
        .await
        .unwrap();
    let (a, b, read) = tokio::join!(
        Repo::stop_adjustment(&db, 24120, NOW + 750),
        Repo::stop_adjustment(&db, 24120, NOW + 751),
        Repo::list_adjustments(&db, Some(22))
    );
    assert_eq!(
        [&a, &b].iter().filter(|r| r.is_ok()).count(),
        1,
        "{a:?} {b:?}"
    );
    assert_eq!(
        [&a, &b]
            .iter()
            .filter(|r| matches!(r, Err(Error::InvalidBinding)))
            .count(),
        1,
        "{a:?} {b:?}"
    );
    read.unwrap();
    Repo::insert_adjustment(&db, adjustment(24121, NOW + 900, NOW + 1000))
        .await
        .unwrap();
    let (a, b) = tokio::join!(
        Repo::delete_adjustment(&db, 24121, NOW),
        Repo::delete_adjustment(&db, 24121, NOW)
    );
    assert_eq!(
        [&a, &b].iter().filter(|r| r.is_ok()).count(),
        1,
        "{a:?} {b:?}"
    );
    assert_eq!(
        [&a, &b]
            .iter()
            .filter(|r| matches!(r, Err(Error::InvalidBinding)))
            .count(),
        1,
        "{a:?} {b:?}"
    );
    let sql = |id| {
        format!(
            "INSERT INTO pricing_adjustment(id,model_id,name,factor_permille,starts_at,ends_at,created_at) VALUES({id},22,'Raw {id}',1000,{NOW}+1100,{NOW}+1200,{NOW})"
        )
    };
    let (a, b) = tokio::join!(db.execute_batch(sql(24122)), db.execute_batch(sql(24123)));
    assert_eq!(
        [&a, &b].iter().filter(|r| r.is_ok()).count(),
        1,
        "{a:?} {b:?}"
    );
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT CAST(revision AS TEXT) AS value FROM model WHERE id=22"
        ),
        original_revision
    );
    db.runtime().close_and_drain().await;
}
async fn referenced_and_independent_log(db: TestDatabase) {
    seed(&db).await;
    Repo::insert_adjustment(&db, adjustment(24200, AT - 100, AT + 100))
        .await
        .unwrap();
    reference(&db, 24200, false).await;
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record_data WHERE pricing_adjustment_id=24200"
        ),
        ["1"]
    );
    assert!(matches!(
        Repo::delete_adjustment(&db, 24200, AT - 200).await,
        Err(Error::InvalidBinding)
    ));
    Repo::insert_adjustment(&db, adjustment(24201, NOW + 2000, NOW + 3000))
        .await
        .unwrap();
    let log_fault = match db.backend() {
        DatabaseBackendKind::Sqlite => {
            "CREATE TRIGGER adjustment_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT, 'synthetic log failure'); END;"
        }
        DatabaseBackendKind::Postgres => {
            "CREATE FUNCTION adjustment_log_fault() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic log failure'; END $$; CREATE TRIGGER adjustment_log_fault BEFORE INSERT ON operation_audit FOR EACH ROW EXECUTE FUNCTION adjustment_log_fault();"
        }
    };
    db.execute_batch(log_fault).await.unwrap();
    let business_fault = match db.backend() {
        DatabaseBackendKind::Sqlite => {
            "CREATE TRIGGER adjustment_stop_fault BEFORE UPDATE ON pricing_adjustment BEGIN SELECT RAISE(ABORT, 'synthetic stop failure'); END;"
        }
        DatabaseBackendKind::Postgres => {
            "CREATE FUNCTION adjustment_stop_fault() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic stop failure'; END $$; CREATE TRIGGER adjustment_stop_fault BEFORE UPDATE ON pricing_adjustment FOR EACH ROW EXECUTE FUNCTION adjustment_stop_fault();"
        }
    };
    db.execute_batch(business_fault).await.unwrap();
    assert!(Repo::stop_adjustment(&db, 24200, AT).await.is_err());
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT COALESCE(CAST(stopped_at AS TEXT),'NULL') AS value FROM pricing_adjustment WHERE id=24200"
        ),
        vec!["NULL"]
    );
    let drop_fault = match db.backend() {
        DatabaseBackendKind::Sqlite => "DROP TRIGGER adjustment_stop_fault;",
        DatabaseBackendKind::Postgres => {
            "DROP TRIGGER adjustment_stop_fault ON pricing_adjustment; DROP FUNCTION adjustment_stop_fault();"
        }
    };
    db.execute_batch(drop_fault).await.unwrap();
    Repo::stop_adjustment(&db, 24200, AT).await.unwrap();
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT CAST(stopped_at AS TEXT) AS value FROM pricing_adjustment WHERE id=24200"
        ),
        vec![AT.to_string()]
    );
    Repo::delete_adjustment(&db, 24201, NOW).await.unwrap();
    Repo::insert_adjustment(&db, adjustment(24202, NOW + 4000, NOW + 5000))
        .await
        .unwrap();
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT CAST(id AS TEXT) AS value FROM pricing_adjustment WHERE id IN (24201,24202) ORDER BY id"
        ),
        vec!["24202"]
    );
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record_data WHERE pricing_adjustment_id=24200"
        ),
        vec!["1"]
    );
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit WHERE id BETWEEN 24900 AND 24902"
        ),
        vec!["0"]
    );
    db.runtime().close_and_drain().await;
}
async fn tool_reference_keeps_identity_and_allows_stop(db: TestDatabase) {
    seed(&db).await;
    Repo::insert_adjustment(&db, adjustment(24200, AT - 100, AT + 100))
        .await
        .unwrap();
    reference(&db, 24200, true).await;
    assert!(matches!(
        Repo::delete_adjustment(&db, 24200, AT - 200).await,
        Err(Error::InvalidBinding)
    ));
    Repo::stop_adjustment(&db, 24200, AT).await.unwrap();
    assert_eq!(
        Repo::list_adjustments(&db, Some(22)).await.unwrap()[0].stopped_at,
        Some(AT)
    );
    assert_eq!(
        fixture::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record_tool WHERE tool_ordinal=7 AND pricing_adjustment_id=24200 AND amount_picos=0"
        ),
        ["1"]
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_adjustment_raw_overlap() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    raw_overlap(resource.repository().await).await;
}
#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_adjustment_raw_overlap() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    raw_overlap(resource.repository().await).await;
}
#[tokio::test]
async fn sqlite_adjustment_lifecycle() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    lifecycle(resource.repository().await).await;
}
#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_adjustment_lifecycle() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    lifecycle(resource.repository().await).await;
}
#[tokio::test]
async fn sqlite_adjustment_references_and_independent_logging() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    referenced_and_independent_log(resource.repository().await).await;
}
#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres17_adjustment_references_and_independent_logging() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    referenced_and_independent_log(resource.repository().await).await;
}
#[tokio::test]
async fn sqlite_later_tool_adjustment_reference_allows_stop() {
    let mut resource = crate::bootstrap::Fixture::new(false);
    tool_reference_keeps_identity_and_allows_stop(resource.repository().await).await;
}
#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres_later_tool_adjustment_reference_allows_stop() {
    let mut resource = crate::bootstrap::Fixture::new(true);
    tool_reference_keeps_identity_and_allows_stop(resource.repository().await).await;
}
