//! Actual opposite-model transactions must share an ordered root lock set.
use super::*;
use cyder_domain::{
    cost::rating::{FrozenOwnerPricing, request::FrozenRequestPricing},
    model::BillingScene,
    usage::{observation::*, owners::normalize_request_usage},
};
use diesel::{connection::SimpleConnection, sql_types::BigInt};

async fn requests(db: &TestDatabase) -> [TerminalRequestInput; 2] {
    fixture::seed(db, AccountingMode::WalletAndCost, true).await;
    fixture::seed_tool(db).await;
    for model in [1000, 2000] {
        db.execute_transactional_fixture_batch(format!(
            "INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES({model},1,{model}+1,'lock-model-{model}',0,1,1);
             INSERT INTO model_version_capability(model_version_id,capability) VALUES({model}+1,'CONVERSATION'),({model}+1,'HOSTED_IMAGE_TOOL');
             INSERT INTO model_version(id,model_id,provider_id,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) VALUES({model}+1,{model},1,'lock-model-{model}','lock-upstream-{model}',TRUE,TRUE,1);
             INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at) VALUES({model}+100,{model},'CONVERSATION',{model}+101,0,1,1),({model}+200,{model},'HOSTED_IMAGE_TOOL',{model}+201,0,1,1);
             INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at) VALUES({model}+101,{model}+100,{model},'WALLET_AND_COST',100,1),({model}+201,{model}+200,{model},'WALLET_AND_COST',200,1);"
        )).await.unwrap();
    }
    // Disjoint Users keep the User wallet lock from serializing this proof.
    db.execute_transactional_fixture_batch("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES(8,'opposite-owner','Other',TRUE,0,1,1,'user','$argon2id$synthetic-lock-verifier','00000000-0000-4000-8000-000000000002',1);
        INSERT INTO api_key(id,user_id,name,is_enabled,revision,created_at,updated_at) VALUES(60,8,'opposite-owner',TRUE,0,1,1);
        INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,created_at) VALUES(62,60,'opposite-owner-key','masked',1);
        INSERT INTO credit_account VALUES(8,'USD',5,0,0,1);
        INSERT INTO credit_transaction(id,user_id,kind,amount_picos,created_at) VALUES(601,8,'OPENING_GRANT',5,1);").await.unwrap();
    let make = |primary_model: i64, tool_model: i64, record, other| {
        let base = fixture::input_with_tool(record);
        let original = base.pricing().unwrap();
        let mut primary = original.primary().draft().clone();
        primary.model_version_id = FactId::try_new(primary_model + 1).unwrap();
        primary.billing_profile_version_id = FactId::try_new(primary_model + 101).unwrap();
        let mut tool = original.tools().next().unwrap().draft().clone();
        tool.model_version_id = FactId::try_new(tool_model + 1).unwrap();
        tool.billing_profile_version_id = FactId::try_new(tool_model + 201).unwrap();
        let pricing = FrozenRequestPricing::try_new(
            100,
            FrozenOwnerPricing::try_new(primary).unwrap(),
            [(2, FrozenOwnerPricing::try_new(tool).unwrap())]
                .into_iter()
                .collect(),
            Some(MoneyCurrency::Usd),
            original.fx(),
        )
        .unwrap();
        let mut observation = RequestUsageObservation::default();
        for (ordinal, model, role, scene, producer) in [
            (
                1,
                primary_model,
                UsageComponentRole::Primary,
                BillingScene::Conversation,
                UsageProducerProfile::OpenAiConversation,
            ),
            (
                2,
                tool_model,
                UsageComponentRole::HostedImageTool,
                BillingScene::HostedImageTool,
                UsageProducerProfile::HostedImageTool,
            ),
        ] {
            let identity = UsageComponentIdentity::new(
                ordinal,
                role,
                scene,
                1,
                model,
                model + 1,
                format!("lock-model-{model}"),
                format!("lock-upstream-{model}"),
            )
            .unwrap();
            let mut owner = UsageComponentObservation::new(identity, producer).unwrap();
            let quantities = if role == UsageComponentRole::Primary {
                vec![(TOKEN_INPUT_STANDARD, 0), (TOKEN_OUTPUT_STANDARD, 0)]
            } else {
                vec![(IMAGE_OUTPUT_FINAL, 1)]
            };
            for (key, quantity) in quantities {
                owner
                    .observe_quantity(
                        key,
                        quantity,
                        UsageQuantitySource::ProviderReported,
                        UsageAccountingRole::Chargeable,
                        UsageObservationSemantics::TerminalAbsolute,
                    )
                    .unwrap();
            }
            if role == UsageComponentRole::HostedImageTool {
                owner
                    .observe_image_result(
                        ImageResultIdentity::new("opposite-tool", format!("image-{record}"))
                            .unwrap(),
                        ImageResultClass::Final,
                        ImageResultSource::ProviderResponse,
                        None,
                        true,
                        true,
                    )
                    .unwrap();
                owner.observe_execution();
            }
            owner.observe_terminal();
            observation.add_component(owner).unwrap();
        }
        let usage = normalize_request_usage(&observation.freeze(UsageFactFinality::Final).unwrap())
            .unwrap();
        let mut graph = base.terminal().input().clone();
        graph.artifacts.clear();
        graph.record.model_id = Some(FactId::try_new(primary_model).unwrap());
        graph.record.model_version_id = Some(FactId::try_new(primary_model + 1).unwrap());
        graph.record.requested_model_name = Some(format!("lock-model-{primary_model}"));
        if other {
            graph.record.user_id = FactId::try_new(8).unwrap();
            graph.record.api_key_id = Some(FactId::try_new(60).unwrap());
            graph.record.api_key_credential_id = Some(FactId::try_new(62).unwrap());
        }
        fixture::rated_input(graph, usage, Some(pricing))
    };
    [make(1000, 2000, 9901, false), make(2000, 1000, 9902, true)]
}

