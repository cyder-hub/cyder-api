use super::seed::{Fixture, Model};
use crate::{Job, Scenario, save, summary};
use cyder_domain::{
    cost::{
        accounting::AccountingMode,
        rate_card::*,
        rating::{request::*, *},
    },
    fx::FxRatio,
    model::BillingScene,
    request_evidence::facts::*,
    usage::{observation::*, owners::*},
};
use serde_json::{Value, json};
use std::{hint::black_box, time::Instant};

pub fn id(n: i64) -> FactId {
    FactId::try_new(n).unwrap()
}
pub fn mode(value: &str) -> AccountingMode {
    value.replace('-', "_").to_uppercase().parse().unwrap()
}
pub fn currency(value: &str) -> MoneyCurrency {
    if value == "usd" {
        MoneyCurrency::Usd
    } else {
        assert_eq!(value, "cny");
        MoneyCurrency::Cny
    }
}
pub fn payload(scene: BillingScene) -> ValidatedPricingPayload {
    let mut items = vec![PriceItem {
        selector: if scene == BillingScene::Conversation {
            PriceSelector::RequestCount
        } else {
            PriceSelector::Usage {
                key: IMAGE_OUTPUT_FINAL,
            }
        },
        unit_price: UnitPrice::Flat {
            amount_picos: if scene == BillingScene::Conversation {
                700
            } else {
                1400
            },
        },
        charge_trigger: if scene == BillingScene::Conversation {
            Some(ChargeTrigger::UpstreamDispatched)
        } else {
            None
        },
    }];
    if scene == BillingScene::Conversation {
        for key in [TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD] {
            items.push(PriceItem {
                selector: PriceSelector::Usage { key },
                unit_price: UnitPrice::Flat { amount_picos: 0 },
                charge_trigger: None,
            });
        }
    }
    ValidatedPricingPayload::try_new(
        scene,
        None,
        PricingPayload {
            standard: Some(PriceProfile {
                tier_mode: TierMode::None,
                base: PriceBand {
                    min_basis_quantity: 0,
                    items,
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap()
}
pub fn owner(m: &Model, card: MoneyCurrency, mode: AccountingMode, at: i64) -> FrozenOwnerPricing {
    FrozenOwnerPricing::try_new(OwnerPricingDraft {
        model_version_id: id(m.version_id),
        billing_profile_version_id: id(m.profile_version_id),
        scene: m.scene,
        mode,
        card: Some(
            FrozenRateCard::try_new(
                id(if card == MoneyCurrency::Usd { 0 } else { 200 }
                    + if m.scene == BillingScene::Conversation {
                        101
                    } else {
                        201
                    }),
                card,
                payload(m.scene),
                1,
                None,
                at,
            )
            .unwrap(),
        ),
        adjustment: None,
        token_contract: TokenPriceContract::WireTotals,
        image_namespaces: ImageSpecNamespaces::default(),
        dispatch_issues: vec![],
    })
    .unwrap()
}
pub fn context(
    primary: &Model,
    tools: &[Model],
    card: MoneyCurrency,
    wallet: MoneyCurrency,
    mode: AccountingMode,
    at: i64,
    fx_id: i64,
    fx_at: i64,
) -> FrozenRequestPricing {
    FrozenRequestPricing::try_new(
        at,
        owner(primary, card, mode, at),
        tools
            .iter()
            .enumerate()
            .map(|(i, m)| (i as u16 + 2, owner(m, card, mode, at)))
            .collect(),
        if mode.requires_wallet() {
            Some(wallet)
        } else {
            None
        },
        FrozenRequestFx::try_new(id(fx_id), FxRatio::try_new(7, 1).unwrap(), fx_at).unwrap(),
    )
    .unwrap()
}
fn owner_usage(primary: &Model, tools: &[Model], offset: usize) -> NormalizedRequestUsage {
    let mut observation = RequestUsageObservation::default();
    for (i, m) in std::iter::once(primary).chain(tools).enumerate() {
        let main = i == 0;
        let mut c = UsageComponentObservation::new(
            UsageComponentIdentity::new(
                if main { 1 } else { (i + offset + 1) as u16 },
                if main {
                    UsageComponentRole::Primary
                } else {
                    UsageComponentRole::HostedImageTool
                },
                m.scene,
                m.provider_id,
                m.id,
                m.version_id,
                &m.name,
                "benchmark-upstream",
            )
            .unwrap(),
            if main {
                UsageProducerProfile::OpenAiConversation
            } else {
                UsageProducerProfile::HostedImageTool
            },
        )
        .unwrap();
        for (key, value) in if main {
            vec![(TOKEN_INPUT_STANDARD, 10), (TOKEN_OUTPUT_STANDARD, 20)]
        } else {
            vec![(IMAGE_OUTPUT_FINAL, 1)]
        } {
            c.observe_quantity(
                key,
                value,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
        }
        if !main {
            c.observe_image_result(
                ImageResultIdentity::new("benchmark-tool", "image-1").unwrap(),
                ImageResultClass::Final,
                ImageResultSource::ProviderResponse,
                None,
                true,
                true,
            )
            .unwrap();
        }
        c.observe_execution();
        c.observe_terminal();
        observation.add_component(c).unwrap();
    }
    normalize_request_usage(&observation.freeze(UsageFactFinality::Final).unwrap()).unwrap()
}
pub fn usage(primary: &Model, tools: &[Model]) -> Vec<NormalizedRequestUsage> {
    if tools.is_empty() {
        return vec![owner_usage(primary, tools, 0)];
    }
    tools
        .chunks(MAX_USAGE_COMPONENTS - 1)
        .enumerate()
        .map(|(chunk, tools)| owner_usage(primary, tools, chunk * (MAX_USAGE_COMPONENTS - 1)))
        .collect()
}
pub fn rate(usage: &[NormalizedRequestUsage], context: &FrozenRequestPricing) -> RatedRequest {
    // Wire observation bounds stay unchanged. Native evidence may own eight distinct tools.
    let mut result = rate_request(usage[0].clone(), Some(context)).unwrap();
    for part in &usage[1..] {
        let mut next = rate_request(part.clone(), Some(context)).unwrap();
        assert_eq!(result.primary, next.primary);
        let offset = result.tools.len() as u32;
        for tool in &mut next.tools {
            tool.tool_ordinal += offset;
        }
        for reference in &mut next.fx {
            for owner in &mut reference.uses {
                if let Some(ordinal) = &mut owner.tool_ordinal {
                    *ordinal += offset;
                }
            }
            assert!(
                reference.issues.is_empty(),
                "fixed fixture has no FX failure"
            );
            if let Some(existing) = result
                .fx
                .iter_mut()
                .find(|r| r.fx_rate_fact_id == reference.fx_rate_fact_id)
            {
                existing.uses.extend(reference.uses.iter().cloned());
                existing.uses.sort();
                existing.uses.dedup();
            } else {
                result.fx.push(reference.clone());
            }
        }
        result.tools.extend(next.tools);
    }
    let debit = result.primary.money.wallet_amount_picos.get()
        + result
            .tools
            .iter()
            .map(|t| t.owner.money.wallet_amount_picos.get())
            .sum::<i64>();
    result.cost_debit_picos = if debit > 0 { Some(-debit) } else { None };
    result
}
pub fn oracle(
    rated: &RatedRequest,
    tools: usize,
    card: MoneyCurrency,
    wallet: MoneyCurrency,
    mode: AccountingMode,
) -> Value {
    assert_eq!(rated.tools.len(), tools);
    let mut total = 0;
    for (i, owner) in std::iter::once(&rated.primary)
        .chain(rated.tools.iter().map(|t| &t.owner))
        .enumerate()
    {
        let raw = if i == 0 { 700 } else { 1400 };
        let usd = if card == MoneyCurrency::Usd {
            raw
        } else {
            raw / 7
        };
        let debit = if !mode.requires_wallet() {
            0
        } else if card == wallet {
            raw
        } else if wallet == MoneyCurrency::Usd {
            usd
        } else {
            usd * 7
        };
        assert_eq!(owner.money.amount_picos.get(), raw);
        assert_eq!(owner.money.usd_amount_picos.get(), usd);
        assert_eq!(owner.money.wallet_amount_picos.get(), debit);
        assert_eq!(
            owner.cost_status,
            if mode.includes_cost() {
                PricingStatus::Rated
            } else {
                PricingStatus::NotBillable
            }
        );
        assert_eq!(
            owner.wallet_settlement_status,
            if mode.requires_wallet() {
                WalletSettlementStatus::Settled
            } else {
                WalletSettlementStatus::NotRequired
            }
        );
        total += debit;
    }
    assert_eq!(
        rated.cost_debit_picos,
        if total > 0 { Some(-total) } else { None }
    );
    json!({"pricing_picos":700+tools as i64*1400,"wallet_debit_picos":total,"tools":tools,"passed":true,"method":"integer constants and exact 7:1 conversion; no rate_request in expected calculation"})
}
fn sample(round: usize, index: usize, phase: &str, elapsed: u128, operations: usize) -> Value {
    json!({"round":round,"index":index,"phase":phase,"status":"success","elapsed_ns":elapsed,"operations":operations,"unit":"batch_ns"})
}
pub async fn run(job: &Job) -> Result<Value, String> {
    let mut results = vec![];
    for s in &job.scenarios {
        crate::begin_scenario(job, &results, s);
        let p = &s.parameters;
        let tools = p["tools"].as_u64().unwrap() as usize;
        let card = currency(p["card"].as_str().unwrap());
        let wallet = currency(p["wallet"].as_str().unwrap());
        let mode = mode(p["mode"].as_str().unwrap());
        if p["action"] == "rating" {
            let models = Fixture::synthetic_models();
            let primary = &models[0];
            let tools_input = &models[4..4 + tools];
            let context = context(
                primary,
                tools_input,
                card,
                wallet,
                mode,
                job.anchor_ms,
                500,
                1,
            );
            let usage = usage(primary, tools_input);
            let check = oracle(&rate(&usage, &context), tools, card, wallet, mode);
            let mut samples = vec![];
            let (warmup, count, operations) = if job.check() {
                (0, 1, 1)
            } else {
                (5, 30, 1000)
            };
            for i in 0..warmup + count {
                let begin = Instant::now();
                for _ in 0..operations {
                    black_box(rate(black_box(&usage), black_box(&context)));
                }
                samples.push(sample(
                    0,
                    i,
                    if i < warmup { "warmup" } else { "sample" },
                    begin.elapsed().as_nanos(),
                    operations,
                ));
                crate::retain_sample(job, s, samples.last().unwrap());
            }
            results.push(json!({"id":s.id,"status":"completed","oracle":check,"samples":samples,"summary":summary(&samples,"batch"),"fixture":{"primary":primary,"tools":tools_input,"primary_flat_picos":700,"tool_image_picos":1400,"factor_permille":1000,"fx":"USD/CNY 7/1","rating_calls_per_operation":usage.len(),"native_tools":"at eight tools, rate 7+1 actual owners and merge the primary once; production component bound remains eight"}}));
        } else {
            results.push(write(job, s).await?);
        }
        save(
            job.output.join("results.json"),
            &json!({"scenarios":results}),
        );
    }
    Ok(json!({"scenarios":results}))
}

async fn write(job: &Job, s: &Scenario) -> Result<Value, String> {
    use cyder_database::{credit_account::WalletRepository, terminal::TerminalStore};
    let tools = s.parameters["tools"].as_u64().unwrap() as usize;
    let mode = mode(s.parameters["mode"].as_str().unwrap());
    let mut samples = vec![];
    let mut rounds = vec![];
    for round in 0..if job.check() { 1 } else { 3 } {
        let preparation = Instant::now();
        let fixture = Fixture::with_mode(
            s.parameters["db"].as_str().unwrap(),
            job.anchor_ms,
            Some(mode),
        )
        .await;
        let user = &fixture.users[16];
        let primary = &fixture.models[0];
        let tool_models = &fixture.models[4..4 + tools];
        // Version IDs in a write must reference the actual persisted card versions.
        let context = fixture.pricing_context(
            primary,
            tool_models,
            MoneyCurrency::Usd,
            MoneyCurrency::Cny,
            mode,
            job.anchor_ms,
        );
        let usage = usage(primary, tool_models);
        let check = oracle(
            &rate(&usage, &context),
            tools,
            MoneyCurrency::Usd,
            MoneyCurrency::Cny,
            mode,
        );
        let (warmup, count) = if job.check() { (0, 1) } else { (100, 1000) };
        let inputs: Vec<_> = (0..warmup + count)
            .map(|i| {
                fixture.terminal(
                    user,
                    primary,
                    tool_models,
                    mode,
                    job.anchor_ms + i as i64,
                    fixture.database.runtime().id_generator().generate_id(),
                    "SUCCESS",
                    true,
                )
            })
            .collect();
        let before = WalletRepository::get(&fixture.database, user.id)
            .await
            .unwrap()
            .amounts()
            .available();
        let prepare_ns = preparation.elapsed().as_nanos();
        for (index, input) in inputs.into_iter().enumerate() {
            let scope = super::observation::scope(&fixture.database);
            let begin = Instant::now();
            let commit = scope
                .run(TerminalStore::persist(&fixture.database, input))
                .await
                .map_err(|error| {
                    use cyder_database::terminal::TerminalStoreError::*;
                    let message = match error {
                        HistoricalReference(field) => {
                            format!("terminal historical reference: {field}")
                        }
                        Evidence(error) => format!("terminal evidence: {error}"),
                        Pricing(error) => format!("terminal pricing: {error}"),
                        OwnerMismatch => "terminal owner mismatch".into(),
                        InvalidInput => "terminal invalid input".into(),
                        _ => "terminal database or wallet failure".into(),
                    };
                    eprintln!("{message}");
                    message
                })?;
            let elapsed = begin.elapsed().as_nanos();
            assert!(matches!(
                commit,
                cyder_database::terminal::TerminalPersistOutcome::Inserted(_)
            ));
            let mut value = sample(
                round,
                index,
                if index < warmup { "warmup" } else { "sample" },
                elapsed,
                1,
            );
            value["database_observation"] = serde_json::to_value(scope.finish_caller()).unwrap();
            crate::retain_sample(job, s, &value);
            samples.push(value);
        }
        let after = WalletRepository::get(&fixture.database, user.id)
            .await
            .unwrap()
            .amounts()
            .available();
        let debit = check["wallet_debit_picos"].as_i64().unwrap();
        assert_eq!(before - after, debit * (warmup + count) as i64);
        fixture.verify_counts(
            warmup + count,
            tools * (warmup + count),
            if debit > 0 { warmup + count } else { 0 },
        );
        let round_samples = samples
            .iter()
            .filter(|sample| sample["round"] == round)
            .cloned()
            .collect::<Vec<_>>();
        rounds.push(json!({"round":round,"summary":summary(&round_samples,"operation"),"preparation_ns":prepare_ns,"oracle":check,"available_before_picos":before.to_string(),"available_after_picos":after.to_string(),"fixture":fixture.manifest()}));
        fixture.close().await;
    }
    Ok(
        json!({"id":s.id,"status":"completed","rounds":rounds,"samples":samples,"summary":summary(&samples,"operation")}),
    )
}
