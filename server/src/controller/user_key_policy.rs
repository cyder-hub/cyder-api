//! Admin-only specialized User Key limit setting.

use std::sync::Arc;

use axum::{
    Extension, Json,
    extract::{State, rejection::JsonRejection},
    response::{IntoResponse, Response},
    routing::get,
};
use serde::Deserialize;

use crate::{
    service::app_state::{AppState, StateRouter, create_state_router},
    utils::HttpResult,
};

use super::ManagerApiError;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdatePolicyRequest {
    expected_revision: i64,
    max_keys_per_user: i64,
}

async fn get_policy(State(state): State<Arc<AppState>>) -> Result<Response, ManagerApiError> {
    let policy = state.user_keys().policy().await?;
    Ok(super::web_auth::no_store(
        HttpResult::new(policy).into_response(),
    ))
}

async fn update_policy(
    State(state): State<Arc<AppState>>,
    Extension(actor): Extension<crate::service::operation_audit::VerifiedOperationActor>,
    body: Result<Json<UpdatePolicyRequest>, JsonRejection>,
) -> Result<Response, Response> {
    let Json(request) = body.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!("invalid JSON body: {error}"))).into_response()
    })?;
    let policy = state
        .user_keys()
        .update_policy_audited(
            actor,
            request.expected_revision,
            request.max_keys_per_user,
            chrono::Utc::now().timestamp_millis().max(0),
        )
        .await
        .map_err(|error| ManagerApiError::from(error).into_response())?;
    Ok(super::web_auth::no_store(
        HttpResult::new(policy).into_response(),
    ))
}

pub fn create_user_key_policy_router() -> StateRouter {
    create_state_router().route("/user-key-policy", get(get_policy).put(update_policy))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::ClientIdentityConfig, ingress::client_identity::ClientIdentityResolver,
        service::app_state::create_test_app_state,
    };
    use axum::{
        body::{Body, to_bytes},
        extract::ConnectInfo,
        http::{Method, Request, StatusCode, header},
    };
    use cyder_database::{TestDatabase, startup::StartupDatabaseConnection};
    use serde_json::{Value, json};
    use std::{net::SocketAddr, time::Duration};
    use tower::ServiceExt;

    async fn send(
        state: &Arc<AppState>,
        method: Method,
        access: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value, bool) {
        let mut builder = Request::builder()
            .method(method)
            .uri("/api/admin/user-key-policy")
            .header(header::ORIGIN, "http://127.0.0.1:29528")
            .header("sec-fetch-site", "same-origin")
            .header("x-cyder-auth", "1");
        if let Some(access) = access {
            builder = builder.header(header::AUTHORIZATION, format!("Bearer {access}"));
        }
        let body = match body {
            Some(body) => {
                builder = builder.header(header::CONTENT_TYPE, "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        let mut request = builder.body(body).unwrap();
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 32_001))));
        let router = crate::controller::create_application_router(
            Arc::clone(state),
            Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
        )
        .with_state(Arc::clone(state));
        let response = router.oneshot(request).await.unwrap();
        let status = response.status();
        let no_store = response
            .headers()
            .get(header::CACHE_CONTROL)
            .is_some_and(|value| value == "no-store");
        let bytes = to_bytes(response.into_body(), 128 * 1024).await.unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
            no_store,
        )
    }

    #[tokio::test]
    async fn manager_policy_is_guarded_validated_and_cas_updated() {
        let database = TestDatabase::new_sqlite_default("user-key-policy-controller.sqlite").await;
        drop(
            StartupDatabaseConnection::establish_with_id_generator_and_currency(
                database.database_url(),
                Duration::from_secs(5),
                database.runtime().id_generator().as_ref(),
                cyder_domain::credit::AccountCurrency::Usd,
            )
            .unwrap(),
        );
        let state = create_test_app_state(database.clone()).await;
        let access = state
            .auth()
            .bootstrap_admin("a sufficiently long admin password 123")
            .await
            .unwrap()
            .access_token;
        assert_eq!(
            send(&state, Method::GET, None, None).await.0,
            StatusCode::UNAUTHORIZED
        );
        let (status, initial, no_store) = send(&state, Method::GET, Some(&access), None).await;
        assert_eq!(status, StatusCode::OK, "{initial}");
        assert!(no_store);
        assert_eq!(initial["data"]["max_keys_per_user"], 5);
        assert_eq!(initial["data"]["revision"], 0);
        assert_eq!(
            send(
                &state,
                Method::PUT,
                Some(&access),
                Some(json!({
                    "expected_revision":0,"max_keys_per_user":3,"default_action":"ALLOW"
                }))
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            send(
                &state,
                Method::PUT,
                Some(&access),
                Some(json!({
                    "expected_revision":0,"max_keys_per_user":0
                }))
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
        let before = cyder_database::system_setting::SystemSettingRepository::get(
            &database.runtime(),
            cyder_domain::system_setting::SystemSettingKey::UserMaxKeysPerUser,
        )
        .await
        .unwrap();
        let (status, unchanged, _) = send(
            &state,
            Method::PUT,
            Some(&access),
            Some(json!({"expected_revision":0,"max_keys_per_user":5})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{unchanged}");
        assert_eq!(unchanged["data"], initial["data"]);
        assert_eq!(
            cyder_database::system_setting::SystemSettingRepository::get(
                &database.runtime(),
                cyder_domain::system_setting::SystemSettingKey::UserMaxKeysPerUser,
            )
            .await
            .unwrap(),
            before
        );
        let (status, updated, no_store) = send(
            &state,
            Method::PUT,
            Some(&access),
            Some(json!({
                "expected_revision":0,"max_keys_per_user":3
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{updated}");
        assert!(no_store);
        assert_eq!(updated["data"]["max_keys_per_user"], 3);
        assert_eq!(updated["data"]["revision"], 1);
        assert_eq!(
            send(
                &state,
                Method::PUT,
                Some(&access),
                Some(json!({
                    "expected_revision":0,"max_keys_per_user":4
                }))
            )
            .await
            .0,
            StatusCode::CONFLICT
        );
        assert_eq!(
            send(&state, Method::GET, Some(&access), None).await.1["data"]["max_keys_per_user"],
            3
        );
        database
            .execute_batch(format!(
                "UPDATE system_setting SET revision={} WHERE setting_key='user.max_keys_per_user'",
                i64::MAX
            ))
            .await
            .unwrap();
        let (status, unchanged, _) = send(
            &state,
            Method::PUT,
            Some(&access),
            Some(json!({"expected_revision":i64::MAX,"max_keys_per_user":3})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{unchanged}");
        assert_eq!(unchanged["data"]["revision"], i64::MAX);
        assert_eq!(
            send(
                &state,
                Method::PUT,
                Some(&access),
                Some(json!({"expected_revision":i64::MAX,"max_keys_per_user":4}))
            )
            .await
            .0,
            StatusCode::CONFLICT
        );
        database.runtime().close_and_drain().await;
    }
}
