#[path = "fixtures/phase1_terminal_v21.rs"]
mod current_fixture;
use current_fixture::{AT, NOW, fixture, setup_mode};
use cyder_database::{
    TestDatabase,
    query_v2::*,
    source28_statistics::{facts::*, *},
    terminal_v21::*,
};
use cyder_domain::{
    cost::{accounting::AccountingMode, rating::v7::*},
    credit::settlement_v3::*,
    request_evidence::{RequestRecordId, v21::*},
    statistics::{StatisticsRange, operations::*, self_statistics::*},
};
use fixture::fixture::rows;
macro_rules! paired {
    ($sq:ident,$pg:ident,$case:ident) => {
        #[tokio::test]
        async fn $sq() {
            $case(
                TestDatabase::new_sqlite_source16_default(concat!(stringify!($sq), ".sqlite"))
                    .await,
            )
            .await;
        }
        #[tokio::test]
        #[ignore = "requires owned phase2 PostgreSQL17 fixture for frozen Source28 history"]
        async fn $pg() {
            let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
            cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
            TestDatabase::reset_dedicated_postgres17_schema(
                &url,
                cyder_database::test_support::phase2_source28_postgres::DATABASE,
                "postgres",
            );
            $case(TestDatabase::new_postgres_source16(&url).await).await;
        }
    };
}

