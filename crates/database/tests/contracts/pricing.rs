use super::bootstrap::Fixture;
use cyder_database::catalog::{
    CatalogPersistenceError, rate_card::RateCardPricingRepository as Cards,
};
use cyder_domain::{cost::rate_card::*, model::BillingScene};

fn card() -> RateCardAggregate {
    let payload = ValidatedPricingPayload::from_json(
        BillingScene::Conversation,
        None,
        r#"{"standard":{"tier_mode":"NONE","base":{"min_basis_quantity":0,"items":[{"selector":{"kind":"REQUEST_COUNT"},"unit_price":{"mode":"FLAT","amount_picos":0},"charge_trigger":"UPSTREAM_DISPATCHED"}]},"tiers":[]},"scheduled":null}"#,
    )
    .unwrap();
    RateCardAggregate {
        root: RateCardRoot {
            id: 300,
            name_key: "native price".into(),
            name: "Native price".into(),
            description: None,
            scene: BillingScene::Conversation,
            currency_code: CurrencyCode::parse("USD").unwrap(),
            revision: 0,
            created_at: 1,
            updated_at: 1,
        },
        versions: vec![RateCardVersion {
            id: 301,
            rate_card_id: 300,
            effective_from: 100,
            pricing_payload: payload.canonical().into(),
            schedule_id: None,
            cancelled_at: None,
            cancellation_reason: None,
            created_at: 1,
        }],
    }
}

macro_rules! both {
    ($sqlite:ident, $postgres:ident, $body:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            $body(false).await;
        }
        #[tokio::test]
        #[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
        async fn $postgres() {
            $body(true).await;
        }
    };
}

both!(
    sqlite_native_price_cancel_and_replace_preserve_identity,
    postgres_native_price_cancel_and_replace_preserve_identity,
    lifecycle
);
async fn lifecycle(postgres: bool) {
    let mut fixture = Fixture::new(postgres);
    let db = fixture.runtime().await;
    let original = card();
    Cards::insert_with_initial_version(&db, original.clone(), 10)
        .await
        .unwrap();
    assert_eq!(Cards::get(&db, 300, 10).await.unwrap(), original);
    assert_eq!(
        fixture.db.text("SELECT CASE WHEN archived_at IS NULL THEN 'null' ELSE 'set' END AS value FROM rate_card WHERE id=300"),
        "null"
    );
    let snapshot = Cards::get_for_pricing(&db, 300, 99).await.unwrap();
    assert!(snapshot.effective_version.is_none());
    assert_eq!(snapshot.next_effective_from, Some(100));
    assert_eq!(
        Cards::get_for_pricing(&db, 300, 100)
            .await
            .unwrap()
            .effective_version
            .unwrap()
            .id,
        301
    );
    Cards::cancel_version(
        &db,
        300,
        original
            .plan_cancel(0, 301, 50, "Correction".into())
            .unwrap(),
    )
    .await
    .unwrap();
    let current = Cards::get(&db, 300, 50).await.unwrap();
    assert_eq!(current.root.revision, 1);
    assert_eq!(current.versions[0].cancelled_at, Some(50));
    let payload = original.versions[0]
        .validated_pricing(&original.root)
        .unwrap();
    let plan = current.plan_version(1, 302, 100, payload, 60).unwrap();
    Cards::commit_version(&db, 300, plan.clone(), 60)
        .await
        .unwrap();
    assert!(matches!(
        Cards::commit_version(&db, 300, plan, 60).await,
        Err(CatalogPersistenceError::RevisionConflict)
    ));
    let saved = Cards::get(&db, 300, 60).await.unwrap();
    assert_eq!(saved.root.revision, 2);
    assert_eq!(saved.versions.len(), 2);
    assert_eq!(saved.effective_version(100).unwrap().id, 302);
    assert_eq!(saved.root.scene, original.root.scene);
    assert_eq!(saved.root.currency_code, original.root.currency_code);
    db.close_and_drain().await;
}

fn record(fixture: &mut Fixture, primary: bool) {
    fixture.db.execute(
        "BEGIN; INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch) VALUES(1,'reference_owner','Reference',TRUE,0,1,1,'user','$argon2id$synthetic-verifier','11111111-1111-4111-8111-111111111111');
         INSERT INTO api_key(id,user_id,name,is_enabled,revision,created_at,updated_at) VALUES(10,1,'Key',TRUE,0,1,1);
         INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,created_at) VALUES(11,10,'synthetic-hash','mask',1);
         INSERT INTO request_record(record_id,request_id,user_id,api_key_id,api_key_credential_id,operation,downstream_protocol,status,visibility,upstream_outcome,actual_response_mode,received_at,persisted_at,total_duration_ms,request_source)
         VALUES(1000,'aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa',1,10,11,'CONVERSATION','OPENAI','ERROR','not_visible','NOT_DISPATCHED','NOT_FORMED',100,101,1,'STANDARD')",
    );
    fixture.db.execute(&format!(
        "INSERT INTO request_record_data(request_record_id,primary_pricing_status,primary_cost_status,primary_wallet_settlement_status,request_transform_status,response_transform_status,detail_json,billing_json,rate_card_version_id)
         VALUES(1000,'NOT_BILLABLE','NOT_BILLABLE','NOT_REQUIRED','NOT_EXECUTED','NOT_EXECUTED','{{}}','{{}}',{}); COMMIT",
        if primary { "301" } else { "NULL" }
    ));
}

