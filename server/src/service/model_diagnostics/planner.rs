use std::collections::BTreeSet;
use std::sync::Arc;

use chrono::Utc;
use cyder_database::provider::ProviderApiKeyRepository;
use cyder_domain::{
    channel::{ApiRequestContractId, ChannelApiId, ChannelApiIdentity},
    model::{ModelCapability, ModelCapabilitySet},
    model_diagnostics::{
        CaseApplicability, DiagnosticCaseId, DiagnosticDependencyContext, DiagnosticEntryKind,
        DiagnosticIntent, PlanExclusionReason, default_selected_cases, diagnostic_case,
        evaluate_advanced_cases_for_channel, quick_case,
    },
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use super::{
    DiagnosticConsumerIdentityError, DiagnosticConsumerIdentityResolver,
    DiagnosticExecutionCredential,
};
use crate::service::{
    app_state::{AppState, AppStoreError},
    cache::types::CacheModel,
    runtime::ProviderKeySelectionOutcome,
};

const MAX_PLAN_ITEMS: usize = 512;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DiagnosticApiCaseSelection {
    pub(crate) api_id: ChannelApiId,
    pub(crate) case_ids: Vec<DiagnosticCaseId>,
}

#[derive(Clone, Debug)]
pub(crate) struct DiagnosticPlanInput {
    pub(crate) manager_id: i64,
    pub(crate) provider_id: i64,
    pub(crate) intent: DiagnosticIntent,
    pub(crate) entry_kind: DiagnosticEntryKind,
    pub(crate) model_id: Option<i64>,
    pub(crate) provider_credential_id: Option<i64>,
    pub(crate) reference_model_id: Option<i64>,
    pub(crate) host_model_id: Option<i64>,
    pub(crate) api_ids: Vec<ChannelApiId>,
    pub(crate) case_ids: Vec<DiagnosticCaseId>,
    pub(crate) api_case_selections: Vec<DiagnosticApiCaseSelection>,
    pub(crate) preview_fingerprint: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct DiagnosticPlanConsumer {
    pub(crate) api_key_id: i64,
    pub(crate) name: String,
    pub(crate) key_mask: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct DiagnosticPlanItem {
    pub(crate) case_id: DiagnosticCaseId,
    pub(crate) model_id: i64,
    pub(crate) model_version_id: i64,
    pub(crate) model_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) hosted_tool_model_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) hosted_tool_model_version_id: Option<i64>,
    pub(crate) provider_credential_id: Option<i64>,
    pub(crate) api: ChannelApiIdentity,
    pub(crate) executable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) exclusion_reason: Option<PlanExclusionReason>,
    pub(crate) max_requests: u8,
    pub(crate) involved_images: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) execution_credential: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct DiagnosticPlan {
    pub(crate) intent: DiagnosticIntent,
    pub(crate) entry_kind: DiagnosticEntryKind,
    pub(crate) provider_id: i64,
    pub(crate) provider_version_id: i64,
    pub(crate) fingerprint: String,
    pub(crate) max_requests: u32,
    pub(crate) involved_images: u32,
    pub(crate) consumer: DiagnosticPlanConsumer,
    pub(crate) items: Vec<DiagnosticPlanItem>,
}

