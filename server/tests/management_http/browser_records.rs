use std::{collections::BTreeMap, sync::Arc};

use cyder_database::{
    DatabaseIoConfig,
    fx_rate::FxRateRepository,
    runtime::DatabaseRuntime,
    terminal::{TerminalRequestInput, TerminalStore},
};
use cyder_domain::{
    cost::{accounting::AccountingMode, rating::request::*, rating::*},
    id::IdGenerator,
    model::BillingScene,
    request_evidence::{facts::*, *},
    usage::{observation::*, owners::*},
};
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Model {
    id: i64,
    version_id: i64,
    billing_profile_version_id: i64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    user_id: i64,
    key_id: i64,
    key_credential_id: i64,
    provider_id: i64,
    provider_version_id: i64,
    provider_credential_id: i64,
    model: Model,
    tools: Vec<Model>,
}
fn id(value: i64) -> FactId {
    FactId::try_new(value).unwrap()
}
fn owner(model: &Model, scene: BillingScene) -> FrozenOwnerPricing {
    FrozenOwnerPricing::try_new(OwnerPricingDraft {
        model_version_id: id(model.version_id),
        billing_profile_version_id: id(model.billing_profile_version_id),
        scene,
        mode: AccountingMode::CostOnly,
        card: None,
        adjustment: None,
        token_contract: TokenPriceContract::WireTotals,
        image_namespaces: ImageSpecNamespaces::default(),
        dispatch_issues: vec![],
    })
    .unwrap()
}
fn observations(input: &Input, tools: bool) -> NormalizedRequestUsage {
    let mut observation = RequestUsageObservation::default();
    for (index, model) in std::iter::once(&input.model)
        .chain(input.tools.iter().take(if tools { 3 } else { 0 }))
        .enumerate()
    {
        let primary = index == 0;
        let mut component = UsageComponentObservation::new(
            UsageComponentIdentity::new(
                index as u16 + 1,
                if primary {
                    UsageComponentRole::Primary
                } else {
                    UsageComponentRole::HostedImageTool
                },
                if primary {
                    BillingScene::Conversation
                } else {
                    BillingScene::HostedImageTool
                },
                input.provider_id,
                model.id,
                model.version_id,
                format!("browser-owner-{index}"),
                "synthetic-upstream",
            )
            .unwrap(),
            if primary {
                UsageProducerProfile::OpenAiConversation
            } else {
                UsageProducerProfile::HostedImageTool
            },
        )
        .unwrap();
        for key in if primary {
            vec![TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD]
        } else {
            vec![IMAGE_OUTPUT_FINAL]
        } {
            component
                .observe_quantity(
                    key,
                    1,
                    UsageQuantitySource::ProviderReported,
                    UsageAccountingRole::Chargeable,
                    UsageObservationSemantics::TerminalAbsolute,
                )
                .unwrap();
        }
        component.observe_execution();
        component.observe_terminal();
        observation.add_component(component).unwrap();
    }
    normalize_request_usage(&observation.freeze(UsageFactFinality::Final).unwrap()).unwrap()
}
fn event(index: u64) -> TransformEvent {
    TransformEvent {
        phase: TransformPhase::RequestEncode,
        semantic_object: TransformSemanticUnit::RequestEnvelope,
        action: TransformEventAction::Supplement,
        reason_code: TransformReasonCode::SyntheticAnthropicMaxTokens,
        impact: TransformEventImpact::Equivalent,
        occurrence_count: std::num::NonZeroU64::new(3).unwrap(),
        parameters: TransformSafeParameters {
            default_max_tokens: Some(1024),
            input_count: Some(index),
            ..Default::default()
        },
    }
}

