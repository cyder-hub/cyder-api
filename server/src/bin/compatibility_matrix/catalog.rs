#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CompatibilityMatrix {
    schema_version: u32,
    release: String,
    product_boundary: ProductBoundary,
    downstream_protocols: Vec<DownstreamProtocol>,
    upstream_protocols: Vec<UpstreamProtocol>,
    channels: Vec<ChannelContract>,
    routes: Vec<RouteContract>,
    generation_cells: Vec<GenerationCell>,
    image_generation: ImageGenerationContract,
    utilities: Vec<UtilityContract>,
    usage: UsageContract,
    evidence: Vec<Evidence>,
    follow_up: Vec<FollowUp>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct ProductBoundary {
    administrator_model: String,
    max_business_dispatches: u8,
    evidence_schema: String,
    usage_schema: String,
    cost_schema: String,
    settlement_schema: String,
    artifact_schema: String,
    old_business_schema: String,
    evidence: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct ChannelContract {
    channel_type: ChannelType,
    apis: Vec<ChannelApiContract>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct ChannelApiContract {
    api_id: ChannelApiId,
    operations: Vec<RequestOperation>,
    upstream_protocol: UpstreamProtocol,
    supports_streaming: bool,
    default_conversation: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct RouteContract {
    entry: RouteEntry,
    public_prefix: String,
    versions: Vec<String>,
    endpoints: Vec<RouteEndpoint>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct RouteEndpoint {
    path: String,
    method: String,
    operation: RouteOperation,
    policy: RouteProtocolPolicy,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum RouteEntry {
    Openai,
    Anthropic,
    Gemini,
    Aggregate,
}

impl RouteEntry {
    const fn label(self) -> &'static str {
        match self {
            Self::Openai => "OpenAI explicit",
            Self::Anthropic => "Anthropic explicit",
            Self::Gemini => "Gemini explicit",
            Self::Aggregate => "Aggregate",
        }
    }
}

/// AggregateModels is a directory selection policy, not a wire protocol.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum RouteProtocolPolicy {
    Openai,
    Responses,
    Anthropic,
    Gemini,
    AggregateModels,
}

impl RouteProtocolPolicy {
    const fn label(self) -> &'static str {
        match self {
            Self::Openai => "OPENAI",
            Self::Responses => "RESPONSES",
            Self::Anthropic => "ANTHROPIC",
            Self::Gemini => "GEMINI",
            Self::AggregateModels => "AGGREGATE_MODELS",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum RouteOperation {
    Conversation,
    ImageGeneration,
    ImageEdit,
    Embedding,
    Rerank,
    CountTokens,
    LocalModelsDirectory,
    LocalModelDetail,
}

impl RouteOperation {
    const fn label(self) -> &'static str {
        match self {
            Self::Conversation => "CONVERSATION",
            Self::ImageGeneration => "IMAGE_GENERATION",
            Self::ImageEdit => "IMAGE_EDIT",
            Self::Embedding => "EMBEDDING",
            Self::Rerank => "RERANK",
            Self::CountTokens => "COUNT_TOKENS",
            Self::LocalModelsDirectory => "LOCAL_MODELS_DIRECTORY",
            Self::LocalModelDetail => "LOCAL_MODEL_DETAIL",
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct GenerationCell {
    downstream: DownstreamProtocol,
    upstream: UpstreamProtocol,
    non_stream: CellStatus,
    stream: CellStatus,
    evidence: Vec<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum CellStatus {
    Verified,
}

impl CellStatus {
    const fn label(self) -> &'static str {
        match self {
            Self::Verified => "verified",
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct ImageGenerationContract {
    public_routes: Vec<String>,
    max_business_dispatches: u8,
    remote_image_fetch: bool,
    channels: Vec<ImageChannelContract>,
    evidence: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct ImageChannelContract {
    channel_type: ChannelType,
    independent_images: String,
    conversation_image_output: String,
    streaming: String,
    evidence: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct UtilityContract {
    name: String,
    routes: Vec<String>,
    method: String,
    exposed_on: Vec<DownstreamProtocol>,
    allowed_upstreams: Vec<UpstreamProtocol>,
    evidence: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct UsageContract {
    schema_version: u16,
    evidence_schema_version: u16,
    storage: String,
    semantic_dimensions: Vec<String>,
    unknown_policy: String,
    evidence: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Evidence {
    id: String,
    kind: EvidenceKind,
    reference: String,
    summary: String,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum EvidenceKind {
    Test,
    Command,
    Browser,
    Document,
}

impl EvidenceKind {
    const fn label(self) -> &'static str {
        match self {
            Self::Test => "test",
            Self::Command => "command",
            Self::Browser => "browser",
            Self::Document => "document",
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct FollowUp {
    owner: String,
    scope: String,
    reason: String,
}
