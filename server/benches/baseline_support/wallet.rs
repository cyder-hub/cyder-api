use super::seed::Fixture;
use crate::{Job, Scenario, save, summary};
use cyder_api::service::runtime::user_governance::{
    MemoryUserRuntimeStore, RedisUserRuntimeStore, UserRuntimePolicy, UserRuntimeStore,
};
use cyder_database::{
    credit_account::{WalletAdjustmentInput, WalletRepository},
    credit_replenishment::{PlanRepository, PlanSave},
    terminal::{TerminalPersistOutcome, TerminalStore, TerminalStoreError},
    test_support::fresh::rows,
    user::UserRepository,
    user_admission_policy::UserAdmissionPolicyRepository,
};
use cyder_domain::{
    credit::{wallet::*, *},
    user::UserAdmissionPolicyDraft,
};
use futures::{StreamExt, stream};
use serde_json::{Value, json};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

const GRANT: i64 = 100_000_000;
fn transient_status(error: TerminalStoreError) -> Result<&'static str, TerminalStoreError> {
    use cyder_database::error::PersistenceError;
    let error = match error {
        TerminalStoreError::Database(error) => {
            TerminalStoreError::Persistence(PersistenceError::from(error))
        }
        error => error,
    };
    match error {
        TerminalStoreError::Persistence(PersistenceError::SqliteBusy(_)) => Ok("busy"),
        TerminalStoreError::Persistence(PersistenceError::QueueFull { .. }) => Ok("queue_full"),
        TerminalStoreError::Persistence(PersistenceError::AcquireTimeout { .. }) => Ok("timeout"),
        error => Err(error),
    }
}
fn outcomes(samples: &[Value]) -> Value {
    let statuses: std::collections::BTreeSet<_> = samples
        .iter()
        .map(|sample| sample["status"].as_str().unwrap())
        .collect();
    Value::Object(
        statuses
            .into_iter()
            .map(|status| {
                let matching = samples
                    .iter()
                    .filter(|sample| sample["status"] == status)
                    .map(|sample| {
                        let mut sample = sample.clone();
                        sample["status"] = json!("success");
                        sample
                    })
                    .collect::<Vec<_>>();
                (status.to_string(), summary(&matching, "operation"))
            })
            .collect(),
    )
}
fn verify_outcome_reporting() {
    let busy = TerminalStoreError::Database(diesel::result::Error::DatabaseError(
        diesel::result::DatabaseErrorKind::Unknown,
        Box::new("database is locked".to_string()),
    ));
    assert_eq!(transient_status(busy).unwrap(), "busy");
    assert!(transient_status(TerminalStoreError::OwnerMismatch).is_err());
    let samples = vec![
        json!({"phase":"sample","status":"busy","elapsed_ns":20}),
        json!({"phase":"sample","status":"success","elapsed_ns":10}),
    ];
    let result = outcomes(&samples);
    assert_eq!(result["busy"]["samples"], 1);
    assert_eq!(result["busy"]["p95"], 20.0);
    assert_eq!(result["success"]["median"], 10.0);
}
fn sample(round: usize, index: usize, warmup: usize, start: Instant, metadata: Value) -> Value {
    json!({"round":round,"index":index,"phase":if index<warmup{"warmup"}else{"sample"},"status":"success","elapsed_ns":start.elapsed().as_nanos(),"operations":1,"unit":"operation_ns","result":metadata})
}
fn user_index(s: &Scenario, index: usize) -> usize {
    if s.parameters["distribution"] == "hot" {
        2
    } else {
        index % 32
    }
}
fn adjustment(
    user: i64,
    index: u128,
    operation: CreditAdjustmentOperation,
    amount: i64,
    at: i64,
) -> WalletAdjustmentInput {
    WalletAdjustmentInput {
        user_id: user,
        operation_id: uuid::Uuid::from_u128(index + 1),
        operation,
        amount: ManagerAmountMicros::try_new(amount).unwrap(),
        reason: "Synthetic benchmark adjustment".into(),
        created_at: at,
    }
}
fn ledger(f: &Fixture) {
    assert_eq!(
        rows(
            &f.database,
            "SELECT CAST(count(*) AS TEXT) AS value FROM credit_account a WHERE a.available_amount_picos<>(SELECT COALESCE(SUM(t.amount_picos),0) FROM credit_transaction t WHERE t.user_id=a.user_id)"
        ),
        vec!["0"]
    );
}
async fn redis_store() -> (
    Arc<dyn UserRuntimeStore>,
    Option<(cyder_api::service::redis::RedisPool, String)>,
) {
    use bb8_redis::RedisConnectionManager;
    let value = std::env::var("CYDER_TEST_REDIS_URL").expect("isolated Redis required");
    let url = url::Url::parse(&value).unwrap();
    assert_eq!(url.scheme(), "redis");
    assert_eq!(url.host_str(), Some("127.0.0.1"));
    assert_eq!(url.path(), "/15");
    let pool = bb8::Pool::builder()
        .max_size(32)
        .connection_timeout(Duration::from_secs(5))
        .build(RedisConnectionManager::new(value).unwrap())
        .await
        .unwrap();
    let prefix = format!("cyder:benchmark:{}:", uuid::Uuid::new_v4().simple());
    (
        Arc::new(RedisUserRuntimeStore::new(
            pool.clone(),
            prefix.clone(),
            Duration::from_secs(900),
            Duration::from_secs(3600),
        )),
        Some((pool, prefix)),
    )
}
pub async fn cleanup_redis(owned: Option<(cyder_api::service::redis::RedisPool, String)>) -> Value {
    if let Some((pool, prefix)) = owned {
        let mut connection = pool.get().await.unwrap();
        let mut cursor = 0u64;
        let mut keys = vec![];
        loop {
            let (next, found): (u64, Vec<String>) = redis::cmd("SCAN")
                .arg(cursor)
                .arg("MATCH")
                .arg(format!("{prefix}*"))
                .arg("COUNT")
                .arg(100)
                .query_async(&mut *connection)
                .await
                .unwrap();
            keys.extend(found);
            cursor = next;
            if cursor == 0 {
                break;
            }
        }
        assert!(keys.len() <= 128 && keys.iter().all(|k| k.starts_with(&prefix)));
        if !keys.is_empty() {
            let _: i64 = redis::cmd("DEL")
                .arg(&keys)
                .query_async(&mut *connection)
                .await
                .unwrap();
        }
        let mut cursor = 0u64;
        loop {
            let (next, left): (u64, Vec<String>) = redis::cmd("SCAN")
                .arg(cursor)
                .arg("MATCH")
                .arg(format!("{prefix}*"))
                .arg("COUNT")
                .arg(100)
                .query_async(&mut *connection)
                .await
                .unwrap();
            assert!(left.is_empty());
            cursor = next;
            if cursor == 0 {
                break;
            }
        }
        json!({"namespace":prefix,"removed_owned_keys":keys.len(),"remaining_owned_keys":0})
    } else {
        json!({"backend":"memory","persistent_keys":false})
    }
}

