use std::{collections::BTreeMap, sync::Arc};

use cyder_database::provider::{
    AllowanceCredentialTarget, AllowanceQueryRepository, AllowanceQueryScope, AllowanceQueryTarget,
    AvailableProviderBalanceCredential, ProviderBalanceQueryRepository,
};
use cyder_domain::{channel::ChannelApiAuth, provider::balance::*};
use futures::future::join_all;
use reqwest::{
    Url,
    header::{ACCEPT, HeaderMap, HeaderValue},
};
use tokio::time::{Instant, timeout_at};

use super::{
    ProviderBalanceService, ProviderBalanceServiceError,
    query::{self, balance_body_limits, duration_millis, unix_millis, wait_for_lifecycle_stop},
};
use crate::service::{
    app_state::AppState,
    provider_credential::{
        apply_channel_api_auth_header, resolve_stored_provider_credential_for_channel_auth,
    },
    upstream_response::{apply_upstream_accept_encoding, read_complete_response_body},
};

impl ProviderBalanceService {
    pub(crate) async fn query_allowances(
        &self,
        state: &Arc<AppState>,
        scope: AllowanceQueryScope,
    ) -> Result<AllowanceBatchResult, ProviderBalanceServiceError> {
        self.ensure_available(state)?;
        let started_at = unix_millis();
        let mut lifecycle = state.subscribe_lifecycle();
        let targets = tokio::select! {
            biased;
            _ = wait_for_lifecycle_stop(&mut lifecycle) => return Err(ProviderBalanceServiceError::ShuttingDown),
            targets = AllowanceQueryRepository::list_targets(state.database(), scope) => targets.map_err(|_| ProviderBalanceServiceError::PreparationFailed)?,
        };
        if matches!(scope, AllowanceQueryScope::Provider(_)) && targets.is_empty() {
            return Err(ProviderBalanceServiceError::ProviderNotFound);
        }
        self.ensure_available(state)?;
        let items = join_all(
            targets
                .into_iter()
                .map(|target| self.query_allowance_provider(state, target)),
        )
        .await;
        Ok(AllowanceBatchResult {
            started_at,
            completed_at: unix_millis().max(started_at),
            items,
        })
    }

    async fn query_allowance_provider(
        &self,
        state: &Arc<AppState>,
        target: AllowanceQueryTarget,
    ) -> AllowanceItemResult {
        let strategy = AllowanceStrategy::for_channel(target.channel_config.channel_type());
        let unavailable = if !target.is_enabled {
            Some(AllowanceErrorCode::ProviderDisabled)
        } else if strategy.is_none() {
            Some(AllowanceErrorCode::UnsupportedChannel)
        } else if target.credentials.is_empty() {
            Some(AllowanceErrorCode::NoEnabledCredentials)
        } else {
            None
        };
        if let Some(code) = unavailable {
            return unavailable_item(&target, code);
        }
        let strategy = strategy.expect("checked supported strategy");
        let mut aliases =
            BTreeMap::<(Option<String>, Option<i64>), Vec<AllowanceCredentialTarget>>::new();
        for credential in &target.credentials {
            let fingerprint = credential
                .secret_hmac
                .clone()
                .filter(|value| !value.is_empty());
            let isolated = fingerprint.is_none().then_some(credential.credential_id);
            aliases
                .entry((fingerprint, isolated))
                .or_default()
                .push(credential.clone());
        }
        let mut groups: Vec<_> = aliases.into_values().collect();
        groups.sort_by_key(|aliases| aliases[0].credential_id);
        let mut inputs: Vec<AllowanceKeyInput> = join_all(
            groups
                .into_iter()
                .map(|aliases| self.query_allowance_group(state, &target, strategy, aliases)),
        )
        .await
        .into_iter()
        .flatten()
        .collect();
        inputs.sort_by_key(|key| key.credential_id);
        // Final current-version read prevents an in-flight result publishing an old configuration.
        let mut lifecycle = state.subscribe_lifecycle();
        let current = tokio::select! {
            biased;
            _ = wait_for_lifecycle_stop(&mut lifecycle) => return unavailable_item(&target, AllowanceErrorCode::Cancelled),
            current = AllowanceQueryRepository::list_targets(state.database(), AllowanceQueryScope::Provider(target.provider_id)) => current,
        };
        let current = match current {
            Ok(mut current)
                if current.first().is_some_and(|current| {
                    current.provider_revision == target.provider_revision
                        && current.provider_version_id == target.provider_version_id
                        && current.is_enabled
                }) =>
            {
                current.remove(0)
            }
            Ok(_) => return unavailable_item(&target, AllowanceErrorCode::ContextChanged),
            Err(_) => return unavailable_item(&target, AllowanceErrorCode::InternalError),
        };
        let expected: BTreeMap<_, _> = target
            .credentials
            .iter()
            .map(|key| (key.credential_id, key))
            .collect();
        let current: BTreeMap<_, _> = current
            .credentials
            .iter()
            .map(|key| (key.credential_id, key))
            .collect();
        for input in &mut inputs {
            let previous = expected[&input.credential_id];
            let error = match current.get(&input.credential_id) {
                None => Some(AllowanceErrorCode::CredentialUnavailable),
                Some(key)
                    if key.revision != previous.revision
                        || key.secret_hmac != previous.secret_hmac =>
                {
                    Some(AllowanceErrorCode::ContextChanged)
                }
                Some(_) => None,
            };
            if let Some(code) = error {
                input.observations.clear();
                input.error = Some(AllowanceError::new(code));
            }
        }
        summarize_allowances(target.provider_id, target.provider_revision, inputs)
            .unwrap_or_else(|error| unavailable_item(&target, error.code))
    }

