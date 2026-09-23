use serde::{Deserialize, Serialize};

use crate::{
    enums::RequestOperation,
    model::{ModelCapability, ModelCapabilitySet},
};

/// Bumped whenever a diagnostic request template or its assertion semantics
/// change. Prepared execution credentials bind this value.
pub const DIAGNOSTIC_TEMPLATE_VERSION: u32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiagnosticEntryKind {
    ModelQuick,
    AllModels,
    CredentialQuick,
    AllCredentials,
    ModelAdvanced,
}

impl DiagnosticEntryKind {
    pub const ALL: [Self; 5] = [
        Self::ModelQuick,
        Self::AllModels,
        Self::CredentialQuick,
        Self::AllCredentials,
        Self::ModelAdvanced,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiagnosticIntent {
    Preview,
    Prepare,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiagnosticCaseId {
    ConversationTextNonStreaming,
    ConversationTextStreaming,
    ConversationToolNonStreaming,
    ConversationToolStreaming,
    ConversationMultiTurn,
    ConversationVision,
    ConversationReasoning,
    EmbeddingBasic,
    RerankBasic,
    CountTokensBasic,
    ImageGeneration,
    ImageEdit,
    ConversationImageOutput,
    HostedImageTool,
}

impl DiagnosticCaseId {
    pub const ALL: [Self; 14] = [
        Self::ConversationTextNonStreaming,
        Self::ConversationTextStreaming,
        Self::ConversationToolNonStreaming,
        Self::ConversationToolStreaming,
        Self::ConversationMultiTurn,
        Self::ConversationVision,
        Self::ConversationReasoning,
        Self::EmbeddingBasic,
        Self::RerankBasic,
        Self::CountTokensBasic,
        Self::ImageGeneration,
        Self::ImageEdit,
        Self::ConversationImageOutput,
        Self::HostedImageTool,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiagnosticCaseDefinition {
    pub id: DiagnosticCaseId,
    pub operation: RequestOperation,
    pub required_capability: ModelCapability,
    pub selected_by_default: bool,
    pub max_requests: u8,
    pub input_images: u8,
    pub output_images: u8,
    pub requires_streaming: bool,
}

const fn case(
    id: DiagnosticCaseId,
    operation: RequestOperation,
    required_capability: ModelCapability,
    selected_by_default: bool,
    max_requests: u8,
    input_images: u8,
    output_images: u8,
    requires_streaming: bool,
) -> DiagnosticCaseDefinition {
    DiagnosticCaseDefinition {
        id,
        operation,
        required_capability,
        selected_by_default,
        max_requests,
        input_images,
        output_images,
        requires_streaming,
    }
}

/// Closed diagnostic case registry. Structured output, long-context, load,
/// arbitrary prompts/bodies and file uploads deliberately do not appear here.
pub const DIAGNOSTIC_CASES: [DiagnosticCaseDefinition; 14] = [
    case(
        DiagnosticCaseId::ConversationTextNonStreaming,
        RequestOperation::Conversation,
        ModelCapability::Conversation,
        true,
        1,
        0,
        0,
        false,
    ),
    case(
        DiagnosticCaseId::ConversationTextStreaming,
        RequestOperation::Conversation,
        ModelCapability::Conversation,
        true,
        1,
        0,
        0,
        true,
    ),
    case(
        DiagnosticCaseId::ConversationToolNonStreaming,
        RequestOperation::Conversation,
        ModelCapability::Conversation,
        true,
        2,
        0,
        0,
        false,
    ),
    case(
        DiagnosticCaseId::ConversationToolStreaming,
        RequestOperation::Conversation,
        ModelCapability::Conversation,
        true,
        2,
        0,
        0,
        true,
    ),
    case(
        DiagnosticCaseId::ConversationMultiTurn,
        RequestOperation::Conversation,
        ModelCapability::Conversation,
        false,
        2,
        0,
        0,
        false,
    ),
    case(
        DiagnosticCaseId::ConversationVision,
        RequestOperation::Conversation,
        ModelCapability::Conversation,
        false,
        1,
        1,
        0,
        false,
    ),
    case(
        DiagnosticCaseId::ConversationReasoning,
        RequestOperation::Conversation,
        ModelCapability::Conversation,
        false,
        1,
        0,
        0,
        false,
    ),
    case(
        DiagnosticCaseId::EmbeddingBasic,
        RequestOperation::Embedding,
        ModelCapability::Embedding,
        true,
        1,
        0,
        0,
        false,
    ),
    case(
        DiagnosticCaseId::RerankBasic,
        RequestOperation::Rerank,
        ModelCapability::Rerank,
        true,
        1,
        0,
        0,
        false,
    ),
    case(
        DiagnosticCaseId::CountTokensBasic,
        RequestOperation::CountTokens,
        ModelCapability::CountTokens,
        true,
        1,
        0,
        0,
        false,
    ),
    case(
        DiagnosticCaseId::ImageGeneration,
        RequestOperation::ImageGeneration,
        ModelCapability::ImageGeneration,
        false,
        1,
        0,
        1,
        false,
    ),
    case(
        DiagnosticCaseId::ImageEdit,
        RequestOperation::ImageEdit,
        ModelCapability::ImageEdit,
        false,
        1,
        1,
        1,
        false,
    ),
    case(
        DiagnosticCaseId::ConversationImageOutput,
        RequestOperation::Conversation,
        ModelCapability::ConversationImageOutput,
        false,
        1,
        0,
        1,
        false,
    ),
    case(
        DiagnosticCaseId::HostedImageTool,
        RequestOperation::Conversation,
        ModelCapability::HostedImageTool,
        false,
        1,
        0,
        1,
        false,
    ),
];

pub fn diagnostic_case(id: DiagnosticCaseId) -> &'static DiagnosticCaseDefinition {
    DIAGNOSTIC_CASES
        .iter()
        .find(|definition| definition.id == id)
        .expect("DiagnosticCaseId::ALL and DIAGNOSTIC_CASES must stay exhaustive")
}

/// Selects exactly one quick case using the product-owned priority order.
/// ConversationImageOutput accompanies Conversation and is never selected as
/// a separate quick request.
pub fn quick_case(capabilities: &ModelCapabilitySet) -> Option<DiagnosticCaseId> {
    [
        (
            ModelCapability::Conversation,
            DiagnosticCaseId::ConversationTextNonStreaming,
        ),
        (ModelCapability::Embedding, DiagnosticCaseId::EmbeddingBasic),
        (ModelCapability::Rerank, DiagnosticCaseId::RerankBasic),
        (
            ModelCapability::CountTokens,
            DiagnosticCaseId::CountTokensBasic,
        ),
        (
            ModelCapability::ImageGeneration,
            DiagnosticCaseId::ImageGeneration,
        ),
        (ModelCapability::ImageEdit, DiagnosticCaseId::ImageEdit),
        (
            ModelCapability::HostedImageTool,
            DiagnosticCaseId::HostedImageTool,
        ),
    ]
    .into_iter()
    .find_map(|(capability, case)| capabilities.contains(capability).then_some(case))
}
