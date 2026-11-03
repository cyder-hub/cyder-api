use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};

use axum::http::HeaderMap;
use cyder_database::{catalog_v2::CatalogV2Repository, error::PersistenceError};
use cyder_domain::channel::ChannelType;
use serde::{Deserialize, Serialize};
use tokio::time::{Instant, timeout_at};

use super::adapter::*;
use crate::{
    config::NonStreamResponseConfig,
    service::{
        admin::provider::ProviderAdminError,
        app_state::AppState,
        auxiliary_http::{
            AuxiliaryHttpError, parse_auxiliary_json, read_auxiliary_response_body,
            send_auxiliary_request_with_deadline,
        },
        provider_credential::ProviderCredential,
        upstream_response::{UpstreamResponseReadError, apply_upstream_accept_encoding},
    },
};

pub(crate) const DISCOVERY_REQUEST_BYTES: usize = 4 * 1024;
pub(crate) const DIRECTORY_PAGE_BYTES: usize = 4 * 1024 * 1024;
pub(crate) const DIRECTORY_TOTAL_BYTES: usize = 16 * 1024 * 1024;
pub(crate) const DIRECTORY_PROJECTION_BYTES: usize = 16 * 1024 * 1024;
pub(crate) const DIRECTORY_CONCURRENCY: usize = 2;

#[derive(Default)]
pub(crate) struct DirectoryAdmission {
    active: Mutex<BTreeSet<i64>>,
}

pub(crate) struct DirectoryPermit {
    owner: Arc<DirectoryAdmission>,
    provider_id: i64,
}

impl DirectoryAdmission {
    pub(crate) fn try_acquire(
        self: &Arc<Self>,
        provider_id: i64,
    ) -> Result<DirectoryPermit, DiscoveryError> {
        let mut active = self
            .active
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if active.len() >= DIRECTORY_CONCURRENCY || active.contains(&provider_id) {
            return Err(DiscoveryError::Busy);
        }
        active.insert(provider_id);
        Ok(DirectoryPermit {
            owner: Arc::clone(self),
            provider_id,
        })
    }
}

impl Drop for DirectoryPermit {
    fn drop(&mut self) {
        self.owner
            .active
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&self.provider_id);
    }
}

#[derive(Debug)]
pub(crate) enum DiscoveryError {
    InvalidCredential,
    NotFound,
    Busy,
    Unavailable,
}

