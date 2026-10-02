//! Pure public-name resolution shared by execution and browser projections.
use crate::service::cache::types::{
    CacheLogicalModel, CacheModel, CacheModelsCatalog, CacheProvider,
};
use cyder_domain::logical_model::LogicalPublicNameEntry;

pub(crate) enum DirectNameError {
    InvalidFormat,
    ProviderMissing(String),
    ModelMissing,
}

pub(crate) struct DirectPublicModel<'a> {
    pub provider: &'a CacheProvider,
    pub model: &'a CacheModel,
    pub name: ResolvedRequestedModelName,
}

pub(crate) fn resolve_direct_public_model<'a>(
    catalog: &'a CacheModelsCatalog,
    name: &str,
    allow_suffix: bool,
) -> Result<DirectPublicModel<'a>, DirectNameError> {
    fn exact<'a>(
        catalog: &'a CacheModelsCatalog,
        name: &str,
    ) -> Result<DirectPublicModel<'a>, DirectNameError> {
        let (provider_key, model_name) = name.split_once('/').unwrap_or((name, ""));
        if provider_key.is_empty() || model_name.is_empty() {
            return Err(DirectNameError::InvalidFormat);
        }
        let provider = catalog
            .providers
            .iter()
            .find(|p| p.provider_key == provider_key && p.is_enabled)
            .ok_or_else(|| DirectNameError::ProviderMissing(provider_key.to_string()))?;
        let model = catalog
            .models
            .iter()
            .find(|m| {
                m.provider_id == provider.id
                    && m.model_name == model_name
                    && m.is_enabled
                    && m.is_direct_access_enabled
            })
            .ok_or(DirectNameError::ModelMissing)?;
        Ok(DirectPublicModel {
            provider,
            model,
            name: ResolvedRequestedModelName {
                original_requested_name: name.to_string(),
                base_requested_name: name.to_string(),
                requested_suffix: None,
            },
        })
    }
    match exact(catalog, name) {
        Ok(value) => Ok(value),
        Err(error) if allow_suffix => {
            let Some(parsed) = parse_patch_suffix(name, &enabled_patch_suffixes(catalog)) else {
                return Err(error);
            };
            let Ok(mut value) = exact(catalog, &parsed.base_requested_name) else {
                return Err(error);
            };
            value.name = parsed;
            Ok(value)
        }
        Err(error) => Err(error),
    }
}

pub(crate) enum LogicalNameError {
    NotFound,
    MissingLogicalModel,
}

pub(crate) fn logical_public_model<'a>(
    catalog: &'a CacheModelsCatalog,
    name: &str,
) -> Result<(&'a LogicalPublicNameEntry, &'a CacheLogicalModel), LogicalNameError> {
    let index = catalog
        .logical_public_names
        .binary_search_by(|e| e.public_name.as_str().cmp(name))
        .map_err(|_| LogicalNameError::NotFound)?;
    let entry = &catalog.logical_public_names[index];
    let model = catalog
        .logical_models
        .iter()
        .find(|m| m.id == entry.logical_model_id)
        .ok_or(LogicalNameError::MissingLogicalModel)?;
    Ok((entry, model))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedRequestedModelName {
    pub original_requested_name: String,
    pub base_requested_name: String,
    pub requested_suffix: Option<String>,
}

pub(crate) fn enabled_patch_suffixes(catalog: &CacheModelsCatalog) -> Vec<String> {
    let mut suffixes = catalog
        .request_patch_variants
        .iter()
        .filter(|variant| variant.enabled)
        .filter_map(|variant| variant.suffix.clone())
        .collect::<Vec<_>>();
    suffixes.sort_by(|left, right| right.len().cmp(&left.len()).then_with(|| left.cmp(right)));
    suffixes.dedup();
    suffixes
}

pub(crate) fn parse_patch_suffix(
    requested_name: &str,
    suffixes: &[String],
) -> Option<ResolvedRequestedModelName> {
    let (direct_provider, suffix_target) = requested_name
        .split_once('/')
        .map_or((None, requested_name), |(provider, model)| {
            (Some(provider), model)
        });

    for suffix in suffixes {
        let marker = format!("-{suffix}");
        let Some(base_target) = suffix_target.strip_suffix(&marker) else {
            continue;
        };
        if base_target.is_empty() {
            continue;
        }
        let base_requested_name = match direct_provider {
            Some(provider) => format!("{provider}/{base_target}"),
            None => base_target.to_string(),
        };
        return Some(ResolvedRequestedModelName {
            original_requested_name: requested_name.to_string(),
            base_requested_name,
            requested_suffix: Some(suffix.clone()),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_model_names_are_not_split_by_this_helper() {
        let parsed = parse_patch_suffix(
            "openai/gpt-4o-mini-fast",
            &["fast-long".to_string(), "fast".to_string()],
        )
        .unwrap();
        assert_eq!(parsed.base_requested_name, "openai/gpt-4o-mini");
        assert_eq!(parsed.requested_suffix.as_deref(), Some("fast"));
    }

    #[test]
    fn longest_suffix_wins_stably() {
        let parsed = parse_patch_suffix(
            "gpt-fast-long",
            &["fast".to_string(), "fast-long".to_string()],
        )
        .unwrap();
        assert_eq!(parsed.base_requested_name, "gpt");
        assert_eq!(parsed.requested_suffix.as_deref(), Some("fast-long"));
    }
}