    async fn query_allowance_group(
        &self,
        state: &Arc<AppState>,
        target: &AllowanceQueryTarget,
        strategy: AllowanceStrategy,
        aliases: Vec<AllowanceCredentialTarget>,
    ) -> Vec<AllowanceKeyInput> {
        let mut lifecycle = state.subscribe_lifecycle();
        let permit = tokio::select! {
            biased;
            _ = wait_for_lifecycle_stop(&mut lifecycle) => return failed_inputs(target, aliases, AllowanceErrorCode::Cancelled),
            permit = self.semaphore.acquire() => match permit { Ok(permit) => permit, Err(_) => return failed_inputs(target, aliases, AllowanceErrorCode::InternalError) },
        };
        let attempted_at = unix_millis();
        let start = Instant::now();
        let deadline = start + self.key_timeout;
        let credential = &aliases[0];
        let mut observations = Vec::new();
        // The permit and deadline belong to the complete same-Key flow, not each HTTP step.
        let mut lifecycle = state.subscribe_lifecycle();
        let result = tokio::select! {
            biased;
            _ = wait_for_lifecycle_stop(&mut lifecycle) => Err(AllowanceError::new(AllowanceErrorCode::Cancelled)),
            result = timeout_at(deadline, self.execute_allowance(state, target, credential, strategy, deadline, &mut observations)) => result.unwrap_or_else(|_| Err(AllowanceError::new(AllowanceErrorCode::Timeout))),
        };
        drop(permit);
        let error = result.err();
        let completed_at = unix_millis().max(attempted_at);
        let duration_ms = duration_millis(start.elapsed());
        aliases
            .into_iter()
            .map(|alias| AllowanceKeyInput {
                provider_id: target.provider_id,
                credential_id: alias.credential_id,
                description: alias.description,
                key_mask: alias.key_mask,
                attempted_at,
                completed_at,
                duration_ms,
                observations: observations.clone(),
                error: error.clone(),
            })
            .collect()
    }