pub async fn run(job: &Job) -> Result<Value, String> {
    verify_outcome_reporting();
    let mut results = vec![];
    for s in &job.scenarios {
        crate::begin_scenario(job, &results, s);
        let mut samples = vec![];
        let mut rounds = vec![];
        for round in 0..if job.check() { 1 } else { 3 } {
            let p = &s.parameters;
            let action = p["action"].as_str().unwrap();
            let backend = p["backend"].as_str().unwrap();
            let prepare = Instant::now();
            let f = Fixture::with_mode(
                if backend == "postgres" {
                    "postgres"
                } else {
                    "sqlite"
                },
                job.anchor_ms,
                Some(cyder_domain::cost::accounting::AccountingMode::WalletAndCost),
            )
            .await;
            let (warmup, count) = if job.check() { (0, 1) } else { (100, 1000) };
            let concurrency = p["concurrency"].as_u64().unwrap() as usize;
            let mut expected = vec![0i64; 32];
            let before: Vec<_> = f.users.iter().map(|_| 1_000_000_000_000_000i64).collect();
            let extra;
            if action == "wallet" {
                let inputs: Vec<_> = (0..warmup + count)
                    .map(|i| {
                        let u = user_index(s, i);
                        let model = &f.models[0];
                        let id = f.database.runtime().id_generator().generate_id();
                        (
                            i,
                            u,
                            id,
                            f.terminal(
                                &f.users[u],
                                model,
                                &[],
                                model.mode,
                                job.anchor_ms + i as i64,
                                id,
                                "SUCCESS",
                                true,
                            ),
                        )
                    })
                    .collect();
                let preparation_ns = prepare.elapsed().as_nanos();
                let mut iterator = inputs.into_iter();
                for (phase_count, offset) in [(warmup, 0), (count, warmup)] {
                    let operations: Vec<_> = iterator.by_ref().take(phase_count).collect();
                    let measured = stream::iter(operations)
                        .map(|(index, u, id, input)| {
                            let database = f.database.clone();
                            async move {
                                let scope = super::observation::scope(&database);
                                let start = Instant::now();
                                let result =
                                    scope.run(TerminalStore::persist(&database, input)).await;
                                let elapsed = start.elapsed();
                                let status = match result {
                                    Ok(TerminalPersistOutcome::Inserted(_)) => "success",
                                    Ok(TerminalPersistOutcome::Existing(_)) => {
                                        panic!("fresh request already existed")
                                    }
                                    Err(error) => transient_status(error).unwrap_or_else(|_| {
                                        panic!(
                                            "terminal correctness or unclassified execution failure"
                                        )
                                    }),
                                };
                                let mut value = sample(
                                    round,
                                    index,
                                    warmup,
                                    start,
                                    json!({"user_index":u,"record_id":id.to_string()}),
                                );
                                value["elapsed_ns"] = json!(elapsed.as_nanos());
                                value["status"] = json!(status);
                                value["database_observation"] =
                                    serde_json::to_value(scope.finish_caller()).unwrap();
                                crate::retain_sample(job, s, &value);
                                value
                            }
                        })
                        .buffer_unordered(concurrency)
                        .collect::<Vec<_>>()
                        .await;
                    assert_eq!(measured.len(), phase_count);
                    let _ = offset;
                    samples.extend(measured);
                }
                let committed: Vec<_> = samples
                    .iter()
                    .filter(|sample| sample["round"] == round && sample["status"] == "success")
                    .collect();
                for sample in &committed {
                    expected[sample["result"]["user_index"].as_u64().unwrap() as usize] += 700;
                }
                let actual_ids: std::collections::BTreeSet<_> = rows(
                    &f.database,
                    "SELECT CAST(record_id AS TEXT) AS value FROM request_record",
                )
                .into_iter()
                .collect();
                let committed_ids: std::collections::BTreeSet<_> = committed
                    .iter()
                    .map(|sample| sample["result"]["record_id"].as_str().unwrap().to_string())
                    .collect();
                assert_eq!(
                    actual_ids, committed_ids,
                    "failed operations must leave no request or debit"
                );
                // USD/CNY wallets remain separate; USD prices convert exactly at 7:1.
                for i in 0..32 {
                    if f.users[i].currency
                        == cyder_domain::request_evidence::facts::MoneyCurrency::Cny
                    {
                        expected[i] *= 7;
                    }
                }
                for (i, user) in f.users.iter().enumerate() {
                    assert_eq!(
                        WalletRepository::get(&f.database, user.id)
                            .await
                            .unwrap()
                            .amounts()
                            .available(),
                        before[i] - expected[i]
                    );
                }
                f.verify_counts(committed.len(), 0, committed.len());
                extra = json!({"preparation_ns":preparation_ns,"request_debit_rows":committed.len(),"failed_operations_left_no_rows":true,"attempted_operations":warmup+count,"wallet_debits_picos":expected.iter().map(i64::to_string).collect::<Vec<_>>(),"unique_record_ids":true,"entry":"TerminalStore atomic request and User-wallet transaction"});
            } else if action == "admission" {
                let (store, owned) = if backend == "redis" {
                    redis_store().await
                } else {
                    (
                        Arc::new(MemoryUserRuntimeStore::default()) as Arc<dyn UserRuntimeStore>,
                        None,
                    )
                };
                let mut policies = vec![];
                for user in &f.users {
                    let policy = UserAdmissionPolicyRepository::get(&f.database, user.id)
                        .await
                        .unwrap();
                    let policy = UserAdmissionPolicyRepository::update(
                        &f.database,
                        user.id,
                        policy.revision(),
                        job.anchor_ms,
                        UserAdmissionPolicyDraft {
                            rate_limit_rpm: Some(100000),
                            max_concurrent_requests: Some(32),
                        },
                    )
                    .await
                    .unwrap();
                    let root = UserRepository::get_root(&f.database, user.id)
                        .await
                        .unwrap();
                    let policy = UserRuntimePolicy::from_user(&root, &policy);
                    store.publish_policy(policy).await.unwrap();
                    policies.push(policy);
                }
                let business_at = job.anchor_ms.div_euclid(60000) * 60000;
                let preparation_ns = prepare.elapsed().as_nanos();
                for (phase_count, offset) in [(warmup, 0), (count, warmup)] {
                    let measured=stream::iter(offset..offset+phase_count).map(|index|{
                        let store=store.clone();let u=user_index(s,index);let policy=policies[u];
                        async move {let start=Instant::now();let lease=store.try_begin(policy.user_id,policy.revision,business_at+index as i64).await.unwrap();store.release(&lease).await.unwrap();let elapsed=start.elapsed();let mut value=sample(round,index,warmup,start,json!({"user_index":u,"business_at_ms":business_at+index as i64}));value["elapsed_ns"]=json!(elapsed.as_nanos());crate::retain_sample(job,s,&value);value}
                    }).buffer_unordered(concurrency).collect::<Vec<_>>().await;
                    assert_eq!(measured.len(), phase_count);
                    samples.extend(measured);
                }
                for user in &f.users {
                    assert_eq!(
                        store.snapshot(user.id).await.unwrap().current_concurrency,
                        0
                    );
                }
                drop(store);
                extra = json!({"preparation_ns":preparation_ns,"entry":"UserRuntimeStore try_begin plus release","rpm":100000,"concurrency_limit":32,"business_minute_ms":business_at,"cleanup":cleanup_redis(owned).await,"remaining_leases":0});
            } else if action == "adjustment" {
                let preparation_ns = prepare.elapsed().as_nanos();
                for index in 0..warmup + count {
                    let u = index % 32;
                    let user = &f.users[u];
                    let input = adjustment(
                        user.id,
                        index as u128,
                        CreditAdjustmentOperation::Add,
                        1,
                        job.anchor_ms + index as i64,
                    );
                    let scope = super::observation::scope(&f.database);
                    let start = Instant::now();
                    let receipt = scope
                        .run(WalletRepository::adjust(&f.database, input))
                        .await
                        .unwrap();
                    let elapsed = start.elapsed();
                    assert!(receipt.created && receipt.transaction_id.is_some());
                    assert_eq!(receipt.applied_delta_picos, 1_000_000);
                    expected[u] += 1_000_000;
                    let mut value = sample(
                        round,
                        index,
                        warmup,
                        start,
                        json!({"user_index":u,"operation_id":receipt.receipt.input().operation_id().to_string(),"delta_picos":"1000000"}),
                    );
                    value["elapsed_ns"] = json!(elapsed.as_nanos());
                    value["database_observation"] =
                        serde_json::to_value(scope.finish_caller()).unwrap();
                    crate::retain_sample(job, s, &value);
                    samples.push(value);
                }
                for (i, user) in f.users.iter().enumerate() {
                    assert_eq!(
                        WalletRepository::get(&f.database, user.id)
                            .await
                            .unwrap()
                            .amounts()
                            .available(),
                        before[i] + expected[i]
                    );
                }
                extra = json!({"preparation_ns":preparation_ns,"entry":"WalletRepository adjust","receipt_count":warmup+count,"positive_amount_micros":1});
            } else {
                assert_eq!(action, "plan");
                let topup = p["case"] == "top-up-to";
                let timezone: chrono_tz::Tz = "Asia/Shanghai".parse().unwrap();
                for user in &f.users {
                    PlanRepository::save(
                        &f.database,
                        PlanSave {
                            user_id: user.id,
                            expected_revision: None,
                            initial_enabled: Some(true),
                            rules: CreditPlanRules::new(
                                CreditTerms::try_new(
                                    if topup {
                                        CreditReplenishmentMode::TopUpTo
                                    } else {
                                        CreditReplenishmentMode::FixedGrant
                                    },
                                    GRANT,
                                    None,
                                )
                                .unwrap(),
                                CreditReplenishmentInterval::Daily,
                                timezone,
                            ),
                            now: job.anchor_ms,
                        },
                    )
                    .await
                    .unwrap();
                }
                let preparation_ns = prepare.elapsed().as_nanos();
                let mut prepared_ns = 0u128;
                for index in 0..warmup + count {
                    let prep = Instant::now();
                    let u = index % 32;
                    let user = &f.users[u];
                    let plan = PlanRepository::get(&f.database, user.id)
                        .await
                        .unwrap()
                        .unwrap();
                    let business_at = plan.plan.next_scheduled_at().unwrap();
                    if topup {
                        WalletRepository::adjust(
                            &f.database,
                            adjustment(
                                user.id,
                                1_000_000 + index as u128,
                                CreditAdjustmentOperation::SetTo,
                                0,
                                business_at - 1,
                            ),
                        )
                        .await
                        .unwrap();
                    }
                    let available = WalletRepository::get(&f.database, user.id)
                        .await
                        .unwrap()
                        .amounts()
                        .available();
                    prepared_ns += prep.elapsed().as_nanos();
                    let scope = super::observation::scope(&f.database);
                    let start = Instant::now();
                    let result = scope
                        .run(PlanRepository::execute_due(
                            &f.database,
                            user.id,
                            timezone,
                            business_at,
                        ))
                        .await
                        .unwrap()
                        .unwrap();
                    let elapsed = start.elapsed();
                    assert!(
                        result.processed_current_cycle && result.mutation.transaction_id.is_some()
                    );
                    assert_eq!(result.mutation.granted_amount_picos, GRANT);
                    assert_eq!(
                        result.mutation.wallet.amounts().available(),
                        available + GRANT
                    );
                    let mut value = sample(
                        round,
                        index,
                        warmup,
                        start,
                        json!({"user_index":u,"business_at_ms":business_at,"delta_picos":GRANT.to_string(),"transaction_id":result.mutation.transaction_id.unwrap().to_string()}),
                    );
                    value["elapsed_ns"] = json!(elapsed.as_nanos());
                    value["database_observation"] =
                        serde_json::to_value(scope.finish_caller()).unwrap();
                    crate::retain_sample(job, s, &value);
                    samples.push(value);
                }
                extra = json!({"preparation_ns":preparation_ns,"per_operation_preparation_ns":prepared_ns,"entry":"PlanRepository execute_due","interval":"DAILY","timezone":"Asia/Shanghai","grant_picos":GRANT.to_string(),"initial_cycle_preparation":"save enabled plan processes its initial natural cycle; those grants are outside samples","top_up_preparation":if topup{Some("unique Set(0) adjustment before each next natural cycle; excluded from measured grant")}else{None}});
            }
            ledger(&f);
            let round_samples = samples
                .iter()
                .filter(|s| s["round"] == round)
                .cloned()
                .collect::<Vec<_>>();
            rounds.push(json!({"round":round,"fixture":f.manifest(),"oracle":{"passed":true,"wallet_equals_posted_ledger":true},"details":extra,"summary":summary(&round_samples,"operation"),"outcomes":outcomes(&round_samples)}));
            f.close().await;
        }
        results.push(json!({"id":s.id,"status":"completed","rounds":rounds,"samples":samples,"summary":summary(&samples,"operation"),"outcomes":outcomes(&samples),"dispatch_order":"ascending operation index; spread assigns index modulo 32; concurrent completion order retained"}));
        save(
            job.output.join("results.json"),
            &json!({"scenarios":results}),
        );
    }
    Ok(json!({"scenarios":results}))
}