pub async fn seed() {
    let data = cyder_api::config::paths::ConfigPaths::current()
        .unwrap()
        .directory()
        .join("data");
    assert!(data.is_absolute());
    let input: Input =
        serde_json::from_slice(&std::fs::read(data.join("browser-record-input.json")).unwrap())
            .unwrap();
    assert_eq!(input.tools.len(), 3);
    let generator = Arc::new(IdGenerator::new(30));
    let database = DatabaseRuntime::connect(
        &data.join("db/test.sqlite").to_string_lossy(),
        1,
        DatabaseIoConfig::default(),
        Arc::clone(&generator),
    )
    .await
    .unwrap();
    let now = chrono::Utc::now().timestamp_millis();
    let fx = FxRateRepository::effective_at(&database, now)
        .await
        .unwrap()
        .unwrap();
    let mut samples = Vec::new();
    for (name, request, response) in [
        (
            "partial",
            TransformStatus::Lossy,
            TransformStatus::NotExecuted,
        ),
        (
            "empty",
            TransformStatus::Passthrough,
            TransformStatus::Passthrough,
        ),
        (
            "converted",
            TransformStatus::Converted,
            TransformStatus::Converted,
        ),
        (
            "unavailable",
            TransformStatus::Unknown,
            TransformStatus::Unknown,
        ),
        ("many", TransformStatus::Lossy, TransformStatus::NotExecuted),
        (
            "tools",
            TransformStatus::Lossy,
            TransformStatus::NotExecuted,
        ),
    ] {
        let record_id = id(generator.generate_id());
        let request_id = uuid::Uuid::new_v4().to_string();
        let context = FrozenRequestPricing::try_new(
            now,
            owner(&input.model, BillingScene::Conversation),
            if name == "tools" {
                input
                    .tools
                    .iter()
                    .enumerate()
                    .map(|(i, m)| (i as u16 + 2, owner(m, BillingScene::HostedImageTool)))
                    .collect()
            } else {
                BTreeMap::new()
            },
            None,
            FrozenRequestFx::try_new(id(fx.id()), fx.candidate().ratio(), fx.effective_at())
                .unwrap(),
        )
        .unwrap();
        let rated = rate_request(observations(&input, name == "tools"), Some(&context)).unwrap();
        let record = serde_json::from_value(json!({
            "record_id":record_id,"request_id":request_id,"user_id":input.user_id.to_string(),
            "api_key_id":input.key_id.to_string(),"api_key_credential_id":input.key_credential_id.to_string(),
            "model_id":input.model.id.to_string(),"model_version_id":input.model.version_id.to_string(),
            "provider_id":input.provider_id.to_string(),"provider_version_id":input.provider_version_id.to_string(),
            "provider_credential_id":input.provider_credential_id.to_string(),"api_id":"chat_completions",
            "requested_model_name":"browser-records/native","operation":"CONVERSATION","downstream_protocol":"OPENAI",
            "status":"SUCCESS","visibility":"headers_committed","upstream_outcome":"SUCCEEDED","actual_response_mode":"NON_STREAMING",
            "upstream_http_status":200,"received_at":now,"persisted_at":now+10,"total_duration_ms":10,
            "request_source":"STANDARD","upstream_request_sent_after_ms":0,
        })).unwrap();
        let detail = serde_json::from_value(json!({"terminal_stage":"DOWNSTREAM_DELIVERY","downstream_http_status":200,
            "upstream_request_sent_at":now,"actual_upstream_method":"POST","actual_upstream_url":"http://127.0.0.1/native",
            "request_contract":"CHAT_COMPLETIONS","producer_profile":UsageProducerProfile::OpenAiConversation})).unwrap();
        let mut facts = rated.request_data(record_id, Some(0), None, detail);
        facts.request_transform_status = request;
        facts.response_transform_status = response;
        let unavailable = Some(DiagnosticUnavailableReason::ObservationFailed);
        facts.diagnostic_json = Some(match name {
            "partial" => Diagnostic {
                request: DiagnosticSide {
                    events: vec![event(0)],
                    unavailable_reason: unavailable,
                },
                response: DiagnosticSide::default(),
            },
            "unavailable" => Diagnostic {
                request: DiagnosticSide {
                    events: vec![],
                    unavailable_reason: unavailable,
                },
                response: DiagnosticSide {
                    events: vec![],
                    unavailable_reason: unavailable,
                },
            },
            "many" => Diagnostic {
                request: DiagnosticSide {
                    events: (0..131).map(event).collect(),
                    unavailable_reason: None,
                },
                response: DiagnosticSide::default(),
            },
            _ => Diagnostic::default(),
        });
        let terminal = TerminalRecord::try_new(TerminalRecordInput {
            record,
            data: facts,
            tools: rated.tool_rows(record_id),
            artifacts: vec![],
        })
        .unwrap();
        let prepared = TerminalRequestInput::new(terminal, rated, Some(Box::new(context)), None);
        prepared.verify_first_write().unwrap();
        TerminalStore::persist(&database, prepared).await.unwrap();
        samples.push(
            json!({"name":name,"request_id":request_id,"request":request,"response":response}),
        );
    }
    std::fs::write(
        data.join("browser-record-samples.json"),
        serde_json::to_vec(&samples).unwrap(),
    )
    .unwrap();
    database.close_and_drain().await;
}