    async fn execute_allowance(
        &self,
        state: &Arc<AppState>,
        target: &AllowanceQueryTarget,
        credential: &AllowanceCredentialTarget,
        strategy: AllowanceStrategy,
        deadline: Instant,
        observations: &mut Vec<AllowanceObservation>,
    ) -> Result<(), AllowanceError> {
        let origin = match strategy {
            AllowanceStrategy::Deepseek => "https://api.deepseek.com".into(),
            AllowanceStrategy::Openrouter => "https://openrouter.ai".into(),
            AllowanceStrategy::Clinepass => "https://api.cline.bot".into(),
            AllowanceStrategy::OpencodeGo => "https://opencode.ai".into(),
            AllowanceStrategy::CommandCode => "https://api.commandcode.ai".into(),
            AllowanceStrategy::OllamaCloud => "https://ollama.com".into(),
            AllowanceStrategy::NewApi => target
                .channel_config
                .resolved_api_root()
                .map_err(|_| AllowanceError::new(AllowanceErrorCode::InvalidResponse))?
                .to_string(),
        };
        let mut append = |metrics: Vec<AllowanceMetric>, owner: Option<&str>| {
            observations.extend(metrics.into_iter().map(|metric| {
                let pool = metric.metric_id.clone();
                AllowanceObservation {
                    metric,
                    identity: AllowanceIdentity {
                        origin: origin.clone(),
                        owner_id: owner.map(str::to_owned),
                        pool,
                        secret_hmac: credential.secret_hmac.clone(),
                    },
                }
            }));
        };
        if strategy == AllowanceStrategy::Openrouter {
            let budget = self
                .fetch_allowance(
                    state,
                    target,
                    credential,
                    fixed_url("https://openrouter.ai/api/v1/key"),
                    deadline,
                )
                .await
                .and_then(|body| parse_openrouter_allowance(&body.1));
            append(
                budget.unwrap_or_else(|error| {
                    vec![failed_allowance_metric(
                        "openrouter.key_budget.USD",
                        AllowanceScope::Key,
                        AllowanceKind::Money,
                        error,
                    )]
                }),
                None,
            );
            let balance = self
                .fetch_allowance(
                    state,
                    target,
                    credential,
                    fixed_url("https://openrouter.ai/api/v1/credits"),
                    deadline,
                )
                .await
                .and_then(|body| parse_openrouter_credits(&body.1));
            append(
                vec![balance.unwrap_or_else(|error| {
                    failed_allowance_metric(
                        "openrouter.account_balance.USD",
                        AllowanceScope::Account,
                        AllowanceKind::Money,
                        error,
                    )
                })],
                None,
            );
            Ok(())
        } else if strategy == AllowanceStrategy::Clinepass {
            let profile = self
                .fetch_allowance(
                    state,
                    target,
                    credential,
                    fixed_url("https://api.cline.bot/api/v1/users/me"),
                    deadline,
                )
                .await
                .and_then(|body| parse_cline_profile(&body.1));
            let wallet = match &profile {
                Ok(owner) => {
                    let mut url = fixed_url("https://api.cline.bot/api/v1/users");
                    url.path_segments_mut()
                        .expect("fixed hierarchical URL")
                        .push(owner)
                        .push("balance");
                    self.fetch_allowance(state, target, credential, url, deadline)
                        .await
                        .and_then(|body| parse_cline_wallet(&body.1, owner))
                }
                Err(error) => Err(error.clone()),
            };
            let owner = wallet.as_ref().ok().and(profile.as_deref().ok());
            append(
                vec![wallet.unwrap_or_else(|error| {
                    failed_allowance_metric(
                        "cline.credits",
                        AllowanceScope::Account,
                        AllowanceKind::Points,
                        error,
                    )
                })],
                owner,
            );
            let pass = self
                .fetch_allowance(
                    state,
                    target,
                    credential,
                    fixed_url("https://api.cline.bot/api/v1/users/me/plan/usage-limits"),
                    deadline,
                )
                .await
                .and_then(|body| parse_cline_pass(&body.1));
            append(
                pass.unwrap_or_else(|error| {
                    vec![failed_allowance_metric(
                        "cline.pass",
                        AllowanceScope::Subscription,
                        AllowanceKind::Window,
                        error,
                    )]
                }),
                owner,
            );
            Ok(())
        } else {
            let url = match strategy {
                AllowanceStrategy::Deepseek => fixed_url("https://api.deepseek.com/user/balance"),
                AllowanceStrategy::OpencodeGo => fixed_url("https://opencode.ai/zen/go/v1/usage"),
                AllowanceStrategy::CommandCode => {
                    fixed_url("https://api.commandcode.ai/alpha/billing/credits")
                }
                AllowanceStrategy::OllamaCloud => fixed_url(query::OLLAMA_CLOUD_BALANCE_URL),
                AllowanceStrategy::NewApi => {
                    let mut url = target
                        .channel_config
                        .resolved_api_root()
                        .map_err(|_| AllowanceError::new(AllowanceErrorCode::InvalidResponse))?;
                    url.path_segments_mut()
                        .map_err(|_| AllowanceError::new(AllowanceErrorCode::InvalidResponse))?
                        .pop_if_empty()
                        .extend(["api", "usage", "token", ""]);
                    url
                }
                AllowanceStrategy::Clinepass | AllowanceStrategy::Openrouter => {
                    unreachable!("handled multi-step flow")
                }
            };
            let (status, body) = self
                .fetch_allowance(state, target, credential, url, deadline)
                .await?;
            let metrics = match strategy {
                AllowanceStrategy::Deepseek => parse_deepseek_allowance(&body),
                AllowanceStrategy::NewApi => parse_new_api_allowance(&body),
                AllowanceStrategy::OpencodeGo => parse_opencode_go_allowance(&body, status),
                AllowanceStrategy::CommandCode => parse_command_allowance(&body),
                AllowanceStrategy::OllamaCloud => parse_ollama_cloud_allowance(&body),
                AllowanceStrategy::Clinepass | AllowanceStrategy::Openrouter => {
                    unreachable!("handled multi-step flow")
                }
            }?;
            append(metrics, None);
            Ok(())
        }
    }

