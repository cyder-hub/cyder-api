//! Final byte boundary, including same-wire passthrough. Only the paths
//! actually changed by the existing matrix are projected into the raw JSON.
use super::{
    JsonOutputMode, TextAccessError, TextProtectionError, TextProtectionFailure,
    json_text::{Path, wipe},
    response::restore_response_for_wire,
    stream::{StreamRestoreError, wire},
};
use cyder_domain::{
    enums::DownstreamProtocol,
    sensitive_content::{BudgetKind, ProcessingError, RestoreMap, SensitiveText, TextLimits},
};
use serde_json::Value;
use std::collections::HashSet;
use zeroize::{Zeroize, Zeroizing};

#[derive(Debug)]
pub struct ResponseJsonRestoration {
    /// None means the caller keeps the original byte buffer without copying.
    pub body: Option<SensitiveText>,
    pub restorations: u64,
}
struct PrivateValue(Value);
impl Drop for PrivateValue {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}
#[derive(Default)]
struct PrivatePaths(HashSet<String>);
impl Drop for PrivatePaths {
    fn drop(&mut self) {
        for mut path in self.0.drain() {
            path.zeroize();
        }
    }
}
fn invalid() -> TextProtectionFailure {
    TextProtectionFailure {
        error: TextProtectionError::Access(TextAccessError::InvalidJson),
        path: None,
        stats: Default::default(),
    }
}

pub fn restore_response_json(
    protocol: DownstreamProtocol,
    raw: &[u8],
    mapping: &RestoreMap,
    mode: JsonOutputMode,
    limits: TextLimits,
    cancelled: impl Fn() -> bool,
) -> Result<ResponseJsonRestoration, TextProtectionFailure> {
    if cancelled() {
        return Err(ProcessingError::Cancelled.into());
    }
    if raw.len() > limits.max_input_bytes {
        return Err(ProcessingError::LimitExceeded(BudgetKind::InputBytes).into());
    }
    if mapping.is_empty() && mode == JsonOutputMode::Plain {
        if raw.len() > limits.max_output_bytes {
            return Err(ProcessingError::LimitExceeded(BudgetKind::OutputBytes).into());
        }
        return Ok(ResponseJsonRestoration {
            body: None,
            restorations: 0,
        });
    }
    let raw = std::str::from_utf8(raw).map_err(|_| invalid())?;
    let mut value = PrivateValue(serde_json::from_str(raw).map_err(|_| invalid())?);
    let mut paths = PrivatePaths::default();
    let restored = restore_response_for_wire(
        protocol,
        &mut value.0,
        mapping,
        mode,
        limits,
        &cancelled,
        &mut |path: &Path| {
            paths.0.insert(std::mem::take(&mut *path.pointer()));
        },
    )?;
    if !restored.changed {
        if raw.len() > limits.max_output_bytes {
            return Err(ProcessingError::LimitExceeded(BudgetKind::OutputBytes).into());
        }
        return Ok(ResponseJsonRestoration {
            body: None,
            restorations: restored.restorations,
        });
    }
    let mut bytes =
        wire::project_json(raw, &value.0, &paths.0, limits.max_output_bytes, &cancelled).map_err(
            |error| {
                if cancelled() {
                    return TextProtectionFailure::from(ProcessingError::Cancelled);
                }
                match error {
                    StreamRestoreError::Core(error) => error.into(),
                    StreamRestoreError::TransportBytes => {
                        ProcessingError::LimitExceeded(BudgetKind::OutputBytes).into()
                    }
                    _ => ProcessingError::Internal.into(),
                }
            },
        )?;
    let text = String::from_utf8(std::mem::take(&mut *bytes)).map_err(|error| {
        let _bytes = Zeroizing::new(error.into_bytes());
        TextProtectionFailure::from(ProcessingError::Internal)
    })?;
    Ok(ResponseJsonRestoration {
        body: Some(SensitiveText::new(text)),
        restorations: restored.restorations,
    })
}
