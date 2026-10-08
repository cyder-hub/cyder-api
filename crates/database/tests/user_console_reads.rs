//! Cross-database read contracts used by the self catalog now and extended by
//! later request-record and home reads. The production repository performs the
//! read; these tests do not simulate its SQL with an in-memory filter.

use std::time::Duration;

use cyder_database::{
    TestDatabase,
    api_key::ApiKeyIssuance,
    catalog_v2::CatalogV2Repository,
    query_v2::{QueryV2Repository, UserRequestFiltersV1},
    startup::StartupDatabaseConnection,
    statistics::{StatisticsBucketRange, StatisticsMoneyKind, StatisticsRepository},
    user::{CreateUserKeyInput, UserKeyRepository},
    user_auth::{CreateAuthenticatedUserInput, UserAuthRepository},
    user_group::{GroupDraft, UserGroupRepository},
};
use cyder_domain::{
    cost::accounting::AccountingMode,
    credit::{AccountCurrency, ManagerAmountMicros},
    model::{BillingScene, CapabilityModelDraft},
    user_group::{GroupAction, GroupModelRule, GroupRuleTarget},
};

async fn assert_catalog_and_group_reads(database: &TestDatabase) {
    drop(
        StartupDatabaseConnection::establish_with_id_generator_and_currency(
            database.database_url(),
            Duration::from_secs(5),
            database.runtime().id_generator().as_ref(),
            AccountCurrency::Usd,
        )
        .unwrap(),
    );
    database.refresh_statistics_schema_boundary();
    let mut seed_sql = "BEGIN;
        INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at)
        VALUES(1,2,'read-provider','Read Provider',0,1,1);
        INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json)
        VALUES(2,1,1,'Read Provider',TRUE,'QUEUE',1,'OPENAI',1,'{}');
        INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at)
        VALUES(10,1,11,'direct',0,1,1),(20,1,21,'logical-target',0,1,1);
        INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at)
        VALUES(11,10,1,1,'direct','hidden-direct-upstream',TRUE,TRUE,1),
              (21,20,1,1,'logical-target','hidden-logical-upstream',TRUE,FALSE,1);
        INSERT INTO model_version_capability(model_version_id,capability)
        VALUES(11,'CONVERSATION'),(21,'CONVERSATION');
        INSERT INTO logical_model(id,current_version_id,current_public_name,revision,created_at,updated_at)
        VALUES(40,41,'new-current-logical',0,1,1);
        INSERT INTO logical_model_version(id,logical_model_id,version_no,public_name,target_model_id,is_enabled,capability_policy,created_at)
        VALUES(41,40,1,'new-current-logical',20,TRUE,'FOLLOW_TARGET',1);
        INSERT INTO rate_card(id,name_key,name,billing_scene,currency_code,current_version_id,revision,created_at,updated_at)
        VALUES(100,'self-read-price','Self read price','CONVERSATION','USD',101,0,1,1);
        INSERT INTO rate_card_version(id,rate_card_id,version_no,effective_from,pricing_schema_version,canonical_sha256,created_at)
        VALUES(101,100,1,1,2,zeroblob(32),1);
        INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at)
        VALUES(30,20,'CONVERSATION',31,0,1,1),(32,10,'CONVERSATION',33,0,1,1);
        INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at)
        VALUES(31,30,20,1,'WALLET_ONLY',100,1),(33,32,10,1,'VALUATION_ONLY',NULL,1);
        COMMIT;".to_owned();
    if database.backend() == cyder_database::runtime::DatabaseBackendKind::Postgres {
        seed_sql = seed_sql.replace("zeroblob(32)", "decode(repeat('00',32),'hex')");
    }
    database.execute_batch(seed_sql).await.unwrap();
    let runtime = database.runtime();
    let models = CatalogV2Repository::list_models(&runtime, false)
        .await
        .unwrap();
    assert_eq!(models.len(), 2);
    assert!(models[0].current.direct_access_enabled);
    assert!(!models[1].current.direct_access_enabled);
    let profiles = CatalogV2Repository::list_accounting_profiles(&runtime, Some(20))
        .await
        .unwrap();
    assert_eq!(profiles.len(), 1);
    assert_eq!(profiles[0].root.scene, BillingScene::Conversation);
    assert!(profiles[0].current.accounting_mode.requires_wallet());
    assert_eq!(
        profiles[0].current.accounting_mode,
        AccountingMode::WalletOnly
    );
    assert_eq!(profiles[0].current.rate_card_id, Some(100));

    let group = UserGroupRepository::create(
        &runtime,
        GroupDraft {
            name: "catalog-readers".into(),
            description: None,
            default_action: GroupAction::Deny,
            is_enabled: true,
            rules: vec![
                GroupModelRule::try_new(GroupAction::Allow, GroupRuleTarget::Model(20)).unwrap(),
            ],
        },
        2,
    )
    .await
    .unwrap();
    let snapshot = UserGroupRepository::load_snapshot(&runtime).await.unwrap();
    assert_eq!(snapshot.groups.len(), 1);
    assert_eq!(snapshot.groups[0].state.id, group.state.id);
    assert_eq!(snapshot.groups[0].rules.len(), 1);
    assert_eq!(snapshot.policy.access_revision, 1);
    assert_user_request_reads(database).await;
    runtime.close_and_drain().await;
}