#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL test resource; run serially"]
async fn postgres_opposite_primary_tool_models_commit_both_user_wallets() {
    #[derive(QueryableByName)]
    struct Waiting {
        #[diesel(sql_type=BigInt)]
        count: i64,
    }
    async fn wait(conn: &mut diesel::PgConnection, count: i64) {
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            let mut poll = tokio::time::interval(std::time::Duration::from_millis(10));
            loop {
                poll.tick().await;
                let waiting = diesel::sql_query("SELECT COUNT(*) AS count FROM pg_stat_activity WHERE datname=current_database() AND usename=current_user AND state='active' AND cardinality(pg_blocking_pids(pid))>0 AND query LIKE 'UPDATE model SET revision=revision WHERE id=%'").get_result::<Waiting>(conn).unwrap();
                if waiting.count == count { break; }
            }
        }).await.expect("actual terminal transactions must reach model-root SQL waits");
    }
    let mut resource = crate::bootstrap::Fixture::new(true);
    let db = resource.repository().await;
    let [forward, reverse] = requests(&db).await;
    let before = [
        Wallets::get(&db, 7).await.unwrap(),
        Wallets::get(&db, 8).await.unwrap(),
    ];
    let mut blocker = diesel::PgConnection::establish(db.database_url()).unwrap();
    blocker
        .batch_execute("BEGIN; UPDATE model SET revision=revision WHERE id=2000")
        .unwrap();
    let mut probe = diesel::PgConnection::establish(db.database_url()).unwrap();
    let runtime = db.runtime();
    let input = reverse.clone();
    let first = tokio::spawn(async move { TerminalStore::persist(&runtime, input).await });
    wait(&mut probe, 1).await;
    let runtime = db.runtime();
    let input = forward.clone();
    let second = tokio::spawn(async move { TerminalStore::persist(&runtime, input).await });
    wait(&mut probe, 2).await;
    blocker.batch_execute("ROLLBACK").unwrap();
    let (first, second) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        tokio::join!(first, second)
    })
    .await
    .unwrap();
    assert!(matches!(
        first.unwrap().unwrap(),
        TerminalPersistOutcome::Inserted(_)
    ));
    assert!(matches!(
        second.unwrap().unwrap(),
        TerminalPersistOutcome::Inserted(_)
    ));
    for (index, input) in [forward, reverse].into_iter().enumerate() {
        let record = input.terminal().input().record.record_id.get();
        let actual = cyder_database::test_support::terminal_read::load_terminal(
            &db,
            input.terminal().input().record.request_id.as_str(),
        )
        .await
        .unwrap();
        assert_eq!(actual, *input.terminal());
        assert_eq!(actual.input().tools.len(), 1);
        assert_eq!(
            scalar(
                &db,
                &format!(
                    "SELECT COUNT(*) AS value FROM credit_transaction WHERE request_record_id={record} AND kind='COST_DEBIT' AND amount_picos=-11"
                )
            ),
            1
        );
        let wallet = Wallets::get(&db, 7 + index as i64).await.unwrap();
        assert_eq!(
            wallet.amounts().available(),
            before[index].amounts().available() - 11
        );
        assert_eq!(
            wallet.amounts().consumed(),
            before[index].amounts().consumed() + 11
        );
        assert_eq!(wallet.revision(), before[index].revision() + 1);
        assert!(matches!(
            TerminalStore::persist(&db, input).await.unwrap(),
            TerminalPersistOutcome::Existing(_)
        ));
        assert_eq!(Wallets::get(&db, 7 + index as i64).await.unwrap(), wallet);
    }
    assert!(db.runtime().close_and_drain().await.completed);
}
