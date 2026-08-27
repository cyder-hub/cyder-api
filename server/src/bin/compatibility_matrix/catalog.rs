#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CompatibilityMatrix {
    schema_version: u32,
    downstream_protocols: Vec<DownstreamProtocol>,
    upstream_protocols: Vec<UpstreamProtocol>,
    downstream_error_contracts: DownstreamErrorContracts,
    evidence: Vec<Evidence>,
    transform_runtime_contract: TransformRuntimeContract,
    upstream_source_contract: UpstreamSourceContract,
    upstream_source_profiles: Vec<UpstreamSourceProfileContract>,
    openai_wire_profiles: Vec<OpenAiWireProfileContract>,
    gemini_wire_contract: GeminiWireContract,
    usage_fact_contract: UsageFactCompatibilityContract,
    routes: Vec<RouteContract>,
    generation_cells: Vec<GenerationCell>,
    generation_usage_cells: Vec<GenerationUsageCell>,
    utilities: Vec<UtilityContract>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct UsageFactCompatibilityContract {
    owner: String,
    schema_version: u16,
    evidence_schema_version: u16,
    diagnostic_schema_version: u16,
    storage: String,
    fact_source: String,
    lifecycle: UsageLifecycleContract,
    fields: Vec<UsageFieldProducerContract>,
    evidence: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct UsageLifecycleContract {
    dispatch: String,
    no_dispatch: String,
    complete_response: String,
    complete_http_error: String,
    abnormal_eof: String,
    client_cancel: String,
    fact_projection_boundary: String,
    evidence: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct UsageFieldProducerContract {
    key: String,
    kind: UsageFieldKind,
    producers: Vec<UsageProducerProfile>,
    evidence: Vec<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum UsageFieldKind {
    RatingMeter,
    NonAdditiveDetail,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct DownstreamErrorContracts {
    scope: ErrorContractScope,
    router_rejections: Vec<RouterRejectionContract>,
    protocols: Vec<ProtocolErrorContract>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct ErrorContractScope {
    before_headers_committed: bool,
    after_headers_committed_owners: Vec<String>,
    upstream_error_location: ExtensionLocation,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum ExtensionLocation {
    TopLevel,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct RouterRejectionContract {
    code: String,
    http_status: u16,
    required_header: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct ProtocolErrorContract {
    downstream_protocol: DownstreamProtocol,
    envelope: ErrorEnvelope,
    stable_code_path: String,
    request_id_body_path: String,
    request_id_headers: Vec<String>,
    upstream_error_path: String,
    evidence: Vec<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum ErrorEnvelope {
    OpenaiError,
    AnthropicError,
    GoogleRpcError,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Evidence {
    id: String,
    kind: EvidenceKind,
    reference: String,
    summary: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct TransformRuntimeContract {
    owner: String,
    same_wire_behavior: String,
    same_wire_observation_failure: String,
    cross_wire_pipeline: Vec<String>,
    cross_wire_failure_behavior: String,
    unknown_field_policy: UnknownFieldPolicy,
    loss_policy: TransformLossPolicy,
    header_boundary: TransformHeaderBoundary,
    diagnostics: TransformDiagnosticsContract,
    persistence: TransformPersistenceContract,
    advanced_cell_owners: Vec<TransformAdvancedCellOwner>,
    final_matrix_owner: String,
    evidence: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct TransformLossPolicy {
    minor: String,
    major: String,
    deterministic_text_downgrade: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct UnknownFieldPolicy {
    ordinary_object_fields: String,
    unknown_tagged_semantics: String,
    registered_conflicts: String,
    full_second_schema_audit: bool,
    strict_target_profile_exception: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct TransformHeaderBoundary {
    before_commit: String,
    after_commit: String,
    normal_terminal_after_failure: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct TransformDiagnosticsContract {
    visibility: String,
    max_retained_facts: usize,
    overflow_accounted: bool,
    payload_free: bool,
    public_extensions: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct TransformPersistenceContract {
    enabled: bool,
    owner: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct TransformAdvancedCellOwner {
    upstream_protocol: UpstreamProtocol,
    owner: String,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum EvidenceKind {
    Test,
    Code,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpstreamSourceContract {
    owner: String,
    source_cardinality: String,
    source_identity: String,
    aggregate_field: String,
    source_state: String,
    default_semantics: String,
    profile_mutability: String,
    family_uniqueness: String,
    disabled_source_reserves_family: bool,
    deleted_source_releases_family: bool,
    selection_order: Vec<String>,
    no_fallback_after_selection: bool,
    credential_scope: String,
    credential_representation: String,
    model_scope: String,
    model_owner: String,
    request_patch_scope: String,
    reasoning_scope: String,
    config_owner: String,
    evidence: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpstreamSourceProfileContract {
    profile_type: UpstreamProfileType,
    upstream_protocol: UpstreamProtocol,
    dialect: String,
    auth: String,
    endpoint: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct OpenAiWireProfileContract {
    profile_type: UpstreamProfileType,
    base_url_requirement: BaseUrlRequirement,
    default_base_url: Option<String>,
    base_url_customizable: bool,
    auth: String,
    chat: OpenAiWireOperationContract,
    embeddings: OpenAiWireOperationContract,
    rerank: OpenAiWireOperationContract,
    evidence: Vec<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum BaseUrlRequirement {
    OptionalWithDefault,
    Required,
}

impl BaseUrlRequirement {
    const fn label(self) -> &'static str {
        match self {
            Self::OptionalWithDefault => "optional_with_default",
            Self::Required => "required",
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct OpenAiWireOperationContract {
    availability: OperationAvailability,
    default_enabled: bool,
    field_policy: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct GeminiWireContract {
    profiles: Vec<GeminiWireProfileContract>,
    operations: Vec<GeminiWireOperationContract>,
    downstream_surface: GeminiDownstreamSurfaceContract,
    evidence: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct GeminiWireProfileContract {
    profile_type: UpstreamProfileType,
    auth: String,
    endpoint: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct GeminiWireOperationContract {
    action: String,
    suffix: String,
    query: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct GeminiDownstreamSurfaceContract {
    exposed: Vec<String>,
    prohibited: Vec<String>,
    models_execution: String,
    count_tokens_allowed_upstreams: Vec<UpstreamProtocol>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum OperationAvailability {
    Configurable,
    Unsupported,
}

impl OperationAvailability {
    const fn label(self) -> &'static str {
        match self {
            Self::Configurable => "configurable",
            Self::Unsupported => "unsupported",
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct RouteContract {
    downstream_protocol: DownstreamProtocol,
    public_prefix: String,
    versions: Vec<String>,
    unversioned_alias_target: String,
    endpoints: Vec<RouteEndpoint>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct RouteEndpoint {
    path: String,
    method: String,
    kind: EndpointKind,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum EndpointKind {
    Generation,
    Utility,
    Local,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GenerationCell {
    downstream: DownstreamProtocol,
    upstream: UpstreamProtocol,
    base: BaseDimensions,
    advanced: AdvancedDimensions,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct GenerationUsageCell {
    downstream: DownstreamProtocol,
    upstream: UpstreamProtocol,
    mode: GenerationMode,
    producer_profile: UsageProducerProfile,
    usage_fact: BaseStatus,
    downstream_projection: UsageProjectionBehavior,
    evidence: Vec<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
enum GenerationMode {
    NonStream,
    Stream,
}

impl GenerationMode {
    const ALL: [Self; 2] = [Self::NonStream, Self::Stream];

    const fn label(self) -> &'static str {
        match self {
            Self::NonStream => "non_stream",
            Self::Stream => "stream",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum UsageProjectionBehavior {
    NativePreserved,
    PresentExact,
    OmittedInexact,
}

impl UsageProjectionBehavior {
    const fn label(self) -> &'static str {
        match self {
            Self::NativePreserved => "native_preserved",
            Self::PresentExact => "present_exact",
            Self::OmittedInexact => "omitted_inexact",
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BaseDimensions {
    non_stream_text: BaseAssessment,
    stream_text: BaseAssessment,
    usage: BaseAssessment,
    normal_termination: BaseAssessment,
    upstream_error: BaseAssessment,
    cancellation: BaseAssessment,
}

impl BaseDimensions {
    fn entries(&self) -> [(&'static str, &BaseAssessment); 6] {
        [
            ("non_stream_text", &self.non_stream_text),
            ("stream_text", &self.stream_text),
            ("usage", &self.usage),
            ("normal_termination", &self.normal_termination),
            ("upstream_error", &self.upstream_error),
            ("cancellation", &self.cancellation),
        ]
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AdvancedDimensions {
    tools: AdvancedAssessment,
    reasoning: AdvancedAssessment,
    multimodal: AdvancedAssessment,
    structured_output: AdvancedAssessment,
}

impl AdvancedDimensions {
    fn entries(&self) -> [(&'static str, &AdvancedAssessment); 4] {
        [
            ("tools", &self.tools),
            ("reasoning", &self.reasoning),
            ("multimodal", &self.multimodal),
            ("structured_output", &self.structured_output),
        ]
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BaseAssessment {
    status: BaseStatus,
    evidence: Vec<String>,
    owner: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum BaseStatus {
    Verified,
    Partial,
    Unavailable,
    NotVerified,
}

impl BaseStatus {
    const fn label(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Partial => "partial",
            Self::Unavailable => "unavailable",
            Self::NotVerified => "not_verified",
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AdvancedAssessment {
    status: AdvancedStatus,
    evidence: Vec<String>,
    owner: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum AdvancedStatus {
    Full,
    ControlledLoss,
    ExplicitReject,
    NotVerified,
}

impl AdvancedStatus {
    const fn label(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::ControlledLoss => "controlled_loss",
            Self::ExplicitReject => "explicit_reject",
            Self::NotVerified => "not_verified",
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UtilityContract {
    name: String,
    route_suffix: String,
    method: String,
    exposed_on: Vec<DownstreamProtocol>,
    not_exposed_on: Vec<DownstreamProtocol>,
    execution: UtilityExecution,
    allowed_upstreams: Vec<UpstreamProtocol>,
    incompatible_upstream_behavior: IncompatibleUpstreamBehavior,
    usage_fact_behavior: UtilityUsageFactBehavior,
    verification: UtilityVerification,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum UtilityUsageFactBehavior {
    AbsentNotDispatched,
    DispatchedBillable,
    DispatchedNotBillable,
}

impl UtilityUsageFactBehavior {
    const fn label(self) -> &'static str {
        match self {
            Self::AbsentNotDispatched => "absent_not_dispatched",
            Self::DispatchedBillable => "dispatched_billable",
            Self::DispatchedNotBillable => "dispatched_not_billable",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum UtilityExecution {
    Local,
    Upstream,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum IncompatibleUpstreamBehavior {
    NotApplicable,
    PreSendReject,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UtilityVerification {
    status: UtilityVerificationStatus,
    evidence: Vec<String>,
    owner: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum UtilityVerificationStatus {
    Verified,
    Partial,
    NotVerified,
}

impl UtilityVerificationStatus {
    const fn label(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Partial => "partial",
            Self::NotVerified => "not_verified",
        }
    }
}

