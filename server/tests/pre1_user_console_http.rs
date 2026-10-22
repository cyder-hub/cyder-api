#![cfg(unix)]

use std::{fs, net::SocketAddr, os::unix::fs::PermissionsExt, sync::Arc, time::Duration};

use argon2::{
    Algorithm, Argon2, Params, Version,
    password_hash::{PasswordHasher, SaltString},
};
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::connect_info::ConnectInfo,
    http::{Method, Request, StatusCode, header},
};
use cyder_api::{
    config::CONFIG, controller::create_application_router,
    ingress::client_identity::ClientIdentityResolver, service::app_state::AppState,
};
use cyder_database::{
    DatabaseIoConfig,
    runtime::DatabaseRuntime,
    startup::StartupDatabaseConnection,
    user_auth::{CreateAuthenticatedUserInput, UserAuthRepository},
};
use cyder_domain::{
    credit::{AccountCurrency, ManagerAmountMicros},
    id::IdGenerator,
};
use diesel::{Connection, connection::SimpleConnection};
use serde_json::{Value, json};
use tower::ServiceExt;

#[path = "pre1_user_console_http/connection.rs"]
mod connection;
#[path = "pre1_user_console_http/credit.rs"]
mod credit;
#[path = "pre1_user_console_http/diagnostic.rs"]
mod diagnostic;
#[path = "pre1_user_console_http/errors.rs"]
mod errors;
#[path = "user_console_http/model_discovery.rs"]
mod model_discovery;
#[path = "pre1_user_console_http/operations_key.rs"]
mod operations_key;
#[path = "user_console_http/price_simulation.rs"]
mod price_simulation;
#[path = "pre1_user_console_http/security.rs"]
mod security;
#[path = "pre1_user_console_http/statistics.rs"]
mod statistics;

const ADMIN_PASSWORD: &str = "a sufficiently long admin password 123";
const USER_PASSWORD: &str = "a sufficiently long user password 456";
// A full day of five-minute home statistics buckets can exceed 64 KiB.
const RESPONSE_LIMIT_BYTES: usize = 1024 * 1024;

fn request(method: Method, path: &str, access: Option<&str>, body: Option<Value>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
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
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 32_100))));
    request
}

async fn send(router: &Router, request: Request<Body>) -> (StatusCode, Value, bool) {
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let no_store = response
        .headers()
        .get(header::CACHE_CONTROL)
        .is_some_and(|value| value == "no-store");
    let gzip = response
        .headers()
        .get(header::CONTENT_ENCODING)
        .is_some_and(|value| value == "gzip");
    let bytes = to_bytes(response.into_body(), RESPONSE_LIMIT_BYTES)
        .await
        .unwrap();
    let bytes = if gzip {
        use std::io::Read;
        let mut decoded = Vec::new();
        flate2::read::GzDecoder::new(bytes.as_ref())
            .take((RESPONSE_LIMIT_BYTES + 1) as u64)
            .read_to_end(&mut decoded)
            .unwrap();
        assert!(decoded.len() <= RESPONSE_LIMIT_BYTES);
        decoded
    } else {
        bytes.to_vec()
    };
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        no_store,
    )
}

