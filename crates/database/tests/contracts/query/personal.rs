//! Personal catalog, records and statistics use actual repositories and native facts.

#[path = "personal_catalog.rs"]
mod current_catalog;

use std::time::Duration;

use cyder_database::{
    TestDatabase,
    api_key::ApiKeyIssuance,
    catalog::CatalogRepository,
    query::{RequestFilters, RequestQueryRepository},
    startup::StartupDatabaseConnection,
    statistics::{
        StatisticsBucketRange, StatisticsRepository, StatisticsSelfCurrentQuery,
        StatisticsSelfRangeQuery,
    },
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
        StartupDatabaseConnection::establish_for_test(
            database.database_url(),
            Duration::from_secs(5),
        )
        .unwrap(),
    );
    let seed_sql = current_catalog::sql()
        .replace("logical-target", "retained-physical")
        .replace("'direct'", "'other-physical'")
        .replace("hidden-logical-upstream", "SECRET_UPSTREAM_MODEL")
        .replace("hidden-direct-upstream", "SECRET_OTHER_UPSTREAM");
    database
        .execute_transactional_fixture_batch(seed_sql)
        .await
        .unwrap();
    let runtime = database.runtime();
    let models = CatalogRepository::list_models(&runtime, false)
        .await
        .unwrap();
    assert_eq!(models.len(), 2);
    assert!(models[0].current.direct_access_enabled);
    assert!(!models[1].current.direct_access_enabled);
    let profiles = CatalogRepository::list_accounting_profiles(&runtime, Some(20))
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
    assert_eq!(
        snapshot.groups[0].rules[0].target,
        GroupRuleTarget::Model(20)
    );
    assert_user_request_reads(database).await;
    runtime.close_and_drain().await;
}