#[derive(Debug, Error)]
pub(crate) enum DiagnosticPlanBuildError {
    #[error("the Provider or requested target does not exist")]
    TargetNotFound,
    #[error("the plan selection is invalid: {0}")]
    InvalidSelection(&'static str),
    #[error("the plan has no executable diagnostic cases")]
    NoExecutableCases,
    #[error("the plan exceeds the bounded item limit")]
    TooManyItems,
    #[error("the preview is stale")]
    PreviewStale,
    #[error("the Models Catalog is unavailable")]
    CatalogUnavailable,
    #[error("the Provider credential catalog is unavailable")]
    CredentialUnavailable,
    #[error(transparent)]
    Consumer(#[from] DiagnosticConsumerIdentityError),
    #[error("the diagnostic execution credential could not be issued")]
    CredentialSigning,
}

impl From<AppStoreError> for DiagnosticPlanBuildError {
    fn from(_: AppStoreError) -> Self {
        Self::CatalogUnavailable
    }
}

pub(crate) async fn build_plan(
    app_state: &Arc<AppState>,
    input: DiagnosticPlanInput,
) -> Result<DiagnosticPlan, DiagnosticPlanBuildError> {
    validate_plan_selection(&input)?;
    let catalog = app_state.catalog().get_models_catalog().await?;
    let provider = catalog
        .providers
        .iter()
        .find(|provider| provider.id == input.provider_id)
        .ok_or(DiagnosticPlanBuildError::TargetNotFound)?;
    let all_credentials =
        ProviderApiKeyRepository::list_summaries_by_provider_id(app_state.database(), provider.id)
            .await
            .map_err(|_| DiagnosticPlanBuildError::CredentialUnavailable)?;
    let consumer = app_state
        .model_diagnostics()
        .resolve(Utc::now().timestamp_millis())
        .await?;

    let selected_models = select_models(&catalog.models, provider.id, &input)?;
    let hosted_image_host = input
        .host_model_id
        .and_then(|id| catalog.models.iter().find(|model| model.id == id));
    let selected_credential_id =
        select_credential(app_state, provider, &all_credentials, &input).await?;
    let mut items = Vec::new();
    for (model, credential_id) in selected_models {
        if input.entry_kind == DiagnosticEntryKind::AllCredentials {
            for credential in all_credentials.iter().filter(|credential| {
                credential.is_enabled
                    && credential.credential_form
                        == provider.channel_type.definition().credential_form
            }) {
                append_model_items(
                    provider,
                    model,
                    Some(credential.id),
                    hosted_image_host,
                    &input,
                    &mut items,
                )?;
                ensure_plan_item_limit(items.len())?;
            }
            continue;
        }
        let credential_id = match input.entry_kind {
            DiagnosticEntryKind::CredentialQuick | DiagnosticEntryKind::AllCredentials => {
                credential_id
            }
            _ => selected_credential_id,
        };
        if matches!(input.entry_kind, DiagnosticEntryKind::CredentialQuick) {
            let credential_id =
                credential_id.ok_or(DiagnosticPlanBuildError::CredentialUnavailable)?;
            let credential = all_credentials
                .iter()
                .find(|credential| credential.id == credential_id)
                .ok_or(DiagnosticPlanBuildError::CredentialUnavailable)?;
            if credential.credential_form != provider.channel_type.definition().credential_form {
                return Err(DiagnosticPlanBuildError::CredentialUnavailable);
            }
        }
        append_model_items(
            provider,
            model,
            credential_id,
            hosted_image_host,
            &input,
            &mut items,
        )?;
        ensure_plan_item_limit(items.len())?;
    }
    if input.intent == DiagnosticIntent::Prepare && !items.iter().any(|item| item.executable) {
        return Err(DiagnosticPlanBuildError::NoExecutableCases);
    }

    let fingerprint = plan_fingerprint(
        provider.id,
        provider.version_id,
        consumer.api_key.id,
        consumer.api_key.revision,
        &input,
        &items,
    );
    if input.intent == DiagnosticIntent::Prepare
        && input.preview_fingerprint.as_deref() != Some(fingerprint.as_str())
    {
        return Err(DiagnosticPlanBuildError::PreviewStale);
    }
    if input.intent == DiagnosticIntent::Prepare {
        let issued_at = Utc::now().timestamp();
        for item in items.iter_mut().filter(|item| item.executable) {
            let credential_id = item
                .provider_credential_id
                .ok_or(DiagnosticPlanBuildError::CredentialUnavailable)?;
            let provider_credential = all_credentials
                .iter()
                .find(|credential| credential.id == credential_id)
                .ok_or(DiagnosticPlanBuildError::CredentialUnavailable)?;
            item.execution_credential = Some(
                app_state
                    .model_diagnostics()
                    .authority()
                    .issue(DiagnosticExecutionCredential {
                        schema_version: 0,
                        template_version: 0,
                        manager_id: input.manager_id,
                        issued_at,
                        expires_at: 0,
                        entry_kind: input.entry_kind,
                        case_id: item.case_id,
                        provider_id: provider.id,
                        provider_version_id: provider.version_id,
                        model_id: item.model_id,
                        model_version_id: item.model_version_id,
                        hosted_tool_model_id: item.hosted_tool_model_id,
                        hosted_tool_model_version_id: item.hosted_tool_model_version_id,
                        credential_id,
                        credential_updated_at: provider_credential.updated_at,
                        consumer_api_key_id: consumer.api_key.id,
                        consumer_api_key_revision: consumer.api_key.revision,
                        api: item.api,
                    })
                    .map_err(|_| DiagnosticPlanBuildError::CredentialSigning)?,
            );
        }
    }
    let max_requests = items
        .iter()
        .filter(|item| item.executable)
        .map(|item| u32::from(item.max_requests))
        .sum();
    let involved_images = items
        .iter()
        .filter(|item| item.executable)
        .map(|item| u32::from(item.involved_images))
        .sum();
    Ok(DiagnosticPlan {
        intent: input.intent,
        entry_kind: input.entry_kind,
        provider_id: provider.id,
        provider_version_id: provider.version_id,
        fingerprint,
        max_requests,
        involved_images,
        consumer: DiagnosticPlanConsumer {
            api_key_id: consumer.api_key.id,
            name: consumer.api_key.name,
            key_mask: consumer.api_key.key_mask,
        },
        items,
    })
}

fn validate_plan_selection(input: &DiagnosticPlanInput) -> Result<(), DiagnosticPlanBuildError> {
    reject_duplicates(&input.api_ids, "duplicate API")?;
    reject_duplicates(&input.case_ids, "duplicate case")?;
    if !input.api_case_selections.is_empty() {
        if input.entry_kind != DiagnosticEntryKind::ModelAdvanced
            || !input.api_ids.is_empty()
            || !input.case_ids.is_empty()
        {
            return Err(DiagnosticPlanBuildError::InvalidSelection(
                "API case selections are only valid for advanced diagnostics",
            ));
        }
        reject_duplicates(
            &input
                .api_case_selections
                .iter()
                .map(|selection| selection.api_id)
                .collect::<Vec<_>>(),
            "duplicate API case selection",
        )?;
        for selection in &input.api_case_selections {
            if selection.case_ids.is_empty() {
                return Err(DiagnosticPlanBuildError::InvalidSelection(
                    "API case selection cannot be empty",
                ));
            }
            reject_duplicates(&selection.case_ids, "duplicate case in API selection")?;
        }
    }
    Ok(())
}

fn reject_duplicates<T: Ord + Copy>(
    values: &[T],
    reason: &'static str,
) -> Result<(), DiagnosticPlanBuildError> {
    let unique = values.iter().copied().collect::<BTreeSet<_>>();
    if unique.len() != values.len() {
        return Err(DiagnosticPlanBuildError::InvalidSelection(reason));
    }
    Ok(())
}

fn ensure_plan_item_limit(item_count: usize) -> Result<(), DiagnosticPlanBuildError> {
    if item_count > MAX_PLAN_ITEMS {
        return Err(DiagnosticPlanBuildError::TooManyItems);
    }
    Ok(())
}

fn select_models<'a>(
    models: &'a [CacheModel],
    provider_id: i64,
    input: &DiagnosticPlanInput,
) -> Result<Vec<(&'a CacheModel, Option<i64>)>, DiagnosticPlanBuildError> {
    match input.entry_kind {
        DiagnosticEntryKind::ModelQuick | DiagnosticEntryKind::ModelAdvanced => {
            let model_id = input
                .model_id
                .ok_or(DiagnosticPlanBuildError::InvalidSelection(
                    "model_id is required",
                ))?;
            let model = models
                .iter()
                .find(|model| model.id == model_id && model.provider_id == provider_id)
                .ok_or(DiagnosticPlanBuildError::TargetNotFound)?;
            Ok(vec![(model, None)])
        }
        DiagnosticEntryKind::AllModels => Ok(models
            .iter()
            .filter(|model| {
                model.provider_id == provider_id
                    && model.is_enabled
                    && quick_case(&model_capabilities(model)).is_some()
            })
            .map(|model| (model, None))
            .collect()),
        DiagnosticEntryKind::CredentialQuick => {
            let model_id =
                input
                    .reference_model_id
                    .ok_or(DiagnosticPlanBuildError::InvalidSelection(
                        "reference_model_id is required",
                    ))?;
            let credential_id =
                input
                    .provider_credential_id
                    .ok_or(DiagnosticPlanBuildError::InvalidSelection(
                        "provider_credential_id is required",
                    ))?;
            let model = models
                .iter()
                .find(|model| model.id == model_id && model.provider_id == provider_id)
                .ok_or(DiagnosticPlanBuildError::TargetNotFound)?;
            if !model.is_enabled {
                return Err(DiagnosticPlanBuildError::InvalidSelection(
                    "reference Model must be enabled",
                ));
            }
            Ok(vec![(model, Some(credential_id))])
        }
        DiagnosticEntryKind::AllCredentials => {
            let model_id =
                input
                    .reference_model_id
                    .ok_or(DiagnosticPlanBuildError::InvalidSelection(
                        "reference_model_id is required",
                    ))?;
            let model = models
                .iter()
                .find(|model| model.id == model_id && model.provider_id == provider_id)
                .ok_or(DiagnosticPlanBuildError::TargetNotFound)?;
            if !model.is_enabled {
                return Err(DiagnosticPlanBuildError::InvalidSelection(
                    "reference Model must be enabled",
                ));
            }
            Ok(vec![(model, None)])
        }
    }
}

async fn select_credential(
    app_state: &Arc<AppState>,
    provider: &crate::service::cache::types::CacheProvider,
    credentials: &[cyder_domain::provider::ProviderCredentialSummary],
    input: &DiagnosticPlanInput,
) -> Result<Option<i64>, DiagnosticPlanBuildError> {
    if matches!(
        input.entry_kind,
        DiagnosticEntryKind::CredentialQuick | DiagnosticEntryKind::AllCredentials
    ) {
        return Ok(None);
    }
    if let Some(id) = input.provider_credential_id {
        let credential = credentials
            .iter()
            .find(|credential| credential.id == id && credential.provider_id == provider.id)
            .ok_or(DiagnosticPlanBuildError::CredentialUnavailable)?;
        if !credential.is_enabled {
            return Err(DiagnosticPlanBuildError::CredentialUnavailable);
        }
        return Ok(Some(id));
    }
    let compatible = credentials
        .iter()
        .filter(|credential| {
            credential.is_enabled
                && credential.credential_form == provider.channel_type.definition().credential_form
        })
        .collect::<Vec<_>>();
    if input.entry_kind == DiagnosticEntryKind::ModelAdvanced && compatible.len() != 1 {
        return Err(DiagnosticPlanBuildError::InvalidSelection(
            "advanced diagnostics require exactly one credential",
        ));
    }
    if input.intent == DiagnosticIntent::Preview {
        return compatible
            .first()
            .map(|credential| Some(credential.id))
            .ok_or(DiagnosticPlanBuildError::CredentialUnavailable);
    }
    match app_state
        .provider_key_selector()
        .select_provider_key(
            provider.id,
            provider.channel_type.definition().credential_form,
            provider.provider_api_key_mode.clone().into(),
        )
        .await
    {
        ProviderKeySelectionOutcome::Selected { selected_key, .. } => Ok(Some(selected_key.id)),
        ProviderKeySelectionOutcome::Failed { .. } => {
            Err(DiagnosticPlanBuildError::CredentialUnavailable)
        }
    }
}

fn append_model_items(
    provider: &crate::service::cache::types::CacheProvider,
    model: &CacheModel,
    credential_id: Option<i64>,
    hosted_image_host: Option<&CacheModel>,
    input: &DiagnosticPlanInput,
    items: &mut Vec<DiagnosticPlanItem>,
) -> Result<(), DiagnosticPlanBuildError> {
    let capabilities = model_capabilities(model);
    if input.entry_kind != DiagnosticEntryKind::ModelAdvanced {
        let case_id =
            quick_case(&capabilities).ok_or(DiagnosticPlanBuildError::NoExecutableCases)?;
        let api = quick_api(
            provider.channel_type,
            provider
                .channel_config
                .generation_api_policy()
                .default_api(),
            case_id,
        )
        .ok_or(DiagnosticPlanBuildError::NoExecutableCases)?;
        let (execution_model, applicability, hosted_tool) =
            if case_id == DiagnosticCaseId::HostedImageTool {
                resolve_hosted_image_host(provider.id, model, hosted_image_host)
            } else {
                (model, CaseApplicability::Executable, None)
            };
        items.push(plan_item(
            provider,
            execution_model,
            credential_id,
            case_id,
            api.id,
            applicability,
            hosted_tool,
        ));
        return Ok(());
    }

    let available_api_ids = provider
        .channel_type
        .definition()
        .apis
        .iter()
        .map(|api| api.id)
        .collect::<Vec<_>>();
    let api_cases = selected_advanced_api_cases(&available_api_ids, input);
    for (api_id, selected) in api_cases {
        let api = provider
            .channel_type
            .definition()
            .api(api_id)
            .map_err(|_| DiagnosticPlanBuildError::InvalidSelection("unknown API"))?;
        let dependencies = DiagnosticDependencyContext {
            conversation_image_requires_hosted_tool: matches!(
                provider.channel_type,
                cyder_domain::channel::ChannelType::Xai
                    | cyder_domain::channel::ChannelType::NewApi
            ) && api.request_contract
                == ApiRequestContractId::Responses,
            default_hosted_image_tool_available: model.default_image_tool_model_id.is_some(),
            ..Default::default()
        };
        let evaluations = evaluate_advanced_cases_for_channel(
            provider.channel_type,
            api,
            &capabilities,
            dependencies,
        );
        let selected = selected.unwrap_or_else(|| default_selected_cases(&evaluations));
        for evaluation in evaluations
            .into_iter()
            .filter(|evaluation| selected.contains(&evaluation.case_id))
        {
            let (execution_model, applicability, hosted_tool) = if evaluation.case_id
                == DiagnosticCaseId::HostedImageTool
                && evaluation.applicability.is_executable()
            {
                resolve_hosted_image_host(provider.id, model, hosted_image_host)
            } else {
                (model, evaluation.applicability, None)
            };
            items.push(plan_item(
                provider,
                execution_model,
                credential_id,
                evaluation.case_id,
                api.id,
                applicability,
                hosted_tool,
            ));
        }
    }
    Ok(())
}

fn selected_advanced_api_cases(
    available_api_ids: &[ChannelApiId],
    input: &DiagnosticPlanInput,
) -> Vec<(ChannelApiId, Option<BTreeSet<DiagnosticCaseId>>)> {
    if !input.api_case_selections.is_empty() {
        return input
            .api_case_selections
            .iter()
            .map(|selection| {
                (
                    selection.api_id,
                    Some(selection.case_ids.iter().copied().collect()),
                )
            })
            .collect();
    }
    let api_ids = if input.api_ids.is_empty() {
        available_api_ids.to_vec()
    } else {
        input.api_ids.clone()
    };
    let selected = (!input.case_ids.is_empty())
        .then(|| input.case_ids.iter().copied().collect::<BTreeSet<_>>());
    api_ids
        .into_iter()
        .map(|api_id| (api_id, selected.clone()))
        .collect()
}

fn quick_api(
    channel_type: cyder_domain::channel::ChannelType,
    generation_default: ChannelApiId,
    case_id: DiagnosticCaseId,
) -> Option<&'static cyder_domain::channel::ChannelApiDefinition> {
    let channel = channel_type.definition();
    if case_id == DiagnosticCaseId::HostedImageTool {
        return channel
            .apis
            .iter()
            .find(|api| api.request_contract == ApiRequestContractId::Responses);
    }
    let definition = diagnostic_case(case_id);
    if definition.operation == cyder_domain::enums::RequestOperation::Conversation {
        channel.api(generation_default).ok()
    } else {
        channel
            .apis
            .iter()
            .find(|api| api.implements_operation(definition.operation))
    }
}

