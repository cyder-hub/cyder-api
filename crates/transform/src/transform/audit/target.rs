use super::*;
use crate::transform::unified::UnifiedToolResultPart;

fn push_kind(kinds: &mut Vec<TransformValueKind>, kind: TransformValueKind) {
    if !kinds.contains(&kind) {
        kinds.push(kind);
    }
}

fn collect_content_kind(kinds: &mut Vec<TransformValueKind>, part: &UnifiedContentPart) {
    push_kind(kinds, TransformValueKind::from(part));
}

fn collect_request_content_kind(kinds: &mut Vec<TransformValueKind>, part: &UnifiedContentPart) {
    if matches!(part, UnifiedContentPart::Reasoning { .. }) {
        push_kind(kinds, TransformValueKind::ReasoningHistory);
    } else {
        collect_content_kind(kinds, part);
    }
}

fn collect_item_kinds(kinds: &mut Vec<TransformValueKind>, item: &UnifiedItem) {
    match item {
        UnifiedItem::Message(message) => {
            for part in &message.content {
                collect_content_kind(kinds, part);
            }
        }
        UnifiedItem::Reasoning(reasoning) => {
            for part in &reasoning.content {
                collect_content_kind(kinds, part);
            }
        }
        UnifiedItem::FunctionCall(_) => push_kind(kinds, TransformValueKind::ToolCall),
        UnifiedItem::FunctionCallOutput(_) => push_kind(kinds, TransformValueKind::ToolResult),
        UnifiedItem::FileReference(file) => {
            if file.file_url.is_some() {
                push_kind(kinds, TransformValueKind::FileUrl);
            }
            if file.file_id.is_some() {
                push_kind(kinds, TransformValueKind::FileId);
            }
        }
    }
}

fn collect_request_item_kinds(kinds: &mut Vec<TransformValueKind>, item: &UnifiedItem) {
    match item {
        UnifiedItem::Message(message) => {
            for part in &message.content {
                collect_request_content_kind(kinds, part);
            }
        }
        UnifiedItem::Reasoning(_) => push_kind(kinds, TransformValueKind::ReasoningHistory),
        UnifiedItem::FunctionCall(_) => push_kind(kinds, TransformValueKind::ToolCall),
        UnifiedItem::FunctionCallOutput(_) => push_kind(kinds, TransformValueKind::ToolResult),
        UnifiedItem::FileReference(file) => {
            if file.file_url.is_some() {
                push_kind(kinds, TransformValueKind::FileUrl);
            }
            if file.file_id.is_some() {
                push_kind(kinds, TransformValueKind::FileId);
            }
        }
    }
}

fn collect_request_kinds(request: &UnifiedRequest) -> Vec<TransformValueKind> {
    let mut kinds = Vec::new();
    if request.tools.is_some() {
        push_kind(&mut kinds, TransformValueKind::ToolDefinitions);
    }
    if request.top_k().is_some() {
        push_kind(&mut kinds, TransformValueKind::TopKParameter);
    }
    for message in &request.messages {
        if message.role == UnifiedRole::Tool {
            push_kind(&mut kinds, TransformValueKind::ToolRoleMessage);
        }
        for part in &message.content {
            collect_request_content_kind(&mut kinds, part);
        }
    }
    for item in &request.items {
        collect_request_item_kinds(&mut kinds, item);
    }
    kinds
}

fn collect_response_kinds(response: &UnifiedResponse) -> Vec<TransformValueKind> {
    let mut kinds = Vec::new();
    for choice in &response.choices {
        for item in choice.content_items() {
            collect_item_kinds(&mut kinds, &item);
        }
    }
    kinds
}

pub(in crate::transform) fn audit_target_request(
    target: UpstreamProtocol,
    request: &UnifiedRequest,
) {
    audit_target_request_profile(target, request, false);
}

pub(in crate::transform) fn audit_deepseek_chat_request(request: &UnifiedRequest) {
    audit_target_request_profile(UpstreamProtocol::Openai, request, true);
}

