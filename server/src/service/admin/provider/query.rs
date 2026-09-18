use cyder_domain::{
    channel::{ApiRequestContractId, ChannelApiIdentity, ChannelConfig, ChannelType},
    enums::{BillingMode, ModelKind},
    model::Model,
    provider::{ProviderAggregate, ProviderCredentialSummary, ProviderSummaryItem},
};

use crate::service::{
    admin::{
        fx_rate::FxRateAdminService,
        model::{
            ModelAdminService, ModelBillingReadiness, ModelChannelSummary, ModelDetail,
            ModelRateCardSummary, project_model_billing_readiness,
        },
    },
    cache::types::CacheModel,
};

use super::{ProviderAdminError, ProviderAdminService};
use crate::service::admin::request_patch::RequestPatchAdminVariantAggregate;

pub struct ProviderModelAdminDetail {
    pub detail: ModelDetail,
    pub channel: ModelChannelSummary,
    pub rate_card: Option<ModelRateCardSummary>,
    pub billing_readiness: ModelBillingReadiness,
}

pub struct ProviderAdminDetail {
    pub provider: ProviderAggregate,
    pub models: Vec<ProviderModelAdminDetail>,
    pub provider_credentials: Vec<ProviderCredentialSummary>,
    pub request_patch_variants: Vec<RequestPatchAdminVariantAggregate>,
}

#[derive(Debug, Clone)]
pub struct ProviderCheckDraftModel {
    pub model_kind: ModelKind,
    pub upstream_model_name: String,
}

#[derive(Debug, Clone)]
pub struct ProviderCheckDraftChannel {
    pub channel_type: ChannelType,
    pub channel_config: ChannelConfig,
}

#[derive(Debug, Clone)]
pub struct PrepareProviderCheckInput {
    pub draft_channel: Option<ProviderCheckDraftChannel>,
    pub model_id: Option<i64>,
    pub draft_model: Option<ProviderCheckDraftModel>,
    pub provider_credential_id: Option<i64>,
    pub provider_credential: Option<String>,
}

pub struct ProviderCheckContext {
    pub provider: ProviderAggregate,
    pub cache_model: Option<CacheModel>,
    pub upstream_model_name: String,
    pub channel_api: ChannelApiIdentity,
    pub request_contract: ApiRequestContractId,
    pub provider_credential_id: Option<i64>,
    pub provider_credential: Option<String>,
}

impl ProviderAdminService {
    pub async fn list_providers(&self) -> Result<Vec<ProviderAggregate>, ProviderAdminError> {
        Ok(
            cyder_database::provider::ProviderRepository::list_all(
                &self.mutation_runner.database(),
            )
            .await?,
        )
    }

    pub async fn list_provider_summaries(
        &self,
    ) -> Result<Vec<ProviderSummaryItem>, ProviderAdminError> {
        Ok(cyder_database::provider::ProviderRepository::list_summary(
            &self.mutation_runner.database(),
        )
        .await?)
    }

    pub async fn get_provider(
        &self,
        provider_id: i64,
    ) -> Result<ProviderAggregate, ProviderAdminError> {
        Ok(cyder_database::provider::ProviderRepository::get_by_id(
            &self.mutation_runner.database(),
            provider_id,
        )
        .await?)
    }

    pub async fn get_provider_detail(
        &self,
        provider_id: i64,
        model_admin: &ModelAdminService,
        fx_rate_admin: &FxRateAdminService,
    ) -> Result<ProviderAdminDetail, ProviderAdminError> {
        let database = self.mutation_runner.database();
        let detail =
            cyder_database::provider::ProviderRepository::get_detail_by_id(&database, provider_id)
                .await?;
        let models = model_admin.list_models_by_provider_id(provider_id).await?;
        let mut rate_cards = model_admin
            .load_rate_card_summaries(&models.iter().map(|model| model.id).collect::<Vec<_>>())
            .await?;
        let needs_fx = models.iter().any(|model| {
            model.billing_mode == BillingMode::Metered
                && rate_cards
                    .get(&model.id)
                    .is_some_and(|rate_card| rate_card.current_version.is_some())
        });
        let fx_ready = if needs_fx {
            fx_rate_admin
                .status()
                .await
                .map(|status| status.latest_fact_id.is_some())
                .map_err(|_| {
                    ProviderAdminError::Invariant(Some(
                        "failed to load global FX readiness for Provider response".to_string(),
                    ))
                })?
        } else {
            false
        };
        let mut projected = Vec::with_capacity(models.len());
        for model in models {
            let channel = model_admin.explain_model_channel(model.id).await?;
            let stored = model_admin.get_model_detail(model.id).await?;
            let rate_card = rate_cards.remove(&model.id);
            let billing_readiness = project_model_billing_readiness(
                model.billing_mode,
                rate_card
                    .as_ref()
                    .is_some_and(|rate_card| rate_card.current_version.is_some()),
                fx_ready,
            );
            projected.push(ProviderModelAdminDetail {
                detail: stored,
                channel,
                rate_card,
                billing_readiness,
            });
        }
        Ok(ProviderAdminDetail {
            request_patch_variants: detail
                .request_patch_variants
                .into_iter()
                .map(|aggregate| {
                    RequestPatchAdminVariantAggregate::from_persisted(
                        aggregate,
                        detail.provider.channel_type,
                    )
                })
                .collect(),
            provider: detail.provider,
            models: projected,
            provider_credentials: detail.credentials,
        })
    }

