use super::*;
use cyder_domain::channel::{ApiRequestContractId, ChannelType};

/// CLIProxyAPI exposes four independent public wire contracts. Native requests
/// keep bounded extensions, while the shared cross-contract audit remains the
/// authority that rejects unregistered controls before a lossy codec runs.
pub(super) fn validate_source(
    data: &Value,
    source: DownstreamProtocol,
    target_contract: ApiRequestContractId,
) -> TransformResult<()> {
    if crate::protocols_share_wire_format(source, target_contract.wire_protocol()) {
        validate_native_extensions(data, target_contract).map_err(|_| invalid_extension())?;
    }
    Ok(transform_success(
        (),
        TransformPhase::RequestDecode,
        TransformSemanticUnit::RequestEnvelope,
        TransformOutcomeKind::Lossless,
        TransformAction::PassThrough,
        TransformReasonCode::LosslessConversion,
    ))
}

pub(super) fn validate_target(
    data: &Value,
    target_contract: ApiRequestContractId,
) -> Result<(), FinalRequestValidationError> {
    validate_native_extensions(data, target_contract)
}

fn validate_native_extensions(
    data: &Value,
    target_contract: ApiRequestContractId,
) -> Result<(), FinalRequestValidationError> {
    if target_contract != ApiRequestContractId::ChatCompletions {
        return Ok(());
    }
    if let Some(value) = data
        .get("repetition_penalty")
        .filter(|value| !value.is_null())
    {
        cyder_domain::channel::validate_channel_parameter_value(
            ChannelType::Cliproxyapi,
            target_contract,
            "/repetition_penalty",
            value,
        )
        .map_err(|_| FinalRequestValidationError {
            path: "/repetition_penalty",
            reason: "must be a finite number greater than zero and at most two",
        })?;
    }
    Ok(())
}

fn invalid_extension() -> TransformFailure {
    transform_failure(
        TransformFailureOrigin::DownstreamInput,
        TransformPhase::RequestDecode,
        TransformSemanticUnit::RequestEnvelope,
        TransformReasonCode::InvalidProtocolShape,
        None,
    )
}