async fn assert_user_request_reads(database: &TestDatabase) {
    let runtime = database.runtime();
    let create_user = |username: &str, epoch: &str, currency| {
        CreateAuthenticatedUserInput {
        username: username.into(), nickname: username.into(), currency,
        opening_balance: ManagerAmountMicros::try_new(1_000_000).unwrap(),
        password_verifier: "$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00".into(),
        credential_epoch: epoch.into(), now_ms: 1_800_000_000_000, now_sec: 1_800_000_000,
    }
    };
    let a = UserAuthRepository::create_user(
        &runtime,
        create_user(
            "reader_a",
            "018fa7d8-6a00-7c9a-8f7e-111111111111",
            AccountCurrency::Usd,
        ),
    )
    .await
    .unwrap();
    let b = UserAuthRepository::create_user(
        &runtime,
        create_user(
            "reader_b",
            "018fa7d8-6a00-7c9a-8f7e-222222222222",
            AccountCurrency::Cny,
        ),
    )
    .await
    .unwrap();
    let issue = |user_id, label: &str| {
        let runtime = std::sync::Arc::clone(&runtime);
        let label = label.to_owned();
        async move {
            let id = runtime.id_generator().generate_id();
            UserKeyRepository::issue(
                &runtime,
                CreateUserKeyInput {
                    user_id,
                    name: label.clone(),
                    description: None,
                    is_enabled: true,
                    expires_at: None,
                    created_at: 1_800_000_000_000,
                },
                &ApiKeyIssuance::new(id, &format!("cyder-read-{label}-{id}"), None),
            )
            .await
            .unwrap()
        }
    };
    let a_key = issue(a.user_id, "a-key").await;
    let b_key = issue(b.user_id, "b-key").await;
    let mut request_sql = format!("BEGIN;
        INSERT INTO request_record(record_id,request_id,user_id,username_snapshot,api_key_id,api_key_version_id,api_key_credential_id,logical_model_id,logical_model_version_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,first_token_after_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256)
        VALUES
        (1001,'00000000-0000-0000-0000-000000001001',{a_user},'reader_a',{a_key},{a_version},{a_credential},40,41,'CONVERSATION','OPENAI','old-logical-public','LOGICAL','BASE','SUCCESS','DOWNSTREAM_DELIVERY','body_started',120000,120010,10,6,20,X'0101010101010101010101010101010101010101010101010101010101010101',X'1111111111111111111111111111111111111111111111111111111111111111'),
        (1002,'00000000-0000-0000-0000-000000001002',{b_user},'reader_b',{b_key},{b_version},{b_credential},NULL,NULL,'CONVERSATION','OPENAI','other-private-model','PHYSICAL','BASE','ERROR','UPSTREAM','not_visible',119000,119020,20,NULL,20,X'0202020202020202020202020202020202020202020202020202020202020202',X'1212121212121212121212121212121212121212121212121212121212121212'),
        (1003,'00000000-0000-0000-0000-000000001003',{a_user},'reader_a',{a_key},{a_version},{a_credential},NULL,NULL,'CONVERSATION','OPENAI','old-logical-public','PHYSICAL','BASE','ERROR','UPSTREAM','not_visible',118000,118020,20,NULL,20,X'0303030303030303030303030303030303030303030303030303030303030303',X'1313131313131313131313131313131313131313131313131313131313131313');
        INSERT INTO request_record_detail(request_record_id,downstream_route_id,upstream_outcome,actual_response_mode,error_summary)
        VALUES(1001,'openai.chat','SUCCEEDED','NON_STREAMING',NULL),(1002,'openai.chat','FAILED','NON_STREAMING','SECRET_UPSTREAM_ERROR'),(1003,'openai.chat','FAILED','NON_STREAMING','SECRET_A_UPSTREAM_ERROR');
        INSERT INTO request_execution_component(request_record_id,component_ordinal,component_role,billing_scene,provider_id,provider_version_id,model_id,model_version_id,public_name,upstream_model_name,billing_profile_id,billing_profile_version_id,producer_profile,usage_finality)
        VALUES(1001,0,'PRIMARY','CONVERSATION',1,2,20,21,'retained-physical','SECRET_UPSTREAM_MODEL',30,31,'OPENAI_CHAT','FINAL'),
              (1002,0,'PRIMARY','CONVERSATION',1,2,10,11,'other-physical','SECRET_OTHER_UPSTREAM',32,33,'OPENAI_CHAT','FINAL'),
              (1003,0,'PRIMARY','CONVERSATION',1,2,20,21,'retained-physical','SECRET_UPSTREAM_MODEL',30,31,'OPENAI_CHAT','FINAL');
        INSERT INTO request_usage_fact(request_record_id,schema_version,applicability,completeness,finality,request_count,known_token_lower_bound,producer_profile,created_at)
        VALUES(1001,2,'APPLICABLE','PARTIAL','FINAL',1,15,'OPENAI_CHAT',120010);
        INSERT INTO request_usage_quantity(request_record_id,component_ordinal,quantity_ordinal,measure,direction,modality,cache_kind,purpose,observation_scope,accounting_role,availability,quantity,source)
        VALUES(1001,0,0,'TOKEN','INPUT','TEXT','UNCACHED','STANDARD','COMPONENT','BILLABLE_LEAF','KNOWN',15,'PROVIDER_REPORTED');
        INSERT INTO cost_fact(request_record_id,schema_version,status,pricing_at,input_fingerprint,canonical_sha256,created_at)
        VALUES(1001,6,'RATED',120000,X'2121212121212121212121212121212121212121212121212121212121212121',X'3131313131313131313131313131313131313131313131313131313131313131',120010);
        INSERT INTO cost_component(request_record_id,component_ordinal,status,billing_mode,billing_scene,currency_code,known_subtotal_picos,adjusted_subtotal_picos,rate_card_id,rate_card_version_id,price_profile)
        VALUES(1001,0,'RATED','WALLET_ONLY','CONVERSATION','USD',100,100,100,101,'STANDARD');
        INSERT INTO cost_line(request_record_id,component_ordinal,line_ordinal,selector_kind,measure,direction,modality,cache_kind,purpose,observation_scope,quantity,pricing_quantity,unit_amount_picos,amount_picos,unit_price_source)
        VALUES(1001,0,0,'USAGE','TOKEN','INPUT','TEXT','UNCACHED','STANDARD','COMPONENT',15,15,100,100,'FLAT');
        INSERT INTO credit_settlement(request_record_id,schema_version,api_key_id,credit_account_id,status,account_currency_code,converted_amount_picos,unknown_exposure_added,created_at)
        VALUES(1001,3,{a_key},{a_account},'SETTLED','USD',100,FALSE,120010);
        INSERT INTO credit_settlement_component(request_record_id,component_ordinal,source_currency_code,source_amount_picos,account_currency_code,converted_amount_picos)
        VALUES(1001,0,'USD',100,'USD',100);
        INSERT INTO credit_transaction(id,credit_account_id,kind,amount_picos,request_record_id,created_at)
        VALUES(9001,{a_account},'COST_DEBIT',-100,1001,120010);
        COMMIT;",
        a_user=a.user_id,a_account=a.account_id,a_key=a_key.id,a_version=a_key.current_version_id,a_credential=a_key.credential_id,
        b_user=b.user_id,b_key=b_key.id,b_version=b_key.current_version_id,b_credential=b_key.credential_id,
    );
    if database.backend() == cyder_database::runtime::DatabaseBackendKind::Postgres {
        for hex in ["01", "02", "03", "11", "12", "13", "21", "31"] {
            request_sql = request_sql.replace(
                &format!("X'{}'", hex.repeat(32)),
                &format!("decode('{}','hex')", hex.repeat(32)),
            );
        }
    }
    database.execute_batch(request_sql).await.unwrap();
    let a_page = QueryV2Repository::list_user_requests(
        &runtime,
        a.user_id,
        UserRequestFiltersV1::default(),
        120_100,
        None,
        20,
    )
    .await
    .unwrap();
    assert_eq!(a_page.total, 2);
    assert_eq!(a_page.items.len(), 2);
    assert_eq!(
        a_page.items[0].request_id,
        "00000000-0000-0000-0000-000000001001"
    );
    assert_eq!(a_page.items[0].api_key_name, "a-key");
    assert_eq!(a_page.items[0].known_input_tokens, Some(15));
    assert_eq!(a_page.items[0].wallet_debit_delta_picos, Some(-100));
    assert_eq!(
        a_page.items[0].wallet_debit_currency.as_deref(),
        Some("USD")
    );
    assert_eq!(
        a_page.items[0].settlement_status.as_deref(),
        Some("SETTLED")
    );
    assert_eq!(
        QueryV2Repository::load_cost_lines(&runtime, 1001)
            .await
            .unwrap()[0]
            .amount_picos,
        100
    );
    assert_eq!(
        a_page.items[0].physical_model_name.as_deref(),
        Some("retained-physical")
    );
    assert!(!format!("{a_page:?}").contains("SECRET_"));
    assert_eq!(a_page.items[1].usage_completeness, None);
    let earlier_snapshot = QueryV2Repository::list_user_requests(
        &runtime,
        a.user_id,
        UserRequestFiltersV1::default(),
        120_005,
        None,
        20,
    )
    .await
    .unwrap();
    assert_eq!(earlier_snapshot.total, 1);
    assert_eq!(
        earlier_snapshot.items[0].request_id,
        "00000000-0000-0000-0000-000000001003"
    );
    let first = QueryV2Repository::list_user_requests(
        &runtime,
        a.user_id,
        UserRequestFiltersV1::default(),
        120_100,
        None,
        1,
    )
    .await
    .unwrap();
    assert_eq!(first.total, 2);
    assert_eq!(first.items.len(), 1);
    let second = QueryV2Repository::list_user_requests(
        &runtime,
        a.user_id,
        UserRequestFiltersV1::default(),
        120_100,
        first.next,
        1,
    )
    .await
    .unwrap();
    assert_eq!(second.total, 2);
    assert_eq!(
        second.items[0].request_id,
        "00000000-0000-0000-0000-000000001003"
    );
    assert!(second.next.is_none());
    let filtered = QueryV2Repository::list_user_requests(
        &runtime,
        a.user_id,
        UserRequestFiltersV1 {
            model_id: Some(10),
            ..Default::default()
        },
        120_100,
        None,
        20,
    )
    .await
    .unwrap();
    assert_eq!(filtered.total, 0);
    let b_page = QueryV2Repository::list_user_requests(
        &runtime,
        b.user_id,
        UserRequestFiltersV1::default(),
        120_100,
        None,
        20,
    )
    .await
    .unwrap();
    assert_eq!(b_page.total, 1);
    assert_eq!(
        b_page.items[0].request_id,
        "00000000-0000-0000-0000-000000001002"
    );
    assert!(
        QueryV2Repository::get_user_request(
            &runtime,
            a.user_id,
            "00000000-0000-0000-0000-000000001002".into()
        )
        .await
        .unwrap()
        .is_none()
    );
    let options =
        QueryV2Repository::user_request_filter_options(&runtime, a.user_id, String::new(), 20, 0)
            .await
            .unwrap();
    assert_eq!(options.total, 2);
    assert!(options.items.iter().any(|item| item.kind == "PHYSICAL"
        && item.name == "retained-physical"
        && item.provider_name.as_deref() == Some("Read Provider")
        && item.id == 20));
    assert!(options.items.iter().any(|item| item.kind == "LOGICAL"
        && item.name == "old-logical-public"
        && item.provider_name.is_none()
        && item.id == 40));
    assert!(
        !options
            .items
            .iter()
            .any(|item| item.name == "new-current-logical")
    );
    let logical = QueryV2Repository::list_user_requests(
        &runtime,
        a.user_id,
        UserRequestFiltersV1 {
            logical_model_id: Some(40),
            ..Default::default()
        },
        120_100,
        None,
        20,
    )
    .await
    .unwrap();
    assert_eq!(logical.total, 1);
    assert_eq!(
        logical.items[0].request_id,
        "00000000-0000-0000-0000-000000001001"
    );
    let success = QueryV2Repository::list_user_requests(
        &runtime,
        a.user_id,
        UserRequestFiltersV1 {
            status: Some("SUCCESS".into()),
            received_at_from: Some(119_000),
            downstream_protocol: Some("OPENAI".into()),
            ..Default::default()
        },
        120_100,
        None,
        20,
    )
    .await
    .unwrap();
    assert_eq!(success.total, 1);
    let searched = QueryV2Repository::user_request_filter_options(
        &runtime,
        a.user_id,
        "old-logical".into(),
        1,
        0,
    )
    .await
    .unwrap();
    assert_eq!(searched.total, 1);
    assert_eq!(searched.items[0].kind, "LOGICAL");
    assert_eq!(
        QueryV2Repository::user_request_filter_options(&runtime, b.user_id, String::new(), 20, 0)
            .await
            .unwrap()
            .items[0]
            .name,
        "other-physical"
    );
    UserKeyRepository::revoke(&runtime, a_key.id, 0, 1_800_000_000_001)
        .await
        .unwrap();
    // Statistics deep links keep exact Key/operation/range and cursor semantics.
    // A revoked credential remains a historical filter; foreign keys stay empty.
    let own_filters = UserRequestFiltersV1 {
        api_key_id: Some(a_key.id),
        operation: Some("CONVERSATION".into()),
        received_at_from: Some(118_000),
        received_at_to: Some(120_100),
        ..Default::default()
    };
    let own_first = QueryV2Repository::list_user_requests(
        &runtime,
        a.user_id,
        own_filters.clone(),
        120_100,
        None,
        1,
    )
    .await
    .unwrap();
    assert_eq!(own_first.total, 2);
    assert_eq!(own_first.items.len(), 1);
    let own_second = QueryV2Repository::list_user_requests(
        &runtime,
        a.user_id,
        own_filters,
        120_100,
        own_first.next,
        1,
    )
    .await
    .unwrap();
    assert_eq!(own_second.total, 2);
    assert_eq!(own_second.items.len(), 1);
    assert_ne!(
        own_first.items[0].request_id,
        own_second.items[0].request_id
    );
    let foreign = QueryV2Repository::list_user_requests(
        &runtime,
        a.user_id,
        UserRequestFiltersV1 {
            api_key_id: Some(b_key.id),
            ..Default::default()
        },
        120_100,
        None,
        20,
    )
    .await
    .unwrap();
    assert_eq!(foreign.total, 0);
    assert!(foreign.items.is_empty());
    assert!(
        QueryV2Repository::list_user_requests(
            &runtime,
            a.user_id,
            UserRequestFiltersV1 {
                api_key_id: Some(0),
                ..Default::default()
            },
            120_100,
            None,
            20,
        )
        .await
        .is_err()
    );
    let old_model = CatalogV2Repository::get_model(&runtime, 20).await.unwrap();
    let plan = old_model
        .plan_update(
            0,
            22,
            1_800_000_000_002,
            CapabilityModelDraft {
                public_name: "renamed-current-only".into(),
                upstream_model_name: "renamed-secret-upstream".into(),
                is_enabled: true,
                direct_access_enabled: false,
                capabilities: old_model.current.capabilities.clone(),
                default_image_tool_model_id: None,
            },
        )
        .unwrap();
    CatalogV2Repository::commit_model(&runtime, plan, 1_800_000_000_002)
        .await
        .unwrap();
    CatalogV2Repository::delete_logical_model(&runtime, 40, 0, 1_800_000_000_003)
        .await
        .unwrap();
    CatalogV2Repository::delete_model(&runtime, 20, 1, 1_800_000_000_003)
        .await
        .unwrap();
    let retained = QueryV2Repository::get_user_request(
        &runtime,
        a.user_id,
        "00000000-0000-0000-0000-000000001001".into(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(retained.api_key_name, "a-key");
    assert_eq!(
        retained.physical_model_name.as_deref(),
        Some("retained-physical")
    );
    assert!(
        QueryV2Repository::user_request_filter_options(&runtime, a.user_id, String::new(), 20, 0)
            .await
            .unwrap()
            .items
            .iter()
            .any(|item| item.name == "retained-physical")
    );

    let mut later_sql = format!("INSERT INTO request_record(record_id,request_id,user_id,username_snapshot,api_key_id,api_key_version_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256)
        VALUES(1004,'00000000-0000-0000-0000-000000001004',{},'reader_a',{},{},{},'CONVERSATION','OPENAI','next-day-history','PHYSICAL','BASE','SUCCESS','DOWNSTREAM_DELIVERY','body_started',86520000,86520010,10,20,X'0404040404040404040404040404040404040404040404040404040404040404',X'1414141414141414141414141414141414141414141414141414141414141414');",
        a.user_id, a_key.id, a_key.current_version_id, a_key.credential_id);
    if database.backend() == cyder_database::runtime::DatabaseBackendKind::Postgres {
        for hex in ["04", "14"] {
            later_sql = later_sql.replace(
                &format!("X'{}'", hex.repeat(32)),
                &format!("decode('{}','hex')", hex.repeat(32)),
            );
        }
    }
    database.execute_batch(later_sql).await.unwrap();

    // The Key and model are already revoked/deleted here. Retained facts must
    // still project to their original User, including the actual wallet debit.
    for record_id in [1001, 1002, 1003, 1004] {
        StatisticsRepository::ingest_request_participation(
            &runtime,
            record_id,
            130_000 + record_id,
        )
        .await
        .unwrap();
        StatisticsRepository::ingest_usage(&runtime, record_id, 140_000 + record_id)
            .await
            .unwrap();
    }
    StatisticsRepository::ingest_money_source(
        &runtime,
        1001,
        StatisticsMoneyKind::WalletDebit,
        150_001,
    )
    .await
    .unwrap();
    let buckets = vec![
        StatisticsBucketRange {
            start_ms: 0,
            end_ms: 60_000,
        },
        StatisticsBucketRange {
            start_ms: 60_000,
            end_ms: 120_000,
        },
        StatisticsBucketRange {
            start_ms: 120_000,
            end_ms: 180_000,
        },
    ];
    let a_home =
        StatisticsRepository::self_home(&runtime, a.user_id, "USD", 0, 180_000, buckets.clone())
            .await
            .unwrap();
    let b_home = StatisticsRepository::self_home(&runtime, b.user_id, "CNY", 0, 180_000, buckets)
        .await
        .unwrap();
    assert_eq!(a_home.lifetime.requests.total_count().unwrap(), 2);
    assert_eq!(b_home.lifetime.requests.total_count().unwrap(), 1);
    assert_eq!(a_home.today.requests.total_count().unwrap(), 2);
    assert_eq!(a_home.today.usage.uncached_input.known_sum, 15);
    assert_eq!(a_home.today.wallet.source_known_picos, 100);
    assert_eq!(b_home.today.wallet.source_known_picos, 0);
    assert_eq!(b_home.today.wallet_currency, "CNY");
    assert_eq!(a_home.trend[1].requests.total_count().unwrap(), 1);
    assert_eq!(a_home.trend[2].requests.total_count().unwrap(), 1);
    assert_eq!(a_home.trend[2].wallet.source_known_picos, 100);
    assert_eq!(b_home.trend[1].requests.total_count().unwrap(), 1);
    let next_day = StatisticsRepository::self_home(
        &runtime,
        a.user_id,
        "USD",
        86_400_000,
        86_580_000,
        vec![StatisticsBucketRange {
            start_ms: 86_400_000,
            end_ms: 86_580_000,
        }],
    )
    .await
    .unwrap();
    assert_eq!(next_day.lifetime.requests.total_count().unwrap(), 3);
    assert_eq!(next_day.today.requests.total_count().unwrap(), 1);
    assert_eq!(next_day.today.wallet.source_known_picos, 0);
    assert!(
        StatisticsRepository::self_home(
            &runtime,
            0,
            "USD",
            0,
            180_000,
            vec![StatisticsBucketRange {
                start_ms: 0,
                end_ms: 180_000
            }],
        )
        .await
        .is_err()
    );
    StatisticsRepository::start_full_rebuild(&runtime, 200_000)
        .await
        .unwrap();
    assert_eq!(
        StatisticsRepository::projection_status(&runtime)
            .await
            .unwrap()
            .mode(),
        "BUILDING"
    );
    let progress = StatisticsRepository::scan_rebuild_batch(&runtime, 500, 200_001)
        .await
        .unwrap();
    assert_eq!(progress.scanned, 4);
    for item in StatisticsRepository::pending_items(&runtime, 500)
        .await
        .unwrap()
    {
        StatisticsRepository::ingest_pending_item(&runtime, &item, 200_002)
            .await
            .unwrap();
    }
    assert!(
        StatisticsRepository::complete_rebuild_if_drained(&runtime, 200_003)
            .await
            .unwrap()
    );
    let rebuilt = StatisticsRepository::self_home(
        &runtime,
        a.user_id,
        "USD",
        0,
        180_000,
        vec![StatisticsBucketRange {
            start_ms: 0,
            end_ms: 180_000,
        }],
    )
    .await
    .unwrap();
    assert_eq!(rebuilt.lifetime.requests.total_count().unwrap(), 2);
    assert_eq!(rebuilt.today.wallet.source_known_picos, 100);
}

#[tokio::test]
async fn sqlite_catalog_and_group_reads() {
    let database = TestDatabase::new_sqlite_default("user-console-reads.sqlite").await;
    assert_catalog_and_group_reads(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated PostgreSQL 17 cyder_user_console_test"]
async fn postgres17_catalog_and_group_reads() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must point at dedicated cyder_user_console_test");
    TestDatabase::reset_dedicated_postgres17_schema(&url, "cyder_user_console_test", "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_catalog_and_group_reads(&database).await;
}