    pub async fn list_provider_details(
        &self,
        model_admin: &ModelAdminService,
        fx_rate_admin: &FxRateAdminService,
    ) -> Result<Vec<ProviderAdminDetail>, ProviderAdminError> {
        let providers = self.list_providers().await?;
        let mut details = Vec::with_capacity(providers.len());
        for provider in providers {
            details.push(
                self.get_provider_detail(provider.id, model_admin, fx_rate_admin)
                    .await?,
            );
        }
        Ok(details)
    }

    pub async fn prepare_provider_check(
        &self,
        provider_id: i64,
        input: PrepareProviderCheckInput,
    ) -> Result<ProviderCheckContext, ProviderAdminError> {
        match (
            input.provider_credential_id,
            input.provider_credential.as_deref(),
        ) {
            (Some(id), None) if id > 0 => {}
            (None, Some(secret)) if !secret.trim().is_empty() => {}
            _ => {
                return Err(ProviderAdminError::InvalidInput(Some(
                    "Exactly one non-empty provider_credential_id or provider_credential must be provided"
                        .to_string(),
                )));
            }
        }
        let database = self.mutation_runner.database();
        let mut provider =
            cyder_database::provider::ProviderRepository::get_by_id(&database, provider_id).await?;
        if !provider.is_enabled {
            return Err(ProviderAdminError::InvalidInput(Some(
                "Provider is disabled".to_string(),
            )));
        }
        if let Some(draft) = input.draft_channel {
            super::validate_provider_input(draft.channel_type, &draft.channel_config)?;
            provider.provider.channel_type = draft.channel_type;
            provider.provider.channel_config = draft.channel_config;
        }
        super::validate_provider_input(provider.channel_type, &provider.channel_config)?;
        let definition = provider.channel_type.definition();
        let default_api = definition
            .api(
                provider
                    .channel_config
                    .generation_api_policy()
                    .default_api(),
            )
            .map_err(|error| {
                ProviderAdminError::Invariant(Some(format!(
                    "Provider generation_api_policy.default_api is invalid: {error}"
                )))
            })?;
        let (cache_model, upstream_model_name) = match (input.model_id, input.draft_model) {
            (Some(model_id), None) => {
                let model =
                    cyder_database::model::ModelRepository::get_by_id(&database, model_id).await?;
                validate_check_model(provider_id, &model)?;
                let aggregate =
                    cyder_database::model::ModelVersionedRepository::get(&database, model.id)
                        .await
                        .map_err(|error| ProviderAdminError::Invariant(Some(error.to_string())))?;
                let upstream = model
                    .real_model_name
                    .clone()
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| model.model_name.clone());
                (Some(CacheModel::from_versioned(&aggregate)), upstream)
            }
            (None, Some(draft)) => {
                if draft.model_kind != ModelKind::Chat {
                    return Err(ProviderAdminError::InvalidInput(Some(
                        "Provider Check only supports CHAT draft models".to_string(),
                    )));
                }
                let upstream = draft.upstream_model_name.trim().to_string();
                if upstream.is_empty() {
                    return Err(ProviderAdminError::InvalidInput(Some(
                        "draft_model.upstream_model_name must not be empty".to_string(),
                    )));
                }
                (None, upstream)
            }
            _ => {
                return Err(ProviderAdminError::InvalidInput(Some(
                    "Exactly one of model_id or draft_model must be provided".to_string(),
                )));
            }
        };
        Ok(ProviderCheckContext {
            provider,
            cache_model,
            upstream_model_name,
            channel_api: ChannelApiIdentity {
                channel_type: definition.channel_type,
                api_id: default_api.id,
            },
            request_contract: default_api.request_contract,
            provider_credential_id: input.provider_credential_id,
            provider_credential: input.provider_credential,
        })
    }
}

fn validate_check_model(provider_id: i64, model: &Model) -> Result<(), ProviderAdminError> {
    if model.provider_id != provider_id {
        return Err(ProviderAdminError::InvalidInput(Some(format!(
            "Model {} does not belong to Provider {provider_id}",
            model.id
        ))));
    }
    if model.model_kind != ModelKind::Chat {
        return Err(ProviderAdminError::InvalidInput(Some(
            "Provider Check only supports CHAT models".to_string(),
        )));
    }
    if !model.is_enabled {
        return Err(ProviderAdminError::InvalidInput(Some(format!(
            "Model {} is disabled",
            model.id
        ))));
    }
    Ok(())
}
