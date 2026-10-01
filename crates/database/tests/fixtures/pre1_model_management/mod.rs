use cyder_database::{
    TestDatabase,
    api_key::ApiKeyIssuance,
    query_v2::QueryV2Repository,
    runtime::DatabaseBackendKind,
    startup::StartupDatabaseConnection,
    user::{CreateUserKeyInput, UserKeyRepository},
    user_auth::{CreateAuthenticatedUserInput, UserAuthRepository},
};
use cyder_domain::credit::{AccountCurrency, ManagerAmountMicros};

pub const POSTGRES_DATABASE: &str = "cyder_pre1_model_management_test";

pub fn dedicated_postgres_url() -> String {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated PostgreSQL test URL");
    let rest = url
        .strip_prefix("postgres://")
        .expect("postgres:// test URL");
    let (authority, database) = rest.split_once('/').expect("database name");
    assert_eq!(database, POSTGRES_DATABASE);
    let host = authority.rsplit('@').next().unwrap();
    let (host, port) = host.split_once(':').expect("loopback port");
    assert!(matches!(host, "127.0.0.1" | "localhost"));
    assert!(port.parse::<u16>().is_ok_and(|port| port > 0));
    assert!(!rest.contains(['?', '#']));
    url
}

pub async fn wallet_matrix(database: &TestDatabase) {
    drop(
        StartupDatabaseConnection::establish_with_id_generator_and_currency(
            database.database_url(),
            std::time::Duration::from_secs(5),
            database.runtime().id_generator().as_ref(),
            AccountCurrency::Usd,
        )
        .unwrap(),
    );
    let runtime = database.runtime();
    let mut users = Vec::new();
    for name in ["pre1_owner", "pre1_other"] {
        users.push(UserAuthRepository::create_user(&runtime, CreateAuthenticatedUserInput {
            username:name.into(), nickname:name.into(), currency:AccountCurrency::Usd,
            opening_balance:ManagerAmountMicros::try_new(0).unwrap(),
            password_verifier:"$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00".into(),
            credential_epoch:uuid::Uuid::new_v4().to_string(), now_ms:1_800_000_000_000, now_sec:1_800_000_000,
        }).await.unwrap());
    }
    let key = UserKeyRepository::issue(
        &runtime,
        CreateUserKeyInput {
            user_id: users[0].user_id,
            name: "fixture key".into(),
            description: None,
            is_enabled: true,
            expires_at: None,
            created_at: 1_800_000_000_000,
        },
        &ApiKeyIssuance::new(
            runtime.id_generator().generate_id(),
            "cyder-pre1-synthetic-key",
            None,
        ),
    )
    .await
    .unwrap();
    let mut sql = "BEGIN;
      INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at) VALUES(1,2,'pre1','Pre1 Provider',0,1,1);
      INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) VALUES(2,1,1,'Pre1 Provider',TRUE,'QUEUE',1,'OPENAI',1,'{}');
      INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(10,1,11,'pre1-chat',0,1,1),(20,1,21,'pre1-tool',0,1,1);
      INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) VALUES(11,10,1,1,'pre1-chat','private-chat',TRUE,TRUE,1),(21,20,1,1,'pre1-tool','private-tool',TRUE,FALSE,1);
      INSERT INTO model_version_capability(model_version_id,capability) VALUES(11,'CONVERSATION'),(21,'HOSTED_IMAGE_TOOL');
      INSERT INTO rate_card(id,name_key,name,billing_scene,currency_code,current_version_id,revision,created_at,updated_at) VALUES(1000,'pre1-chat-card','Chat card','CONVERSATION','USD',1001,0,1,1),(2000,'pre1-tool-card','Tool card','HOSTED_IMAGE_TOOL','CNY',2001,0,1,1);
      INSERT INTO rate_card_version(id,rate_card_id,version_no,effective_from,pricing_schema_version,canonical_sha256,created_at) VALUES(1001,1000,1,1,2,zeroblob(32),1),(2001,2000,1,1,2,zeroblob(32),1);
      INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at) VALUES(30,10,'CONVERSATION',31,0,1,1),(40,20,'HOSTED_IMAGE_TOOL',41,0,1,1);
      INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at) VALUES(31,30,10,1,'COST_ONLY',1000,1),(41,40,20,1,'WALLET_ONLY',2000,1);
    ".to_owned();
    // Current modes, retained modes, known zero, partial pricing, unknown,
    // missing settlement, and a free primary with independently priced tool.
    let cases = [
        ("COST_ONLY", "RATED", Some(100), Some(90), true, false),
        ("VALUATION_ONLY", "RATED", Some(100), Some(90), true, false),
        ("WALLET_ONLY", "RATED", Some(100), Some(90), true, false),
        ("WALLET_AND_COST", "RATED", Some(100), Some(90), true, false),
        ("FREE", "NOT_BILLABLE", Some(0), Some(0), false, false),
        ("METERED", "RATED", Some(100), Some(90), true, false),
        ("WALLET_ONLY", "RATED", Some(0), Some(0), true, false),
        (
            "WALLET_ONLY",
            "PARTIALLY_RATED",
            Some(100),
            Some(90),
            true,
            false,
        ),
        ("WALLET_ONLY", "UNRATED", None, None, true, false),
        ("WALLET_ONLY", "RATED", Some(100), Some(90), false, false),
        ("COST_ONLY", "RATED", Some(100), Some(90), true, true),
    ];
    for (index, (mode, status, before, after, settled, tool)) in cases.iter().enumerate() {
        let record = 5000 + index as i64;
        let version = 300 + index as i64;
        let legacy = matches!(*mode, "FREE" | "METERED");
        let cost_schema = if legacy { 4 } else { 6 };
        let evidence_schema = if legacy { 17 } else { 20 };
        let amount = |n: Option<i64>| n.map_or("NULL".into(), |n| n.to_string());
        sql.push_str(&format!("
          INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at) VALUES({version},30,10,{version},'{mode}',1000,1);
          INSERT INTO request_record(record_id,request_id,user_id,username_snapshot,api_key_id,api_key_version_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256)
          VALUES({record},'00000000-0000-0000-0000-{record:012}',{user},{username},{key},{kv},{kc},'CONVERSATION','OPENAI','retained-chat','PHYSICAL','BASE','SUCCESS','DOWNSTREAM_DELIVERY','body_started',1,2,1,{evidence_schema},X'01',X'{record:08x}');
          INSERT INTO request_record_detail(request_record_id,downstream_route_id,upstream_outcome,actual_response_mode) VALUES({record},'openai.chat','SUCCEEDED','NON_STREAMING');
          INSERT INTO request_execution_component(request_record_id,component_ordinal,component_role,billing_scene,provider_id,provider_version_id,model_id,model_version_id,public_name,upstream_model_name,billing_profile_id,billing_profile_version_id,producer_profile,usage_finality) VALUES({record},0,'PRIMARY','CONVERSATION',1,2,10,11,'retained-chat','private-chat',30,{version},'OPENAI_CHAT','FINAL');
          INSERT INTO cost_fact(request_record_id,schema_version,status,pricing_at,input_fingerprint,canonical_sha256,created_at) VALUES({record},{cost_schema},'{status}',1,X'01',X'02',2);
          INSERT INTO cost_component(request_record_id,component_ordinal,status,billing_mode,billing_scene,currency_code,known_subtotal_picos,adjusted_subtotal_picos,rate_card_id,rate_card_version_id,price_profile,adjustment_factor_ppm) VALUES({record},0,'{status}','{mode}','CONVERSATION','USD',{before},{after},1000,1001,'STANDARD',900000);
        ",username=if legacy {"NULL"} else {"'pre1_owner'"},user=users[0].user_id,key=key.id,kv=key.current_version_id,kc=key.credential_id,before=amount(*before),after=amount(*after)));
        if before.is_some() {
            sql.push_str(&format!("INSERT INTO cost_line(request_record_id,component_ordinal,line_ordinal,selector_kind,quantity,pricing_quantity,unit_amount_picos,amount_picos,unit_price_source) VALUES({record},0,0,'REQUEST_COUNT',1,1,{n},{n},'FLAT');",n=before.unwrap()));
        }
        if *tool {
            sql.push_str(&format!("
              INSERT INTO request_execution_component(request_record_id,component_ordinal,component_role,billing_scene,provider_id,provider_version_id,model_id,model_version_id,public_name,upstream_model_name,billing_profile_id,billing_profile_version_id,producer_profile,usage_finality) VALUES({record},1,'HOSTED_IMAGE_TOOL','HOSTED_IMAGE_TOOL',1,2,20,21,'retained-tool','private-tool',40,41,'OPENAI_RESPONSES','FINAL');
              INSERT INTO cost_component(request_record_id,component_ordinal,status,billing_mode,billing_scene,currency_code,known_subtotal_picos,adjusted_subtotal_picos,rate_card_id,rate_card_version_id,price_profile) VALUES({record},1,'RATED','WALLET_ONLY','HOSTED_IMAGE_TOOL','CNY',700,700,2000,2001,'STANDARD');
              INSERT INTO cost_line(request_record_id,component_ordinal,line_ordinal,selector_kind,measure,direction,modality,cache_kind,purpose,quantity,pricing_quantity,unit_amount_picos,amount_picos,unit_price_source) VALUES({record},1,0,'USAGE','IMAGE','OUTPUT','IMAGE','NONE','FINAL',1,1,700,700,'FLAT');
            "));
        }
        let wallet = matches!(*mode, "WALLET_ONLY" | "WALLET_AND_COST" | "METERED") || *tool;
        if wallet && *settled {
            let currency = if *tool { "CNY" } else { "USD" };
            let subtotal = if *tool { Some(700) } else { *after };
            let converted = if *tool { Some(100) } else { *after };
            let ordinal = i32::from(*tool);
            let settlement_schema = if legacy { 2 } else { 3 };
            let settlement_status = if after.is_none() {
                "UNSETTLED"
            } else if *status == "PARTIALLY_RATED" {
                "PARTIALLY_SETTLED"
            } else {
                "SETTLED"
            };
            sql.push_str(&format!("
              INSERT INTO credit_settlement(request_record_id,schema_version,api_key_id,credit_account_id,status,account_currency_code,converted_amount_picos,unknown_exposure_added,created_at) VALUES({record},{settlement_schema},{key},{account},'{settlement_status}','USD',{converted},FALSE,2);
              INSERT INTO credit_settlement_component(request_record_id,component_ordinal,source_currency_code,source_amount_picos,account_currency_code,converted_amount_picos,fx_numerator,fx_denominator) VALUES({record},{ordinal},'{currency}',{subtotal},'USD',{converted},{numerator},{denominator});
            ",key=key.id,account=users[0].account_id,subtotal=amount(subtotal),converted=amount(converted),numerator=1,denominator=if *tool {7} else {1}));
        }
    }
    sql.push_str("COMMIT;");
    if database.backend() == DatabaseBackendKind::Postgres {
        let re = |s: String| {
            let mut out = s;
            for n in ["00", "01", "02"]
                .into_iter()
                .map(str::to_owned)
                .chain((5000..5011).map(|n| format!("{n:08x}")))
            {
                out = out.replace(&format!("X'{n}'"), &format!("decode('{n}','hex')"));
            }
            out
        };
        sql = re(sql).replace("zeroblob(32)", "decode(repeat('00',32),'hex')");
    }
    database.execute_batch(sql).await.unwrap();
    for (index, (mode, _, before, after, settled, tool)) in cases.iter().enumerate() {
        let id = 5000 + index as i64;
        let rows =
            QueryV2Repository::load_user_wallet_pricing_components(&runtime, users[0].user_id, id)
                .await
                .unwrap();
        if matches!(*mode, "COST_ONLY" | "VALUATION_ONLY" | "FREE") && !tool {
            assert!(rows.is_empty(), "{mode}: internal pricing must not escape");
        } else {
            assert_eq!(rows.len(), 1);
            let row = &rows[0];
            assert_eq!(row.component_ordinal, i64::from(*tool));
            assert_eq!(
                row.subtotal_before_picos,
                if *tool { Some(700) } else { *before }
            );
            assert_eq!(
                row.subtotal_after_picos,
                if *tool { Some(700) } else { *after }
            );
            assert_eq!(row.lines.len(), usize::from(before.is_some()));
            assert_eq!(
                row.converted_picos,
                if *tool {
                    Some(100)
                } else if *settled {
                    *after
                } else {
                    None
                }
            );
            if *tool {
                assert_eq!(row.fx_numerator, Some(1));
                assert_eq!(row.fx_denominator, Some(7));
                assert_eq!(row.currency.as_deref(), Some("CNY"));
            }
        }
        assert!(
            QueryV2Repository::load_user_wallet_pricing_components(&runtime, users[1].user_id, id)
                .await
                .unwrap()
                .is_empty()
        );
    }
    assert!(
        QueryV2Repository::load_user_wallet_pricing_components(&runtime, users[0].user_id, 9999)
            .await
            .unwrap()
            .is_empty()
    );
    // Mutable Key lifecycle and today's profile root cannot change retained reads.
    let before =
        QueryV2Repository::load_user_wallet_pricing_components(&runtime, users[0].user_id, 5002)
            .await
            .unwrap();
    UserKeyRepository::revoke(&runtime, key.id, 0, 1_800_000_000_001)
        .await
        .unwrap();
    database.execute_batch("UPDATE model_billing_profile SET current_version_id=303,revision=revision+1 WHERE id=30;").await.unwrap();
    assert_eq!(
        QueryV2Repository::load_user_wallet_pricing_components(&runtime, users[0].user_id, 5002)
            .await
            .unwrap(),
        before
    );
}

pub async fn import_atomic_matrix(database: &TestDatabase) {
    use cyder_database::catalog_v2::CatalogV2Repository;
    use cyder_domain::{cost::accounting::AccountingMode, model::*};
    let runtime = database.runtime();
    let config = cyder_domain::channel::ChannelConfig::Openai(
        cyder_domain::channel::KnownApiRootConfig::default(),
    )
    .to_json()
    .unwrap()
    .replace(char::from(39), "''");
    database.execute_batch(format!("BEGIN; INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at) VALUES(1,2,'atomic','Atomic',0,1,1),(3,4,'other','Other',0,1,1); INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) VALUES(2,1,1,'Atomic',TRUE,'QUEUE',1,'OPENAI',2,'{config}'),(4,3,1,'Other',TRUE,'QUEUE',1,'OPENAI',2,'{config}'); COMMIT;")).await.unwrap();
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
                    version_no: 1,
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
                    version_no: 1,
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
    CatalogV2Repository::insert_model_with_accounting_profiles(
        &runtime,
        first.clone(),
        profiles.clone(),
    )
    .await
    .unwrap();
    assert_eq!(
        CatalogV2Repository::get_model(&runtime, 100).await.unwrap(),
        first
    );
    assert_eq!(
        CatalogV2Repository::list_accounting_profiles(&runtime, Some(100))
            .await
            .unwrap(),
        profiles
    );
    // The duplicate child root fails only after the new model graph has been
    // inserted inside the transaction. Both databases must roll it back.
    let (second, collision) = graph(101, 200, 1, "rolled-back", "rolled-back");
    assert!(
        CatalogV2Repository::insert_model_with_accounting_profiles(&runtime, second, collision)
            .await
            .is_err()
    );
    assert!(CatalogV2Repository::get_model(&runtime, 101).await.is_err());
    assert!(
        CatalogV2Repository::list_accounting_profiles(&runtime, Some(101))
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        CatalogV2Repository::list_models(&runtime, false)
            .await
            .unwrap()
            .len(),
        1
    );
    // Command deduplication does not impose global or Provider-wide upstream
    // uniqueness on deliberate manual aliases or other Providers.
    for (id, pid, provider, public) in [(102, 202, 1, "manual-alias"), (103, 203, 3, "atomic")] {
        let (model, profile) = graph(id, pid, provider, public, "atomic");
        CatalogV2Repository::insert_model_with_accounting_profiles(&runtime, model, profile)
            .await
            .unwrap();
    }
    assert_eq!(
        CatalogV2Repository::list_models(&runtime, false)
            .await
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        CatalogV2Repository::list_accounting_profiles(&runtime, None)
            .await
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        CatalogV2Repository::current_model_directory_names(&runtime, 1)
            .await
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        CatalogV2Repository::current_model_directory_names(&runtime, 3)
            .await
            .unwrap()
            .len(),
        1
    );
}

pub async fn batch_cas_matrix(database: &TestDatabase) {
    use cyder_database::catalog_v2::{CatalogV2PersistenceError, CatalogV2Repository};
    use cyder_domain::{
        cost::{
            accounting::AccountingMode,
            rate_card::{CurrencyCode, v2::RateCardRootV2, v3::*},
        },
        model::*,
    };
    import_atomic_matrix(database).await;
    let runtime = database.runtime();
    let original = CatalogV2Repository::get_model(&runtime, 100).await.unwrap();
    let profiles = CatalogV2Repository::list_accounting_profiles(&runtime, None)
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
    CatalogV2Repository::commit_model_with_accounting_profiles(
        &runtime,
        100,
        plan.clone(),
        vec![],
        2,
    )
    .await
    .unwrap();
    assert!(matches!(
        CatalogV2Repository::commit_model_with_accounting_profiles(&runtime, 100, plan, vec![], 2)
            .await,
        Err(CatalogV2PersistenceError::RevisionConflict)
    ));
    let saved = CatalogV2Repository::get_model(&runtime, 100).await.unwrap();
    assert_eq!(saved.root.revision, 1);
    assert!(!saved.current.is_enabled && !saved.current.direct_access_enabled);
    assert_eq!(saved.current.public_name, original.current.public_name);
    assert_eq!(
        saved.current.upstream_model_name,
        original.current.upstream_model_name
    );
    assert_eq!(saved.current.capabilities, original.current.capabilities);
    assert_eq!(
        CatalogV2Repository::list_accounting_profiles(&runtime, None)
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
        CatalogV2Repository::commit_model_with_accounting_profiles(&runtime, 100, noop, vec![], 3)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        CatalogV2Repository::get_model(&runtime, 100).await.unwrap(),
        saved
    );
    let payload = ValidatedPricingPayloadV3::try_new(BillingScene::Conversation, serde_json::from_value(serde_json::json!({"standard":{"tier_basis":null,"base":{"min_basis_quantity":0,"items":[{"selector":{"kind":"REQUEST_COUNT"},"unit_price":{"mode":"FLAT","amount_picos":5,"pricing_quantity":1},"charge_trigger":"UPSTREAM_DISPATCHED"}]},"tiers":[]},"scheduled":null})).unwrap()).unwrap();
    CatalogV2Repository::insert_rate_card_v3(
        &runtime,
        RateCardAggregateMixed {
            root: RateCardRootV2 {
                id: 3000,
                name_key: "batch".into(),
                name: "Batch".into(),
                description: None,
                scene: BillingScene::Conversation,
                currency_code: CurrencyCode::parse("USD").unwrap(),
                archived_at: None,
                revision: 0,
                created_at: 1,
                updated_at: 1,
            },
            current_version_id: 3001,
            versions: vec![RateCardVersionAny::V3(RateCardVersionV3 {
                id: 3001,
                rate_card_id: 3000,
                version_no: 1,
                effective_from: 1,
                pricing_schema_version: 3,
                pricing_payload: payload.canonical().into(),
                payload_hash: payload.digest(),
                cancelled_at: None,
                cancellation_reason: None,
                created_at: 1,
            })],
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
        CatalogV2Repository::commit_accounting_profile(&runtime, collision, 2)
            .await
            .is_err()
    );
    assert_eq!(
        CatalogV2Repository::list_accounting_profiles(&runtime, Some(100))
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
        CatalogV2Repository::commit_accounting_profile(&runtime, plan.clone(), now)
            .await
            .unwrap();
        assert!(matches!(
            CatalogV2Repository::commit_accounting_profile(&runtime, plan, now).await,
            Err(CatalogV2PersistenceError::RevisionConflict)
        ));
        current = CatalogV2Repository::list_accounting_profiles(&runtime, Some(100))
            .await
            .unwrap()
            .remove(0);
        assert_eq!(current.current.accounting_mode, mode);
        assert_eq!(current.current.rate_card_id, Some(3000));
        assert_eq!(current.root.revision, index as i64 + 1);
        assert_eq!(current.current.version_no, index as i64 + 2);
        assert_eq!(
            CatalogV2Repository::get_model(&runtime, 100).await.unwrap(),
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
        CatalogV2Repository::commit_accounting_profile(&runtime, noop, 10)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        CatalogV2Repository::list_accounting_profiles(&runtime, Some(100))
            .await
            .unwrap()[0],
        current
    );
    for model_id in [102, 103] {
        assert_eq!(
            CatalogV2Repository::list_accounting_profiles(&runtime, Some(model_id))
                .await
                .unwrap()[0],
            *profiles
                .iter()
                .find(|profile| profile.root.model_id == model_id)
                .unwrap()
        );
    }
}
