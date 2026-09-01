use serde::{Deserialize, Serialize};

/// Namespace selected from the immutable model name received by the gateway.
///
/// This classification intentionally does not depend on whether resolution
/// succeeded or on any current Registry state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RequestedModelNamespace {
    Direct,
    Logical,
    Unknown,
}

impl RequestedModelNamespace {
    pub const ALL: [Self; 3] = [Self::Direct, Self::Logical, Self::Unknown];

    pub fn from_persisted_name(requested_model_name: Option<&str>) -> Self {
        match requested_model_name {
            Some(value) if !value.is_empty() && value.contains('/') => Self::Direct,
            Some(value) if !value.is_empty() => Self::Logical,
            Some(_) | None => Self::Unknown,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "DIRECT",
            Self::Logical => "LOGICAL",
            Self::Unknown => "UNKNOWN",
        }
    }
}

/// Base/suffix classification derived only from persisted request identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RequestedModelVariant {
    Base,
    Suffix,
    Unknown,
}

impl RequestedModelVariant {
    pub const ALL: [Self; 3] = [Self::Base, Self::Suffix, Self::Unknown];

    pub fn from_persisted_identity(
        requested_model_name: Option<&str>,
        base_requested_model_name: Option<&str>,
        resolved_patch_suffix: Option<&str>,
    ) -> Self {
        if requested_model_name.is_none_or(str::is_empty) {
            return Self::Unknown;
        }

        match resolved_patch_suffix {
            Some("") => Self::Unknown,
            Some(_) if base_requested_model_name.is_none_or(str::is_empty) => Self::Unknown,
            Some(_) => Self::Suffix,
            None => Self::Base,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Base => "BASE",
            Self::Suffix => "SUFFIX",
            Self::Unknown => "UNKNOWN",
        }
    }
}

/// Immutable requested-model identity exposed by operational read models.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestedModelIdentity {
    pub namespace: RequestedModelNamespace,
    pub variant: RequestedModelVariant,
    pub full_name: Option<String>,
    pub base_name: Option<String>,
    pub suffix: Option<String>,
}

impl RequestedModelIdentity {
    pub fn from_persisted(
        full_name: Option<String>,
        base_name: Option<String>,
        suffix: Option<String>,
    ) -> Self {
        let namespace = RequestedModelNamespace::from_persisted_name(full_name.as_deref());
        let variant = RequestedModelVariant::from_persisted_identity(
            full_name.as_deref(),
            base_name.as_deref(),
            suffix.as_deref(),
        );
        Self {
            namespace,
            variant,
            full_name,
            base_name,
            suffix,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn r54_requested_namespace_uses_only_the_unmodified_persisted_name() {
        let cases = [
            (None, RequestedModelNamespace::Unknown),
            (Some(""), RequestedModelNamespace::Unknown),
            (Some("logical-name"), RequestedModelNamespace::Logical),
            (Some(" "), RequestedModelNamespace::Logical),
            (Some("provider/model"), RequestedModelNamespace::Direct),
            (Some("/"), RequestedModelNamespace::Direct),
        ];

        for (name, expected) in cases {
            assert_eq!(
                RequestedModelNamespace::from_persisted_name(name),
                expected,
                "unexpected namespace for {name:?}"
            );
        }
    }

    #[test]
    fn r54_requested_variant_preserves_empty_and_inconsistent_evidence_as_unknown() {
        let cases = [
            ((None, None, None), RequestedModelVariant::Unknown),
            ((Some(""), None, None), RequestedModelVariant::Unknown),
            ((Some("logical"), None, None), RequestedModelVariant::Base),
            (
                (Some("logical/fast"), Some("logical"), Some("fast")),
                RequestedModelVariant::Suffix,
            ),
            (
                (Some("logical/fast"), Some(""), Some("fast")),
                RequestedModelVariant::Unknown,
            ),
            (
                (Some("logical/fast"), None, Some("fast")),
                RequestedModelVariant::Unknown,
            ),
            (
                (Some("logical"), Some("logical"), Some("")),
                RequestedModelVariant::Unknown,
            ),
        ];

        for ((full_name, base_name, suffix), expected) in cases {
            assert_eq!(
                RequestedModelVariant::from_persisted_identity(full_name, base_name, suffix),
                expected,
                "unexpected variant for {:?}",
                (full_name, base_name, suffix)
            );
        }
    }

    #[test]
    fn r54_requested_identity_is_strict_and_keeps_raw_snapshot_values() {
        let identity = RequestedModelIdentity::from_persisted(
            Some("logical/fast".to_string()),
            Some("logical".to_string()),
            Some("fast".to_string()),
        );
        assert_eq!(identity.namespace, RequestedModelNamespace::Direct);
        assert_eq!(identity.variant, RequestedModelVariant::Suffix);
        assert_eq!(identity.full_name.as_deref(), Some("logical/fast"));

        let json = serde_json::to_value(&identity).unwrap();
        assert_eq!(json["namespace"], "DIRECT");
        assert_eq!(json["variant"], "SUFFIX");
        assert!(
            serde_json::from_value::<RequestedModelIdentity>(serde_json::json!({
                "namespace": "DIRECT",
                "variant": "SUFFIX",
                "full_name": "logical/fast",
                "base_name": "logical",
                "suffix": "fast",
                "current_name": "renamed"
            }))
            .is_err()
        );
        assert!(serde_json::from_str::<RequestedModelNamespace>("\"OTHER\"").is_err());
        assert!(serde_json::from_str::<RequestedModelVariant>("\"OTHER\"").is_err());
    }
}