fn resolve_hosted_image_host<'a>(
    provider_id: i64,
    tool: &'a CacheModel,
    host: Option<&'a CacheModel>,
) -> (&'a CacheModel, CaseApplicability, Option<(i64, i64)>) {
    match host {
        None => (
            tool,
            CaseApplicability::Excluded(PlanExclusionReason::HostedImageHostRequired),
            None,
        ),
        Some(host) if host.provider_id != provider_id => (
            tool,
            CaseApplicability::Excluded(PlanExclusionReason::HostedImageHostProviderMismatch),
            None,
        ),
        Some(host) if !host.is_enabled => (
            tool,
            CaseApplicability::Excluded(PlanExclusionReason::HostedImageHostDisabled),
            None,
        ),
        Some(host)
            if !host.supports_capability("CONVERSATION")
                || !host.supports_capability("CONVERSATION_IMAGE_OUTPUT")
                || host.default_image_tool_model_id != Some(tool.id) =>
        {
            (
                tool,
                CaseApplicability::Excluded(
                    PlanExclusionReason::HostedImageHostCapabilitiesMissing,
                ),
                None,
            )
        }
        Some(host) => (
            host,
            CaseApplicability::Executable,
            Some((tool.id, tool.version_id)),
        ),
    }
}

fn plan_item(
    provider: &crate::service::cache::types::CacheProvider,
    model: &CacheModel,
    credential_id: Option<i64>,
    case_id: DiagnosticCaseId,
    api_id: ChannelApiId,
    applicability: CaseApplicability,
    hosted_tool: Option<(i64, i64)>,
) -> DiagnosticPlanItem {
    let definition = diagnostic_case(case_id);
    let (executable, exclusion_reason) = match applicability {
        CaseApplicability::Executable => (true, None),
        CaseApplicability::Excluded(reason) => (false, Some(reason)),
    };
    DiagnosticPlanItem {
        case_id,
        model_id: model.id,
        model_version_id: model.version_id,
        model_name: model.model_name.clone(),
        hosted_tool_model_id: hosted_tool.map(|(id, _)| id),
        hosted_tool_model_version_id: hosted_tool.map(|(_, version_id)| version_id),
        provider_credential_id: credential_id,
        api: ChannelApiIdentity {
            channel_type: provider.channel_type,
            api_id,
        },
        executable,
        exclusion_reason,
        max_requests: if executable {
            definition.max_requests
        } else {
            0
        },
        involved_images: if executable {
            definition.input_images + definition.output_images
        } else {
            0
        },
        execution_credential: None,
    }
}