fn audit_target_request_profile(
    target: UpstreamProtocol,
    request: &UnifiedRequest,
    deepseek_chat: bool,
) {
    if request.items.is_empty() {
        for message in &request.messages {
            for part in &message.content {
                if let UnifiedContentPart::ToolResult(result) = part {
                    audit_tool_result_media(target, &result.output, deepseek_chat);
                }
            }
        }
    } else {
        for item in &request.items {
            match item {
                UnifiedItem::FunctionCallOutput(output) => {
                    audit_tool_result_media(target, &output.output, deepseek_chat)
                }
                UnifiedItem::Message(message) => {
                    for part in &message.content {
                        if let UnifiedContentPart::ToolResult(result) = part {
                            audit_tool_result_media(target, &result.output, deepseek_chat);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    if target != UpstreamProtocol::Anthropic
        && request.content_items().iter().any(|item| match item {
            UnifiedItem::FunctionCallOutput(output) => matches!(output.output, UnifiedToolResultOutput::Error { .. }),
            UnifiedItem::Message(message) => message.content.iter().any(|part| matches!(part,
                UnifiedContentPart::ToolResult(result) if matches!(result.output, UnifiedToolResultOutput::Error { .. })
            )),
            _ => false,
        })
    {
        // The explicit Anthropic error flag has no equivalent control on these
        // wires. Serializing an `error` business key cannot preserve provenance.
        record_rejection(
            TransformPhase::RequestEncode,
            TransformSemanticUnit::ToolResult,
            TransformReasonCode::UnsupportedContent,
        );
    }
    for kind in collect_request_kinds(request) {
        if target == UpstreamProtocol::Gemini && kind == TransformValueKind::ImageUrl {
            // Gemini inline image data URLs are classified from their source value below.
            continue;
        }
        apply_transform_policy(
            TransformProtocol::Unified,
            TransformProtocol::Upstream(target),
            kind,
            "non-stream request adapter audit",
        );
    }

    if target == UpstreamProtocol::Gemini {
        let system_count = request
            .messages
            .iter()
            .filter(|message| message.role == UnifiedRole::System)
            .count();
        let mut saw_non_system = false;
        let mut moved_system_instruction = false;
        for message in &request.messages {
            if message.role == UnifiedRole::System {
                moved_system_instruction |= saw_non_system;
            } else {
                saw_non_system = true;
            }
        }
        if system_count > 1 || moved_system_instruction {
            record_minor_mapping(
                TransformPhase::RequestEncode,
                TransformSemanticUnit::Role,
                TransformReasonCode::SystemInstructionMerged,
            );
        }

        let mut previous_target_role = None;
        for message in &request.messages {
            let target_role = match message.role {
                UnifiedRole::System => continue,
                UnifiedRole::Assistant => "model",
                UnifiedRole::User | UnifiedRole::Tool => "user",
            };
            if previous_target_role == Some(target_role) {
                record_minor_mapping(
                    TransformPhase::RequestEncode,
                    TransformSemanticUnit::Role,
                    TransformReasonCode::ConsecutiveRoleMerged,
                );
            }
            previous_target_role = Some(target_role);
        }

        if request
            .seed
            .is_some_and(|seed| i32::try_from(seed).is_err())
        {
            record_rejection(
                TransformPhase::RequestEncode,
                TransformSemanticUnit::RequestEnvelope,
                TransformReasonCode::InvalidProtocolShape,
            );
        }

        for message in &request.messages {
            for part in &message.content {
                let is_media = matches!(
                    part,
                    UnifiedContentPart::ImageUrl { .. }
                        | UnifiedContentPart::ImageData { .. }
                        | UnifiedContentPart::AudioData { .. }
                        | UnifiedContentPart::FileUrl { .. }
                        | UnifiedContentPart::FileData { .. }
                        | UnifiedContentPart::FileId { .. }
                );
                if is_media && message.role != UnifiedRole::User {
                    record_rejection(
                        TransformPhase::RequestEncode,
                        TransformSemanticUnit::Role,
                        TransformReasonCode::UnsupportedContent,
                    );
                    continue;
                }
                match part {
                    UnifiedContentPart::ImageUrl { url, detail } => {
                        let parsed = parse_base64_data_url(url);
                        if parsed.is_none_or(|value| {
                            portable_gemini_inline_mime(value.mime_type)
                                .is_none_or(|mime_type| !mime_type.starts_with("image/"))
                        }) {
                            record_rejection(
                                TransformPhase::RequestEncode,
                                TransformSemanticUnit::ImageUrl,
                                TransformReasonCode::UnsupportedContent,
                            );
                            continue;
                        }
                        if detail.as_deref().is_some_and(|value| !value.is_empty()) {
                            record_minor_drop_with_reason(
                                TransformPhase::RequestEncode,
                                TransformSemanticUnit::Metadata,
                                TransformReasonCode::MediaDetailNotPortable,
                            );
                        }
                        if parsed.is_some_and(|value| value.has_parameters) {
                            record_minor_drop_with_reason(
                                TransformPhase::RequestEncode,
                                TransformSemanticUnit::Metadata,
                                TransformReasonCode::MediaDataUrlParametersNotPortable,
                            );
                        }
                    }
                    UnifiedContentPart::ImageData { mime_type, data } => {
                        if portable_gemini_inline_mime(mime_type)
                            .is_none_or(|mime_type| !mime_type.starts_with("image/"))
                            || !is_valid_base64(data)
                        {
                            record_rejection(
                                TransformPhase::RequestEncode,
                                TransformSemanticUnit::ImageData,
                                TransformReasonCode::UnsupportedContent,
                            );
                        }
                    }
                    UnifiedContentPart::AudioData { data, format } => {
                        let mime_type = match format.as_str() {
                            "wav" => "audio/wav",
                            "mp3" => "audio/mpeg",
                            _ => "",
                        };
                        if portable_gemini_inline_mime(mime_type).is_none()
                            || !is_valid_base64(data)
                        {
                            record_rejection(
                                TransformPhase::RequestEncode,
                                TransformSemanticUnit::AudioData,
                                TransformReasonCode::UnsupportedContent,
                            );
                        }
                    }
                    UnifiedContentPart::FileData {
                        data,
                        mime_type,
                        filename,
                    } => {
                        if portable_gemini_inline_mime(mime_type) != Some("application/pdf")
                            || !is_valid_base64(data)
                        {
                            record_rejection(
                                TransformPhase::RequestEncode,
                                TransformSemanticUnit::FileData,
                                TransformReasonCode::UnsupportedContent,
                            );
                        } else if filename.is_some() {
                            record_minor_drop_with_reason(
                                TransformPhase::RequestEncode,
                                TransformSemanticUnit::Metadata,
                                TransformReasonCode::MediaFilenameNotPortable,
                            );
                        }
                    }
                    UnifiedContentPart::FileUrl { .. } => record_rejection(
                        TransformPhase::RequestEncode,
                        TransformSemanticUnit::FileUrl,
                        TransformReasonCode::UnsupportedContent,
                    ),
                    UnifiedContentPart::FileId { .. } => record_rejection(
                        TransformPhase::RequestEncode,
                        TransformSemanticUnit::FileId,
                        TransformReasonCode::UnsupportedContent,
                    ),
                    _ => {}
                }
            }
        }
    }

    let tool_names = request
        .tools
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|tool| tool.function.name.as_str())
        .collect::<std::collections::HashSet<_>>();
    let selected_names = match request.tool_choice.as_ref() {
        Some(UnifiedToolChoice::Named { name }) => vec![name.as_str()],
        Some(UnifiedToolChoice::Allowed { names, .. }) => {
            names.iter().map(String::as_str).collect()
        }
        _ => Vec::new(),
    };
    if !selected_names.is_empty() && selected_names.iter().any(|name| !tool_names.contains(name)) {
        record_rejection(
            TransformPhase::RequestEncode,
            TransformSemanticUnit::ToolDefinitions,
            TransformReasonCode::InvalidProtocolShape,
        );
    }

    if target == UpstreamProtocol::Openai {
        for message in &request.messages {
            for part in &message.content {
                if let UnifiedContentPart::ToolResult(result) = part
                    && !matches!(result.output, UnifiedToolResultOutput::Text { .. })
                    && !(deepseek_chat
                        && match &result.output {
                            UnifiedToolResultOutput::Image { .. } => true,
                            UnifiedToolResultOutput::Content { parts } => {
                                parts.iter().all(|part| {
                                    matches!(
                                        part,
                                        UnifiedToolResultPart::Text { .. }
                                            | UnifiedToolResultPart::Image { .. }
                                    )
                                })
                            }
                            _ => false,
                        })
                {
                    record_fact(
                        TransformPhase::RequestEncode,
                        TransformSemanticUnit::ToolResult,
                        TransformOutcomeKind::ControlledLossMajor,
                        TransformAction::Send,
                        TransformReasonCode::DeterministicTextDowngrade,
                    );
                }
            }
        }
    }

    if target == UpstreamProtocol::Anthropic {
        for message in &request.messages {
            for part in &message.content {
                match part {
                    UnifiedContentPart::ImageUrl { url, detail } => {
                        if !is_valid_image_reference(url) {
                            record_rejection(
                                TransformPhase::RequestEncode,
                                TransformSemanticUnit::ImageUrl,
                                TransformReasonCode::UnsupportedContent,
                            );
                        }
                        if detail.as_deref().is_some_and(|detail| !detail.is_empty()) {
                            record_minor_drop_with_reason(
                                TransformPhase::RequestEncode,
                                TransformSemanticUnit::Metadata,
                                TransformReasonCode::UnsupportedImageDetail,
                            );
                        }
                    }
                    UnifiedContentPart::ImageData { mime_type, data } => {
                        if classify_inline_mime(mime_type) != Some(InlineMediaKind::Image)
                            || !is_valid_base64(data)
                        {
                            record_rejection(
                                TransformPhase::RequestEncode,
                                TransformSemanticUnit::ImageData,
                                TransformReasonCode::UnsupportedContent,
                            );
                        }
                    }
                    UnifiedContentPart::FileUrl {
                        url,
                        mime_type,
                        filename,
                    } => {
                        let resolved_mime = mime_type
                            .as_deref()
                            .or_else(|| filename.as_deref().and_then(mime_type_from_filename))
                            .or_else(|| mime_type_from_url(url));
                        if !is_valid_http_url(url) || resolved_mime != Some("application/pdf") {
                            record_rejection(
                                TransformPhase::RequestEncode,
                                TransformSemanticUnit::FileUrl,
                                TransformReasonCode::UnsupportedContent,
                            );
                        }
                    }
                    UnifiedContentPart::FileData {
                        data, mime_type, ..
                    } => match mime_type.as_str() {
                        "application/pdf" if is_valid_base64(data) => {}
                        "text/plain" | "text/markdown" | "text/csv" | "application/json"
                            if decode_base64_utf8(data).is_some() =>
                        {
                            if mime_type != "text/plain" {
                                record_minor_drop_with_reason(
                                    TransformPhase::RequestEncode,
                                    TransformSemanticUnit::Metadata,
                                    TransformReasonCode::TextDocumentMimeNormalized,
                                );
                            }
                        }
                        _ => record_rejection(
                            TransformPhase::RequestEncode,
                            TransformSemanticUnit::FileData,
                            TransformReasonCode::UnsupportedContent,
                        ),
                    },
                    _ => {}
                }
            }
        }
    }

    if target == UpstreamProtocol::Gemini
        && request
            .tools
            .as_deref()
            .is_some_and(|tools| tools.iter().any(|tool| tool.function.strict == Some(true)))
    {
        record_rejection(
            TransformPhase::RequestEncode,
            TransformSemanticUnit::ToolDefinitions,
            TransformReasonCode::ToolStrictnessNotPortable,
        );
    }
    if target == UpstreamProtocol::Gemini && request.parallel_tool_calls.is_some() {
        record_rejection(
            TransformPhase::RequestEncode,
            TransformSemanticUnit::ToolDefinitions,
            TransformReasonCode::ParallelToolPolicyNotPortable,
        );
    }
    if target == UpstreamProtocol::Gemini {
        let signatures = request
            .gemini_extension()
            .into_iter()
            .flat_map(|extension| extension.tool_associations.iter())
            .map(|association| {
                (
                    association.unified_tool_call_id.as_str(),
                    association
                        .thought_signature
                        .as_deref()
                        .is_some_and(|signature| !signature.is_empty()),
                )
            })
            .collect::<std::collections::HashMap<_, _>>();
        let missing_history_signature = request.content_items().iter().any(|item| match item {
            UnifiedItem::FunctionCallOutput(output) => {
                signatures.get(output.tool_call_id.as_str()).copied() != Some(true)
            }
            UnifiedItem::Message(message) => message.content.iter().any(|part| match part {
                UnifiedContentPart::ToolResult(result) => {
                    signatures.get(result.tool_call_id.as_str()).copied() != Some(true)
                }
                _ => false,
            }),
            _ => false,
        });
        if missing_history_signature {
            record_rejection(
                TransformPhase::RequestEncode,
                TransformSemanticUnit::ToolResult,
                TransformReasonCode::ThoughtSignatureRequired,
            );
        }
    } else if request.gemini_extension().is_some_and(|extension| {
        extension
            .tool_associations
            .iter()
            .any(|association| association.thought_signature.is_some())
    }) {
        record_minor_drop_with_reason(
            TransformPhase::RequestEncode,
            TransformSemanticUnit::Metadata,
            TransformReasonCode::ThoughtSignatureNotPortable,
        );
    }

    for message in request
        .messages
        .iter()
        .filter(|message| message.role == UnifiedRole::System)
    {
        for part in &message.content {
            let supported = match target {
                UpstreamProtocol::Anthropic => matches!(
                    part,
                    UnifiedContentPart::Text { .. }
                        | UnifiedContentPart::Reasoning { .. }
                        | UnifiedContentPart::ImageUrl { .. }
                        | UnifiedContentPart::FileUrl { .. }
                        | UnifiedContentPart::FileData { .. }
                        | UnifiedContentPart::ExecutableCode { .. }
                ),
                UpstreamProtocol::Gemini => matches!(
                    part,
                    UnifiedContentPart::Text { .. } | UnifiedContentPart::ImageUrl { .. }
                ),
                UpstreamProtocol::Openai => matches!(
                    part,
                    UnifiedContentPart::Text { .. } | UnifiedContentPart::Reasoning { .. }
                ),
                UpstreamProtocol::Responses => true,
            };
            if !supported {
                record_rejection(
                    TransformPhase::RequestEncode,
                    TransformSemanticUnit::from(TransformValueKind::from(part)),
                    TransformReasonCode::UnsupportedContent,
                );
            }
        }
    }

    for message in request
        .messages
        .iter()
        .filter(|message| message.role != UnifiedRole::User)
    {
        for part in &message.content {
            if matches!(
                part,
                UnifiedContentPart::ImageUrl { .. }
                    | UnifiedContentPart::ImageData { .. }
                    | UnifiedContentPart::AudioData { .. }
                    | UnifiedContentPart::FileUrl { .. }
                    | UnifiedContentPart::FileData { .. }
                    | UnifiedContentPart::FileId { .. }
            ) {
                record_rejection(
                    TransformPhase::RequestEncode,
                    TransformSemanticUnit::from(TransformValueKind::from(part)),
                    TransformReasonCode::UnsupportedContent,
                );
            }
        }
    }

    if target == UpstreamProtocol::Openai {
        for message in &request.messages {
            for part in &message.content {
                match part {
                    UnifiedContentPart::AudioData { format, .. }
                        if !matches!(format.as_str(), "wav" | "mp3") =>
                    {
                        record_rejection(
                            TransformPhase::RequestEncode,
                            TransformSemanticUnit::AudioData,
                            TransformReasonCode::UnsupportedContent,
                        );
                    }
                    UnifiedContentPart::FileData { filename, .. }
                        if filename
                            .as_deref()
                            .is_none_or(|filename| filename.trim().is_empty()) =>
                    {
                        record_rejection(
                            TransformPhase::RequestEncode,
                            TransformSemanticUnit::FileData,
                            TransformReasonCode::UnsupportedContent,
                        );
                    }
                    UnifiedContentPart::FileId { file_id, .. } if file_id.trim().is_empty() => {
                        record_rejection(
                            TransformPhase::RequestEncode,
                            TransformSemanticUnit::FileId,
                            TransformReasonCode::UnsupportedContent,
                        );
                    }
                    _ => {}
                }
            }
        }
    }

    if request.model.as_deref().is_none_or(str::is_empty) {
        // Gemini identifies the model in the URL. Every other upstream model field is
        // overwritten by materialization after this adapter step.
        record_synthesis(
            TransformPhase::RequestEncode,
            TransformSemanticUnit::Model,
            TransformReasonCode::SyntheticEnvelope,
        );
    }

    if request.max_tokens.is_none() && target == UpstreamProtocol::Anthropic {
        record_synthesis(
            TransformPhase::RequestEncode,
            TransformSemanticUnit::RequestEnvelope,
            TransformReasonCode::SyntheticAnthropicMaxTokens,
        );
    }

    if let Some(effort) = request.reasoning_effort {
        if target == UpstreamProtocol::Anthropic {
            record_minor_reasoning_mapping(TransformPhase::RequestEncode);
        } else if target == UpstreamProtocol::Gemini {
            if matches!(
                effort,
                UnifiedReasoningEffort::Xhigh | UnifiedReasoningEffort::Max
            ) {
                record_rejection(
                    TransformPhase::RequestEncode,
                    TransformSemanticUnit::ReasoningContent,
                    TransformReasonCode::UnsupportedReasoning,
                );
            }
        } else if !matches!(
            target,
            UpstreamProtocol::Openai | UpstreamProtocol::Responses
        ) {
            record_rejection(
                TransformPhase::RequestEncode,
                TransformSemanticUnit::ReasoningContent,
                TransformReasonCode::UnsupportedReasoning,
            );
        }
    }

    if let Some(structured_output) = request.structured_output.as_ref() {
        match (target, structured_output) {
            (
                UpstreamProtocol::Gemini,
                UnifiedStructuredOutput::JsonSchema {
                    schema,
                    strict: true,
                    ..
                },
            ) if !crate::transform::structured::gemini_strict_schema_is_portable(schema) => {
                record_rejection(
                    TransformPhase::RequestEncode,
                    TransformSemanticUnit::StructuredOutput,
                    TransformReasonCode::StrictSchemaConstraintNotPortable,
                );
            }
            (UpstreamProtocol::Anthropic, UnifiedStructuredOutput::JsonSchema { schema, .. })
                if schema.is_object() =>
            {
                record_minor_drop_with_reason(
                    TransformPhase::RequestEncode,
                    TransformSemanticUnit::StructuredOutput,
                    TransformReasonCode::StructuredOutputMetadataDropped,
                );
            }
            (UpstreamProtocol::Anthropic, _) => record_rejection(
                TransformPhase::RequestEncode,
                TransformSemanticUnit::StructuredOutput,
                TransformReasonCode::UnsupportedContent,
            ),
            (UpstreamProtocol::Openai | UpstreamProtocol::Responses, _) => {}
            (UpstreamProtocol::Gemini, UnifiedStructuredOutput::JsonSchema { schema, .. })
                if schema.is_object() =>
            {
                let reason = if request
                    .anthropic_extension()
                    .is_some_and(|extension| extension.structured_output_envelope_present)
                {
                    TransformReasonCode::StructuredOutputEnvelopeNotPortable
                } else {
                    TransformReasonCode::StructuredOutputOuterMetadataNotPortable
                };
                record_minor_drop_with_reason(
                    TransformPhase::RequestEncode,
                    TransformSemanticUnit::StructuredOutput,
                    reason,
                );
            }
            (UpstreamProtocol::Gemini, UnifiedStructuredOutput::JsonObject) => {}
            _ => record_rejection(
                TransformPhase::RequestEncode,
                TransformSemanticUnit::StructuredOutput,
                TransformReasonCode::UnsupportedContent,
            ),
        }
    }

    if request
        .anthropic_extension()
        .and_then(|extension| extension.metadata.as_ref())
        .is_some()
        && target != UpstreamProtocol::Anthropic
    {
        record_minor_drop(
            TransformPhase::RequestEncode,
            TransformSemanticUnit::Metadata,
        );
    }

    if let Some(openai) = request.openai_extension() {
        if openai.tool_choice.is_some()
            && !matches!(
                target,
                UpstreamProtocol::Openai | UpstreamProtocol::Responses
            )
        {
            record_rejection(
                TransformPhase::RequestEncode,
                TransformSemanticUnit::ToolDefinitions,
                TransformReasonCode::UnsupportedContent,
            );
        }
        if openai.n.is_some_and(|candidate_count| candidate_count != 1)
            && target != UpstreamProtocol::Openai
        {
            record_rejection(
                TransformPhase::RequestEncode,
                TransformSemanticUnit::RequestEnvelope,
                TransformReasonCode::UnsupportedContent,
            );
        }
        if openai
            .logit_bias
            .as_ref()
            .is_some_and(|bias| !bias.as_object().is_some_and(serde_json::Map::is_empty))
            && target != UpstreamProtocol::Openai
        {
            record_rejection(
                TransformPhase::RequestEncode,
                TransformSemanticUnit::Metadata,
                TransformReasonCode::UnsupportedContent,
            );
        }
        if openai.user.is_some() && target != UpstreamProtocol::Openai {
            record_minor_drop(
                TransformPhase::RequestEncode,
                TransformSemanticUnit::Metadata,
            );
        }
        if let Some(passthrough) = openai.passthrough.as_ref() {
            if passthrough.get("parallel_tool_calls").is_some()
                && !matches!(
                    target,
                    UpstreamProtocol::Openai
                        | UpstreamProtocol::Responses
                        | UpstreamProtocol::Gemini
                )
            {
                record_rejection(
                    TransformPhase::RequestEncode,
                    TransformSemanticUnit::ToolDefinitions,
                    TransformReasonCode::UnsupportedContent,
                );
            }
            let active_logprobs = passthrough.get("logprobs").and_then(Value::as_bool)
                == Some(true)
                || passthrough
                    .get("top_logprobs")
                    .and_then(Value::as_u64)
                    .is_some_and(|count| count > 0);
            if target != UpstreamProtocol::Openai && active_logprobs {
                record_rejection(
                    TransformPhase::RequestEncode,
                    TransformSemanticUnit::Metadata,
                    TransformReasonCode::UnsupportedContent,
                );
            }
        }
    }

    if let Some(responses) = request.responses_extension() {
        if responses.tool_choice.is_some() && target != UpstreamProtocol::Responses {
            record_rejection(
                TransformPhase::RequestEncode,
                TransformSemanticUnit::ToolDefinitions,
                TransformReasonCode::UnsupportedContent,
            );
        }
        if responses.reasoning.is_some()
            && !matches!(
                target,
                UpstreamProtocol::Openai
                    | UpstreamProtocol::Responses
                    | UpstreamProtocol::Anthropic
                    | UpstreamProtocol::Gemini
            )
        {
            record_rejection(
                TransformPhase::RequestEncode,
                TransformSemanticUnit::ReasoningContent,
                TransformReasonCode::UnsupportedReasoning,
            );
        }
        if responses.parallel_tool_calls.is_some()
            && !matches!(
                target,
                UpstreamProtocol::Responses | UpstreamProtocol::Gemini
            )
        {
            record_rejection(
                TransformPhase::RequestEncode,
                TransformSemanticUnit::ToolDefinitions,
                TransformReasonCode::UnsupportedContent,
            );
        }
    }

    if target == UpstreamProtocol::Responses
        && (!request.messages.is_empty() || !request.items.is_empty())
    {
        record_synthesis(
            TransformPhase::RequestEncode,
            TransformSemanticUnit::Metadata,
            TransformReasonCode::SyntheticCorrelationId,
        );
    }
}

fn audit_tool_result_media(
    target: UpstreamProtocol,
    output: &UnifiedToolResultOutput,
    deepseek_chat: bool,
) {
    let single = match output {
        UnifiedToolResultOutput::File { filename, file_url } => vec![UnifiedToolResultPart::File {
            filename: filename.clone(),
            file_url: file_url.clone(),
        }],
        UnifiedToolResultOutput::Image {
            image_url,
            file_url,
        } => vec![UnifiedToolResultPart::Image {
            image_url: image_url.clone(),
            file_url: file_url.clone(),
            detail: None,
        }],
        _ => Vec::new(),
    };
    let parts = match output {
        UnifiedToolResultOutput::Content { parts } => parts.as_slice(),
        _ => single.as_slice(),
    };
    let has_media = parts.iter().any(|part| {
        matches!(
            part,
            UnifiedToolResultPart::File { .. } | UnifiedToolResultPart::Image { .. }
        )
    });
    if has_media
        && target == UpstreamProtocol::Openai
        && (!deepseek_chat
            || parts
                .iter()
                .any(|part| matches!(part, UnifiedToolResultPart::File { .. })))
    {
        record_rejection(
            TransformPhase::RequestEncode,
            TransformSemanticUnit::ToolResult,
            TransformReasonCode::UnsupportedContent,
        );
    }
    if target != UpstreamProtocol::Anthropic && !deepseek_chat {
        return;
    }
    if has_media
        && parts
            .iter()
            .any(|part| matches!(part, UnifiedToolResultPart::Json { .. }))
    {
        record_rejection(
            TransformPhase::RequestEncode,
            TransformSemanticUnit::ToolResult,
            TransformReasonCode::UnsupportedContent,
        );
    }
    for part in parts {
        if target == UpstreamProtocol::Anthropic
            && matches!(
                part,
                UnifiedToolResultPart::Image {
                    detail: Some(_),
                    ..
                }
            )
        {
            record_fact(
                TransformPhase::RequestEncode,
                TransformSemanticUnit::ImageUrl,
                TransformOutcomeKind::ControlledLossMinor,
                TransformAction::Drop,
                TransformReasonCode::UnsupportedContent,
            );
        }
        let url = match part {
            UnifiedToolResultPart::Image {
                image_url,
                file_url,
                ..
            } => image_url.as_deref().or(file_url.as_deref()),
            UnifiedToolResultPart::File { file_url, .. } => file_url.as_deref(),
            _ => continue,
        };
        let valid = match part {
            UnifiedToolResultPart::Image {
                image_url,
                file_url,
                ..
            } => {
                !(image_url.is_some() && file_url.is_some() && image_url != file_url)
                    && url.is_some_and(is_valid_image_reference)
            }
            UnifiedToolResultPart::File { .. } => url.is_some_and(|url| {
                crate::transform::media::is_valid_http_url(url)
                    || parse_base64_data_url(url).is_some_and(|data| {
                        data.mime_type == "application/pdf"
                            && crate::transform::media::is_valid_base64(data.data)
                    })
            }),
            _ => unreachable!("matched media"),
        };
        if !valid {
            record_rejection(
                TransformPhase::RequestEncode,
                TransformSemanticUnit::ToolResult,
                TransformReasonCode::UnsupportedContent,
            );
        }
        if url
            .and_then(parse_base64_data_url)
            .is_some_and(|data| data.has_parameters)
        {
            record_minor_drop_with_reason(
                TransformPhase::RequestEncode,
                TransformSemanticUnit::Metadata,
                TransformReasonCode::MediaDataUrlParametersNotPortable,
            );
        }
    }
}

pub(in crate::transform) fn audit_target_response(
    target: DownstreamProtocol,
    response: &UnifiedResponse,
) {
    if target != DownstreamProtocol::Gemini
        && response
            .provider_response_metadata
            .as_ref()
            .and_then(|metadata| metadata.gemini.as_ref())
            .is_some_and(|metadata| {
                metadata.candidates.iter().any(|candidate| {
                    candidate.thought_signature_present
                        || candidate
                            .tool_associations
                            .iter()
                            .any(|association| association.thought_signature.is_some())
                })
            })
    {
        record_minor_drop_with_reason(
            TransformPhase::ResponseEncode,
            TransformSemanticUnit::Metadata,
            TransformReasonCode::ThoughtSignatureNotPortable,
        );
    }

    let response_kinds = collect_response_kinds(response);
    for kind in response_kinds.iter().copied() {
        if kind == TransformValueKind::ToolResult && target != DownstreamProtocol::Responses {
            record_rejection(
                TransformPhase::ResponseEncode,
                TransformSemanticUnit::ToolResult,
                TransformReasonCode::UnsupportedContent,
            );
            continue;
        }
        if kind == TransformValueKind::ImageData && target == DownstreamProtocol::Anthropic {
            record_rejection(
                TransformPhase::ResponseEncode,
                TransformSemanticUnit::ImageData,
                TransformReasonCode::UnsupportedContent,
            );
            continue;
        }
        apply_transform_policy(
            TransformProtocol::Unified,
            TransformProtocol::Downstream(target),
            kind,
            "non-stream response adapter audit",
        );
    }

    let has_annotations = response.choices.iter().any(|choice| {
        choice.content_items().iter().any(|item| match item {
            UnifiedItem::Message(message) => !message.annotations.is_empty(),
            UnifiedItem::Reasoning(reasoning) => !reasoning.annotations.is_empty(),
            _ => false,
        })
    });
    if has_annotations
        && matches!(
            target,
            DownstreamProtocol::Openai | DownstreamProtocol::Anthropic
        )
    {
        record_rejection(
            TransformPhase::ResponseEncode,
            TransformSemanticUnit::Metadata,
            TransformReasonCode::UnsupportedContent,
        );
    }

    for choice in &response.choices {
        if choice.logprobs.is_some() && target != DownstreamProtocol::Openai {
            record_rejection(
                TransformPhase::ResponseEncode,
                TransformSemanticUnit::Metadata,
                TransformReasonCode::UnsupportedContent,
            );
        }
        if let Some(reason) = choice.finish_reason.as_deref() {
            let supported = match target {
                DownstreamProtocol::Openai => {
                    matches!(reason, "stop" | "length" | "tool_calls" | "content_filter")
                }
                DownstreamProtocol::Gemini | DownstreamProtocol::Anthropic => {
                    matches!(reason, "stop" | "length" | "tool_calls" | "content_filter")
                }
                DownstreamProtocol::Responses => {
                    matches!(reason, "stop" | "length" | "tool_calls" | "content_filter")
                }
            };
            if !supported {
                record_rejection(
                    TransformPhase::ResponseEncode,
                    TransformSemanticUnit::Lifecycle,
                    TransformReasonCode::UnknownSemanticUnit,
                );
            }
        }
        if choice.content_items().is_empty() && choice.finish_reason.is_none() {
            record_no_semantic_output(
                TransformPhase::ResponseEncode,
                TransformSemanticUnit::ResponseEnvelope,
            );
        }
        for item in choice.content_items() {
            if let UnifiedItem::FileReference(file) = item
                && file.file_url.is_none()
                && target != DownstreamProtocol::Responses
            {
                record_rejection(
                    TransformPhase::ResponseEncode,
                    TransformSemanticUnit::FileUrl,
                    TransformReasonCode::UnsupportedContent,
                );
            }
        }
    }

    if response.choices.len() > 1 && target == DownstreamProtocol::Anthropic {
        record_rejection(
            TransformPhase::ResponseEncode,
            TransformSemanticUnit::ResponseEnvelope,
            TransformReasonCode::UnsupportedContent,
        );
    }
    if response.choices.len() > 1 && target == DownstreamProtocol::Responses {
        record_rejection(
            TransformPhase::ResponseEncode,
            TransformSemanticUnit::ResponseEnvelope,
            TransformReasonCode::UnsupportedContent,
        );
    }
    let gemini_blocked_response = target == DownstreamProtocol::Gemini
        && response
            .provider_response_metadata
            .as_ref()
            .and_then(|metadata| metadata.gemini.as_ref())
            .and_then(|metadata| metadata.prompt_feedback.as_ref())
            .is_some();
    if response.choices.is_empty() && !gemini_blocked_response {
        record_rejection(
            TransformPhase::ResponseEncode,
            TransformSemanticUnit::ResponseEnvelope,
            TransformReasonCode::NoSemanticOutput,
        );
    }

    if target != DownstreamProtocol::Gemini && response.model.as_deref().is_none_or(str::is_empty) {
        record_rejection(
            TransformPhase::ResponseEncode,
            TransformSemanticUnit::Model,
            TransformReasonCode::TargetEncodeFailed,
        );
    }

    match target {
        DownstreamProtocol::Openai => {
            if response.object.is_none() {
                record_synthesis(
                    TransformPhase::ResponseEncode,
                    TransformSemanticUnit::ResponseEnvelope,
                    TransformReasonCode::SyntheticEnvelope,
                );
            }
            if response.created.is_none() {
                record_synthesis(
                    TransformPhase::ResponseEncode,
                    TransformSemanticUnit::Metadata,
                    TransformReasonCode::SyntheticEnvelope,
                );
            }
        }
        DownstreamProtocol::Responses => record_synthesis(
            TransformPhase::ResponseEncode,
            TransformSemanticUnit::ResponseEnvelope,
            TransformReasonCode::SyntheticEnvelope,
        ),
        DownstreamProtocol::Anthropic => {
            record_synthesis(
                TransformPhase::ResponseEncode,
                TransformSemanticUnit::ResponseEnvelope,
                TransformReasonCode::SyntheticEnvelope,
            );
            if response.usage.is_none() {
                record_synthesis(
                    TransformPhase::ResponseEncode,
                    TransformSemanticUnit::Usage,
                    TransformReasonCode::SyntheticEnvelope,
                );
            }
            if response.created.is_some() || response.object.is_some() {
                record_minor_drop(
                    TransformPhase::ResponseEncode,
                    TransformSemanticUnit::Metadata,
                );
            }
        }
        DownstreamProtocol::Gemini => {}
    }

    if target == DownstreamProtocol::Responses && !response.choices.is_empty() {
        record_synthesis(
            TransformPhase::ResponseEncode,
            TransformSemanticUnit::Metadata,
            TransformReasonCode::SyntheticCorrelationId,
        );
    }

    if target == DownstreamProtocol::Gemini {
        record_minor_drop(
            TransformPhase::ResponseEncode,
            TransformSemanticUnit::Metadata,
        );
        if response.model.is_some() {
            record_minor_drop(TransformPhase::ResponseEncode, TransformSemanticUnit::Model);
        }
    }

    if response.system_fingerprint.is_some() && target != DownstreamProtocol::Openai {
        record_minor_drop(
            TransformPhase::ResponseEncode,
            TransformSemanticUnit::Metadata,
        );
    }
    if let Some(metadata) = response.provider_response_metadata.as_ref() {
        if let Some(gemini) = metadata.gemini.as_ref()
            && target != DownstreamProtocol::Gemini
        {
            let has_grounding_metadata = gemini
                .candidates
                .iter()
                .any(|candidate| candidate.citation_metadata.is_some());
            if has_grounding_metadata {
                record_rejection(
                    TransformPhase::ResponseEncode,
                    TransformSemanticUnit::Metadata,
                    TransformReasonCode::UnsupportedContent,
                );
            } else if gemini.prompt_feedback.is_some()
                || gemini.candidates.iter().any(|candidate| {
                    !candidate.safety_ratings.is_empty() || candidate.token_count.is_some()
                })
            {
                record_minor_drop(
                    TransformPhase::ResponseEncode,
                    TransformSemanticUnit::Metadata,
                );
            }
        }
        if metadata.anthropic.is_some() && target != DownstreamProtocol::Anthropic {
            record_minor_drop(
                TransformPhase::ResponseEncode,
                TransformSemanticUnit::Metadata,
            );
        }
        if let Some(responses) = metadata.responses.as_ref()
            && target != DownstreamProtocol::Responses
        {
            let semantically_material = !responses.citations.is_empty()
                || !responses.refusals.is_empty()
                || !responses.files.is_empty();
            if semantically_material {
                record_rejection(
                    TransformPhase::ResponseEncode,
                    TransformSemanticUnit::Metadata,
                    TransformReasonCode::UnsupportedContent,
                );
            } else if responses.safety_identifier.is_some()
                || responses.prompt_cache_key.is_some()
                || responses.metadata.is_some()
                || responses.reasoning.is_some()
            {
                record_minor_drop(
                    TransformPhase::ResponseEncode,
                    TransformSemanticUnit::Metadata,
                );
            }
        }
    }
}