both!(
    sqlite_zero_primary_reference_blocks_price_cancellation,
    postgres_zero_primary_reference_blocks_price_cancellation,
    primary_reference
);
async fn primary_reference(postgres: bool) {
    referenced(postgres, true).await;
}
both!(
    sqlite_later_tool_reference_blocks_price_cancellation,
    postgres_later_tool_reference_blocks_price_cancellation,
    tool_reference
);
async fn tool_reference(postgres: bool) {
    referenced(postgres, false).await;
}
async fn referenced(postgres: bool, primary: bool) {
    let mut fixture = Fixture::new(postgres);
    let db = fixture.runtime().await;
    let original = card();
    Cards::insert_with_initial_version(&db, original.clone(), 10)
        .await
        .unwrap();
    record(&mut fixture, primary);
    if !primary {
        for ordinal in 0..8 {
            fixture.db.execute(&format!(
                "INSERT INTO request_record_tool(request_record_id,tool_ordinal,tool_kind,pricing_status,cost_status,wallet_settlement_status,detail_json,billing_json,rate_card_version_id)
                 VALUES(1000,{ordinal},'SEARCH','NOT_BILLABLE','NOT_BILLABLE','NOT_REQUIRED','{{}}','{{}}',{})",
                if ordinal == 7 { "301" } else { "NULL" }
            ));
        }
    }
    assert!(matches!(
        Cards::cancel_version(
            &db,
            300,
            original
                .plan_cancel(0, 301, 50, "Clock moved back".into())
                .unwrap()
        )
        .await,
        Err(CatalogPersistenceError::InvalidBinding)
    ));
    assert_eq!(Cards::get(&db, 300, 50).await.unwrap(), original);
    assert_eq!(
        fixture.db.text("SELECT CAST(primary_amount_picos AS TEXT) AS value FROM request_record_data WHERE request_record_id=1000"),
        "0"
    );
    db.close_and_drain().await;
}

both!(
    sqlite_native_price_rejects_old_body_before_creating_root,
    postgres_native_price_rejects_old_body_before_creating_root,
    invalid_body
);
async fn invalid_body(postgres: bool) {
    let mut fixture = Fixture::new(postgres);
    let db = fixture.runtime().await;
    let mut invalid = card();
    let mut body: serde_json::Value =
        serde_json::from_str(&invalid.versions[0].pricing_payload).unwrap();
    body["schema_version"] = 5.into();
    invalid.versions[0].pricing_payload = body.to_string();
    assert!(
        Cards::insert_with_initial_version(&db, invalid, 10)
            .await
            .is_err()
    );
    assert_eq!(
        fixture
            .db
            .text("SELECT CAST(count(*) AS TEXT) AS value FROM rate_card"),
        "0"
    );
    db.close_and_drain().await;
}

both!(
    sqlite_bounded_price_read_validates_only_the_selected_version,
    postgres_bounded_price_read_validates_only_the_selected_version,
    bounded_selected_version
);
async fn bounded_selected_version(postgres: bool) {
    let mut fixture = Fixture::new(postgres);
    let db = fixture.runtime().await;
    let mut initial = card();
    initial.versions[0].effective_from = 10;
    Cards::insert_with_initial_version(&db, initial.clone(), 1)
        .await
        .unwrap();
    for ordinal in 2..=22 {
        let body = if ordinal == 20 {
            initial.versions[0].pricing_payload.as_str()
        } else {
            r#"{"standard":{},"scheduled":null}"#
        };
        let cancellation = if ordinal == 22 {
            "205,'Withdrawn'"
        } else {
            "NULL,NULL"
        };
        fixture.db.execute(&format!(
            "INSERT INTO rate_card_version(id,rate_card_id,effective_from,pricing_payload,schedule_id,cancelled_at,cancellation_reason,created_at)
             VALUES({},300,{},'{}',NULL,{cancellation},1)",
            300 + ordinal,
            ordinal * 10,
            body.replace('\'', "''")
        ));
    }
    let selected = Cards::get_for_pricing(&db, 300, 205).await.unwrap();
    assert_eq!(selected.effective_version.as_ref().unwrap().id, 320);
    assert_eq!(selected.next_effective_from, Some(210));
    assert!(matches!(
        Cards::get(&db, 300, 205).await,
        Err(CatalogPersistenceError::Inconsistent)
    ));
    assert!(matches!(
        Cards::get_for_pricing(&db, 300, 210).await,
        Err(CatalogPersistenceError::Inconsistent)
    ));
    fixture.db.execute(&format!(
        "INSERT INTO rate_card_version(id,rate_card_id,effective_from,pricing_payload,schedule_id,created_at)
         VALUES(323,300,220,'{}',NULL,206)",
        initial.versions[0].pricing_payload.replace('\'', "''")
    ));
    let next = Cards::get_for_pricing(&db, 300, 220).await.unwrap();
    assert_eq!(next.effective_version.unwrap().id, 323);
    assert_eq!(next.next_effective_from, None);
    db.close_and_drain().await;
}

#[path = "pricing/selection_cases.rs"]
mod selection_cases;

#[path = "pricing/rate_cases.rs"]
mod rate_cases;

#[path = "pricing/calendar_cases.rs"]
mod calendar_cases;

#[path = "pricing/adjustment_cases.rs"]
mod adjustment_cases;

#[path = "pricing/accounting_cases.rs"]
mod accounting_cases;

#[path = "pricing/reference_races.rs"]
mod reference_races;
