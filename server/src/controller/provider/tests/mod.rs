use std::collections::BTreeSet;
use std::{net::SocketAddr, sync::Arc, time::Duration};

use axum::{
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header::CONTENT_TYPE},
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::oneshot,
    time::{sleep, timeout},
};
use tower::util::ServiceExt;

use super::*;
use crate::controller::ManagerApiError;
use crate::ingress::client_identity::{ClientIdentity, ClientIdentitySource};
use crate::service::app_state::{AppState, create_test_app_state};
use crate::service::provider_credential::ProviderCredential;
use crate::service::secret_encryption::SecretDomain;
use crate::service::vertex::{cache_vertex_token_for_test, vertex_token_is_cached_for_test};
use crate::utils::HttpResult;
use crate::utils::auth::decode_access_token;
use cyder_database::TestDatabase;
use cyder_database::provider::ProviderApiKeyRepository;
use cyder_database::request_patch::RequestPatchVariantRepository;
use cyder_database::request_record::{RequestRecordListQuery, RequestRecordRepository};
use cyder_domain::enums::{
    ModelKind, ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement,
    UpstreamProfileType,
};
use cyder_domain::model::{Model, ModelSourceBindingInput, ModelSourceConfig};
use cyder_domain::provider::{
    Provider, ProviderAggregate, ProviderCredentialSummary, ProviderSummaryItem, UpstreamSource,
};
use cyder_domain::request_patch::{
    RequestPatchRuleInput, RequestPatchSource, RequestPatchVariantInput, RequestPatchVariantOrigin,
    RuntimeResolvedRequestPatch,
};

fn request_patch(
    id: i64,
    placement: RequestPatchPlacement,
    target: &str,
    operation: RequestPatchOperation,
    value: Option<serde_json::Value>,
) -> RuntimeResolvedRequestPatch {
    RuntimeResolvedRequestPatch {
        placement,
        target: target.to_string(),
        operation,
        value_json: value.map(|item| serde_json::to_string(&item).unwrap()),
        source: RequestPatchSource::Variant {
            variant_id: id,
            version_id: id,
            origin: RequestPatchVariantOrigin::SourceBase,
        },
        source_rule_ordinal: Some(1),
        source_origin: Some(RequestPatchVariantOrigin::SourceBase),
        overridden_rules: Vec::new(),
        overridden_sources: Vec::new(),
        description: None,
    }
}

fn credential(secret: &str) -> ProviderCredential {
    ProviderCredential::for_test(0, secret)
}

async fn send(app_state: &Arc<AppState>, request: Request<Body>) -> axum::response::Response {
    create_provider_router()
        .with_state(Arc::clone(app_state))
        .oneshot(request)
        .await
        .expect("provider router should respond")
}

fn empty_request(method: Method, uri: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .body(Body::empty())
        .expect("request should build")
}

fn json_request(method: Method, uri: &str, payload: Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&payload).expect("payload should serialize"),
        ))
        .expect("request should build")
}

async fn response_json(response: axum::response::Response) -> Value {
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should read");
    serde_json::from_slice(&body).expect("response should be json")
}

fn sample_bootstrap_result() -> super::BootstrapProviderResult {
    super::BootstrapProviderResult {
        provider: sample_provider(UpstreamProfileType::Openai, "https://api.example.com/v1"),
        created_key: ProviderCredentialSummary {
            id: 2,
            provider_id: 1,
            description: Some("bootstrap key".to_string()),
            key_prefix: "sk-t".to_string(),
            key_last4: "test".to_string(),
            is_enabled: true,
            created_at: 0,
            updated_at: 0,
        },
        created_model: Model {
            id: 3,
            provider_id: 1,
            current_version_id: 1,
            revision: 0,
            model_name: "gpt-4o-mini".to_string(),
            real_model_name: None,
            model_kind: cyder_domain::enums::ModelKind::Chat,
            source_selection_mode: "INHERIT_ALL".to_string(),
            billing_mode: cyder_domain::enums::BillingMode::Metered,
            deleted_at: None,
            is_enabled: true,
            is_direct_access_enabled: true,
            created_at: 0,
            updated_at: 0,
        },
    }
}

fn sample_provider(profile_type: UpstreamProfileType, endpoint: &str) -> ProviderAggregate {
    ProviderAggregate {
        provider: Provider {
            id: 1,
            provider_key: "provider".to_string(),
            name: "provider".to_string(),
            balance_query_config: None,
            is_enabled: true,
            deleted_at: None,
            created_at: 0,
            updated_at: 0,
            provider_api_key_mode: ProviderApiKeyMode::Queue,
            revision: 0,
        },
        upstream_sources: vec![UpstreamSource {
            id: 2,
            provider_id: 1,
            profile_type: profile_type.clone(),
            base_url: endpoint.to_string(),
            use_proxy: false,
            is_enabled: true,
            is_default: true,
            deleted_at: None,
            created_at: 0,
            updated_at: 0,
            ..UpstreamSource::test_defaults(profile_type)
        }],
    }
}

mod checks;
mod mutations;
mod queries;
mod sources;