fn context_error(error: ProviderAdminError) -> DiscoveryError {
    match error {
        ProviderAdminError::Persistence(PersistenceError::NotFound(_)) => DiscoveryError::NotFound,
        ProviderAdminError::NotFound(_) => DiscoveryError::NotFound,
        ProviderAdminError::InvalidInput(_) => DiscoveryError::InvalidCredential,
        ProviderAdminError::CredentialUnavailable => DiscoveryError::InvalidCredential,
        _ => DiscoveryError::Unavailable,
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModelDiscoveryRequest {
    pub credential_id: Option<i64>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct ModelDiscoveryEntry {
    pub id: String,
    pub issue: Option<DirectoryEntryIssue>,
    pub existing_model_id: Option<i64>,
    pub existing_model_revision: Option<i64>,
    pub public_name_conflict: bool,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct ModelDiscoveryResponse {
    pub provider_id: i64,
    pub provider_revision: i64,
    pub credential_id: Option<i64>,
    pub channel_type: ChannelType,
    pub public_catalog: bool,
    pub completeness: DirectoryCompleteness,
    pub reason: Option<DirectoryFailure>,
    pub upstream_status: Option<u16>,
    pub pages_read: usize,
    pub duplicates: usize,
    pub missing_ids: usize,
    pub models: Vec<ModelDiscoveryEntry>,
}

fn http_failure(error: AuxiliaryHttpError, limits: &NonStreamResponseConfig) -> DirectoryFailure {
    match error {
        AuxiliaryHttpError::Timeout => DirectoryFailure::Timeout,
        AuxiliaryHttpError::Send { .. } => DirectoryFailure::Transport,
        AuxiliaryHttpError::Parse => DirectoryFailure::InvalidJson,
        AuxiliaryHttpError::Body(error) if error.is_timeout() => DirectoryFailure::Timeout,
        AuxiliaryHttpError::Body(UpstreamResponseReadError::RawBodyLimitExceeded { .. }) => {
            if limits.raw_body_limit_bytes < DIRECTORY_PAGE_BYTES {
                DirectoryFailure::TotalRawBodyLimit
            } else {
                DirectoryFailure::RawBodyLimit
            }
        }
        AuxiliaryHttpError::Body(UpstreamResponseReadError::DecodedBodyLimitExceeded {
            ..
        }) => {
            if limits.decoded_body_limit_bytes < DIRECTORY_PAGE_BYTES {
                DirectoryFailure::TotalDecodedBodyLimit
            } else {
                DirectoryFailure::DecodedBodyLimit
            }
        }
        AuxiliaryHttpError::Body(_) => DirectoryFailure::InvalidBody,
    }
}

/// One deadline across every page, with the shared explicit identity/gzip
/// decoder. No retries, redirect handling, generation or writer ownership.
pub(crate) async fn read_directory(
    client: &reqwest::Client,
    target: DirectoryTarget,
    credential: Option<&ProviderCredential>,
    deadline: Instant,
) -> (DirectoryAccumulator, Option<DirectoryFailure>, Option<u16>) {
    let mut accumulator = DirectoryAccumulator::default();
    let mut cursor = None;
    let mut raw = 0usize;
    let mut decoded = 0usize;
    loop {
        if Instant::now() >= deadline {
            return (accumulator, Some(DirectoryFailure::Timeout), None);
        }
        if raw >= DIRECTORY_TOTAL_BYTES {
            return (accumulator, Some(DirectoryFailure::TotalRawBodyLimit), None);
        }
        if decoded >= DIRECTORY_TOTAL_BYTES {
            return (
                accumulator,
                Some(DirectoryFailure::TotalDecodedBodyLimit),
                None,
            );
        }
        let url = match target.url(cursor.as_ref()) {
            Ok(url) => url,
            Err(error) => return (accumulator, Some(error), None),
        };
        let mut headers = HeaderMap::new();
        if let Err(error) = target.authenticate(&mut headers, credential) {
            return (accumulator, Some(error), None);
        }
        apply_upstream_accept_encoding(&mut headers, false);
        let response =
            match send_auxiliary_request_with_deadline(client.get(url).headers(headers), deadline)
                .await
            {
                Ok(response) => response,
                Err(error) => {
                    return (
                        accumulator,
                        Some(http_failure(
                            error,
                            &NonStreamResponseConfig {
                                raw_body_limit_bytes: DIRECTORY_PAGE_BYTES,
                                decoded_body_limit_bytes: DIRECTORY_PAGE_BYTES,
                            },
                        )),
                        None,
                    );
                }
            };
        let (response, _) = response.into_parts();
        if !response.status().is_success() {
            // Drop the response without reading or reflecting its error body.
            let status = response.status().as_u16();
            return (
                accumulator,
                Some(DirectoryFailure::UpstreamHttp),
                Some(status),
            );
        }
        let limits = NonStreamResponseConfig {
            raw_body_limit_bytes: DIRECTORY_PAGE_BYTES.min(DIRECTORY_TOTAL_BYTES - raw),
            decoded_body_limit_bytes: DIRECTORY_PAGE_BYTES.min(DIRECTORY_TOTAL_BYTES - decoded),
        };
        let body = match read_auxiliary_response_body(
            crate::service::auxiliary_http::AuxiliaryResponse::from_parts(response, deadline),
            &limits,
        )
        .await
        {
            Ok(body) => body,
            Err(error) => return (accumulator, Some(http_failure(error, &limits)), None),
        };
        raw += body.raw_bytes;
        decoded += body.decoded_bytes;
        let value = match parse_auxiliary_json::<serde_json::Value>(body.bytes, deadline).await {
            Ok(value) => value,
            Err(error) => return (accumulator, Some(http_failure(error, &limits)), None),
        };
        let parser = target.clone();
        let page = match timeout_at(
            deadline,
            tokio::task::spawn_blocking(move || parser.parse(&value)),
        )
        .await
        {
            Ok(Ok(Ok(page))) => page,
            Ok(Ok(Err(error))) => return (accumulator, Some(error), None),
            Ok(Err(_)) => return (accumulator, Some(DirectoryFailure::InvalidStructure), None),
            Err(_) => return (accumulator, Some(DirectoryFailure::Timeout), None),
        };
        cursor = match accumulator.accept(page) {
            Ok(cursor) => cursor,
            Err(error) => return (accumulator, Some(error), None),
        };
        if Instant::now() >= deadline {
            return (accumulator, Some(DirectoryFailure::Timeout), None);
        }
        if cursor.is_none() {
            return (accumulator, None, None);
        }
    }
}

pub(crate) async fn discover(
    state: &Arc<AppState>,
    provider_id: i64,
    request: ModelDiscoveryRequest,
) -> Result<ModelDiscoveryResponse, DiscoveryError> {
    if request.credential_id.is_some_and(|id| id <= 0) {
        return Err(DiscoveryError::InvalidCredential);
    }
    let _permit = state
        .infra()
        .model_discovery_admission()
        .try_acquire(provider_id)?;
    let deadline = Instant::now() + state.infra().auxiliary_total_timeout();
    let provider = timeout_at(deadline, state.admin().provider.get_provider(provider_id))
        .await
        .map_err(|_| DiscoveryError::Unavailable)?
        .map_err(context_error)?;
    let public_catalog = provider
        .channel_type
        .definition()
        .model_discovery
        .public_catalog;
    let summary = if let Some(credential_id) = request.credential_id {
        let summary = timeout_at(
            deadline,
            state
                .admin()
                .provider
                .get_provider_credential(provider_id, credential_id),
        )
        .await
        .map_err(|_| DiscoveryError::Unavailable)?
        .map_err(context_error)?;
        if !summary.is_enabled
            || summary.credential_form != provider.channel_type.definition().credential_form
        {
            return Err(DiscoveryError::InvalidCredential);
        }
        Some(summary)
    } else if public_catalog {
        None
    } else {
        return Err(DiscoveryError::InvalidCredential);
    };
    let mut result = ModelDiscoveryResponse {
        provider_id,
        provider_revision: provider.revision,
        credential_id: summary.as_ref().map(|summary| summary.id),
        channel_type: provider.channel_type,
        public_catalog,
        completeness: DirectoryCompleteness::Incomplete,
        reason: None,
        upstream_status: None,
        pages_read: 0,
        duplicates: 0,
        missing_ids: 0,
        models: Vec::new(),
    };
    let target = match DirectoryTarget::resolve(&provider.channel_config) {
        Ok(target) => target,
        Err(error) => {
            result.reason = Some(error);
            return Ok(result);
        }
    };
    let client = state
        .infra()
        .auxiliary_client(target.use_proxy())
        .await
        .map_err(|_| DiscoveryError::Unavailable)?;
    let initial_names = timeout_at(
        deadline,
        CatalogV2Repository::current_model_directory_names(state.database(), provider_id),
    )
    .await
    .map_err(|_| DiscoveryError::Unavailable)?
    .map_err(|_| DiscoveryError::Unavailable)?;
    // A public catalog needs only the saved Provider context and never decrypts a Key.
    let credential = if target.public_catalog() {
        None
    } else {
        let summary = summary.as_ref().ok_or(DiscoveryError::InvalidCredential)?;
        let secret = timeout_at(
            deadline,
            state
                .admin()
                .provider
                .decrypt_provider_api_key(provider_id, summary.id),
        )
        .await
        .map_err(|_| DiscoveryError::Unavailable)?
        .map_err(context_error)?;
        Some(ProviderCredential::from_saved_api_key(summary.id, secret))
    };
    let (accumulator, failure, upstream_status) =
        read_directory(&client, target, credential.as_ref(), deadline).await;
    result.completeness = if failure.is_some() {
        DirectoryCompleteness::Incomplete
    } else {
        accumulator.completeness()
    };
    result.reason = failure;
    result.upstream_status = upstream_status;
    result.pages_read = accumulator.pages;
    result.duplicates = accumulator.duplicates;
    result.missing_ids = accumulator.missing_ids;
    // Matching is advisory and reads only current, live models of this Provider.
    // Disabled models are included; import will re-read under its write fence.
    let current = if Instant::now() < deadline {
        match timeout_at(
            deadline,
            CatalogV2Repository::current_model_directory_names(state.database(), provider_id),
        )
        .await
        {
            Ok(Ok(current)) => current,
            _ => {
                result.completeness = DirectoryCompleteness::Incomplete;
                result.reason = Some(if Instant::now() >= deadline {
                    DirectoryFailure::Timeout
                } else {
                    DirectoryFailure::ContextChanged
                });
                initial_names
            }
        }
    } else {
        initial_names
    };
    let mut upstream = BTreeMap::new();
    let mut names = BTreeSet::new();
    for model in current {
        names.insert(model.public_name);
        upstream
            .entry(model.upstream_model_name)
            .or_insert((model.id, model.revision));
    }
    let mut projected_bytes = 1024usize; // fixed response + HttpResult envelope
    for entry in accumulator.entries() {
        let Some(id) = &entry.id else {
            continue;
        };
        let existing = upstream.get(id).copied();
        let model = ModelDiscoveryEntry {
            id: id.clone(),
            issue: entry.issue,
            existing_model_id: existing.map(|value| value.0),
            existing_model_revision: existing.map(|value| value.1),
            public_name_conflict: existing.is_none() && names.contains(id),
        };
        projected_bytes += serde_json::to_vec(&model)
            .map_err(|_| DiscoveryError::Unavailable)?
            .len()
            + 1;
        if projected_bytes > DIRECTORY_PROJECTION_BYTES {
            result.completeness = DirectoryCompleteness::Incomplete;
            result.reason = Some(DirectoryFailure::ProjectionLimit);
            break;
        }
        result.models.push(model);
    }
    if Instant::now() < deadline {
        match timeout_at(deadline, state.admin().provider.get_provider(provider_id)).await {
            Ok(Ok(current_provider)) if current_provider.revision == provider.revision => {}
            _ => {
                result.completeness = DirectoryCompleteness::Incomplete;
                result.reason = Some(if Instant::now() >= deadline {
                    DirectoryFailure::Timeout
                } else {
                    DirectoryFailure::ContextChanged
                });
            }
        }
    }
    if Instant::now() >= deadline {
        result.completeness = DirectoryCompleteness::Incomplete;
        result.reason = Some(DirectoryFailure::Timeout);
    }
    Ok(result)
}

#[cfg(test)]
pub(crate) mod tests;