fn verifier(password: &str) -> String {
    let params = Params::new(65_536, 3, 4, Some(32)).unwrap();
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let salt = SaltString::encode_b64(b"selfconsole-salt").unwrap();
    argon2
        .hash_password(password.as_bytes(), &salt)
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn production_management_operation_matrix_and_member_selector() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    let config_dir = data.join("config");
    let db_dir = data.join("db");
    let artifacts = root.path().join("artifacts");
    for path in [&data, &config_dir, &db_dir] {
        fs::create_dir_all(path).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let db_path = db_dir.join("user-console-http.sqlite");
    let config_path = config_dir.join("config.yaml");
    fs::write(&config_path, format!(
        "host: 127.0.0.1\nport: 29528\njwt_secret: R102_HTTP_TEST_JWT_SECRET_0123456789_ABCDEFGHIJKLMNOPQRSTUVWXYZ\ndb_url: '{}'\nrequest_artifact:\n  backend:\n    type: LOCAL\n    root: '{}'\nsecret_encryption:\n  encryption_key: '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef'\n",
        db_path.display(), artifacts.display(),
    )).unwrap();
    fs::set_permissions(&config_path, fs::Permissions::from_mode(0o600)).unwrap();
    unsafe {
        std::env::set_var("CYDER_DATA_DIR", &data);
        std::env::set_var("CYDER_CONFIG_PATH", &config_path);
    }
    let generator = Arc::new(IdGenerator::new(31));
    assert!(
        cyder_api::service::id_generator::install_process_id_generator(Arc::clone(&generator))
            .is_ok(),
        "formal HTTP fixture owns its process ID generator"
    );
    let db_url = db_path.to_string_lossy().into_owned();
    drop(
        StartupDatabaseConnection::establish_with_id_generator(
            &db_url,
            Duration::from_secs(5),
            &generator,
        )
        .unwrap(),
    );
    let mut seed = diesel::SqliteConnection::establish(&db_url).unwrap();
    let channel_config = cyder_domain::channel::ChannelConfig::Openai(
        cyder_domain::channel::KnownApiRootConfig::default(),
    )
    .to_json()
    .unwrap()
    .replace('\'', "''");
    seed.batch_execute(&format!("BEGIN;
        INSERT INTO provider(id,current_version_id,provider_key,name,revision,created_at,updated_at)
        VALUES(1,2,'self-provider','Self Provider',0,1,1);
        INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json)
        VALUES(2,1,TRUE,'QUEUE',1,'OPENAI',{},'{}');
        INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at)
        VALUES(10,1,11,'self-chat',0,1,1);
        INSERT INTO model_version_capability(model_version_id,capability) VALUES(11,'CONVERSATION');
        INSERT INTO model_version(id,model_id,provider_id,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at)
        VALUES(11,10,1,'self-chat','SECRET_UPSTREAM_SELF_CHAT',TRUE,TRUE,1);
        INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at)
        VALUES(30,10,'CONVERSATION',31,0,1,1);
        INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at)
        VALUES(31,30,10,'COST_ONLY',NULL,1);
        COMMIT;", cyder_domain::channel::CHANNEL_CONFIG_STRUCTURE_VERSION, channel_config)).unwrap();
    drop(seed);
    let database = Arc::new(
        DatabaseRuntime::connect(
            &db_url,
            2,
            DatabaseIoConfig::default(),
            Arc::clone(&generator),
        )
        .await
        .unwrap(),
    );
    use cyder_database::fx_rate::v2::FxRateRepositoryV2;
    let control = FxRateRepositoryV2::control(&database).await.unwrap();
    FxRateRepositoryV2::toggle(
        &database,
        control.pair(),
        false,
        chrono::Utc::now().timestamp_millis(),
    )
    .await
    .unwrap();
    let control = FxRateRepositoryV2::control(&database).await.unwrap();
    FxRateRepositoryV2::manual(
        &database,
        control.pair(),
        cyder_domain::fx::v2::FxFactCandidateV2::manual(
            cyder_domain::fx::FxRatio::try_new(7, 1).unwrap(),
            None,
        )
        .unwrap(),
        chrono::Utc::now().timestamp_millis(),
    )
    .await
    .unwrap();
    let state = Arc::new(AppState::new(Arc::clone(&database), generator).await);
    let router = create_application_router(
        Arc::clone(&state),
        Arc::new(ClientIdentityResolver::new(&CONFIG.client_identity)),
    )
    .with_state(Arc::clone(&state));

    let (status, admin, _) = send(
        &router,
        request(
            Method::POST,
            "/api/auth/bootstrap",
            None,
            Some(json!({"password":ADMIN_PASSWORD})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{admin}");
    let admin_access = admin["data"]["access_token"].as_str().unwrap().to_owned();
    let mut accounts = Vec::new();
    for (name, role) in [
        ("manager", cyder_domain::user::UserRole::Manager),
        ("ordinary", cyder_domain::user::UserRole::User),
        ("other_manager", cyder_domain::user::UserRole::Manager),
    ] {
        let now = chrono::Utc::now().timestamp_millis();
        let user = UserAuthRepository::create_user(
            &database,
            CreateAuthenticatedUserInput {
                username: name.into(),
                nickname: name.into(),
                currency: AccountCurrency::Usd,
                opening_balance: ManagerAmountMicros::try_new(100).unwrap(),
                password_verifier: verifier(USER_PASSWORD),
                credential_epoch: uuid::Uuid::new_v4().to_string(),
                now_ms: now,
            },
        )
        .await
        .unwrap();
        if role == cyder_domain::user::UserRole::Manager {
            UserAuthRepository::change_user_role(
                &database,
                cyder_database::user_auth::UserSecurityMutationInput {
                    user_id: user.user_id,
                    expected: cyder_domain::user::ExpectedUserRevisions {
                        revision: 0,
                        credential_revision: 1,
                    },
                    new_epoch: uuid::Uuid::new_v4().to_string(),
                    now_ms: now,
                },
                role,
            )
            .await
            .unwrap();
        }
        let (status, login, _) = send(
            &router,
            request(
                Method::POST,
                "/api/auth/login/password",
                None,
                Some(json!({"username":name,"password":USER_PASSWORD})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{login}");
        assert_eq!(login["data"]["subject"]["role"], role.as_str());
        accounts.push((
            user.user_id,
            login["data"]["access_token"].as_str().unwrap().to_owned(),
        ));
    }
    let (manager_id, manager) = &accounts[0];
    let (user_id, user) = &accounts[1];
    let (_, other_manager) = &accounts[2];
    // Every registered method/template crosses the real production guard.
    // Valid actors reach validation/read handlers; rejected actors have no
    // write or upstream effects. FX is explicitly disabled in this fixture.
    for entry in cyder_api::controller::management_permissions::MANAGEMENT_ROUTES {
        let path = entry
            .path
            .split('/')
            .map(|part| {
                if part.starts_with('{') {
                    if part.contains("scene") {
                        "CONVERSATION"
                    } else if part.contains("artifact_kind") {
                        "upstream-request"
                    } else {
                        "999999999"
                    }
                } else {
                    part
                }
            })
            .collect::<Vec<_>>()
            .join("/");
        let path = format!("/api/admin{path}");
        let method = Method::from_bytes(entry.method.as_bytes()).unwrap();
        for (token, role) in [
            (
                Some(admin_access.as_str()),
                cyder_domain::user::UserRole::Admin,
            ),
            (
                Some(manager.as_str()),
                cyder_domain::user::UserRole::Manager,
            ),
            (Some(user.as_str()), cyder_domain::user::UserRole::User),
            (None, cyder_domain::user::UserRole::User),
        ] {
            let (status, body, no_store) = send(
                &router,
                // Empty arrays can deserialize into structs whose fields all
                // have defaults. A boolean remains invalid for command DTOs,
                // so this probe checks permission without executing a command
                // or requesting a full default statistics response.
                request(method.clone(), &path, token, Some(json!(false))),
            )
            .await;
            assert!(no_store, "{} {path}: {status} {body}", entry.method);
            if token.is_none() {
                assert_eq!(
                    status,
                    StatusCode::UNAUTHORIZED,
                    "{} {path}: {body}",
                    entry.method
                );
            } else if !role.allows(entry.operation) {
                assert_eq!(
                    status,
                    StatusCode::FORBIDDEN,
                    "{role:?} {} {path}: {body}",
                    entry.method
                );
            } else if entry.path.ends_with("/reveal")
                || (entry.path.starts_with("/user/")
                    && entry.path.contains("/keys")
                    && entry.method != "GET")
            {
                assert_eq!(status, StatusCode::FORBIDDEN, "reauth needed: {body}");
                assert_eq!(body["code"], 1411, "{body}");
            } else {
                assert_ne!(
                    status,
                    StatusCode::FORBIDDEN,
                    "classified {role:?} {} {path}: {body}",
                    entry.method
                );
                assert_ne!(status, StatusCode::UNAUTHORIZED, "{body}");
            }
        }
    }
    for path in [
        "/api/admin/provider/list/new-operation",
        "/api/admin/user-groups/users/new-operation",
        "/api/admin/provider/1/unclassified",
        "/api/admin/api_key/list",
    ] {
        let status = send(&router, request(Method::GET, path, Some(manager), None))
            .await
            .0;
        assert!(
            matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
            "{path}: {status}"
        );
    }
    assert_eq!(
        send(
            &router,
            request(Method::PATCH, "/api/admin/provider/1", Some(manager), None)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(
            &router,
            request(
                Method::HEAD,
                "/api/admin/provider/list",
                Some(manager),
                None
            )
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        send(
            &router,
            request(Method::HEAD, "/api/admin/user", Some(manager), None)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (status, group, _) = send(
        &router,
        request(
            Method::POST,
            "/api/admin/user-groups",
            Some(manager),
            Some(json!({"name":"manager group","default_action":"ALLOW","rules":[]})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{group}");
    let group_id = group["data"]["state"]["id"].as_i64().unwrap();
    for id in [*manager_id, *user_id] {
        let (status, current, _) = send(
            &router,
            request(
                Method::GET,
                &format!("/api/admin/user/{id}/groups"),
                Some(manager),
                None,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{current}");
        assert!(current["data"].get("access_revision").is_none());
        let (status, saved, _) = send(
            &router,
            request(
                Method::PATCH,
                &format!("/api/admin/user/{id}/groups"),
                Some(manager),
                Some(json!({"add_group_ids":[group_id],"remove_group_ids":[]})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        assert!(
            saved["data"]["group_ids"]
                .as_array()
                .unwrap()
                .contains(&json!(group_id))
        );
    }
    let (status, options, _) = send(
        &router,
        request(
            Method::GET,
            "/api/admin/user-groups/users?limit=2&offset=0",
            Some(manager),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{options}");
    assert_eq!(options["data"]["total"], 4);
    assert_eq!(options["data"]["items"].as_array().unwrap().len(), 2);
    for row in options["data"]["items"].as_array().unwrap() {
        assert_eq!(
            row.as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<std::collections::BTreeSet<_>>(),
            [
                "user_id",
                "username",
                "nickname",
                "is_enabled",
                "role",
                "group_ids"
            ]
            .into_iter()
            .collect()
        );
    }
    for suffix in ["?limit=101", "?offset=-1", "?user_id=1", "?wallet=true"] {
        assert_eq!(
            send(
                &router,
                request(
                    Method::GET,
                    &format!("/api/admin/user-groups/users{suffix}"),
                    Some(manager),
                    None
                )
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
    }
    // Provider import and both batch endpoints are exercised with valid data,
    // using only a bound mock upstream, plus production price simulations.
    price_simulation::verify(&router, manager, user).await;
    model_discovery::verify(&router, manager, user).await;
    scoped_secret_reveal(
        &router,
        &admin_access,
        manager,
        other_manager,
        user,
        &db_url,
        *manager_id,
    )
    .await;
    patch_commands(&router, manager).await;
    diagnostic::verify(
        &router,
        &state,
        &database,
        &db_url,
        &admin_access,
        manager,
        other_manager,
        user,
        *user_id,
    )
    .await;
    statistics::verify(
        &router,
        &database,
        &db_url,
        &admin_access,
        manager,
        user,
        *user_id,
    )
    .await;
    credit::verify(&router, &database, &admin_access, manager, user, *user_id).await;
    assert_eq!(
        send(
            &router,
            request(
                Method::GET,
                "/api/me/request-records/00000000-0000-0000-0000-999999999999",
                Some(user),
                None
            )
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    operations_key::verify(&router, &db_url, &admin_access, manager, user).await;
    connection::verify(&router, &admin_access, manager, user).await;
    errors::verify(
        &router,
        &database,
        &db_url,
        &admin_access,
        manager,
        user,
        *user_id,
    )
    .await;
    let before = business_snapshot(&db_url);
    let last_audit = latest_audit_id(&db_url);
    for (method, path, body) in [
        (
            Method::POST,
            "/api/admin/user".to_owned(),
            json!({"username":"forbidden_new","nickname":"No","currency_code":"USD","opening_balance_micros":100}),
        ),
        (
            Method::PUT,
            format!("/api/admin/user/{user_id}"),
            json!({"expected_revision":0,"expected_policy_revision":1,"nickname":"changed","is_enabled":false,"rate_limit_rpm":1,"max_concurrent_requests":1}),
        ),
        (
            Method::POST,
            format!("/api/admin/user/{user_id}/wallet/adjustments"),
            json!({"operation_id":uuid::Uuid::new_v4().to_string(),"operation":"ADD","amount_micros":999,"reason":"forbidden"}),
        ),
        (
            Method::POST,
            format!("/api/admin/user/{user_id}/keys"),
            json!({"name":"forbidden","description":null,"is_enabled":true,"expires_at":null}),
        ),
        (
            Method::PUT,
            "/api/admin/user-key-policy".into(),
            json!({"expected_revision":0,"max_keys_per_user":20}),
        ),
        (
            Method::PUT,
            "/api/admin/model-diagnostics/settings".into(),
            json!({"expected_revision":0,"default_api_key_id":null}),
        ),
    ] {
        assert_eq!(
            send(&router, request(method, &path, Some(manager), Some(body)))
                .await
                .0,
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(
        without_operation_audit(business_snapshot(&db_url)),
        without_operation_audit(before),
        "forbidden commands cannot change business or financial facts"
    );
    assert_forbidden_audits(&db_url, last_audit, *manager_id);
    for scope in [
        "user_create",
        "user_password_reset",
        "user_role_change",
        "user_totp_clear",
    ] {
        assert_eq!(
            send(
                &router,
                request(
                    Method::POST,
                    "/api/auth/reauth",
                    Some(manager),
                    Some(json!({"scope":scope,"method":"password","password":USER_PASSWORD}))
                )
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
    }
    for actor in [manager, user] {
        let (status, state, _) = send(
            &router,
            request(Method::GET, "/api/auth/totp/status", Some(actor), None),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{state}");
    }
    // The caller cannot replace the administrator-selected diagnostic identity.
    let (status, _, _) = send(
        &router,
        request(
            Method::POST,
            "/api/admin/provider/1/diagnostics/plan",
            Some(manager),
            Some(json!({"intent":"PREVIEW","entry_kind":"ALL_MODELS","api_key_id":user_id})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        send(
            &router,
            request(
                Method::GET,
                "/api/admin/model-diagnostics/settings",
                Some(manager),
                None
            )
        )
        .await
        .0,
        StatusCode::OK
    );
    security::verify(&router, &database, &db_url, &admin_access, group_id).await;
    state.shutdown_persistence().await;
    database.close_and_drain().await;
}

fn without_operation_audit(rows: Vec<String>) -> Vec<String> {
    rows.into_iter()
        .filter(|row| {
            !row.starts_with("operation_audit:") && !row.starts_with("operation_audit_stage:")
        })
        .collect()
}

fn latest_audit_id(url: &str) -> i64 {
    use diesel::{RunQueryDsl, sql_types::BigInt};
    #[derive(diesel::QueryableByName)]
    struct Id {
        #[diesel(sql_type = BigInt)]
        value: i64,
    }
    let mut connection = diesel::SqliteConnection::establish(url).unwrap();
    diesel::sql_query("SELECT COALESCE(MAX(id),0) AS value FROM operation_audit")
        .get_result::<Id>(&mut connection)
        .unwrap()
        .value
}

fn assert_forbidden_audits(url: &str, last_audit: i64, manager_id: i64) {
    use diesel::{
        RunQueryDsl,
        sql_types::{BigInt, Bool, Text},
    };
    #[derive(diesel::QueryableByName)]
    struct Denied {
        #[diesel(sql_type = Text)]
        operation_kind: String,
        #[diesel(sql_type = BigInt)]
        actor_user_id: i64,
        #[diesel(sql_type = Text)]
        actor_role: String,
        #[diesel(sql_type = Bool)]
        denied: bool,
        #[diesel(sql_type = BigInt)]
        sequence: i64,
        #[diesel(sql_type = Text)]
        phase: String,
        #[diesel(sql_type = Text)]
        result: String,
    }
    let mut connection = diesel::SqliteConnection::establish(url).unwrap();
    let rows = diesel::sql_query("SELECT a.operation_kind,a.actor_user_id,a.actor_role,a.denied,s.sequence,s.phase,s.result FROM operation_audit a JOIN operation_audit_stage s ON s.operation_id=a.id WHERE a.id>$1 ORDER BY a.id,s.sequence")
        .bind::<BigInt,_>(last_audit)
        .load::<Denied>(&mut connection)
        .unwrap();
    assert_eq!(
        rows.len(),
        6,
        "each forbidden command has exactly one denial stage"
    );
    let mut kinds = std::collections::BTreeSet::new();
    for row in rows {
        assert_eq!(row.actor_user_id, manager_id);
        assert_eq!(row.actor_role, "manager");
        assert!(row.denied);
        assert_eq!(row.sequence, 0);
        assert_eq!(row.phase, "DENIED");
        assert_eq!(row.result, "FORBIDDEN");
        kinds.insert(row.operation_kind);
    }
    assert_eq!(
        kinds,
        [
            "USER_CREATE",
            "USER_UPDATE",
            "USER_WALLET_ADJUST",
            "USER_KEY_CREATE",
            "KEY_POLICY_UPDATE",
            "DIAGNOSTIC_SETTINGS_UPDATE",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect()
    );
}

fn business_snapshot(url: &str) -> Vec<String> {
    use diesel::{RunQueryDsl, sql_types::Text};
    #[derive(diesel::QueryableByName)]
    struct Row {
        #[diesel(sql_type=Text)]
        value: String,
    }
    let mut conn = diesel::SqliteConnection::establish(url).unwrap();
    // Enumerate actual tables and encode every column, including binary values.
    let tables=diesel::sql_query("SELECT name AS value FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' AND name<>'__diesel_schema_migrations' ORDER BY name").load::<Row>(&mut conn).unwrap();
    let mut result = Vec::new();
    for table in tables {
        let columns = diesel::sql_query(format!(
            "SELECT name AS value FROM pragma_table_info('{}') ORDER BY cid",
            table.value
        ))
        .load::<Row>(&mut conn)
        .unwrap();
        let encoded = columns
            .iter()
            .map(|column| {
                format!(
                    "length(quote(\"{}\")) || ':' || quote(\"{}\")",
                    column.value, column.value
                )
            })
            .collect::<Vec<_>>()
            .join(" || ");
        let mut rows = diesel::sql_query(format!(
            "SELECT {encoded} AS value FROM \"{}\"",
            table.value
        ))
        .load::<Row>(&mut conn)
        .unwrap()
        .into_iter()
        .map(|row| row.value)
        .collect::<Vec<_>>();
        rows.sort();
        result.push(format!("{}:{rows:?}", table.value));
    }
    result
}

async fn approval(router: &Router, token: &str, password: &str) -> String {
    let (status, response, _) = send(
        router,
        request(
            Method::POST,
            "/api/auth/reauth",
            Some(token),
            Some(json!({"scope":"secret_governance","method":"password","password":password})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    response["data"]["approval_ticket"]
        .as_str()
        .unwrap()
        .to_owned()
}
async fn scoped_secret_reveal(
    router: &Router,
    admin: &str,
    manager: &str,
    other_manager: &str,
    user: &str,
    db: &str,
    manager_id: i64,
) {
    let (status, credential, _) = send(
        router,
        request(
            Method::POST,
            "/api/admin/provider/1/credentials",
            Some(manager),
            Some(json!({"api_key":"pre1-manager-synthetic-secret","description":null})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{credential}");
    let key = credential["data"]["id"].as_i64().unwrap();
    let path = format!("/api/admin/provider/1/credentials/{key}/reveal");
    let ticket = approval(router, manager, USER_PASSWORD).await;
    let (status, second_session, _) = send(
        router,
        request(
            Method::POST,
            "/api/auth/login/password",
            None,
            Some(json!({"username":"manager","password":USER_PASSWORD})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{second_session}");
    let second_access = second_session["data"]["access_token"].as_str().unwrap();
    for actor in [other_manager, user, admin, second_access] {
        let mut req = request(Method::POST, &path, Some(actor), None);
        req.headers_mut()
            .insert("x-cyder-approval", ticket.parse().unwrap());
        assert_eq!(send(router, req).await.0, StatusCode::FORBIDDEN);
    }
    let mut req = request(Method::POST, &path, Some(manager), None);
    req.headers_mut()
        .insert("x-cyder-approval", ticket.parse().unwrap());
    let (status, revealed, _) = send(router, req).await;
    assert_eq!(status, StatusCode::OK, "{revealed}");
    assert!(
        revealed
            .to_string()
            .contains("pre1-manager-synthetic-secret")
    );
    let mut req = request(Method::POST, &path, Some(manager), None);
    req.headers_mut()
        .insert("x-cyder-approval", ticket.parse().unwrap());
    assert_eq!(send(router, req).await.0, StatusCode::FORBIDDEN);
    assert_eq!(send(router,request(Method::POST,"/api/auth/reauth",Some(manager),Some(json!({"scope":"secret_governance","method":"password","password":ADMIN_PASSWORD})))).await.0,StatusCode::UNAUTHORIZED);
    // Seed an existing USER_V1 binding to independently verify the manager's
    // SecretGovernance second factor before general self-TOTP opens in task 6.
    use cyder_api::service::secret_encryption::{
        SecretDomain, SecretEncryptionService, SensitiveSecret,
    };
    use diesel::{
        RunQueryDsl,
        sql_types::{BigInt, Binary, Integer, Text},
    };
    let secret = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
    let now = chrono::Utc::now().timestamp();
    let encrypted = SecretEncryptionService::from_config(&CONFIG.secret_encryption)
        .encrypt_current(
            SecretDomain::UserTotp(manager_id),
            &SensitiveSecret::new(secret.into()),
        )
        .unwrap();
    let mut conn = diesel::SqliteConnection::establish(db).unwrap();
    diesel::sql_query("INSERT INTO user_totp(user_id,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,last_accepted_step,enabled_at,binding_version) VALUES($1,$2,$3,$4,$5,$6,$7,'USER_V1')")
        .bind::<BigInt,_>(manager_id).bind::<Binary,_>(encrypted.ciphertext()).bind::<Binary,_>(encrypted.nonce().as_slice())
        .bind::<Integer,_>(encrypted.format_version()).bind::<Text,_>(encrypted.key_fingerprint().as_str())
        .bind::<BigInt,_>(now/30-1).bind::<BigInt,_>(now*1000).execute(&mut conn).unwrap();
    drop(conn);
    assert_eq!(send(router,request(Method::POST,"/api/auth/reauth",Some(manager),Some(json!({"scope":"secret_governance","method":"password","password":USER_PASSWORD})))).await.0,StatusCode::FORBIDDEN);
    let code = cyder_domain::auth::generate_manager_totp_code(secret, now).unwrap();
    let body = json!({"scope":"secret_governance","method":"totp","totp_code":code.as_str()});
    let (status, response, _) = send(
        router,
        request(
            Method::POST,
            "/api/auth/reauth",
            Some(manager),
            Some(body.clone()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    let ticket = response["data"]["approval_ticket"].as_str().unwrap();
    let mut req = request(Method::POST, &path, Some(manager), None);
    req.headers_mut()
        .insert("x-cyder-approval", ticket.parse().unwrap());
    assert_eq!(send(router, req).await.0, StatusCode::OK);
    assert_eq!(
        send(
            router,
            request(Method::POST, "/api/auth/reauth", Some(manager), Some(body))
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED,
        "TOTP steps cannot be replayed"
    );
}
async fn patch_commands(router: &Router, manager: &str) {
    for path in [
        "/api/admin/provider/1/request-patches",
        "/api/admin/provider/1/models/10/request-patches",
    ] {
        let model_id = path.contains("/models/").then_some(10);
        let input = json!({"provider_id":1,"model_id":model_id,"request_contract":"CHAT_COMPLETIONS","suffix":null,"enabled":true,"expose_in_models":false,"rules":[{"placement":"BODY","target":"/temperature","operation":"SET","value_json":0.2,"description":null}]});
        let (status, created, _) = send(
            router,
            request(Method::POST, path, Some(manager), Some(input.clone())),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created}");
        let id = created["data"]["variant"]["id"]
            .as_i64()
            .or_else(|| created["data"]["id"].as_i64())
            .unwrap();
        let (status, replaced, _) = send(
            router,
            request(
                Method::PUT,
                &format!("{path}/{id}"),
                Some(manager),
                Some(input.clone()),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{replaced}");
        assert_eq!(
            send(
                router,
                request(
                    Method::GET,
                    &format!("{path}/explain?request_contract=CHAT_COMPLETIONS"),
                    Some(manager),
                    None
                )
            )
            .await
            .0,
            StatusCode::OK
        );
        let (status, preview, _) = send(
            router,
            request(
                Method::POST,
                &format!("{path}/preview"),
                Some(manager),
                Some(json!({"operation":"DELETE","variant_id":id})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{preview}");
        let fingerprint = preview["data"]["state_fingerprint"].as_str().unwrap();
        let version = preview["data"]["impact"]["contract_version"]
            .as_i64()
            .unwrap();
        let (status,applied,_)=send(router,request(Method::POST,&format!("{path}/apply"),Some(manager),Some(json!({"operation":"DELETE","variant_id":id,"contract_version":version,"state_fingerprint":fingerprint})))).await;
        assert_eq!(status, StatusCode::OK, "{applied}");
    }
}
