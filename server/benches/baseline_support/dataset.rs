use super::{pricing, seed::Fixture};
use crate::save;
use cyder_database::{
    credit_account::WalletRepository,
    terminal::{TerminalPersistOutcome, TerminalRequestInput, TerminalStore},
    test_support::fresh::rows,
};
use cyder_domain::{
    request_evidence::facts::*,
    statistics::{
        StatisticsTimezone,
        admin_time::{AdminStatisticsTimePlan, AdminStatisticsTimeSelection},
    },
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path, time::Instant};

pub struct Dataset {
    pub count: usize,
    pub details: BTreeMap<usize, String>,
    pub selected_user: usize,
    pub selected_model: usize,
    pub selected_logical: usize,
    pub plan: AdminStatisticsTimePlan,
    pub records: Vec<Value>,
    pub oracle: Value,
    pub preparation_ns: u128,
}

fn classification(index: usize) -> (&'static str, bool, usize) {
    match index % 100 {
        0..60 => ("SUCCESS", true, 0),
        60..75 => ("SUCCESS", true, 1),
        75..80 => ("SUCCESS", true, 8),
        80..85 => ("ERROR", true, 0),
        85..88 => ("ERROR", true, 1),
        88..90 => ("ERROR", true, 8),
        90..92 => ("CANCELLED", true, 1),
        92..95 => ("CANCELLED", true, 8),
        _ => ("ERROR", false, 0),
    }
}