fn selection(user: Option<i64>) -> OperationsSelection {
    OperationsSelection {
        view: OperationsView::Request,
        grouping: OperationsGrouping::Physical,
        money_metric: OperationsMoneyMetric::Valuation,
        filters: OperationsFilters {
            user_id: user,
            ..Default::default()
        },
    }
}
async fn sources(db: &TestDatabase, user: Option<i64>) -> Vec<FactSnapshot> {
    StatisticsFacts::fold(
        db,
        FactReadPlan::lifetime(selection(user)).unwrap(),
        Vec::new(),
        |v, s| {
            v.push(s);
            Ok(())
        },
    )
    .await
    .unwrap()
}
fn next_request(input: &TerminalRequestInputV21) -> TerminalRequestInputV21 {
    let old = &input.envelope;
    let id = RequestRecordId::parse(uuid::Uuid::new_v4().to_string()).unwrap();
    let prior = old.rating_context().unwrap();
    let context = RatingContextV6::try_new(
        id.as_str(),
        AT,
        prior.account_currency().cloned(),
        prior.components().to_vec(),
    )
    .unwrap();
    let usage = fixture::usage(&context, false);
    let cost = rate_cost_fact_v7(&usage, &context).unwrap();
    let credit = TerminalCreditSettlementDraftV3::from_cost_fact_v7(
        &cost,
        &context,
        old.request_record()
            .execution
            .as_ref()
            .unwrap()
            .credit
            .as_ref()
            .map(|c| CreditSettlementAccountV3 {
                api_key_id: c.api_key_id,
                credit_account_id: c.credit_account_id,
                account_currency: c.account_currency,
            }),
    )
    .unwrap();
    let mut record = old.request_record().clone();
    record.request_id = id;
    let mut credentials = old.credentials().clone();
    credentials.api_key_credential_id = 29300;
    let mut next = input.clone();
    next.record_id += 1;
    next.envelope = EvidenceEnvelopeV21::try_new(EvidenceEnvelopeV21Input {
        user_identity: old.user_identity().clone(),
        credentials,
        request_record: record,
        usage_fact: usage,
        rating_context: Some(context),
        cost_fact: Some(cost),
        terminal_credit: credit,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    })
    .unwrap();
    next
}
async fn history(db: TestDatabase) {
    let input = setup_mode(&db, AccountingMode::WalletAndCost).await;
    let user = input.envelope.user_identity().user_id();
    let identity = input
        .envelope
        .credentials()
        .provider
        .as_ref()
        .unwrap()
        .clone();
    let old_mask = rows(
        &db,
        "SELECT key_mask AS value FROM api_key_credential WHERE id=92",
    )[0]
    .clone();
    let upstream_mask = rows(
        &db,
        &format!(
            "SELECT key_mask AS value FROM provider_credential WHERE id={}",
            identity.provider_credential_id
        ),
    )[0]
    .clone();
    let physical = input
        .envelope
        .request_record()
        .execution
        .as_ref()
        .unwrap()
        .components[0]
        .clone();
    let request_id = input.envelope.request_id().as_str().to_owned();
    TerminalStoreV21::persist(&db, input.clone()).await.unwrap();
    let before = QueryV2Repository::get_request(&db, request_id.clone())
        .await
        .unwrap();
    assert_eq!(before.api_key_mask, old_mask);
    assert_eq!(
        before.provider_credential_mask.as_deref(),
        Some(upstream_mask.as_str())
    );
    db.execute_transactional_fixture_batch(format!("UPDATE api_key_credential SET revoked_at={AT},api_key_hash=NULL,secret_ciphertext=NULL,secret_nonce=NULL,secret_format_version=NULL,secret_key_fingerprint=NULL WHERE id=92;
        INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,created_at) VALUES(29300,90,'cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc','cyde****new1',{AT});
        INSERT INTO provider_credential(id,provider_id,credential_form,description,key_mask,revision,is_enabled,created_at,updated_at,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,secret_hmac) SELECT 29301,provider_id,credential_form,NULL,'upst****new2',1,TRUE,{AT},{AT},secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,'dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd' FROM provider_credential WHERE id={old};",old=identity.provider_credential_id)).await.unwrap();
    let second = next_request(&input);
    TerminalStoreV21::persist(&db, second.clone())
        .await
        .unwrap();
    db.execute_transactional_fixture_batch(format!("UPDATE api_key SET name='Current Key',is_enabled=FALSE,revoked_at={AT},revision=revision+1,updated_at={AT} WHERE id=90;
        UPDATE provider SET name='Current Provider',deleted_at={AT},revision=revision+1,updated_at={AT} WHERE id={provider};
        UPDATE provider_credential SET is_enabled=FALSE,deleted_at={AT},revision=revision+1,updated_at={AT},secret_ciphertext=NULL,secret_nonce=NULL,secret_format_version=NULL,secret_key_fingerprint=NULL,secret_hmac=NULL WHERE id={old};",provider=identity.provider_id,old=identity.provider_credential_id)).await.unwrap();
    // A real version publication changes today's names without mutating historical versions.
    let model = cyder_database::catalog_v2::CatalogV2Repository::get_model(&db, physical.model_id)
        .await
        .unwrap();
    let plan = model
        .plan_update(
            model.root.revision,
            29400,
            AT + 2,
            cyder_domain::model::CapabilityModelDraft {
                public_name: "Current Model".into(),
                upstream_model_name: "Current Upstream".into(),
                is_enabled: model.current.is_enabled,
                direct_access_enabled: model.current.direct_access_enabled,
                capabilities: model.current.capabilities.clone(),
                default_image_tool_model_id: model.current.default_image_tool_model_id,
            },
        )
        .unwrap();
    cyder_database::catalog_v2::CatalogV2Repository::commit_model(&db, plan, AT + 2)
        .await
        .unwrap();
    let fingerprint = current_fixture::fingerprints(&db);
    let retained = QueryV2Repository::get_request(&db, request_id.clone())
        .await
        .unwrap();
    assert_eq!(retained.api_key_name, "Current Key");
    assert_eq!(retained.api_key_credential_id, 92);
    assert_eq!(retained.api_key_mask, old_mask);
    assert_eq!(retained.provider_name.as_deref(), Some("Current Provider"));
    assert_eq!(
        retained.provider_credential_id,
        Some(identity.provider_credential_id)
    );
    assert_eq!(
        retained.provider_credential_mask.as_deref(),
        Some(upstream_mask.as_str())
    );
    assert_eq!(retained.requested_model_name, input.requested_model_name);
    assert_eq!(
        retained.physical_model_name.as_deref(),
        Some(physical.public_name.as_str())
    );
    assert_eq!(
        retained.upstream_model_name.as_deref(),
        Some(physical.upstream_model_name.as_str())
    );
    assert_eq!(retained.cost.known_source_amount_picos, Some(175));
    let second_row =
        QueryV2Repository::get_request(&db, second.envelope.request_id().as_str().into())
            .await
            .unwrap();
    assert_eq!(second_row.api_key_credential_id, 29300);
    assert_eq!(second_row.api_key_mask, "cyde****new1");
    let boundary = QueryV2Repository::capture_request_boundary(&db)
        .await
        .unwrap()
        .unwrap();
    let first = QueryV2Repository::list_requests(
        &db,
        RequestReadBoundaryV2 {
            cutoff: boundary,
            after: None,
        },
        1,
    )
    .await
    .unwrap();
    let next = QueryV2Repository::list_requests(
        &db,
        RequestReadBoundaryV2 {
            cutoff: boundary,
            after: first.next,
        },
        1,
    )
    .await
    .unwrap();
    assert_eq!(first.items.len(), 1);
    assert_eq!(next.items.len(), 1);
    assert_ne!(first.items[0].request_id, next.items[0].request_id);
    let numbered = QueryV2Repository::list_requests_numbered(
        &db,
        RequestListFiltersV2 {
            provider_credential_id: Some(identity.provider_credential_id),
            ..Default::default()
        },
        AT + 10,
        1,
        100,
    )
    .await
    .unwrap();
    assert_eq!(numbered.total, 2);
    assert_eq!(numbered.items.len(), 2);
    let costs = QueryV2Repository::load_cost_components(&db, 23000)
        .await
        .unwrap();
    assert_eq!(costs.len(), 1);
    assert_eq!(costs[0].rate_card_id, Some(22100));
    assert_eq!(costs[0].rate_card_version_id, Some(22101));
    assert_eq!(costs[0].rate_card_schema_version, Some(4));
    assert_eq!(costs[0].rate_card_effective_from, Some(AT));
    assert_eq!(
        QueryV2Repository::load_cost_lines(&db, 23000)
            .await
            .unwrap()
            .len(),
        3
    );
    let own = QueryV2Repository::list_user_requests(
        &db,
        user,
        UserRequestFiltersV1::default(),
        AT + 10,
        None,
        100,
    )
    .await
    .unwrap();
    assert_eq!(own.total, 2);
    assert!(own.items.iter().all(|r| r.api_key_name == "Current Key"));
    assert!(own.items.iter().any(|r| r.api_key_mask == old_mask));
    assert_eq!(
        QueryV2Repository::get_user_request(&db, user, request_id.clone())
            .await
            .unwrap()
            .unwrap()
            .api_key_mask,
        old_mask
    );
    let other = user + 999999;
    assert!(
        QueryV2Repository::list_user_requests(
            &db,
            other,
            UserRequestFiltersV1 {
                api_key_id: Some(90),
                ..Default::default()
            },
            AT + 10,
            None,
            100
        )
        .await
        .unwrap()
        .items
        .is_empty()
    );
    assert!(
        QueryV2Repository::get_user_request(&db, other, request_id)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        QueryV2Repository::load_user_wallet_pricing_components(&db, other, 23000)
            .await
            .unwrap()
            .is_empty()
    );
    let pricing = QueryV2Repository::load_user_wallet_pricing_components(&db, user, 23000)
        .await
        .unwrap();
    assert_eq!(pricing.len(), 1);
    assert_eq!(pricing[0].subtotal_after_picos, Some(175));
    assert_eq!(pricing[0].lines.len(), 3);
    let snapshots = sources(&db, Some(user)).await;
    assert_eq!(snapshots.len(), 2);
    for s in &snapshots {
        assert_eq!(
            s.request
                .dimensions()
                .api_key
                .as_ref()
                .unwrap()
                .name
                .as_deref(),
            Some("Current Key")
        );
        assert_eq!(
            s.request
                .primary()
                .unwrap()
                .identity()
                .provider
                .as_ref()
                .unwrap()
                .name
                .as_deref(),
            Some("Current Provider")
        );
    }
    assert!(sources(&db, Some(other)).await.is_empty());
    for (kind, id, name) in [
        (StatisticsOperationsOptionKind::Key, 90, "Current Key"),
        (
            StatisticsOperationsOptionKind::Provider,
            identity.provider_id,
            "Current Provider",
        ),
    ] {
        let options = StatisticsRepository::operations_facts_options(
            &db,
            StatisticsOperationsOptionsQuery {
                range: StatisticsRange {
                    start_ms: AT - 10,
                    end_ms: AT + 10,
                },
                selection: selection(None),
                kind,
                page: StatisticsOperationsPage::default(),
                search: String::new(),
            },
        )
        .await
        .unwrap();
        assert_eq!(options.total, 1);
        assert_eq!(options.items[0].id, id);
        assert_eq!(options.items[0].name.as_deref(), Some(name));
    }
    let home = StatisticsRepository::personal_facts_home(
        &db,
        user,
        AT - 10,
        AT + 10,
        vec![StatisticsBucketRange {
            start_ms: AT - 10,
            end_ms: AT + 10,
        }],
    )
    .await
    .unwrap();
    assert_eq!(home.lifetime.requests.total_count().unwrap(), 2);
    assert_eq!(home.lifetime.wallet.known_debit_picos, 350);
    let range = StatisticsRange {
        start_ms: AT - 10,
        end_ms: AT + 10,
    };
    for metric in [
        OperationsMoneyMetric::Valuation,
        OperationsMoneyMetric::Cost,
        OperationsMoneyMetric::WalletDebit,
    ] {
        let mut selection = selection(None);
        selection.money_metric = metric;
        let plan = cyder_domain::statistics::comparison::OperationsComparisonPlan::for_custom(
            range,
            cyder_domain::statistics::StatisticsTimezone::parse("UTC").unwrap(),
            AT + 10,
            selection,
        )
        .unwrap();
        let stats = StatisticsRepository::operations_facts_snapshot(
            &db,
            StatisticsOperationsQuery {
                plan,
                page: StatisticsOperationsPage::default(),
                order: StatisticsOperationsOrder::Money,
            },
        )
        .await
        .unwrap();
        assert_eq!(stats.current.totals.totals.requests.total().unwrap(), 2);
        assert_eq!(stats.current.totals.totals.valuation.known_usd_picos, 350);
        assert_eq!(stats.current.totals.totals.cost.known_usd_picos, 350);
        assert_eq!(stats.models.total, 1);
    }
    let personal = StatisticsRepository::personal_facts_usage(
        &db,
        StatisticsSelfUsageQuery {
            user_id: user,
            from_ms: AT - 10,
            to_ms: AT + 10,
            filters: SelfStatisticsFilters::default(),
            buckets: vec![StatisticsBucketRange {
                start_ms: AT - 10,
                end_ms: AT + 10,
            }],
            physical_page: StatisticsSelfPage::default(),
            logical_page: StatisticsSelfPage::default(),
        },
    )
    .await
    .unwrap();
    assert_eq!(personal.totals.requests.total_count().unwrap(), 2);
    assert_eq!(personal.totals.wallet.known_debit_picos, 350);
    assert_eq!(personal.physical.total, 1);
    let opts = StatisticsRepository::personal_facts_history_options(
        &db,
        StatisticsSelfHistoryOptionsQuery {
            user_id: user,
            from_ms: AT - 10,
            to_ms: AT + 10,
            kind: StatisticsSelfOptionKind::ApiKey,
            search: String::new(),
            page: StatisticsSelfPage {
                limit: 100,
                offset: 0,
            },
        },
    )
    .await
    .unwrap();
    assert_eq!(opts.total, 1);
    assert_eq!(opts.items[0].name, "Current Key");
    assert_eq!(
        current_fixture::fingerprints(&db),
        fingerprint,
        "every history read is read-only"
    );
    assert!(matches!(
        QueryV2Repository::get_request(&db, uuid::Uuid::new_v4().to_string()).await,
        Err(cyder_database::error::PersistenceError::NotFound(_))
    ));
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_phase1_history_identity,
    postgres17_phase1_history_identity,
    history
);

async fn logical_history(db: TestDatabase) {
    use cyder_database::catalog_v2::CatalogV2Repository as Catalog;
    use cyder_domain::{logical_model::capability::*, model::LogicalCapabilityPolicy};
    let mut input = setup_mode(&db, AccountingMode::CostOnly).await;
    let physical = Catalog::get_model(&db, 22).await.unwrap();
    let logical = VersionedCapabilityLogicalModel {
        root: CapabilityLogicalModelRoot {
            id: 33000,
            current_version_id: 33001,
            current_public_name: "original-logical".into(),
            description: None,
            revision: 0,
            deleted_at: None,
            created_at: NOW,
            updated_at: NOW,
        },
        current: CapabilityLogicalModelVersion {
            id: 33001,
            logical_model_id: 33000,
            public_name: "original-logical".into(),
            target_model_id: 22,
            is_enabled: true,
            capability_policy: LogicalCapabilityPolicy::FollowTarget,
            created_at: NOW,
        },
    };
    Catalog::insert_logical_model(&db, logical.clone(), &physical)
        .await
        .unwrap();
    input.logical_model_id = Some(33000);
    input.logical_model_version_id = Some(33001);
    input.requested_model_namespace = "LOGICAL".into();
    input.requested_model_name = "original-logical-fast".into();
    input.requested_model_variant = "SUFFIX".into();
    input.resolved_patch_suffix = Some("fast".into());
    input.base_requested_model_name = Some("original-logical".into());
    let request_id = input.envelope.request_id().as_str().to_owned();
    let user = input.envelope.user_identity().user_id();
    TerminalStoreV21::persist(&db, input).await.unwrap();
    let draft = CapabilityLogicalModelDraft {
        public_name: "current-logical".into(),
        description: None,
        target_model_id: 22,
        is_enabled: true,
        capability_policy: LogicalCapabilityPolicy::FollowTarget,
    };
    let plan = logical
        .plan_update(0, 33002, AT + 1, draft, &physical, &physical)
        .unwrap();
    Catalog::commit_logical_model(&db, 33000, plan, AT + 1)
        .await
        .unwrap();
    let current = Catalog::get_logical_model(&db, 33000).await.unwrap();
    Catalog::delete_logical_model(&db, 33000, current.root.revision, AT + 2)
        .await
        .unwrap();
    let record = QueryV2Repository::get_request(&db, request_id.clone())
        .await
        .unwrap();
    assert_eq!(record.requested_model_name, "original-logical-fast");
    assert_eq!(
        record.logical_model_name.as_deref(),
        Some("original-logical")
    );
    let own = QueryV2Repository::get_user_request(&db, user, request_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(own.requested_model_name, "original-logical-fast");
    assert_eq!(own.logical_model_name.as_deref(), Some("original-logical"));
    let snapshots = sources(&db, Some(user)).await;
    assert_eq!(snapshots.len(), 1);
    assert_eq!(
        snapshots[0]
            .request
            .dimensions()
            .logical_model
            .as_ref()
            .unwrap()
            .name
            .as_deref(),
        Some("original-logical")
    );
    let options = QueryV2Repository::user_request_filter_options(&db, user, String::new(), 100, 0)
        .await
        .unwrap();
    assert!(
        options
            .items
            .iter()
            .any(|v| v.kind == "LOGICAL" && v.id == 33000 && v.name == "original-logical")
    );
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_phase1_logical_history,
    postgres17_phase1_logical_history,
    logical_history
);
