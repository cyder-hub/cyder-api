pub mod cliproxyapi_images;
mod context;
pub mod gemini_images;
pub mod images;
pub mod images_bridge;
pub mod newapi_images;
pub mod openrouter_images;
pub mod responses_image_tool;
pub mod sensitive_content;
pub mod siliconflow_images;
mod sse;
mod transform;
pub mod wire_usage;
pub mod xai_images;

pub use context::TransformContext;
pub use sse::SseEvent;
pub use transform::diagnostics::{
    CollectedTransformV23, TransformCollectorV23, TransformDiagnosticCollector,
    TransformDiagnosticFact, TransformFailure, TransformIssueGroup, TransformIssueKey,
    TransformIssueOmissionCounts, TransformOutcomeSummary, TransformResult, TransformRunFactV23,
    TransformSafeSummary, TransformSeverity, TransformSideV23, TransformSuccess,
    merge_transform_summaries, transform_failure,
};
pub use transform::facade::{
    ResponseApplicationOutcome, ResponseTransformValue, finalize_request_data,
    transform_request_data, transform_result, transform_result_for_channel_api,
    transform_result_for_channel_api_bytes, transform_result_with_public_model_identity,
    transform_result_with_usage, transform_result_with_usage_and_public_model_identity,
    validate_final_generation_request, validate_final_generation_request_for_downstream,
};
pub use transform::policy::GenerationParameterAction;
pub use transform::protocols_share_wire_format;
pub use transform::providers::anthropic::observe_anthropic_response_usage_bytes;
pub use transform::providers::gemini::observe_gemini_usage_bytes;
pub use transform::providers::openai::{
    observe_openai_embedding_usage_bytes, observe_openai_rerank_usage_bytes,
    observe_openai_response_usage_bytes,
};
pub use transform::providers::responses::observe_responses_usage_bytes;
pub use transform::quality;
pub use transform::request::FinalRequestValidationError;
pub use transform::request::{
    GenerationLossLevel, GenerationRequestAssessment, assess_generation_request,
};
pub use transform::response::materialized_response_output_image_count;
pub use transform::stream::error::{
    FatalStreamEncodeError, FatalStreamErrorFact, encode_fatal_stream_error,
};
pub use transform::stream::transformer::{
    SourceStreamTermination, StreamBatchTransformOutput, StreamFrameDisposition,
    StreamTransformOutput, StreamTransformer,
};
pub use transform::unified::UnifiedUsage;

#[cfg(test)]
pub(crate) fn test_transform_context() -> TransformContext {
    use std::sync::Arc;

    TransformContext::new(Arc::new(cyder_domain::id::IdGenerator::new(0)))
}

pub use transform::channel_usage::{
    ChannelUsageError, observe_channel_generation_usage_bytes, observe_channel_images_usage_bytes,
    observe_channel_non_stream_generation_usage_bytes, observe_channel_utility_usage_bytes,
};
pub use transform::input_images::materialized_channel_input_image_count;