fn model_capabilities(model: &CacheModel) -> ModelCapabilitySet {
    let values = ModelCapability::ALL
        .into_iter()
        .filter(|capability| {
            model.capabilities.iter().any(|value| {
                value
                    == serde_json::to_value(capability)
                        .ok()
                        .as_ref()
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
            })
        })
        .collect::<Vec<_>>();
    ModelCapabilitySet::try_from_vec(values).expect("capability projection is unique and bounded")
}

fn plan_fingerprint(
    provider_id: i64,
    provider_version_id: i64,
    consumer_api_key_id: i64,
    consumer_api_key_revision: i64,
    input: &DiagnosticPlanInput,
    items: &[DiagnosticPlanItem],
) -> String {
    let value = serde_json::json!({
        "provider_id":provider_id,
        "provider_version_id":provider_version_id,
        "consumer_api_key_id":consumer_api_key_id,
        "consumer_api_key_revision":consumer_api_key_revision,
        "entry_kind":input.entry_kind,
        "model_id":input.model_id,
        "provider_credential_id":input.provider_credential_id,
        "reference_model_id":input.reference_model_id,
        "host_model_id":input.host_model_id,
        "api_ids":input.api_ids,
        "case_ids":input.case_ids,
        "api_case_selections":input.api_case_selections,
        "items":items.iter().map(|item| serde_json::json!({
            "case_id":item.case_id,"model_id":item.model_id,"model_version_id":item.model_version_id,
            "hosted_tool_model_id":item.hosted_tool_model_id,
            "hosted_tool_model_version_id":item.hosted_tool_model_version_id,
            "api":item.api,"executable":item.executable
        })).collect::<Vec<_>>()
    });
    let digest = Sha256::digest(serde_json::to_vec(&value).expect("plan fingerprint is JSON"));
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::channel::{ChannelApiId, ChannelType};

    fn fingerprint_input() -> DiagnosticPlanInput {
        DiagnosticPlanInput {
            manager_id: 1,
            provider_id: 2,
            intent: DiagnosticIntent::Preview,
            entry_kind: DiagnosticEntryKind::ModelQuick,
            model_id: Some(3),
            provider_credential_id: None,
            reference_model_id: None,
            host_model_id: Some(4),
            api_ids: Vec::new(),
            case_ids: Vec::new(),
            api_case_selections: Vec::new(),
            preview_fingerprint: None,
        }
    }

    fn hosted_tool_item(tool_version_id: i64) -> DiagnosticPlanItem {
        DiagnosticPlanItem {
            case_id: DiagnosticCaseId::HostedImageTool,
            model_id: 4,
            model_version_id: 40,
            model_name: "host".to_string(),
            hosted_tool_model_id: Some(3),
            hosted_tool_model_version_id: Some(tool_version_id),
            provider_credential_id: Some(5),
            api: ChannelApiIdentity {
                channel_type: ChannelType::Cliproxyapi,
                api_id: ChannelApiId::Responses,
            },
            executable: true,
            exclusion_reason: None,
            max_requests: 1,
            involved_images: 1,
            execution_credential: None,
        }
    }

    #[test]
    fn hosted_image_quick_checks_select_the_responses_contract() {
        let api = quick_api(
            ChannelType::Cliproxyapi,
            ChannelApiId::ChatCompletions,
            DiagnosticCaseId::HostedImageTool,
        )
        .expect("CLIProxyAPI exposes Responses");

        assert_eq!(api.id, ChannelApiId::Responses);
        assert_eq!(api.request_contract, ApiRequestContractId::Responses);
    }

    #[test]
    fn advanced_api_case_selections_do_not_expand_to_unsupported_cross_products() {
        let mut input = fingerprint_input();
        input.entry_kind = DiagnosticEntryKind::ModelAdvanced;
        input.api_case_selections = vec![
            DiagnosticApiCaseSelection {
                api_id: ChannelApiId::ChatCompletions,
                case_ids: vec![DiagnosticCaseId::ConversationTextNonStreaming],
            },
            DiagnosticApiCaseSelection {
                api_id: ChannelApiId::Embeddings,
                case_ids: vec![DiagnosticCaseId::EmbeddingBasic],
            },
        ];
        let selected = selected_advanced_api_cases(
            &[
                ChannelApiId::ChatCompletions,
                ChannelApiId::Embeddings,
                ChannelApiId::Rerank,
            ],
            &input,
        );
        assert_eq!(selected.len(), 2);
        assert_eq!(selected[0].0, ChannelApiId::ChatCompletions);
        assert_eq!(
            selected[0].1,
            Some(BTreeSet::from([
                DiagnosticCaseId::ConversationTextNonStreaming
            ]))
        );
        assert_eq!(selected[1].0, ChannelApiId::Embeddings);
        assert_eq!(
            selected[1].1,
            Some(BTreeSet::from([DiagnosticCaseId::EmbeddingBasic]))
        );

        let original = plan_fingerprint(2, 20, 6, 0, &input, &[]);
        input.api_case_selections[1].case_ids = vec![DiagnosticCaseId::RerankBasic];
        assert_ne!(original, plan_fingerprint(2, 20, 6, 0, &input, &[]));
    }

    #[test]
    fn advanced_api_case_selection_rejects_duplicates_and_mixed_legacy_axes() {
        let mut input = fingerprint_input();
        input.entry_kind = DiagnosticEntryKind::ModelAdvanced;
        input.api_case_selections = vec![DiagnosticApiCaseSelection {
            api_id: ChannelApiId::Embeddings,
            case_ids: vec![DiagnosticCaseId::EmbeddingBasic],
        }];
        assert!(validate_plan_selection(&input).is_ok());

        input.api_ids.push(ChannelApiId::Embeddings);
        assert!(validate_plan_selection(&input).is_err());
        input.api_ids.clear();
        let duplicate = input.api_case_selections[0].clone();
        input.api_case_selections.push(duplicate);
        assert!(validate_plan_selection(&input).is_err());
        input.api_case_selections.pop();
        input.api_case_selections[0]
            .case_ids
            .push(DiagnosticCaseId::EmbeddingBasic);
        assert!(validate_plan_selection(&input).is_err());
    }

    #[test]
    fn hosted_tool_version_is_bound_into_the_preview_fingerprint() {
        let input = fingerprint_input();
        let original = plan_fingerprint(2, 20, 6, 0, &input, &[hosted_tool_item(30)]);
        let changed = plan_fingerprint(2, 20, 6, 0, &input, &[hosted_tool_item(31)]);

        assert_ne!(original, changed);
    }

    #[test]
    fn plan_item_limit_rejects_the_first_item_past_the_bound() {
        assert!(ensure_plan_item_limit(MAX_PLAN_ITEMS).is_ok());
        assert!(matches!(
            ensure_plan_item_limit(MAX_PLAN_ITEMS + 1),
            Err(DiagnosticPlanBuildError::TooManyItems)
        ));
    }
}