    async fn fetch_allowance(
        &self,
        state: &Arc<AppState>,
        target: &AllowanceQueryTarget,
        credential: &AllowanceCredentialTarget,
        url: Url,
        deadline: Instant,
    ) -> Result<(u16, String), AllowanceError> {
        if Instant::now() >= deadline {
            return Err(AllowanceError::new(AllowanceErrorCode::Timeout));
        }
        let current = ProviderBalanceQueryRepository::load_current_credential(
            state.database(),
            target.provider_id,
            credential.credential_id,
        )
        .await
        .map_err(|_| AllowanceError::new(AllowanceErrorCode::InternalError))?
        .ok_or_else(|| AllowanceError::new(AllowanceErrorCode::CredentialUnavailable))?;
        check_current(target, credential, &current)?;
        let client = state
            .infra()
            .auxiliary_client(current.use_proxy)
            .await
            .map_err(|_| AllowanceError::new(AllowanceErrorCode::ProxyNotConfigured))?;
        let auth = resolve_stored_provider_credential_for_channel_auth(
            &current.stored,
            ChannelApiAuth::BearerApiKey,
            client.as_ref(),
            state.secret_encryption(),
            &balance_body_limits(),
            deadline,
        )
        .await
        .map_err(query::map_credential_error)?;
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        apply_upstream_accept_encoding(&mut headers, false);
        apply_channel_api_auth_header(&mut headers, ChannelApiAuth::BearerApiKey, &auth)
            .map_err(query::map_credential_error)?;
        let response = self
            .transport
            .send(client.as_ref(), url, headers)
            .await
            .map_err(query::map_send_error)?;
        let status = response.status();
        if !status.is_success()
            && !(status.as_u16() == 403
                && target.channel_config.channel_type()
                    == cyder_domain::channel::ChannelType::OpencodeGo)
        {
            return Err(AllowanceError::upstream_status(status.as_u16()));
        }
        let body = read_complete_response_body(response, &balance_body_limits())
            .await
            .map_err(query::map_body_error)?;
        String::from_utf8(body.bytes.to_vec())
            .map(|body| (status.as_u16(), body))
            .map_err(|_| AllowanceError::new(AllowanceErrorCode::InvalidJson))
    }
}

fn check_current(
    target: &AllowanceQueryTarget,
    expected: &AllowanceCredentialTarget,
    current: &AvailableProviderBalanceCredential,
) -> Result<(), AllowanceError> {
    if current.provider_revision != target.provider_revision
        || current.provider_version_id != target.provider_version_id
        || current.stored.revision != expected.revision
        || current.stored.secret_hmac != expected.secret_hmac
    {
        return Err(AllowanceError::new(AllowanceErrorCode::ContextChanged));
    }
    Ok(())
}

fn unavailable_item(
    target: &AllowanceQueryTarget,
    code: AllowanceErrorCode,
) -> AllowanceItemResult {
    let mut item = summarize_allowances(
        target.provider_id,
        target.provider_revision,
        if matches!(
            code,
            AllowanceErrorCode::ProviderDisabled
                | AllowanceErrorCode::NoEnabledCredentials
                | AllowanceErrorCode::UnsupportedChannel
        ) {
            vec![]
        } else {
            failed_inputs(target, target.credentials.clone(), code)
        },
    )
    .expect("same provider identity");
    item.error = Some(AllowanceError::new(code));
    item.status = AllowanceStatus::Failed;
    item
}

fn failed_inputs(
    target: &AllowanceQueryTarget,
    credentials: Vec<AllowanceCredentialTarget>,
    code: AllowanceErrorCode,
) -> Vec<AllowanceKeyInput> {
    credentials
        .into_iter()
        .map(|credential| AllowanceKeyInput {
            provider_id: target.provider_id,
            credential_id: credential.credential_id,
            description: credential.description,
            key_mask: credential.key_mask,
            attempted_at: unix_millis(),
            completed_at: unix_millis(),
            duration_ms: 0,
            observations: vec![],
            error: Some(AllowanceError::new(code)),
        })
        .collect()
}

fn fixed_url(url: &'static str) -> Url {
    Url::parse(url).expect("code-owned allowance endpoint")
}
