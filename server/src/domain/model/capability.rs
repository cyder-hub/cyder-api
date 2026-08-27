use crate::schema::enum_def::{ModelKind, RequestOperation};

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ModelOperationCapabilityError {
    #[error("model kind {actual:?} cannot execute {operation:?}; required kind is {required:?}")]
    KindMismatch {
        actual: ModelKind,
        required: ModelKind,
        operation: RequestOperation,
    },
    #[error("{0:?} is not a model execution operation")]
    NotModelExecution(RequestOperation),
}

/// Returns the existing fixed Model kind requirement for a gateway operation.
/// Model listing is provider/catalog scoped and therefore has no Model target.
pub const fn required_model_kind(operation: RequestOperation) -> Option<ModelKind> {
    match operation {
        RequestOperation::Generation | RequestOperation::CountTokens => Some(ModelKind::Chat),
        RequestOperation::Embedding => Some(ModelKind::Embedding),
        RequestOperation::Rerank => Some(ModelKind::Rerank),
        RequestOperation::ModelsList => None,
    }
}

pub fn validate_model_operation(
    model_kind: ModelKind,
    operation: RequestOperation,
) -> Result<(), ModelOperationCapabilityError> {
    let Some(required) = required_model_kind(operation) else {
        return Err(ModelOperationCapabilityError::NotModelExecution(operation));
    };
    if model_kind == required {
        Ok(())
    } else {
        Err(ModelOperationCapabilityError::KindMismatch {
            actual: model_kind,
            required,
            operation,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operation_capability_preserves_fixed_model_kind_contract() {
        assert_eq!(
            required_model_kind(RequestOperation::Generation),
            Some(ModelKind::Chat)
        );
        assert_eq!(
            required_model_kind(RequestOperation::CountTokens),
            Some(ModelKind::Chat)
        );
        assert_eq!(
            required_model_kind(RequestOperation::Embedding),
            Some(ModelKind::Embedding)
        );
        assert_eq!(
            required_model_kind(RequestOperation::Rerank),
            Some(ModelKind::Rerank)
        );
        assert_eq!(required_model_kind(RequestOperation::ModelsList), None);

        assert!(
            validate_model_operation(ModelKind::Embedding, RequestOperation::Embedding).is_ok()
        );
        assert!(matches!(
            validate_model_operation(ModelKind::Chat, RequestOperation::Embedding),
            Err(ModelOperationCapabilityError::KindMismatch { .. })
        ));
    }
}