impl Dataset {
    pub fn expected_money(
        &self,
        fixture: &Fixture,
    ) -> BTreeMap<String, BTreeMap<String, (String, String)>> {
        let mut values = BTreeMap::<String, BTreeMap<String, (i64, i64)>>::new();
        for record in self
            .records
            .iter()
            .filter(|r| r["range"] == "current" && r["dispatched"] == true)
        {
            let user = &fixture.users[record["user_index"].as_u64().unwrap() as usize];
            let primary = record["model_index"].as_u64().unwrap() as usize;
            for (ordinal, index) in std::iter::once(primary)
                .chain(
                    record["tool_model_indices"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|n| n.as_u64().unwrap() as usize),
                )
                .enumerate()
            {
                let model = &fixture.models[index];
                let raw = if ordinal == 0 { 700 } else { 1400 };
                let usd = if model.card == MoneyCurrency::Usd {
                    raw
                } else {
                    raw / 7
                };
                let mut add = |measure: &str, currency: MoneyCurrency, amount, usd| {
                    let entry = values
                        .entry(measure.into())
                        .or_default()
                        .entry(
                            if currency == MoneyCurrency::Usd {
                                "USD"
                            } else {
                                "CNY"
                            }
                            .into(),
                        )
                        .or_default();
                    entry.0 += amount;
                    entry.1 += usd;
                };
                add("pricing", model.card, raw, usd);
                if model.mode.includes_cost() {
                    add("cost", model.card, raw, usd);
                }
                if model.mode.requires_wallet() {
                    let amount = if model.card == user.currency {
                        raw
                    } else if user.currency == MoneyCurrency::Usd {
                        usd
                    } else {
                        usd * 7
                    };
                    add("wallet", user.currency, amount, usd);
                }
            }
        }
        values
            .into_iter()
            .map(|(measure, currencies)| {
                (
                    measure,
                    currencies
                        .into_iter()
                        .map(|(currency, (amount, usd))| {
                            (currency, (amount.to_string(), usd.to_string()))
                        })
                        .collect(),
                )
            })
            .collect()
    }
    pub async fn seed(fixture: &Fixture, count: usize, output: &Path) -> Self {
        assert!([1000, 10000, 50000].contains(&count));
        let start = Instant::now();
        let plan = AdminStatisticsTimePlan::at_anchor(
            AdminStatisticsTimeSelection::default(),
            StatisticsTimezone::parse("Asia/Shanghai").unwrap(),
            fixture.anchor,
            chrono::Utc::now().timestamp_millis(),
        )
        .unwrap();
        let previous = plan.previous.unwrap();
        let mut details = BTreeMap::new();
        let mut records = vec![];
        let mut expected_debits = vec![0i64; 32];
        let mut debit_rows = 0;
        let mut expected_status = BTreeMap::<String, usize>::new();
        let mut expected_classes = BTreeMap::<usize, usize>::new();
        let primary_indices: Vec<_> = fixture
            .models
            .iter()
            .enumerate()
            .filter(|(_, m)| m.scene == cyder_domain::model::BillingScene::Conversation)
            .map(|(i, _)| i)
            .collect();
        for ordinal in 0..count {
            let (status, dispatched, tool_count) = classification(ordinal);
            *expected_status.entry(status.into()).or_default() += 1;
            *expected_classes.entry(tool_count).or_default() += 1;
            let user_index = ordinal % 32;
            let user = &fixture.users[user_index];
            let model_index = primary_indices[ordinal % 16];
            let model = &fixture.models[model_index];
            let provider_base = model_index / 12 * 12;
            let tools = &fixture.models[provider_base + 4..provider_base + 4 + tool_count];
            let range = if ordinal < count / 2 {
                plan.current
            } else {
                previous
            };
            let within = ordinal % (count / 2);
            let at = range.start_ms
                + (range.end_ms - range.start_ms - 1000) * within as i64 / (count / 2) as i64;
            assert!(at + 10 < range.end_ms && at + 10 <= fixture.anchor);
            let record_id = fixture.database.runtime().id_generator().generate_id();
            let input = fixture.terminal(
                user, model, tools, model.mode, at, record_id, status, dispatched,
            );
            let mut graph = input.terminal().input().clone();
            let key_index = (ordinal / 32) % 2;
            graph.record.api_key_id = Some(pricing::id(user.keys[key_index].id));
            graph.record.api_key_credential_id =
                Some(pricing::id(user.keys[key_index].credential_id));
            let logical = if dispatched && ordinal % 2 == 0 {
                fixture
                    .logical
                    .iter()
                    .position(|(_, _, target)| *target == model.id)
            } else {
                None
            };
            if let Some(index) = logical {
                let (root, version, _) = fixture.logical[index];
                graph.record.logical_model_id = Some(pricing::id(root));
                graph.record.logical_model_version_id = Some(pricing::id(version));
                let p = model_index / 12;
                let m = model_index % 12;
                graph.record.requested_model_name = Some(format!("benchmark-logical-{p}-{m}"));
            } else if dispatched {
                graph.record.requested_model_name = Some(format!(
                    "benchmark-{}/{name}",
                    model_index / 12,
                    name = model.name
                ));
            }
            let mut expected_debit = 0;
            if dispatched {
                for (index, owner) in std::iter::once(model).chain(tools).enumerate() {
                    let raw = if index == 0 { 700 } else { 1400 };
                    let usd = if owner.card == MoneyCurrency::Usd {
                        raw
                    } else {
                        raw / 7
                    };
                    let wallet = if !owner.mode.requires_wallet() {
                        0
                    } else if owner.card == user.currency {
                        raw
                    } else if user.currency == MoneyCurrency::Usd {
                        usd
                    } else {
                        usd * 7
                    };
                    let money = if index == 0 {
                        input.rated().primary.money
                    } else {
                        input.rated().tools[index - 1].owner.money
                    };
                    assert_eq!(money.amount_picos.get(), raw);
                    assert_eq!(money.usd_amount_picos.get(), usd);
                    assert_eq!(money.wallet_amount_picos.get(), wallet);
                    expected_debit += wallet;
                }
            } else {
                assert!(input.rated().tools.is_empty() && input.rated().pricing_at.is_none());
                assert_eq!(input.rated().primary.money.amount_picos.get(), 0);
                assert_eq!(input.rated().primary.usage.flags.status(), None);
            }
            assert_eq!(
                input.cost_debit_picos(),
                if expected_debit > 0 {
                    Some(-expected_debit)
                } else {
                    None
                }
            );
            expected_debits[user_index] += expected_debit;
            debit_rows += usize::from(expected_debit > 0);
            let request_id = graph.record.request_id.as_str().to_owned();
            let input = TerminalRequestInput::new(
                TerminalRecord::try_new(graph).unwrap(),
                input.rated().clone(),
                input.pricing().cloned().map(Box::new),
                None,
            );
            assert!(matches!(
                TerminalStore::persist(&fixture.database, input)
                    .await
                    .unwrap(),
                TerminalPersistOutcome::Inserted(_)
            ));
            if dispatched {
                details
                    .entry(tool_count)
                    .or_insert_with(|| request_id.clone());
            }
            records.push(json!({"ordinal":ordinal,"record_id":record_id.to_string(),"request_id":request_id,"user_index":user_index,"key_index":key_index,"model_index":if dispatched{Some(model_index)}else{None},"tool_model_indices":if dispatched{(provider_base+4..provider_base+4+tool_count).collect::<Vec<_>>()}else{vec![]},"logical_index":logical,"status":status,"dispatched":dispatched,"tool_count":tool_count,"received_at":at,"range":if ordinal<count/2{"current"}else{"previous"},"wallet_debit_picos":expected_debit.to_string()}));
        }
        assert_eq!(
            expected_status,
            BTreeMap::from([
                ("SUCCESS".into(), count * 80 / 100),
                ("ERROR".into(), count * 15 / 100),
                ("CANCELLED".into(), count * 5 / 100)
            ])
        );
        assert_eq!(
            expected_classes,
            BTreeMap::from([
                (0, count * 70 / 100),
                (1, count * 20 / 100),
                (8, count * 10 / 100)
            ])
        );
        fixture.verify_counts(count, count, debit_rows);
        for (name, expected) in &expected_status {
            assert_eq!(
                rows(
                    &fixture.database,
                    &format!(
                        "SELECT CAST(count(*) AS TEXT) AS value FROM request_record WHERE status='{name}'"
                    )
                ),
                vec![expected.to_string()]
            );
        }
        for range in [plan.current, previous] {
            assert_eq!(
                rows(
                    &fixture.database,
                    &format!(
                        "SELECT CAST(count(*) AS TEXT) AS value FROM request_record WHERE received_at>={} AND received_at<{}",
                        range.start_ms, range.end_ms
                    )
                ),
                vec![(count / 2).to_string()]
            );
        }
        assert_eq!(
            rows(
                &fixture.database,
                "SELECT CAST(count(*) AS TEXT) AS value FROM request_record_tool t JOIN request_record r ON r.record_id=t.request_record_id JOIN model_version m ON m.id=t.model_version_id WHERE m.provider_id<>r.provider_id"
            ),
            vec!["0"]
        );
        for (index, user) in fixture.users.iter().enumerate() {
            let wallet = WalletRepository::get(&fixture.database, user.id)
                .await
                .unwrap();
            assert_eq!(
                wallet.amounts().available(),
                1_000_000_000_000_000 - expected_debits[index]
            );
        }
        let selected_user = 2;
        let selected_model = records
            .iter()
            .find(|r| {
                r["user_index"] == selected_user
                    && r["model_index"].is_number()
                    && r["range"] == "current"
            })
            .unwrap()["model_index"]
            .as_u64()
            .unwrap() as usize;
        let selected_logical = records
            .iter()
            .find_map(|r| r["logical_index"].as_u64())
            .unwrap() as usize;
        let oracle = json!({"passed":true,"method":"closed 100-request matrix, exact integer owner constants, independent persisted COUNT and wallet checks","status":expected_status,"tool_classes":expected_classes,"requests":count,"tools":count,"current":count/2,"previous":count/2,"request_debit_rows":debit_rows,
            "wallet_debits":expected_debits.iter().map(i64::to_string).collect::<Vec<_>>(),"cross_provider_tools":0,"chosen_user_index":selected_user,"chosen_model_index":selected_model,"chosen_logical_index":selected_logical});
        let dataset = Self {
            count,
            details,
            selected_user,
            selected_model,
            selected_logical,
            plan,
            records,
            oracle,
            preparation_ns: start.elapsed().as_nanos(),
        };
        save(
            output.join("fixture.json"),
            &json!({"entities":fixture.manifest(),"time":dataset.plan,"records":dataset.records,"oracle":dataset.oracle,"preparation_ns":dataset.preparation_ns}),
        );
        dataset
    }
}
