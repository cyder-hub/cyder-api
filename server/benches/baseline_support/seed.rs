//! Fresh base fixtures. Entities use current repositories; requests use the atomic Store.
use super::pricing;
use cyder_api::{
    config::CONFIG,
    service::secret_encryption::{SecretDomain, SecretEncryptionService, SensitiveSecret},
};
use cyder_database::{
    DatabaseIoConfig, TestDatabase,
    api_key::{ApiKeyIssuance, generate_api_key_secret},
    catalog::{CatalogRepository, rate_card::RateCardPricingRepository},
    credit_account::{WalletAdjustmentInput, WalletRepository},
    provider::{NewProviderCredential, ProviderCredentialRepository, ProviderVersionedRepository},
    terminal::TerminalRequestInput,
    test_support::fresh::{OwnedPostgres, rows},
    user::{CreateUserKeyInput, UserKeyRepository},
    user_auth::*,
};
use cyder_domain::{
    channel::{ChannelConfig, ChannelCredentialForm, ChannelType},
    cost::{
        accounting::AccountingMode,
        rate_card::*,
        rating::{FrozenRequestFx, request::*},
    },
    credit::*,
    enums::ProviderApiKeyMode,
    fx::{FxFactCandidate, FxRatio},
    logical_model::capability::*,
    model::*,
    provider::{ProviderCatalogAggregate, ProviderRoot, ProviderVersion},
    request_evidence::facts::*,
    user::{ExpectedUserRevisions, UserRole},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::time::Instant;

#[derive(Clone, Serialize)]
pub struct Model {
    #[serde(serialize_with = "exact_id")]
    pub id: i64,
    #[serde(serialize_with = "exact_id")]
    pub version_id: i64,
    #[serde(serialize_with = "exact_id")]
    pub provider_id: i64,
    #[serde(serialize_with = "exact_id")]
    pub provider_version_id: i64,
    #[serde(serialize_with = "exact_id")]
    pub credential_id: i64,
    #[serde(serialize_with = "exact_id")]
    pub profile_version_id: i64,
    #[serde(serialize_with = "exact_id")]
    pub profile_id: i64,
    pub rate_card_id: i64,
    pub name: String,
    pub scene: BillingScene,
    pub mode: AccountingMode,
    pub card: MoneyCurrency,
}
#[derive(Serialize)]
pub struct User {
    #[serde(serialize_with = "exact_id")]
    pub id: i64,
    pub role: &'static str,
    pub currency: MoneyCurrency,
    pub keys: Vec<Key>,
}
#[derive(Serialize)]
pub struct Key {
    #[serde(serialize_with = "exact_id")]
    pub id: i64,
    #[serde(serialize_with = "exact_id")]
    pub credential_id: i64,
    #[serde(skip)]
    pub secret: String,
}
pub struct Fixture {
    pub database: TestDatabase,
    pub users: Vec<User>,
    pub models: Vec<Model>,
    pub logical: Vec<(i64, i64, i64)>,
    pub fx_id: i64,
    pub preparation_ns: u128,
    pub postgres: Option<OwnedPostgres>,
    postgres_lease: Option<diesel::PgConnection>,
    pub anchor: i64,
    pub password: String,
}
fn exact_id<S: serde::Serializer>(value: &i64, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&value.to_string())
}
impl Fixture {
    pub fn synthetic_models() -> Vec<Model> {
        (0..12)
            .map(|i| Model {
                id: 1000 + i * 10,
                version_id: 1001 + i * 10,
                provider_id: 1,
                provider_version_id: 2,
                credential_id: 3,
                profile_version_id: 1003 + i * 10,
                profile_id: 1002 + i * 10,
                rate_card_id: if i < 4 { 100 } else { 200 },
                name: format!("benchmark-model-{i}"),
                scene: if i < 4 {
                    BillingScene::Conversation
                } else {
                    BillingScene::HostedImageTool
                },
                mode: AccountingMode::WalletAndCost,
                card: MoneyCurrency::Usd,
            })
            .collect()
    }
    pub async fn new(backend: &str, anchor: i64) -> Self {
        Self::with_mode(backend, anchor, None).await
    }
    pub async fn with_mode(
        backend: &str,
        anchor: i64,
        override_mode: Option<AccountingMode>,
    ) -> Self {
        let began = Instant::now();
        let postgres_lease = if backend == "postgres" {
            use diesel::{Connection, QueryableByName, RunQueryDsl};
            #[derive(QueryableByName)]
            struct Lease {
                #[diesel(sql_type=diesel::sql_types::Bool)]
                owned: bool,
            }
            let url =
                std::env::var("CYDER_TEST_POSTGRES_URL").expect("isolated PostgreSQL required");
            assert!(cyder_database::test_support::fresh::isolated_postgres_url(
                &url
            ));
            let mut connection = diesel::PgConnection::establish(&url)
                .unwrap_or_else(|_| panic!("isolated PostgreSQL connection failed"));
            let lease = diesel::sql_query("SELECT pg_try_advisory_lock(731702235,0) AS owned")
                .get_result::<Lease>(&mut connection)
                .unwrap();
            assert!(
                lease.owned,
                "isolated PostgreSQL resource is already in use"
            );
            Some(connection)
        } else {
            None
        };
        let postgres = if backend == "postgres" {
            Some(OwnedPostgres::new())
        } else {
            assert_eq!(backend, "sqlite");
            None
        };
        let early = anchor - 30 * 86400000;
        let initialize_fx = |url| {
            cyder_database::startup::StartupDatabaseConnection::establish_for_test_at(
                url,
                DatabaseIoConfig::default().sqlite_busy_timeout(),
                early - 1,
            )
            .unwrap();
        };
        let database = if let Some(p) = &postgres {
            initialize_fx(p.url());
            TestDatabase::new_postgres_with_config(p.url(), 8, DatabaseIoConfig::default()).await
        } else {
            let data = cyder_api::config::paths::ConfigPaths::current()
                .unwrap()
                .directory()
                .join("data");
            let directory = tempfile::Builder::new()
                .prefix("sqlite-")
                .tempdir_in(data)
                .unwrap();
            let path = directory
                .path()
                .join("benchmark.sqlite")
                .to_string_lossy()
                .into_owned();
            initialize_fx(&path);
            TestDatabase::from_existing_sqlite(directory, path, 8, DatabaseIoConfig::default())
                .await
        };
        let ids = database.runtime().id_generator().clone();
        use argon2::{
            Algorithm, Argon2, Params, PasswordHasher, Version, password_hash::SaltString,
        };
        let password = format!("Benchmark password {}", uuid::Uuid::new_v4());
        let salt = SaltString::encode_b64(uuid::Uuid::new_v4().as_bytes()).unwrap();
        let verifier = Argon2::new(
            Algorithm::Argon2id,
            Version::V0x13,
            Params::new(65536, 3, 4, Some(32)).unwrap(),
        )
        .hash_password(password.as_bytes(), &salt)
        .unwrap()
        .to_string();
        let admin = UserAuthRepository::bootstrap_admin(
            &database,
            BootstrapAdminInput {
                nickname: "Benchmark administrator".into(),
                currency: AccountCurrency::Usd,
                password_verifier: verifier.clone(),
                credential_epoch: uuid::Uuid::new_v4().to_string(),
                now_ms: early,
                session: NewUserSession {
                    refresh_jti: uuid::Uuid::new_v4().to_string(),
                    signing_key_id: "benchmark".into(),
                    idle_expires_at: anchor + 86400000,
                    absolute_expires_at: anchor + 86400000,
                },
            },
        )
        .await
        .unwrap();
        WalletRepository::adjust(
            &database,
            WalletAdjustmentInput {
                user_id: admin.user_id,
                operation_id: uuid::Uuid::new_v4(),
                operation: CreditAdjustmentOperation::Add,
                amount: ManagerAmountMicros::try_new(1_000_000_000).unwrap(),
                reason: "Synthetic benchmark opening balance".into(),
                created_at: early,
            },
        )
        .await
        .unwrap();
        let mut users = vec![];
        for i in 0..32 {
            let currency = if i < 16 {
                AccountCurrency::Usd
            } else {
                AccountCurrency::Cny
            };
            let uid = if i == 0 {
                admin.user_id
            } else {
                let user = UserAuthRepository::create_user(
                    &database,
                    CreateAuthenticatedUserInput {
                        username: format!("benchmark_{i:02}"),
                        nickname: format!("Benchmark User {i:02}"),
                        currency,
                        opening_balance: ManagerAmountMicros::try_new(1_000_000_000).unwrap(),
                        password_verifier: verifier.clone(),
                        credential_epoch: uuid::Uuid::new_v4().to_string(),
                        now_ms: early,
                    },
                )
                .await
                .unwrap();
                if i == 1 {
                    UserAuthRepository::change_user_role(
                        &database,
                        UserSecurityMutationInput {
                            user_id: user.user_id,
                            expected: ExpectedUserRevisions {
                                revision: user.user.revision(),
                                credential_revision: user.credential_revision,
                            },
                            new_epoch: uuid::Uuid::new_v4().to_string(),
                            now_ms: early,
                        },
                        UserRole::Manager,
                    )
                    .await
                    .unwrap();
                }
                user.user_id
            };
            let mut keys = vec![];
            for k in 0..2 {
                let secret = generate_api_key_secret();
                let key = UserKeyRepository::issue(
                    &database,
                    CreateUserKeyInput {
                        user_id: uid,
                        name: format!("Benchmark Key {k}"),
                        description: None,
                        is_enabled: true,
                        expires_at: None,
                        created_at: early,
                    },
                    &ApiKeyIssuance::new(ids.generate_id(), &secret, None),
                )
                .await
                .unwrap();
                keys.push(Key {
                    id: key.id,
                    credential_id: key.credential_id,
                    secret,
                });
            }
            users.push(User {
                id: uid,
                role: if i == 0 {
                    "admin"
                } else if i == 1 {
                    "manager"
                } else {
                    "user"
                },
                currency: if currency == AccountCurrency::Usd {
                    MoneyCurrency::Usd
                } else {
                    MoneyCurrency::Cny
                },
                keys,
            });
        }
        for (card_id, scene, currency) in [
            (100, BillingScene::Conversation, "USD"),
            (200, BillingScene::HostedImageTool, "USD"),
            (300, BillingScene::Conversation, "CNY"),
            (400, BillingScene::HostedImageTool, "CNY"),
        ] {
            RateCardPricingRepository::insert_with_initial_version(
                &database,
                RateCardAggregate {
                    root: RateCardRoot {
                        id: card_id,
                        name_key: format!("benchmark card {card_id}"),
                        name: format!("Benchmark card {card_id}"),
                        description: None,
                        scene,
                        currency_code: CurrencyCode::parse(currency).unwrap(),
                        revision: 0,
                        created_at: early,
                        updated_at: early,
                    },
                    versions: vec![RateCardVersion {
                        id: card_id + 1,
                        rate_card_id: card_id,
                        effective_from: early,
                        pricing_payload: pricing::payload(scene).canonical().into(),
                        schedule_id: None,
                        cancelled_at: None,
                        cancellation_reason: None,
                        created_at: early,
                    }],
                },
                early,
            )
            .await
            .unwrap();
        }
        let encryption = SecretEncryptionService::from_config(&CONFIG.secret_encryption);
        let mut models = vec![];
        let mut logical = vec![];
        for p in 0..4 {
            let pid = ids.generate_id();
            let version = ids.generate_id();
            let credential = ids.generate_id();
            let config:ChannelConfig=serde_json::from_value(json!({"channel_type":"OPENAI_COMPATIBLE","config":{"base_url":"http://127.0.0.1:9/v1","use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]}}})).unwrap();
            ProviderVersionedRepository::create(
                &database,
                ProviderCatalogAggregate {
                    root: ProviderRoot {
                        id: pid,
                        current_version_id: version,
                        provider_key: format!("benchmark-{p}"),
                        name: format!("Benchmark Provider {p}"),
                        revision: 0,
                        deleted_at: None,
                        created_at: early,
                        updated_at: early,
                    },
                    current: ProviderVersion {
                        id: version,
                        provider_id: pid,
                        is_enabled: true,
                        credential_selection_mode: ProviderApiKeyMode::Queue,
                        channel_type: ChannelType::OpenaiCompatible,
                        channel_config: config,
                        created_at: early,
                    },
                },
            )
            .await
            .unwrap();
            let secret = SensitiveSecret::new(format!("benchmark-{}", uuid::Uuid::new_v4()));
            let encrypted = encryption
                .encrypt_current(SecretDomain::ProviderApiKey(credential), &secret)
                .unwrap();
            ProviderCredentialRepository::create(
                &database,
                &NewProviderCredential {
                    id: credential,
                    provider_id: pid,
                    credential_form: ChannelCredentialForm::ApiKey,
                    description: None,
                    key_mask: "synthetic***".into(),
                    encrypted_secret: encrypted.to_stored_envelope(),
                    secret_hmac: encryption
                        .provider_secret_fingerprint(pid, &secret)
                        .unwrap()
                        .as_str()
                        .into(),
                    is_enabled: true,
                    created_at: early,
                    updated_at: early,
                },
            )
            .await
            .unwrap();
            for m in 0..12 {
                let mid = ids.generate_id();
                let vid = ids.generate_id();
                let profile = ids.generate_id();
                let profile_version = ids.generate_id();
                let name = format!("benchmark-p{p}-m{m:02}");
                let scene = if m < 4 {
                    BillingScene::Conversation
                } else {
                    BillingScene::HostedImageTool
                };
                let mode = override_mode.unwrap_or(AccountingMode::ALL[m % 4]);
                let card = if p % 2 == 0 {
                    MoneyCurrency::Usd
                } else {
                    MoneyCurrency::Cny
                };
                let card_id = if card == MoneyCurrency::Usd { 0 } else { 200 }
                    + if scene == BillingScene::Conversation {
                        100
                    } else {
                        200
                    };
                let model = VersionedCapabilityModel {
                    root: CapabilityModelRoot {
                        id: mid,
                        provider_id: pid,
                        current_version_id: vid,
                        current_public_name: name.clone(),
                        revision: 0,
                        deleted_at: None,
                        created_at: early,
                        updated_at: early,
                    },
                    current: CapabilityModelVersion {
                        id: vid,
                        model_id: mid,
                        provider_id: pid,
                        public_name: name.clone(),
                        upstream_model_name: "benchmark-upstream".into(),
                        is_enabled: true,
                        direct_access_enabled: true,
                        capabilities: ModelCapabilitySet::try_from_vec(vec![if m < 4 {
                            ModelCapability::Conversation
                        } else {
                            ModelCapability::HostedImageTool
                        }])
                        .unwrap(),
                        default_image_tool_model_id: None,
                        created_at: early,
                    },
                };
                CatalogRepository::insert_model_with_accounting_profiles(
                    &database,
                    model.clone(),
                    vec![VersionedModelAccountingProfile {
                        root: ModelBillingProfileRoot {
                            id: profile,
                            model_id: mid,
                            scene,
                            current_version_id: profile_version,
                            revision: 0,
                            created_at: early,
                            updated_at: early,
                        },
                        current: ModelAccountingProfileVersion {
                            id: profile_version,
                            profile_id: profile,
                            model_id: mid,
                            accounting_mode: mode,
                            rate_card_id: Some(card_id),
                            created_at: early,
                        },
                    }],
                )
                .await
                .unwrap();
                if m < 2 {
                    let lid = ids.generate_id();
                    let lv = ids.generate_id();
                    let lname = format!("benchmark-logical-{p}-{m}");
                    CatalogRepository::insert_logical_model(
                        &database,
                        VersionedCapabilityLogicalModel {
                            root: CapabilityLogicalModelRoot {
                                id: lid,
                                current_version_id: lv,
                                current_public_name: lname.clone(),
                                description: None,
                                revision: 0,
                                deleted_at: None,
                                created_at: early,
                                updated_at: early,
                            },
                            current: CapabilityLogicalModelVersion {
                                id: lv,
                                logical_model_id: lid,
                                public_name: lname,
                                target_model_id: mid,
                                is_enabled: true,
                                capability_policy: LogicalCapabilityPolicy::FollowTarget,
                                created_at: early,
                            },
                        },
                        &model,
                    )
                    .await
                    .unwrap();
                    logical.push((lid, lv, mid));
                }
                models.push(Model {
                    id: mid,
                    version_id: vid,
                    provider_id: pid,
                    provider_version_id: version,
                    credential_id: credential,
                    profile_version_id: profile_version,
                    profile_id: profile,
                    rate_card_id: card_id,
                    name,
                    scene,
                    mode,
                    card,
                });
            }
        }
        let control = cyder_database::fx_rate::FxRateRepository::control(&database)
            .await
            .unwrap();
        // Disable real refresh at wall time before adopting the fixture's synthetic business epoch.
        cyder_database::fx_rate::FxRateRepository::toggle(
            &database,
            control.pair(),
            false,
            chrono::Utc::now().timestamp_millis(),
        )
        .await
        .unwrap();
        let control = cyder_database::fx_rate::FxRateRepository::control(&database)
            .await
            .unwrap();
        let mutation = cyder_database::fx_rate::FxRateRepository::manual(
            &database,
            control.pair(),
            FxFactCandidate::manual(
                FxRatio::try_new(7, 1).unwrap(),
                Some("Synthetic benchmark FX"),
            )
            .unwrap(),
            early,
        )
        .await
        .unwrap();
        let fx = cyder_database::fx_rate::FxRateRepository::effective_at(&database, anchor)
            .await
            .unwrap()
            .unwrap();
        let _ = mutation;
        Self {
            database,
            users,
            models,
            logical,
            fx_id: fx.id(),
            preparation_ns: began.elapsed().as_nanos(),
            postgres,
            postgres_lease,
            anchor,
            password,
        }
    }
    pub fn pricing_context(
        &self,
        primary: &Model,
        tools: &[Model],
        card: MoneyCurrency,
        wallet: MoneyCurrency,
        mode: AccountingMode,
        at: i64,
    ) -> FrozenRequestPricing {
        assert_eq!(mode, primary.mode);
        assert_eq!(card, primary.card);
        FrozenRequestPricing::try_new(
            at,
            pricing::owner(primary, primary.card, primary.mode, at),
            tools
                .iter()
                .enumerate()
                .map(|(i, m)| (i as u16 + 2, pricing::owner(m, m.card, m.mode, at)))
                .collect(),
            if std::iter::once(primary)
                .chain(tools)
                .any(|m| m.mode.requires_wallet())
            {
                Some(wallet)
            } else {
                None
            },
            FrozenRequestFx::try_new(
                pricing::id(self.fx_id),
                FxRatio::try_new(7, 1).unwrap(),
                self.anchor - 30 * 86400000,
            )
            .unwrap(),
        )
        .unwrap()
    }
    pub fn terminal(
        &self,
        user: &User,
        primary: &Model,
        tools: &[Model],
        mode: AccountingMode,
        at: i64,
        record_id: i64,
        status: &str,
        dispatched: bool,
    ) -> TerminalRequestInput {
        let context = if dispatched {
            Some(self.pricing_context(primary, tools, primary.card, user.currency, mode, at))
        } else {
            None
        };
        let rated = if let Some(context) = &context {
            pricing::rate(&pricing::usage(primary, tools), context)
        } else {
            rate_request(Default::default(), None).unwrap()
        };
        let record=serde_json::from_value(json!({
            "record_id":record_id.to_string(),"request_id":uuid::Uuid::from_u128(record_id as u128).to_string(),
            "user_id":user.id.to_string(),"api_key_id":user.keys[0].id.to_string(),"api_key_credential_id":user.keys[0].credential_id.to_string(),
            "model_id":if dispatched{Some(primary.id.to_string())}else{None},"model_version_id":if dispatched{Some(primary.version_id.to_string())}else{None},
            "provider_id":if dispatched{Some(primary.provider_id.to_string())}else{None},"provider_version_id":if dispatched{Some(primary.provider_version_id.to_string())}else{None},
            "provider_credential_id":if dispatched{Some(primary.credential_id.to_string())}else{None},"api_id":if dispatched{Some("chat_completions")}else{None},
            "requested_model_name":primary.name,"operation":"CONVERSATION","downstream_protocol":"OPENAI","status":status,
            "visibility":if dispatched{"headers_committed"}else{"not_visible"},"upstream_outcome":if !dispatched{"NOT_DISPATCHED"}else if status=="SUCCESS"{"SUCCEEDED"}else if status=="CANCELLED"{"INDETERMINATE"}else{"FAILED"},
            "actual_response_mode":if dispatched{"NON_STREAMING"}else{"NOT_FORMED"},"upstream_http_status":if !dispatched{None}else if status=="ERROR"{Some(500)}else{Some(200)},
            "received_at":at,"persisted_at":at+10,"total_duration_ms":10,"request_source":"STANDARD","upstream_request_sent_after_ms":if dispatched{Some(0)}else{None},
            "error_code":if status=="CANCELLED"{Some(cyder_domain::enums::ProxyErrorCode::ClientCancelledError)}else if status=="ERROR"{Some(cyder_domain::enums::ProxyErrorCode::UpstreamServiceError)}else{None},
        })).unwrap();
        let detail=serde_json::from_value(json!({"terminal_stage":if dispatched{"DOWNSTREAM_DELIVERY"}else{"PRE_DISPATCH"},
            "upstream_request_sent_at":if dispatched{Some(at)}else{None},"downstream_http_status":if status=="SUCCESS"{200}else{502},
            "actual_upstream_method":if dispatched{Some("POST")}else{None},"actual_upstream_url":if dispatched{Some("http://127.0.0.1:9/v1/chat/completions")}else{None},
            "request_contract":if dispatched{Some("CHAT_COMPLETIONS")}else{None},"producer_profile":if dispatched{Some(cyder_domain::usage::observation::UsageProducerProfile::OpenAiConversation)}else{None}})).unwrap();
        let data = rated.request_data(
            pricing::id(record_id),
            if dispatched { Some(0) } else { None },
            None,
            detail,
        );
        let tools = rated.tool_rows(pricing::id(record_id));
        TerminalRequestInput::new(
            TerminalRecord::try_new(TerminalRecordInput {
                record,
                data,
                tools,
                artifacts: vec![],
            })
            .unwrap(),
            rated,
            context.map(Box::new),
            None,
        )
    }
    pub fn verify_counts(&self, requests: usize, tools: usize, debits: usize) {
        for (query, expected) in [
            (
                "SELECT CAST(count(*) AS TEXT) AS value FROM request_record",
                requests,
            ),
            (
                "SELECT CAST(count(*) AS TEXT) AS value FROM request_record_tool",
                tools,
            ),
            (
                "SELECT CAST(count(*) AS TEXT) AS value FROM credit_transaction WHERE request_record_id IS NOT NULL",
                debits,
            ),
        ] {
            assert_eq!(rows(&self.database, query), vec![expected.to_string()]);
        }
    }
    pub fn manifest(&self) -> Value {
        json!({"users":self.users,"models":self.models,"logical":self.logical.iter().map(|(id,version,target)|json!({"id":id.to_string(),"version_id":version.to_string(),"target_model_id":target.to_string()})).collect::<Vec<_>>(),"fx_id":self.fx_id.to_string(),"fx":"USD/CNY 7/1","fx_effective_at":self.anchor-30*86400000,"anchor_ms":self.anchor,
        "rate_cards":([(100i64,BillingScene::Conversation,"USD"),(200,BillingScene::HostedImageTool,"USD"),(300,BillingScene::Conversation,"CNY"),(400,BillingScene::HostedImageTool,"CNY")].map(|(id,scene,currency)|json!({"id":id.to_string(),"version_id":(id+1).to_string(),"scene":scene,"currency":currency,"payload":pricing::payload(scene).canonical()}))),
        "preparation_ns":self.preparation_ns,"database_pool_size":8,"database_io":DatabaseIoConfig::default(),"entity_counts":{"users":32,"keys":64,"providers":4,"primary_models":16,"tool_models":32,"logical_models":8,"wallet_usd":16,"wallet_cny":16}})
    }
    pub async fn close(self) {
        self.database.runtime().close_and_drain().await;
        drop(self.database);
        drop(self.postgres);
        drop(self.postgres_lease);
    }
}