async fn assert_user_request_reads(database: &TestDatabase) {
    let runtime = database.runtime();
    let create_user = |username: &str, epoch: &str, currency| {
        CreateAuthenticatedUserInput {
        username: username.into(), nickname: username.into(), currency,
        opening_balance: ManagerAmountMicros::try_new(1_000_000).unwrap(),
        password_verifier: "$argon2id$v=19$m=65536,t=3,p=4$bmF0aXZlLXRlc3Qtc2FsdA$ETyl98CcwkAYt4F1haz4yUN5NUBFwgb56FGx4dpdKmQ".into(),
        credential_epoch: epoch.into(), now_ms: 1,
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
                    created_at: 1,
                },
                &ApiKeyIssuance::new(id, &format!("cyder-read-{label}-{id}"), None),
            )
            .await
            .unwrap()
        }
    };
    let a_key = issue(a.user_id, "a-key").await;
    let b_key = issue(b.user_id, "b-key").await;
    use cyder_database::{
        catalog::rate_card::RateCardPricingRepository,
        terminal::{TerminalRequestInput, TerminalStore},
    };
    use cyder_domain::{
        cost::{
            rate_card::ValidatedPricingPayload,
            rating::{request::*, *},
        },
        fx::FxRatio,
        request_evidence::facts::*,
        usage::{observation::*, owners::*},
    };
    use serde_json::json;
    let secret = if database.backend() == cyder_database::runtime::DatabaseBackendKind::Postgres {
        "decode('1111111111111111111111111111111111111111111111111111111111111111','hex'),decode('222222222222222222222222222222222222222222222222','hex')"
    } else {
        "X'1111111111111111111111111111111111111111111111111111111111111111',X'222222222222222222222222222222222222222222222222'"
    };
    database.execute_transactional_fixture_batch(format!("INSERT INTO provider_credential(id,provider_id,credential_form,key_mask,secret_ciphertext,secret_nonce,secret_key_fingerprint,secret_hmac,is_enabled,created_at,updated_at,revision) VALUES(3,1,'API_KEY','synthetic-provider',{secret},'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',TRUE,1,1,1);
        INSERT INTO fx_rate_fact VALUES(500,'CNY',7,1,'MANUAL',NULL,NULL,1);
        INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at) VALUES(34,30,20,'VALUATION_ONLY',NULL,1);")).await.unwrap();
    let (_, card_version) = RateCardPricingRepository::get_version(&runtime, 101, 120_000)
        .await
        .unwrap();
    let payload = ValidatedPricingPayload::from_json(
        BillingScene::Conversation,
        None,
        &card_version.pricing_payload,
    )
    .unwrap();
    let id = |n| FactId::try_new(n).unwrap();
    // Failed and next-day calls retain an earlier unbound valuation profile.
    // Their unknown prices cannot create wallet debits.
    for (record, user, key, model, version, profile, mode, logical, success, received, persisted) in [
        (
            1001,
            &a,
            &a_key,
            20,
            21,
            31,
            AccountingMode::WalletOnly,
            true,
            true,
            120000,
            120010,
        ),
        (
            1002,
            &b,
            &b_key,
            10,
            11,
            33,
            AccountingMode::ValuationOnly,
            false,
            false,
            119000,
            119020,
        ),
        (
            1003,
            &a,
            &a_key,
            20,
            21,
            34,
            AccountingMode::ValuationOnly,
            false,
            false,
            118000,
            118020,
        ),
        (
            1004,
            &a,
            &a_key,
            20,
            21,
            34,
            AccountingMode::ValuationOnly,
            false,
            true,
            86520000,
            86520010,
        ),
    ] {
        let (name, upstream) = if model == 20 {
            ("retained-physical", "SECRET_UPSTREAM_MODEL")
        } else {
            ("other-physical", "SECRET_OTHER_UPSTREAM")
        };
        let owner = FrozenOwnerPricing::try_new(OwnerPricingDraft {
            model_version_id: id(version),
            billing_profile_version_id: id(profile),
            scene: BillingScene::Conversation,
            mode,
            card: (record == 1001).then(|| {
                FrozenRateCard::try_new(
                    id(101),
                    MoneyCurrency::Usd,
                    payload.clone(),
                    1,
                    None,
                    received,
                )
                .unwrap()
            }),
            adjustment: None,
            token_contract: TokenPriceContract::WireTotals,
            image_namespaces: ImageSpecNamespaces::default(),
            dispatch_issues: vec![],
        })
        .unwrap();
        let pricing = FrozenRequestPricing::try_new(
            received,
            owner,
            Default::default(),
            mode.requires_wallet().then_some(MoneyCurrency::Usd),
            FrozenRequestFx::try_new(id(500), FxRatio::try_new(7, 1).unwrap(), 1).unwrap(),
        )
        .unwrap();
        let identity = UsageComponentIdentity::new(
            1,
            UsageComponentRole::Primary,
            BillingScene::Conversation,
            1,
            model,
            version,
            name,
            upstream,
        )
        .unwrap();
        let mut observed =
            UsageComponentObservation::new(identity, UsageProducerProfile::OpenAiConversation)
                .unwrap();
        if record == 1001 {
            observed
                .observe_quantity(
                    TOKEN_INPUT_STANDARD,
                    15,
                    UsageQuantitySource::ProviderReported,
                    UsageAccountingRole::Chargeable,
                    UsageObservationSemantics::TerminalAbsolute,
                )
                .unwrap();
        }
        if success {
            observed.observe_terminal();
        }
        let mut observation = RequestUsageObservation::default();
        observation.add_component(observed).unwrap();
        let usage = normalize_request_usage(
            &observation
                .freeze(if success {
                    UsageFactFinality::Final
                } else {
                    UsageFactFinality::NonFinal
                })
                .unwrap(),
        )
        .unwrap();
        let rated = rate_request(usage, Some(&pricing)).unwrap();
        let record_row = serde_json::from_value(json!({
            "record_id":record.to_string(),"request_id":format!("00000000-0000-0000-0000-{record:012}"),
            "user_id":user.user_id.to_string(),"api_key_id":key.id.to_string(),"api_key_credential_id":key.credential_id.to_string(),
            "logical_model_id":logical.then_some(id(40)),"logical_model_version_id":logical.then_some(id(41)),
            "model_id":model.to_string(),"model_version_id":version.to_string(),"provider_id":"1","provider_version_id":"2","provider_credential_id":"3",
            "api_id":"chat_completions","requested_model_name":if logical {"old-logical-public"} else if record==1004 {"next-day-history"} else {name},
            "operation":"CONVERSATION","downstream_protocol":"OPENAI","status":if success {"SUCCESS"} else {"ERROR"},
            "visibility":if success {"body_started"} else {"not_visible"},"upstream_outcome":if success {"SUCCEEDED"} else {"FAILED"},
            "actual_response_mode":"NON_STREAMING","upstream_http_status":if success {200} else {502},
            "error_code":(!success).then_some("upstream_service_error"),
            "request_source":"STANDARD","upstream_request_sent_after_ms":0,
            "received_at":received,"persisted_at":persisted,"total_duration_ms":persisted-received
        })).unwrap();
        let detail = serde_json::from_value(json!({
            "terminal_stage":if success {"DOWNSTREAM_DELIVERY"} else {"UPSTREAM"},
            "upstream_request_sent_at":received,"actual_upstream_method":"POST","actual_upstream_url":"https://synthetic.invalid/chat",
            "request_contract":"CHAT_COMPLETIONS","producer_profile":UsageProducerProfile::OpenAiConversation,
            "error_summary":(!success).then_some("SECRET_UPSTREAM_ERROR")
        })).unwrap();
        let data = rated.request_data(id(record), success.then_some(0), None, detail);
        let terminal = TerminalRecord::try_new(TerminalRecordInput {
            record: record_row,
            data,
            tools: vec![],
            artifacts: vec![],
        })
        .unwrap();
        TerminalStore::persist(
            &runtime,
            TerminalRequestInput::new(terminal, rated, Some(Box::new(pricing)), None),
        )
        .await
        .unwrap();
    }
    let a_page = RequestQueryRepository::list_cursor(
        &runtime,
        RequestFilters {
            user_id: Some(a.user_id),
            ..RequestFilters::default()
        },
        120_100,
        None,
        None,
        20,
    )
    .await
    .unwrap();
    assert_eq!(a_page.total, 2);
    assert_eq!(a_page.items.len(), 2);
    assert_eq!(
        a_page.items[0].record.request_id,
        "00000000-0000-0000-0000-000000001001"
    );
    assert_eq!(
        a_page.items[0].display.api_key_name.as_deref(),
        Some("a-key")
    );
    assert_eq!(a_page.items[0].data.primary_input_tokens, 15);
    assert_eq!(a_page.items[0].data.primary_wallet_amount_picos, 100);
    assert_eq!(
        a_page.items[0].data.wallet_currency_code.as_deref(),
        Some("USD")
    );
    assert_eq!(
        a_page.items[0].data.primary_wallet_settlement_status,
        "PARTIALLY_SETTLED"
    );
    assert_eq!(
        RequestQueryRepository::get_user_detail(
            &runtime,
            a.user_id,
            "00000000-0000-0000-0000-000000001001".into()
        )
        .await
        .unwrap()
        .unwrap()
        .billing
        .request_charge
        .unwrap()
        .amount_picos
        .get(),
        100
    );
    assert_eq!(
        a_page.items[0].display.physical_model_name.as_deref(),
        Some("retained-physical")
    );
    assert_eq!(
        a_page.items[0].display.upstream_model_name.as_deref(),
        Some("SECRET_UPSTREAM_MODEL")
    );
    assert!(
        !format!("{a_page:?}").contains("SECRET_UPSTREAM_ERROR"),
        "lists do not read error JSON; personal HTTP separately verifies the safe DTO"
    );
    assert_eq!(
        a_page.items[1].data.usage().unwrap().flags.status(),
        Some(UsageStatus::NonFinal)
    );
    let earlier_snapshot = RequestQueryRepository::list_cursor(
        &runtime,
        RequestFilters {
            user_id: Some(a.user_id),
            ..RequestFilters::default()
        },
        120_005,
        None,
        None,
        20,
    )
    .await
    .unwrap();
    assert_eq!(earlier_snapshot.total, 1);
    assert_eq!(
        earlier_snapshot.items[0].record.request_id,
        "00000000-0000-0000-0000-000000001003"
    );
    let first = RequestQueryRepository::list_cursor(
        &runtime,
        RequestFilters {
            user_id: Some(a.user_id),
            ..RequestFilters::default()
        },
        120_100,
        None,
        None,
        1,
    )
    .await
    .unwrap();
    assert_eq!(first.total, 2);
    assert_eq!(first.items.len(), 1);
    let second = RequestQueryRepository::list_cursor(
        &runtime,
        RequestFilters {
            user_id: Some(a.user_id),
            ..RequestFilters::default()
        },
        120_100,
        first.next,
        None,
        1,
    )
    .await
    .unwrap();
    assert_eq!(second.total, 2);
    assert_eq!(
        second.items[0].record.request_id,
        "00000000-0000-0000-0000-000000001003"
    );
    assert!(second.next.is_none());
    let filtered = RequestQueryRepository::list_cursor(
        &runtime,
        RequestFilters {
            user_id: Some(a.user_id),
            ..RequestFilters {
                model_id: Some(10),
                ..Default::default()
            }
        },
        120_100,
        None,
        None,
        20,
    )
    .await
    .unwrap();
    assert_eq!(filtered.total, 0);
    let b_page = RequestQueryRepository::list_cursor(
        &runtime,
        RequestFilters {
            user_id: Some(b.user_id),
            ..RequestFilters::default()
        },
        120_100,
        None,
        None,
        20,
    )
    .await
    .unwrap();
    assert_eq!(b_page.total, 1);
    assert_eq!(
        b_page.items[0].record.request_id,
        "00000000-0000-0000-0000-000000001002"
    );
    assert!(
        RequestQueryRepository::get_user_request(
            &runtime,
            a.user_id,
            "00000000-0000-0000-0000-000000001002".into()
        )
        .await
        .unwrap()
        .is_none()
    );
    let options =
        RequestQueryRepository::user_filter_options(&runtime, a.user_id, String::new(), 20, 0)
            .await
            .unwrap();
    assert_eq!(options.total, 2);
    assert!(options.items.iter().any(|item| item.kind == "PHYSICAL"
        && item.name == "retained-physical"
        && item.provider_name.as_deref() == Some("Read Provider")
        && item.provider_id == Some(1)
        && item.id == 20));
    assert!(options.items.iter().any(|item| item.kind == "LOGICAL"
        && item.name == "old-logical-public"
        && item.provider_name.is_none()
        && item.provider_id.is_none()
        && item.id == 40));
    assert!(
        !options
            .items
            .iter()
            .any(|item| item.name == "new-current-logical")
    );
    let logical = RequestQueryRepository::list_cursor(
        &runtime,
        RequestFilters {
            user_id: Some(a.user_id),
            ..RequestFilters {
                logical_model_id: Some(40),
                ..Default::default()
            }
        },
        120_100,
        None,
        None,
        20,
    )
    .await
    .unwrap();
    assert_eq!(logical.total, 1);
    assert_eq!(
        logical.items[0].record.request_id,
        "00000000-0000-0000-0000-000000001001"
    );
    let success = RequestQueryRepository::list_cursor(
        &runtime,
        RequestFilters {
            user_id: Some(a.user_id),
            ..RequestFilters {
                status: Some("SUCCESS".into()),
                received_at_from: Some(119_000),
                downstream_protocol: Some("OPENAI".into()),
                ..Default::default()
            }
        },
        120_100,
        None,
        None,
        20,
    )
    .await
    .unwrap();
    assert_eq!(success.total, 1);
    let searched = RequestQueryRepository::user_filter_options(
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
    let provider_search = RequestQueryRepository::user_filter_options(
        &runtime,
        a.user_id,
        "Read Provider".into(),
        20,
        0,
    )
    .await
    .unwrap();
    assert_eq!(provider_search.total, 1);
    assert_eq!(provider_search.items[0].provider_id, Some(1));
    assert_eq!(
        RequestQueryRepository::user_filter_options(&runtime, b.user_id, String::new(), 20, 0)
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
    let own_filters = RequestFilters {
        api_key_id: Some(a_key.id),
        operation: Some("CONVERSATION".into()),
        received_at_from: Some(118_000),
        received_at_to: Some(120_100),
        ..Default::default()
    };
    let own_first = RequestQueryRepository::list_cursor(
        &runtime,
        RequestFilters {
            user_id: Some(a.user_id),
            ..own_filters.clone()
        },
        120_100,
        None,
        None,
        1,
    )
    .await
    .unwrap();
    assert_eq!(own_first.total, 2);
    assert_eq!(own_first.items.len(), 1);
    let own_second = RequestQueryRepository::list_cursor(
        &runtime,
        RequestFilters {
            user_id: Some(a.user_id),
            ..own_filters
        },
        120_100,
        own_first.next,
        None,
        1,
    )
    .await
    .unwrap();
    assert_eq!(own_second.total, 2);
    assert_eq!(own_second.items.len(), 1);
    assert_ne!(
        own_first.items[0].record.request_id,
        own_second.items[0].record.request_id
    );
    let foreign = RequestQueryRepository::list_cursor(
        &runtime,
        RequestFilters {
            user_id: Some(a.user_id),
            ..RequestFilters {
                api_key_id: Some(b_key.id),
                ..Default::default()
            }
        },
        120_100,
        None,
        None,
        20,
    )
    .await
    .unwrap();
    assert_eq!(foreign.total, 0);
    assert!(foreign.items.is_empty());
    assert!(
        RequestQueryRepository::list_cursor(
            &runtime,
            RequestFilters {
                user_id: Some(a.user_id),
                ..RequestFilters {
                    api_key_id: Some(0),
                    ..Default::default()
                }
            },
            120_100,
            None,
            None,
            20
        )
        .await
        .is_err()
    );
    let old_model = CatalogRepository::get_model(&runtime, 20).await.unwrap();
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
    CatalogRepository::commit_model(&runtime, plan, 1_800_000_000_002)
        .await
        .unwrap();
    CatalogRepository::delete_logical_model(&runtime, 40, 0, 1_800_000_000_003)
        .await
        .unwrap();
    CatalogRepository::delete_model(&runtime, 20, 1, 1_800_000_000_003)
        .await
        .unwrap();
    let retained = RequestQueryRepository::get_user_request(
        &runtime,
        a.user_id,
        "00000000-0000-0000-0000-000000001001".into(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(retained.display.api_key_name.as_deref(), Some("a-key"));
    assert_eq!(
        retained.display.physical_model_name.as_deref(),
        Some("retained-physical")
    );
    assert!(
        RequestQueryRepository::user_filter_options(&runtime, a.user_id, String::new(), 20, 0)
            .await
            .unwrap()
            .items
            .iter()
            .any(|item| item.name == "retained-physical")
    );

    // Revoked/deleted current resources never reassign frozen facts.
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
    let current = |user_id, from, to, buckets| StatisticsSelfCurrentQuery {
        scope: StatisticsSelfRangeQuery {
            user_id,
            range: cyder_domain::statistics::StatisticsRange {
                start_ms: from,
                end_ms: to,
            },
            filters: Default::default(),
        },
        buckets,
    };
    let a_current = StatisticsRepository::personal_facts_current(
        &runtime,
        current(a.user_id, 0, 180_000, buckets.clone()),
    )
    .await
    .unwrap();
    let b_current = StatisticsRepository::personal_facts_current(
        &runtime,
        current(b.user_id, 0, 180_000, buckets),
    )
    .await
    .unwrap();
    let a_lifetime = StatisticsRepository::personal_facts_lifetime(&runtime, a.user_id, 180_000)
        .await
        .unwrap();
    let b_lifetime = StatisticsRepository::personal_facts_lifetime(&runtime, b.user_id, 180_000)
        .await
        .unwrap();
    assert_eq!(a_lifetime.requests.total().unwrap(), 2);
    assert_eq!(b_lifetime.requests.total().unwrap(), 1);
    assert_eq!(a_current.totals.requests.total_count().unwrap(), 2);
    assert_eq!(a_current.totals.usage.input_tokens.known_sum, 15);
    assert_eq!(a_current.totals.wallet.known_debit_picos, 100);
    assert_eq!(b_current.totals.wallet.known_debit_picos, 0);
    assert_eq!(b_current.totals.wallet.currency, Some(AccountCurrency::Cny));
    assert_eq!(a_current.trend[1].requests.total_count().unwrap(), 1);
    assert_eq!(a_current.trend[2].requests.total_count().unwrap(), 1);
    assert_eq!(a_current.trend[2].wallet.known_debit_picos, 100);
    assert_eq!(b_current.trend[1].requests.total_count().unwrap(), 1);
    let next_day = StatisticsRepository::personal_facts_current(
        &runtime,
        current(
            a.user_id,
            86_400_000,
            86_580_000,
            vec![StatisticsBucketRange {
                start_ms: 86_400_000,
                end_ms: 86_580_000,
            }],
        ),
    )
    .await
    .unwrap();
    assert_eq!(
        StatisticsRepository::personal_facts_lifetime(&runtime, a.user_id, 86_580_000)
            .await
            .unwrap()
            .requests
            .total()
            .unwrap(),
        3
    );
    assert_eq!(next_day.totals.requests.total_count().unwrap(), 1);
    assert_eq!(next_day.totals.wallet.known_debit_picos, 0);
    assert!(
        StatisticsRepository::personal_facts_current(
            &runtime,
            current(
                0,
                0,
                180_000,
                vec![StatisticsBucketRange {
                    start_ms: 0,
                    end_ms: 180_000
                }]
            )
        )
        .await
        .is_err()
    );
    let reread = StatisticsRepository::personal_facts_current(
        &runtime,
        current(
            a.user_id,
            0,
            180_000,
            vec![StatisticsBucketRange {
                start_ms: 0,
                end_ms: 180_000,
            }],
        ),
    )
    .await
    .unwrap();
    assert_eq!(reread.totals.requests.total_count().unwrap(), 2);
    assert_eq!(reread.totals.wallet.known_debit_picos, 100);
}

both!(
    sqlite_personal_catalog_and_owned_history,
    postgres_personal_catalog_and_owned_history,
    verify
);
async fn verify(database: TestDatabase) {
    assert_catalog_and_group_reads(&database).await;
}
