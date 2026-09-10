use super::*;

pub struct ProviderModelAdminDetail {
    pub detail: ModelDetail,
    pub source_config: ModelSourceConfigSummary,
    pub rate_card: Option<ModelRateCardSummary>,
    pub billing_readiness: ModelBillingReadiness,
}

pub struct ProviderAdminDetail {
    pub provider: ProviderAggregate,
    pub models: Vec<ProviderModelAdminDetail>,
    pub provider_keys: Vec<ProviderCredentialSummary>,
    pub request_patch_variants: Vec<RequestPatchVariantAggregate>,
}

pub struct ProviderCheckDraftModel {
    pub model_kind: ModelKind,
    pub upstream_model_name: String,
}

pub struct PrepareProviderCheckInput {
    pub model_id: Option<i64>,
    pub draft_model: Option<ProviderCheckDraftModel>,
    pub provider_api_key_id: Option<i64>,
    pub provider_api_key: Option<String>,
}

pub struct ProviderCheckContext {
    pub provider: ProviderAggregate,
    pub source: UpstreamSource,
    pub cache_model: Option<CacheModel>,
    pub upstream_model_name: String,
    pub provider_api_key_id: Option<i64>,
    pub provider_api_key: Option<String>,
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
        let detail = cyder_database::provider::ProviderRepository::get_detail_by_id(
            &self.mutation_runner.database(),
            provider_id,
        )
        .await?;
        let models = self
            .provider_model_details(provider_id, model_admin, fx_rate_admin)
            .await?;
        Ok(ProviderAdminDetail {
            provider: detail.provider,
            models,
            provider_keys: detail.api_keys,
            request_patch_variants: detail.request_patch_variants,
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

    async fn provider_model_details(
        &self,
        provider_id: i64,
        model_admin: &ModelAdminService,
        fx_rate_admin: &FxRateAdminService,
    ) -> Result<Vec<ProviderModelAdminDetail>, ProviderAdminError> {
        let database = self.mutation_runner.database();
        let listed = model_admin.list_models_by_provider_id(provider_id).await?;
        let mut models = Vec::with_capacity(listed.len());
        for model in listed {
            models.push(model_admin.get_model_detail(model.id).await?);
        }
        let owners = models
            .iter()
            .map(|detail| ModelSourceSnapshotOwner {
                model_id: detail.model.id,
                provider_id,
                model_kind: detail.model.model_kind,
                source_selection_mode: detail.model.source_selection_mode.clone(),
            })
            .collect::<Vec<_>>();
        let summaries = load_model_source_config_summaries(&database, &owners).await?;
        let mut rate_cards = model_admin
            .load_rate_card_summaries(
                &models
                    .iter()
                    .map(|detail| detail.model.id)
                    .collect::<Vec<_>>(),
            )
            .await?;
        let needs_fx = models.iter().any(|detail| {
            detail.model.billing_mode == BillingMode::Metered
                && rate_cards
                    .get(&detail.model.id)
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
        models
            .into_iter()
            .map(|detail| {
                let source_config = summaries.get(&detail.model.id).cloned().ok_or_else(|| {
                    ProviderAdminError::Invariant(Some(format!(
                        "source config summary for model {} was not loaded",
                        detail.model.id
                    )))
                })?;
                let rate_card = rate_cards.remove(&detail.model.id);
                let billing_readiness = project_model_billing_readiness(
                    detail.model.billing_mode,
                    rate_card
                        .as_ref()
                        .is_some_and(|rate_card| rate_card.current_version.is_some()),
                    fx_ready,
                );
                Ok(ProviderModelAdminDetail {
                    detail,
                    source_config,
                    rate_card,
                    billing_readiness,
                })
            })
            .collect()
    }

    pub async fn prepare_provider_check(
        &self,
        provider_id: i64,
        source_id: i64,
        input: PrepareProviderCheckInput,
    ) -> Result<ProviderCheckContext, ProviderAdminError> {
        let database = self.mutation_runner.database();
        let (saved_model, upstream_model_name) = match (input.model_id, input.draft_model) {
            (Some(model_id), None) => {
                let model =
                    cyder_database::model::ModelRepository::get_by_id(&database, model_id).await?;
                if model.provider_id != provider_id {
                    return Err(ProviderAdminError::InvalidInput(Some(format!(
                        "Model {model_id} does not belong to provider {provider_id}"
                    ))));
                }
                if model.model_kind != ModelKind::Chat {
                    return Err(ProviderAdminError::InvalidInput(Some(
                        "Source Check only supports CHAT models".to_string(),
                    )));
                }
                if !model.is_enabled {
                    return Err(ProviderAdminError::InvalidInput(Some(format!(
                        "Model {model_id} is disabled"
                    ))));
                }
                let upstream_model_name = model
                    .real_model_name
                    .clone()
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| model.model_name.clone());
                (Some(model), upstream_model_name)
            }
            (None, Some(draft)) => {
                if draft.model_kind != ModelKind::Chat {
                    return Err(ProviderAdminError::InvalidInput(Some(
                        "Source Check only supports CHAT draft models".to_string(),
                    )));
                }
                let upstream_model_name = draft.upstream_model_name.trim().to_string();
                if upstream_model_name.is_empty() {
                    return Err(ProviderAdminError::InvalidInput(Some(
                        "draft_model.upstream_model_name must not be empty".to_string(),
                    )));
                }
                (None, upstream_model_name)
            }
            _ => {
                return Err(ProviderAdminError::InvalidInput(Some(
                    "Exactly one of model_id or draft_model must be provided".to_string(),
                )));
            }
        };

        let provider =
            cyder_database::provider::ProviderRepository::get_by_id(&database, provider_id).await?;
        let source =
            cyder_database::provider::UpstreamSourceRepository::get_active_by_id_for_provider(
                &database,
                source_id,
                provider_id,
            )
            .await?;
        let cache_model = if let Some(model) = saved_model {
            let source_config =
                ModelSourceBindingRepository::get_config(&database, model.id).await?;
            match source_config.source_selection_mode.as_str() {
                "INHERIT_ALL" => {}
                "EXPLICIT" => {
                    if !source_config
                        .bindings
                        .iter()
                        .any(|binding| binding.source_id == source_id)
                    {
                        return Err(ProviderAdminError::InvalidInput(Some(format!(
                            "Source {source_id} is not declared by model {}",
                            model.id
                        ))));
                    }
                }
                mode => {
                    return Err(ProviderAdminError::Invariant(Some(format!(
                        "model {} has invalid source selection mode {mode}",
                        model.id
                    ))));
                }
            }
            let aggregate =
                cyder_database::model::ModelVersionedRepository::get(&database, model.id)
                    .await
                    .map_err(|error| ProviderAdminError::Invariant(Some(error.to_string())))?;
            Some(CacheModel::from_versioned(&aggregate))
        } else {
            None
        };

        Ok(ProviderCheckContext {
            provider,
            source,
            cache_model,
            upstream_model_name,
            provider_api_key_id: input.provider_api_key_id,
            provider_api_key: input.provider_api_key,
        })
    }

    pub async fn load_provider_check_cache_model(
        &self,
        model: Model,
    ) -> Result<CacheModel, ProviderAdminError> {
        let aggregate = cyder_database::model::ModelVersionedRepository::get(
            &self.mutation_runner.database(),
            model.id,
        )
        .await
        .map_err(|error| ProviderAdminError::Invariant(Some(error.to_string())))?;
        Ok(CacheModel::from_versioned(&aggregate))
    }
}
