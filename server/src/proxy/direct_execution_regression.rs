use cyder_domain::channel::{
    ApiRequestContractId, ChannelConfig, ChannelType, CompatibleApiRootConfig, KnownApiRootConfig,
    VertexChannelConfig,
};
use cyder_domain::request_evidence::{
    ApiKeySnapshot, ArtifactCaptureOutcomeV4, ArtifactFailureCodeV4, ArtifactInitialManifestV4,
    ArtifactKindV4, ArtifactPartialReasonV4, ArtifactStorageBackendV4,
    CompleteArtifactManifestInputV4, EvidenceGapReason, RequestRecordId, TransformOutcomeKind,
    TransformSemanticUnit, normalize_url,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
    io::Write as _,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use axum::{
    body::{Body, Bytes},
    extract::Request,
    http::{
        HeaderMap, Method, StatusCode,
        header::{CONTENT_TYPE, LOCATION},
    },
    response::Response,
    routing::any,
    serve,
};
use flate2::{Compression, write::GzEncoder};
use futures::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::{
    net::TcpListener,
    sync::{Mutex as AsyncMutex, Notify, oneshot},
    task::JoinHandle,
    time::timeout,
};
use tower::ServiceExt;

use super::{
    ExecutionStage, ResponseVisibility,
    cancellation::ProxyCancellationContext,
    create_proxy_router, create_proxy_router_for_app_state,
    request_context::{X_CLIENT_REQUEST_ID, X_REQUEST_ID},
};
use cyder_domain::cost::analysis::{CostAnalysisFilter, CostAnalysisTimeRange};
use {
    crate::config::{
        ClientIdentityConfig, DatabaseIoConfig, EvidenceWriterConfig, OutboundHttpConfig,
        PrometheusConfig, ProxyRequestConfig, ProxyTimeoutConfig,
    },
    crate::ingress::client_identity::ClientIdentityResolver,
    crate::service::{
        admin::{
            fx_rate::RecordManualFxRateCommand,
            model::{CreateModelInput, UpdateModelInput},
            provider::{
                BootstrapProviderCommand, CreateProviderCredentialInput, ProviderUpdateInput,
                UpdateProviderCredentialInput,
            },
            rate_card::CreateRateCardInput,
        },
        app_state::{AppState, create_test_app_state},
        artifact::ArtifactReadEncoding,
        cost_analysis::{
            CostAnalysisInterval, CostAnalysisProjectionMode, CostAnalysisQueryRequest,
            CostAnalysisReconciliationRequest, CostAnalysisScopeRequest, CostAnalysisTimezone,
        },
        infra::AppInfra,
        request_evidence::{
            EvidenceWriter, RequestEvidenceFinish, RequestEvidenceHandle, RequestEvidenceStart,
            RequestRecordPersistedContext, RequestRecordPersistedSink,
            RequestRecordPersistedSinkError,
        },
        vertex::{cache_vertex_token_for_test, vertex_token_is_cached_for_test},
    },
    crate::utils::sse::{SseFrame, SseParser},
    cyder_database::{
        TestDatabase,
        api_key::CreateApiKeyPayload,
        cost_analysis::CostAnalysisRepository,
        cost_fact::CostFactRepository,
        credit_account::CreditAccountRepository,
        model::UpdateModelData,
        provider::{ProviderApiKeyRepository, UpdateProviderApiKeyMetadata},
        request_patch::RequestPatchVariantRepository,
        request_record::{RequestRecordRepository, RequestRecordRow},
        runtime::DatabaseWorkload,
        test_support::TestPostgresAdvisoryLock,
    },
    cyder_domain::cost::{
        rate_card::{
            CurrencyCode, PRICING_SCHEMA_VERSION, PriceBandV1, PriceItemV1, PriceProfileV1,
            PricingPayloadV1,
        },
        rating::RatingStatus,
    },
    cyder_domain::credit::{CreditAdjustmentOperation, ManagerAmountMicros},
    cyder_domain::enums::{
        Action, ActualResponseMode, DownstreamProtocol, ModelKind, ProviderApiKeyMode,
        RequestOperation, RequestPatchOperation, RequestPatchPlacement, RequestRecordStatus,
        RequestStreamMode, UpstreamOutcome, UpstreamProtocol,
    },
    cyder_domain::request_patch::{RequestPatchRuleInput, RequestPatchVariantInput},
    cyder_domain::usage::{
        UsageBillability, UsageDetail, UsageEvidenceSource, UsageFinality, UsageMeter,
        UsageProducerProfile, UsageValue,
    },
    cyder_transform::SseEvent,
    cyder_transform::StreamTransformer,
};

const DOWNSTREAM_SECRET_MARKER: &str = "cyder-";
const PROVIDER_SECRET: &str = "provider-baseline-secret";

trait RequestRecordChannelTestExt {
    fn channel_type_for_test(&self) -> Option<ChannelType>;
    fn channel_api_selection_reason_for_test(
        &self,
    ) -> Option<cyder_domain::request_evidence::ChannelApiSelectionReason>;
    fn actual_upstream_url_for_test(&self) -> Option<String>;
}

impl RequestRecordChannelTestExt for RequestRecordRow {
    fn channel_type_for_test(&self) -> Option<ChannelType> {
        self.target
            .as_ref()
            .and_then(|target| target.channel_api.as_ref())
            .map(|api| api.identity.api().channel_type)
    }

    fn channel_api_selection_reason_for_test(
        &self,
    ) -> Option<cyder_domain::request_evidence::ChannelApiSelectionReason> {
        self.target
            .as_ref()
            .and_then(|target| target.channel_api.as_ref())
            .map(|api| api.selection_reason)
    }

    fn actual_upstream_url_for_test(&self) -> Option<String> {
        self.target
            .as_ref()
            .and_then(|target| target.channel_api.as_ref())
            .and_then(|api| api.actual_upstream_url.clone())
    }
}
const UPSTREAM_MODEL: &str = "baseline-upstream-model";
const DIRECT_CLIENT_REQUEST_ID: &str = "direct-execution.client-1";
const WAIT_TIMEOUT: Duration = Duration::from_secs(5);

const FIXTURE_SOURCES: [(&str, &str); 4] = [
    (
        "openai",
        include_str!("testdata/direct_execution/openai.json"),
    ),
    (
        "responses",
        include_str!("testdata/direct_execution/responses.json"),
    ),
    (
        "anthropic",
        include_str!("testdata/direct_execution/anthropic.json"),
    ),
    (
        "gemini",
        include_str!("testdata/direct_execution/gemini.json"),
    ),
];

const RESPONSES_TARGET_SOURCE: &str =
    include_str!("testdata/direct_execution/responses_target.json");
const ANTHROPIC_TARGET_SOURCE: &str =
    include_str!("testdata/direct_execution/anthropic_target.json");
const GEMINI_TARGET_SOURCE: &str = include_str!("testdata/direct_execution/gemini_target.json");

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct GoldenEvent {
    #[serde(default)]
    event: Option<String>,
    data: Value,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum DownstreamAuth {
    Bearer,
    XApiKey,
    GeminiQuery,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct RequestGolden {
    pub(super) downstream: Value,
    pub(super) upstream: Value,
    pub(super) upstream_path: String,
    #[serde(default)]
    upstream_query: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct NonStreamGolden {
    pub(super) upstream_response: Value,
    downstream_status: u16,
    downstream_content_type: String,
    downstream_response: Value,
}

#[derive(Clone, Debug, Deserialize)]
struct StreamGolden {
    downstream_request: Value,
    upstream_request: Value,
    upstream_path: String,
    #[serde(default)]
    upstream_query: Option<String>,
    upstream_events: Vec<GoldenEvent>,
    downstream_events: Vec<GoldenEvent>,
    downstream_content_type: String,
    expected_text: String,
}

#[derive(Clone, Debug, Deserialize)]
struct UsageGolden {
    input: i32,
    output: i32,
    total: i32,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct ErrorGolden {
    pub(super) downstream_request: Value,
    pub(super) upstream_status: u16,
    pub(super) upstream_response: Value,
    pub(super) downstream_status: u16,
    pub(super) downstream_response: Value,
}

#[derive(Clone, Debug, Deserialize)]
struct CancellationGolden {
    downstream_request: Value,
    upstream_request: Value,
    upstream_path: String,
    #[serde(default)]
    upstream_query: Option<String>,
    first_upstream_event: GoldenEvent,
    expected_status: RequestRecordStatus,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct DirectExecutionFixture {
    pub(super) protocol: DownstreamProtocol,
    pub(super) channel_type: ChannelType,
    pub(super) downstream_path: String,
    downstream_stream_path: String,
    pub(super) downstream_auth: DownstreamAuth,
    upstream_headers: BTreeMap<String, String>,
    pub(super) request: RequestGolden,
    pub(super) non_stream: NonStreamGolden,
    stream: StreamGolden,
    usage: UsageGolden,
    pub(super) error: ErrorGolden,
    cancellation: CancellationGolden,
}

fn fixture_request_contract(fixture: &DirectExecutionFixture) -> ApiRequestContractId {
    match fixture.channel_type {
        ChannelType::Openai | ChannelType::OpenaiCompatible => {
            ApiRequestContractId::ChatCompletions
        }
        ChannelType::ResponsesCompatible => ApiRequestContractId::Responses,
        ChannelType::Anthropic | ChannelType::AnthropicCompatible => {
            ApiRequestContractId::AnthropicMessages
        }
        ChannelType::Gemini | ChannelType::GeminiCompatible | ChannelType::VertexAi => {
            ApiRequestContractId::GeminiGenerateContent
        }
    }
}

fn fixture_upstream_protocol(fixture: &DirectExecutionFixture) -> UpstreamProtocol {
    fixture_request_contract(fixture).wire_protocol()
}

fn fixture_selection_reason(
    fixture: &DirectExecutionFixture,
) -> cyder_domain::request_evidence::ChannelApiSelectionReason {
    let same_wire = fixture_upstream_protocol(fixture)
        == match fixture.protocol {
            DownstreamProtocol::Openai => UpstreamProtocol::Openai,
            DownstreamProtocol::Responses => UpstreamProtocol::Responses,
            DownstreamProtocol::Anthropic => UpstreamProtocol::Anthropic,
            DownstreamProtocol::Gemini => UpstreamProtocol::Gemini,
        };
    match fixture.channel_type {
        ChannelType::Openai if same_wire => {
            cyder_domain::request_evidence::ChannelApiSelectionReason::ProtocolMatch
        }
        ChannelType::Openai => {
            cyder_domain::request_evidence::ChannelApiSelectionReason::ChannelDefault
        }
        ChannelType::Gemini if same_wire => {
            cyder_domain::request_evidence::ChannelApiSelectionReason::ProtocolMatch
        }
        ChannelType::Anthropic
        | ChannelType::Gemini
        | ChannelType::VertexAi
        | ChannelType::OpenaiCompatible
        | ChannelType::ResponsesCompatible
        | ChannelType::AnthropicCompatible
        | ChannelType::GeminiCompatible => {
            cyder_domain::request_evidence::ChannelApiSelectionReason::OnlyLegalApi
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
struct ResponsesTargetRequestGolden {
    non_stream: Value,
    stream: Value,
}

#[derive(Clone, Debug, Deserialize)]
struct ResponsesHttpErrorGolden {
    status: u16,
    response: Value,
}

#[derive(Clone, Debug, Deserialize)]
struct ResponsesTargetErrorGolden {
    http_429: ResponsesHttpErrorGolden,
    failed_response: Value,
    error_event: GoldenEvent,
}

#[derive(Clone, Debug, Deserialize)]
struct ResponsesTargetCancellationGolden {
    first_upstream_event: GoldenEvent,
}

#[derive(Clone, Debug, Deserialize)]
struct ResponsesTargetGolden {
    channel_type: ChannelType,
    base_url: String,
    upstream_headers: BTreeMap<String, String>,
    upstream_path: String,
    requests: BTreeMap<String, ResponsesTargetRequestGolden>,
    non_stream_response: Value,
    stream_events: Vec<GoldenEvent>,
    usage: UsageGolden,
    error: ResponsesTargetErrorGolden,
    cancellation: ResponsesTargetCancellationGolden,
}

#[derive(Clone, Debug, Deserialize)]
struct AnthropicTargetRequestGolden {
    downstream: String,
    non_stream: Value,
    stream: Value,
}

#[derive(Clone, Debug, Deserialize)]
struct AnthropicTargetErrorGolden {
    http_429: ResponsesHttpErrorGolden,
    stream_error_event: GoldenEvent,
}

#[derive(Clone, Debug, Deserialize)]
struct AnthropicTargetGolden {
    channel_type: ChannelType,
    base_url: String,
    upstream_headers: BTreeMap<String, String>,
    upstream_path: String,
    requests: Vec<AnthropicTargetRequestGolden>,
    non_stream_response: Value,
    stream_events: Vec<GoldenEvent>,
    usage: UsageGolden,
    error: AnthropicTargetErrorGolden,
    cancellation: ResponsesTargetCancellationGolden,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
enum GeminiFixtureAuth {
    XGoogApiKey,
    Bearer,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
enum GeminiFixtureAction {
    GenerateContent,
    StreamGenerateContent,
    CountTokens,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
enum GeminiFixtureCapability {
    Tools,
    Reasoning,
    Multimodal,
    StructuredOutput,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum GeminiFixtureCellStatus {
    Full,
    ControlledLoss,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
enum GeminiFixtureTerminal {
    Stop,
    MaxTokens,
    Safety,
    PromptBlock,
    ApplicationFailure,
    ObservationDegraded,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GeminiTargetProfileGolden {
    channel_type: ChannelType,
    base_url: String,
    auth: GeminiFixtureAuth,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GeminiTargetOperationGolden {
    action: GeminiFixtureAction,
    suffix: String,
    #[serde(default)]
    query: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GeminiAdvancedRequestGolden {
    capability: GeminiFixtureCapability,
    status: GeminiFixtureCellStatus,
    downstream_request: Value,
    expected_upstream: Value,
    #[serde(default)]
    expected_loss_reason: Option<String>,
    rejection_request: Value,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GeminiTargetRequestGolden {
    downstream: DownstreamProtocol,
    non_stream: Value,
    stream: Value,
    advanced: Vec<GeminiAdvancedRequestGolden>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GeminiCountTokensGolden {
    contents_request: Value,
    generate_content_request: Value,
    response: Value,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GeminiTerminalGolden {
    terminal: GeminiFixtureTerminal,
    response: Value,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GeminiOfficialFieldsGolden {
    request_part_tags: Vec<String>,
    finish_reasons: Vec<String>,
    usage_fields: Vec<String>,
    count_tokens_fields: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GeminiTargetErrorGolden {
    http_429: ResponsesHttpErrorGolden,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GeminiTargetGolden {
    fixture_version: u8,
    model: String,
    profiles: Vec<GeminiTargetProfileGolden>,
    operations: Vec<GeminiTargetOperationGolden>,
    requests: Vec<GeminiTargetRequestGolden>,
    non_stream_response: Value,
    stream_events: Vec<GoldenEvent>,
    count_tokens: GeminiCountTokensGolden,
    error: GeminiTargetErrorGolden,
    cancellation: ResponsesTargetCancellationGolden,
    terminal_cases: Vec<GeminiTerminalGolden>,
    official_fields: GeminiOfficialFieldsGolden,
}

pub(super) fn fixtures() -> Vec<(&'static str, DirectExecutionFixture)> {
    FIXTURE_SOURCES
        .iter()
        .map(|(name, source)| {
            let fixture = serde_json::from_str(source).unwrap_or_else(|error| {
                panic!("{name} direct execution fixture should parse: {error}")
            });
            (*name, fixture)
        })
        .collect()
}

fn ollama_openai_compatible_fixture() -> DirectExecutionFixture {
    let (_, mut fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("OpenAI direct execution fixture");
    fixture.channel_type = ChannelType::OpenaiCompatible;
    fixture.upstream_headers.insert(
        "authorization".to_string(),
        "Bearer ollama-local".to_string(),
    );
    fixture
}

fn openai_target_fixtures() -> Vec<(&'static str, DirectExecutionFixture)> {
    let fixtures = fixtures();
    let openai = fixtures
        .iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture.clone())
        .expect("OpenAI direct execution fixture");

    fixtures
        .into_iter()
        .map(|(name, mut fixture)| {
            fixture.channel_type = ChannelType::OpenaiCompatible;
            if fixture.protocol == DownstreamProtocol::Gemini {
                fixture.upstream_headers = openai.upstream_headers.clone();
                fixture.request.upstream = openai.request.upstream.clone();
                fixture.request.upstream["stream"] = json!(false);
                fixture.request.upstream_path = openai.request.upstream_path.clone();
                fixture.request.upstream_query = openai.request.upstream_query.clone();
                fixture.non_stream.upstream_response =
                    openai.non_stream.upstream_response.clone();
                fixture.non_stream.downstream_response["responseId"] =
                    json!("chatcmpl-baseline");
                fixture
                    .non_stream
                    .downstream_response
                    .as_object_mut()
                    .expect("Gemini response fixture must be an object")
                    .remove("usageMetadata");
                fixture.stream.upstream_request = openai.stream.upstream_request.clone();
                fixture.stream.upstream_path = openai.stream.upstream_path.clone();
                fixture.stream.upstream_query = openai.stream.upstream_query.clone();
                fixture.stream.upstream_events = openai.stream.upstream_events.clone();
                fixture.stream.downstream_events = vec![
                    GoldenEvent {
                        event: None,
                        data: json!({"candidates":[{"index":0,"content":{"role":"model","parts":[{"text":"baseline "}]}}]}),
                    },
                    GoldenEvent {
                        event: None,
                        data: json!({"candidates":[{"index":0,"content":{"role":"model","parts":[{"text":"pong"}]}}]}),
                    },
                    GoldenEvent {
                        event: None,
                        data: json!({"candidates":[{"index":0,"finishReason":"STOP"}]}),
                    },
                ];
                fixture.error.upstream_response = openai.error.upstream_response.clone();
                fixture.cancellation.upstream_request =
                    openai.cancellation.upstream_request.clone();
                fixture.cancellation.upstream_path = openai.cancellation.upstream_path.clone();
                fixture.cancellation.upstream_query = openai.cancellation.upstream_query.clone();
                fixture.cancellation.first_upstream_event =
                    openai.cancellation.first_upstream_event.clone();
            } else if fixture.protocol == DownstreamProtocol::Anthropic {
                fixture
                    .non_stream
                    .downstream_response
                    .as_object_mut()
                    .expect("Anthropic response fixture must be an object")
                    .remove("usage");
            }
            (name, fixture)
        })
        .collect()
}

fn responses_target_golden() -> ResponsesTargetGolden {
    serde_json::from_str(RESPONSES_TARGET_SOURCE)
        .expect("Responses target direct execution fixture should parse")
}

fn responses_target_fixtures() -> Vec<(&'static str, DirectExecutionFixture)> {
    let target = responses_target_golden();

    fixtures()
        .into_iter()
        .map(|(name, mut fixture)| {
            let request = target
                .requests
                .get(name)
                .unwrap_or_else(|| panic!("{name}: Responses target request fixture"));
            fixture.channel_type = target.channel_type;
            fixture.upstream_headers = target.upstream_headers.clone();
            fixture.request.upstream = request.non_stream.clone();
            fixture.request.upstream_path = target.upstream_path.clone();
            fixture.request.upstream_query = None;
            fixture.non_stream.upstream_response = target.non_stream_response.clone();
            fixture.stream.upstream_request = request.stream.clone();
            fixture.stream.upstream_path = target.upstream_path.clone();
            fixture.stream.upstream_query = None;
            fixture.stream.upstream_events = target.stream_events.clone();
            fixture.error.upstream_status = target.error.http_429.status;
            fixture.error.upstream_response = target.error.http_429.response.clone();
            fixture.cancellation.upstream_request = request.stream.clone();
            fixture.cancellation.upstream_path = target.upstream_path.clone();
            fixture.cancellation.upstream_query = None;
            fixture.cancellation.first_upstream_event =
                target.cancellation.first_upstream_event.clone();

            if fixture.protocol == DownstreamProtocol::Responses {
                fixture.non_stream.downstream_response = target.non_stream_response.clone();
                fixture.stream.downstream_events = target.stream_events.clone();
            }

            (name, fixture)
        })
        .collect()
}

fn parse_anthropic_target_golden(source: &str) -> Result<AnthropicTargetGolden, String> {
    let target: AnthropicTargetGolden =
        serde_json::from_str(source).map_err(|error| error.to_string())?;
    let mut requests = BTreeMap::new();
    for request in &target.requests {
        if requests
            .insert(request.downstream.as_str(), request)
            .is_some()
        {
            return Err(format!(
                "duplicate Anthropic target request case: {}",
                request.downstream
            ));
        }
    }
    let actual = requests.keys().copied().collect::<Vec<_>>();
    let expected = vec!["anthropic", "gemini", "openai", "responses"];
    if actual != expected {
        return Err(format!(
            "Anthropic target request cases must be exactly {expected:?}, got {actual:?}"
        ));
    }
    if target.upstream_path != "/v1/messages" {
        return Err(format!(
            "Anthropic target upstream path must be /v1/messages, got {}",
            target.upstream_path
        ));
    }
    Ok(target)
}

fn anthropic_target_golden() -> AnthropicTargetGolden {
    parse_anthropic_target_golden(ANTHROPIC_TARGET_SOURCE)
        .expect("Anthropic target direct execution fixture should parse")
}

fn parse_gemini_target_golden(source: &str) -> Result<GeminiTargetGolden, String> {
    let target: GeminiTargetGolden =
        serde_json::from_str(source).map_err(|error| error.to_string())?;

    if target.fixture_version != 1 {
        return Err(format!(
            "Gemini target fixture_version must be 1, got {}",
            target.fixture_version
        ));
    }
    if target.model != "$UPSTREAM_MODEL" {
        return Err("Gemini target model must be $UPSTREAM_MODEL".to_string());
    }

    let mut profiles = Vec::new();
    for profile in &target.profiles {
        if profiles.contains(&profile.channel_type) {
            return Err(format!(
                "duplicate Gemini target profile: {:?}",
                profile.channel_type
            ));
        }
        profiles.push(profile.channel_type);
    }
    let expected_profiles = vec![ChannelType::Gemini, ChannelType::VertexAi];
    if profiles != expected_profiles {
        return Err(format!(
            "Gemini target profiles must be exactly {expected_profiles:?}, got {profiles:?}"
        ));
    }
    if target.profiles[0].auth != GeminiFixtureAuth::XGoogApiKey
        || target.profiles[1].auth != GeminiFixtureAuth::Bearer
    {
        return Err("Gemini target profile auth contract is invalid".to_string());
    }

    let mut operations = BTreeMap::new();
    for operation in &target.operations {
        if operations.insert(operation.action, operation).is_some() {
            return Err(format!(
                "duplicate Gemini target operation: {:?}",
                operation.action
            ));
        }
    }
    let actual_operations = operations.keys().copied().collect::<Vec<_>>();
    let expected_operations = vec![
        GeminiFixtureAction::GenerateContent,
        GeminiFixtureAction::StreamGenerateContent,
        GeminiFixtureAction::CountTokens,
    ];
    if actual_operations != expected_operations {
        return Err(format!(
            "Gemini target operations must be exactly {expected_operations:?}, got {actual_operations:?}"
        ));
    }
    for (action, expected_suffix, expected_query) in [
        (
            GeminiFixtureAction::GenerateContent,
            ":generateContent",
            None,
        ),
        (
            GeminiFixtureAction::StreamGenerateContent,
            ":streamGenerateContent",
            Some("alt=sse"),
        ),
        (GeminiFixtureAction::CountTokens, ":countTokens", None),
    ] {
        let operation = operations[&action];
        if operation.suffix != expected_suffix || operation.query.as_deref() != expected_query {
            return Err(format!(
                "Gemini target {action:?} operation contract is invalid"
            ));
        }
    }

    let mut requests = Vec::new();
    for request in &target.requests {
        if requests.contains(&request.downstream) {
            return Err(format!(
                "duplicate Gemini target downstream request: {:?}",
                request.downstream
            ));
        }
        requests.push(request.downstream);
        let mut capabilities = BTreeMap::new();
        for advanced in &request.advanced {
            if capabilities.insert(advanced.capability, advanced).is_some() {
                return Err(format!(
                    "duplicate Gemini target capability {:?} for {:?}",
                    advanced.capability, request.downstream
                ));
            }
            let expected_status = if request.downstream == DownstreamProtocol::Gemini {
                GeminiFixtureCellStatus::Full
            } else {
                GeminiFixtureCellStatus::ControlledLoss
            };
            if advanced.status != expected_status {
                return Err(format!(
                    "Gemini target {:?} {:?} status must be {expected_status:?}",
                    request.downstream, advanced.capability
                ));
            }
            if advanced.status == GeminiFixtureCellStatus::ControlledLoss
                && advanced
                    .expected_loss_reason
                    .as_deref()
                    .is_none_or(str::is_empty)
            {
                return Err(format!(
                    "Gemini target {:?} {:?} controlled loss needs a reason",
                    request.downstream, advanced.capability
                ));
            }
        }
        let actual_capabilities = capabilities.keys().copied().collect::<Vec<_>>();
        let expected_capabilities = vec![
            GeminiFixtureCapability::Tools,
            GeminiFixtureCapability::Reasoning,
            GeminiFixtureCapability::Multimodal,
            GeminiFixtureCapability::StructuredOutput,
        ];
        if actual_capabilities != expected_capabilities {
            return Err(format!(
                "Gemini target {:?} capabilities must be exactly {expected_capabilities:?}, got {actual_capabilities:?}",
                request.downstream
            ));
        }
    }
    let expected_downstreams = vec![
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini,
    ];
    if requests != expected_downstreams {
        return Err(format!(
            "Gemini target downstream requests must be exactly {expected_downstreams:?}, got {requests:?}"
        ));
    }

    let mut terminals = BTreeSet::new();
    for terminal in &target.terminal_cases {
        if !terminals.insert(terminal.terminal) {
            return Err(format!(
                "duplicate Gemini target terminal case: {:?}",
                terminal.terminal
            ));
        }
    }
    let expected_terminals = BTreeSet::from([
        GeminiFixtureTerminal::Stop,
        GeminiFixtureTerminal::MaxTokens,
        GeminiFixtureTerminal::Safety,
        GeminiFixtureTerminal::PromptBlock,
        GeminiFixtureTerminal::ApplicationFailure,
        GeminiFixtureTerminal::ObservationDegraded,
    ]);
    if terminals != expected_terminals {
        return Err(format!(
            "Gemini target terminal cases must be exactly {expected_terminals:?}, got {terminals:?}"
        ));
    }

    for (name, fields) in [
        (
            "request_part_tags",
            target.official_fields.request_part_tags.as_slice(),
        ),
        (
            "finish_reasons",
            target.official_fields.finish_reasons.as_slice(),
        ),
        (
            "usage_fields",
            target.official_fields.usage_fields.as_slice(),
        ),
        (
            "count_tokens_fields",
            target.official_fields.count_tokens_fields.as_slice(),
        ),
    ] {
        let unique = fields.iter().collect::<BTreeSet<_>>();
        if fields.is_empty() || unique.len() != fields.len() {
            return Err(format!(
                "Gemini target official field list {name} must be non-empty and unique"
            ));
        }
    }

    Ok(target)
}

fn gemini_target_golden() -> GeminiTargetGolden {
    parse_gemini_target_golden(GEMINI_TARGET_SOURCE)
        .expect("Gemini target direct execution fixture should parse")
}

fn gemini_target_fixtures() -> Vec<(&'static str, DirectExecutionFixture)> {
    let target = gemini_target_golden();

    fixtures()
        .into_iter()
        .map(|(name, mut fixture)| {
            let request = target
                .requests
                .iter()
                .find(|request| request.downstream == fixture.protocol)
                .unwrap_or_else(|| panic!("{name}: Gemini target request fixture"));
            fixture.channel_type = ChannelType::GeminiCompatible;
            fixture.upstream_headers =
                BTreeMap::from([("x-goog-api-key".to_string(), PROVIDER_SECRET.to_string())]);
            fixture.request.upstream = request.non_stream.clone();
            fixture.request.upstream_path =
                format!("/v1beta/models/{UPSTREAM_MODEL}:generateContent");
            fixture.request.upstream_query = None;
            fixture.non_stream.upstream_response = target.non_stream_response.clone();
            fixture.stream.upstream_request = request.stream.clone();
            fixture.stream.upstream_path =
                format!("/v1beta/models/{UPSTREAM_MODEL}:streamGenerateContent");
            fixture.stream.upstream_query = Some("alt=sse".to_string());
            fixture.stream.upstream_events = target.stream_events.clone();
            fixture.usage = UsageGolden {
                input: 12,
                output: 9,
                total: 21,
            };
            fixture.error.upstream_status = target.error.http_429.status;
            fixture.error.upstream_response = target.error.http_429.response.clone();
            fixture.error.downstream_status = 429;
            fixture.cancellation.upstream_request = request.stream.clone();
            fixture.cancellation.upstream_path =
                format!("/v1beta/models/{UPSTREAM_MODEL}:streamGenerateContent");
            fixture.cancellation.upstream_query = Some("alt=sse".to_string());
            fixture.cancellation.first_upstream_event =
                target.cancellation.first_upstream_event.clone();
            if fixture.protocol == DownstreamProtocol::Gemini {
                fixture.request.downstream = request.non_stream.clone();
                fixture.error.downstream_request = request.non_stream.clone();
                fixture.stream.downstream_request = request.stream.clone();
                fixture.cancellation.downstream_request = request.stream.clone();
                fixture.non_stream.downstream_response = target.non_stream_response.clone();
                fixture.stream.downstream_events = target.stream_events.clone();
            }
            (name, fixture)
        })
        .collect()
}

fn anthropic_target_fixtures() -> Vec<(&'static str, DirectExecutionFixture)> {
    let target = anthropic_target_golden();
    let requests = target
        .requests
        .iter()
        .map(|request| (request.downstream.as_str(), request))
        .collect::<BTreeMap<_, _>>();

    fixtures()
        .into_iter()
        .map(|(name, mut fixture)| {
            let request = requests
                .get(name)
                .unwrap_or_else(|| panic!("{name}: Anthropic target request fixture"));
            fixture.channel_type = target.channel_type;
            fixture.upstream_headers = target.upstream_headers.clone();
            fixture.request.upstream = request.non_stream.clone();
            fixture.request.upstream_path = target.upstream_path.clone();
            fixture.request.upstream_query = None;
            fixture.non_stream.upstream_response = target.non_stream_response.clone();
            fixture.stream.upstream_request = request.stream.clone();
            fixture.stream.upstream_path = target.upstream_path.clone();
            fixture.stream.upstream_query = None;
            fixture.stream.upstream_events = target.stream_events.clone();
            fixture.usage = target.usage.clone();
            fixture.error.upstream_status = target.error.http_429.status;
            fixture.error.upstream_response = target.error.http_429.response.clone();
            fixture.cancellation.upstream_request = request.stream.clone();
            fixture.cancellation.upstream_path = target.upstream_path.clone();
            fixture.cancellation.upstream_query = None;
            fixture.cancellation.first_upstream_event =
                target.cancellation.first_upstream_event.clone();

            if fixture.protocol == DownstreamProtocol::Anthropic {
                fixture.non_stream.downstream_response = target.non_stream_response.clone();
                fixture.stream.downstream_events = target.stream_events.clone();
            }

            (name, fixture)
        })
        .collect()
}

fn generation_evidence_fixtures() -> Vec<(&'static str, DirectExecutionFixture)> {
    let mut fixtures = openai_target_fixtures();
    let native_gemini = self::fixtures()
        .into_iter()
        .find(|(name, _)| *name == "gemini")
        .map(|(_, fixture)| fixture)
        .expect("native Gemini direct execution fixture");
    fixtures.push(("gemini-native", native_gemini));
    fixtures
}

fn validate_fixture(name: &str, fixture: &DirectExecutionFixture) {
    assert!(
        !fixture.downstream_path.is_empty(),
        "{name}: downstream path"
    );
    assert!(
        !fixture.downstream_stream_path.is_empty(),
        "{name}: stream path"
    );
    assert!(
        fixture.request.downstream.is_object(),
        "{name}: downstream request"
    );
    assert!(
        fixture.request.upstream.is_object(),
        "{name}: upstream request"
    );
    assert!(
        fixture.non_stream.upstream_response.is_object(),
        "{name}: non-stream upstream"
    );
    assert!(
        fixture.non_stream.downstream_response.is_object(),
        "{name}: non-stream downstream"
    );
    assert!(
        fixture.stream.downstream_request.is_object(),
        "{name}: stream request"
    );
    assert!(
        !fixture.stream.upstream_events.is_empty(),
        "{name}: upstream events"
    );
    assert!(
        !fixture.stream.downstream_events.is_empty(),
        "{name}: downstream events"
    );
    assert_eq!(
        fixture.stream.expected_text, "baseline pong",
        "{name}: stream text"
    );
    let expected_usage = if fixture.channel_type == ChannelType::Anthropic
        && fixture.non_stream.upstream_response["usage"]
            .get("cache_creation_input_tokens")
            .is_some()
    {
        (16, 7, 23)
    } else {
        (11, 7, 18)
    };
    assert_eq!(
        (
            fixture.usage.input,
            fixture.usage.output,
            fixture.usage.total
        ),
        expected_usage
    );
    assert_eq!(fixture.error.upstream_status, 429, "{name}: error sample");
    assert!(
        fixture.error.downstream_response.is_object(),
        "{name}: error downstream response"
    );
    assert_eq!(
        fixture.cancellation.expected_status,
        RequestRecordStatus::Cancelled
    );
}

pub(super) fn run_case<F, Fut>(name: &str, test: F)
where
    F: FnOnce(TestDatabase) -> Fut,
    Fut: Future<Output = ()> + 'static,
{
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("direct execution runtime should build");
    runtime.block_on(async move {
        let context = TestDatabase::new_sqlite_default(&format!(
            "direct-execution-{name}-{}.sqlite",
            crate::service::id_generator::generate_id()
        ))
        .await;
        let test = Box::pin(test(context.clone()));
        (test).await;
    });
}

#[derive(Clone, Debug)]
pub(super) struct CapturedRequest {
    method: Method,
    path: String,
    query: Option<String>,
    headers: HeaderMap,
    body: Bytes,
}

include!("direct_execution_regression/harness/upstream.rs");
include!("direct_execution_regression/harness/router.rs");
include!("direct_execution_regression/harness/assertions.rs");
include!("direct_execution_regression/harness/generation.rs");
include!("direct_execution_regression/harness/targets.rs");
include!("direct_execution_regression/harness/usage.rs");
#[path = "direct_execution_regression/evidence_artifact/mod.rs"]
mod evidence_artifact;
#[path = "direct_execution_regression/failure_contracts/mod.rs"]
mod failure_contracts;
#[path = "direct_execution_regression/generation/mod.rs"]
mod generation;
#[path = "direct_execution_regression/governance/mod.rs"]
mod governance;
#[path = "direct_execution_regression/logical_model.rs"]
mod logical_model;
#[path = "direct_execution_regression/observability.rs"]
mod observability;
#[path = "direct_execution_regression/observability_boundary.rs"]
mod observability_boundary;
#[path = "direct_execution_regression/prometheus.rs"]
mod prometheus;
#[path = "direct_execution_regression/shutdown.rs"]
mod shutdown;
#[path = "direct_execution_regression/streaming/mod.rs"]
mod streaming;
#[path = "direct_execution_regression/usage_cost_credit/mod.rs"]
mod usage_cost_credit;
#[path = "direct_execution_regression/utilities/mod.rs"]
mod utilities;
