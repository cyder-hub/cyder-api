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

#[path = "pre1_user_console_http/diagnostic.rs"]
mod diagnostic;

#[path = "pre1_operations_statistics_http/pages.rs"]
mod pages;

const ADMIN_PASSWORD: &str = "a sufficiently long admin password 123";
const USER_PASSWORD: &str = "a sufficiently long user password 456";
// Two bounded periods carry up to 1,000 complete quality/money bucket DTOs.
const RESPONSE_LIMIT_BYTES: usize = 8 * 1024 * 1024;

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
async fn production_historical_options_and_component_record_scope_are_role_bound() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    let config_dir = data.join("config");
    let db_dir = data.join("db");
    let artifacts = root.path().join("artifacts");
    for path in [&data, &config_dir, &db_dir] {
        fs::create_dir_all(path).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let db_path = db_dir.join("operations-statistics-http.sqlite");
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
    use cyder_database::fx_rate::v2::FxRateRepositoryV2 as Fx;
    let fx = Fx::control(&database).await.unwrap();
    Fx::toggle(
        &database,
        fx.pair(),
        false,
        chrono::Utc::now().timestamp_millis(),
    )
    .await
    .unwrap();
    let control = Fx::control(&database).await.unwrap();
    Fx::manual(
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
    // Deleted maintenance paths have no handler, authorization mapping or
    // command audit. Query/auth identities must not resurrect a retired API.
    for (method, path) in [
        (Method::GET, "/api/admin/metrics/ingest/status"),
        (Method::POST, "/api/admin/metrics/reconciliation/preview"),
        (Method::POST, "/api/admin/metrics/reconciliation/run"),
        (Method::POST, "/api/admin/metrics/reconciliation/repair"),
        (Method::GET, "/api/admin/cost-analysis/status"),
        (Method::POST, "/api/admin/cost-analysis/reconciliation/run"),
        (Method::GET, "/api/admin/cost-analysis/usd-backfill"),
        (Method::POST, "/api/admin/cost-analysis/usd-backfill"),
    ] {
        for access in [
            None,
            Some(admin_access.as_str()),
            Some(manager.as_str()),
            Some(user.as_str()),
        ] {
            let (status, body, _) = send(
                &router,
                request(
                    method.clone(),
                    path,
                    access,
                    Some(json!({"start_time":0,"end_time":1})),
                ),
            )
            .await;
            assert_eq!(
                status,
                StatusCode::NOT_FOUND,
                "retired {method} {path}: {body}"
            );
        }
    }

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
    // The router owns no periodic supervisor, and current startup physically
    // removes every disposable table. Management reads use diagnostic facts.
    state.disable_unstarted_workers_for_test();
    use diesel::RunQueryDsl;
    #[derive(diesel::QueryableByName)]
    struct TableName {
        #[diesel(sql_type=diesel::sql_types::Text)]
        value: String,
    }
    let mut connection = diesel::SqliteConnection::establish(&db_url).unwrap();
    let names=diesel::sql_query("SELECT name AS value FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' AND name!='__diesel_schema_migrations'")
        .load::<TableName>(&mut connection).unwrap().into_iter().map(|r|r.value).collect::<std::collections::BTreeSet<_>>();
    let target: serde_json::Value = serde_json::from_str(include_str!(
        "../../crates/database/tests/fixtures/database_refactor_phase3/preservation-plan.json"
    ))
    .unwrap();
    assert_eq!(names.len(), 43);
    assert_eq!(
        names,
        target["tables"]
            .as_object()
            .unwrap()
            .iter()
            .filter(|(_, action)| action.as_str() != Some("remove"))
            .map(|(table, _)| table.clone())
            .collect::<std::collections::BTreeSet<_>>(),
        "the production router preserves the complete 43-table inventory"
    );
    let original: serde_json::Value = serde_json::from_str(include_str!(
        "../../task/evidence/database-facts-only/baseline/source-inventory.json"
    ))
    .unwrap();
    for name in original["references"]
        .as_object()
        .unwrap()
        .keys()
        .filter(|n| {
            !matches!(
                n.as_str(),
                "credit_balance_projection"
                    | "request_transform_segment_projection"
                    | "request_transform_issue_projection"
            )
        })
    {
        assert!(!names.contains(name), "retired table remains: {name}");
    }
    drop(connection);
    // Artifact reads have no audit barrier or deferred stage append.
    verify_operations_reads(&router, &db_url, &admin_access, manager, user).await;
    state.shutdown_persistence().await;
    database.close_and_drain().await;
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

async fn verify_operations_reads(
    router: &Router,
    db: &str,
    admin: &str,
    manager: &str,
    user: &str,
) {
    use diesel::{
        RunQueryDsl,
        sql_types::{BigInt, Text},
    };
    #[derive(diesel::QueryableByName)]
    struct Root {
        #[diesel(sql_type=BigInt)]
        key_id: i64,
        #[diesel(sql_type=BigInt)]
        user_id: i64,
        #[diesel(sql_type=BigInt)]
        model_id: i64,
        #[diesel(sql_type=BigInt)]
        provider_id: i64,
        #[diesel(sql_type=Text)]
        request_id: String,
        #[diesel(sql_type=Text)]
        key_name: String,
        #[diesel(sql_type=Text)]
        model_name: String,
    }
    let mut conn = diesel::SqliteConnection::establish(db).unwrap();
    let roots = diesel::sql_query("SELECT r.api_key_id AS key_id,r.user_id,r.model_id,r.provider_id,r.request_id,kv.name AS key_name,m.public_name AS model_name FROM request_record r JOIN request_record_data d ON d.request_record_id=r.record_id JOIN model_version m ON m.id=r.model_version_id JOIN api_key kv ON kv.id=r.api_key_id WHERE d.record_format_version=24 ORDER BY r.record_id").load::<Root>(&mut conn).unwrap();
    assert!(
        !roots.is_empty(),
        "production diagnostic supplied real V24 evidence"
    );
    drop(conn);
    let root = &roots[0];
    let anchor = (chrono::Utc::now().timestamp_millis() + 999) / 1000 * 1000;
    let wait = anchor - chrono::Utc::now().timestamp_millis();
    if wait > 0 {
        tokio::time::sleep(Duration::from_millis(wait as u64)).await;
    }
    let time = json!({"kind":"PRESET","preset":"LAST_TWENTY_FOUR_HOURS"});
    let definition = json!({"statistics_epoch":4,"quality_version":2,"histogram_version":1});
    let before = business_snapshot(db);
    for actor in [admin, manager] {
        for path in [
            "/api/admin/system/dashboard",
            "/api/admin/system/overview",
            "/api/admin/system/today_record_stats",
            "/api/admin/provider/runtime/snapshot",
        ] {
            let (status, response, _) =
                send(router, request(Method::GET, path, Some(actor), None)).await;
            assert_eq!(status, StatusCode::OK, "{path}: {response}");
            assert!(response["data"].get("projection").is_none());
            assert!(
                response["data"].get("transform_diagnostics").is_none(),
                "retired global Transform summary must not be projected"
            );
        }
    }
    for actor in [Some(user), None] {
        for path in [
            "/api/admin/system/dashboard",
            "/api/admin/provider/runtime/snapshot",
        ] {
            let (status, _, _) = send(router, request(Method::GET, path, actor, None)).await;
            assert_eq!(
                status,
                if actor.is_some() {
                    StatusCode::FORBIDDEN
                } else {
                    StatusCode::UNAUTHORIZED
                }
            );
        }
    }
    for actor in [admin, manager] {
        let (status, context, no_store) = send(
            router,
            request(
                Method::GET,
                "/api/admin/statistics/context",
                Some(actor),
                None,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{context}");
        assert!(no_store);
        assert_eq!(context["data"]["definition"], definition);
        pages::assert_wire("ContextEnvelope", &context);
        pages::verify(
            router,
            db,
            actor,
            anchor,
            &definition,
            json!({"user_id":root.user_id.to_string(),"api_key_id":root.key_id.to_string(),"physical_model_id":root.model_id.to_string(),"primary_model_id":root.model_id.to_string(),"provider_id":root.provider_id.to_string(),"source":"FORMAL_DIAGNOSTIC","response_mode":"NON_STREAMING"}),
        ).await;
        for view in ["REQUEST", "COMPONENT"] {
            let payload = json!({"time":time,"as_of_ms":anchor,"view":view,"kind":"KEY","filters":{"user_id":root.user_id.to_string(),"api_key_id":i64::MAX.to_string(),"physical_model_id":root.model_id.to_string(),"provider_id":root.provider_id.to_string(),"source":"FORMAL_DIAGNOSTIC"},"expected_definition":definition});
            let (status, options, no_store) = send(
                router,
                request(
                    Method::POST,
                    "/api/admin/statistics/options",
                    Some(actor),
                    Some(payload.clone()),
                ),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{options}");
            assert!(no_store);
            assert_eq!(options["data"]["definition"], definition);
            assert_eq!(
                options["data"]["items"],
                json!([{"id":root.key_id.to_string(),"name":root.key_name}])
            );
            assert_eq!(
                options["data"]["total"], "1",
                "selected Key option drops only its own condition"
            );
            let mut primary = payload.clone();
            primary["kind"] = json!("PRIMARY");
            primary["filters"]["api_key_id"] = json!(root.key_id.to_string());
            primary["filters"]["primary_model_id"] = json!(i64::MAX.to_string());
            let (status, options, _) = send(
                router,
                request(
                    Method::POST,
                    "/api/admin/statistics/options",
                    Some(actor),
                    Some(primary),
                ),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{options}");
            assert_eq!(options["data"]["kind"], "PRIMARY");
            assert_eq!(
                options["data"]["items"],
                json!([{"id":root.model_id.to_string(),"name":root.model_name}])
            );
            let mut empty = payload.clone();
            empty["filters"]["user_id"] = json!(i64::MAX.to_string());
            let (status, options, _) = send(
                router,
                request(
                    Method::POST,
                    "/api/admin/statistics/options",
                    Some(actor),
                    Some(empty),
                ),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{options}");
            assert_eq!(options["data"]["total"], "0");
            let path = format!(
                "/api/admin/request-records?view={view}&grouping=PHYSICAL&group_kind=PHYSICAL&group_id={}&api_key_id={}&user_id={}&model_id={}&primary_model_id={}&provider_id={}&source=FORMAL_DIAGNOSTIC&response_mode=NON_STREAMING&page=1&page_size=100",
                root.model_id,
                root.key_id,
                root.user_id,
                root.model_id,
                root.model_id,
                root.provider_id
            );
            let (status, records, no_store) =
                send(router, request(Method::GET, &path, Some(actor), None)).await;
            assert_eq!(status, StatusCode::OK, "{records}");
            assert!(no_store);
            assert_eq!(
                records["data"]["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|r| r["request_id"].as_str().unwrap())
                    .collect::<std::collections::BTreeSet<_>>(),
                roots
                    .iter()
                    .filter(|r| r.key_id == root.key_id
                        && r.user_id == root.user_id
                        && r.model_id == root.model_id
                        && r.provider_id == root.provider_id)
                    .map(|r| r.request_id.as_str())
                    .collect()
            );
            let (status, records, _) = send(
                router,
                request(
                    Method::GET,
                    &format!("{path}&failure_category=NETWORK"),
                    Some(actor),
                    None,
                ),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{records}");
            assert_eq!(records["data"]["total"], 0);
            let mut prior = payload.clone();
            prior["expected_definition"]["statistics_epoch"] = json!(2);
            let (status, conflict, _) = send(
                router,
                request(
                    Method::POST,
                    "/api/admin/statistics/options",
                    Some(actor),
                    Some(prior),
                ),
            )
            .await;
            assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
            assert_eq!(conflict["code"], 1260);
            assert_eq!(conflict["symbol"], "STATISTICS_DEFINITION_CONFLICT");
            assert_eq!(conflict["definition"], definition);
        }
        for payload in [
            json!({"time":time,"as_of_ms":anchor,"kind":"KEY","filters":{"api_key_id":"01"}}),
            json!({"time":time,"as_of_ms":anchor,"kind":"KEY","filters":{"credential":true}}),
            json!({"time":time,"as_of_ms":anchor,"kind":"KEY","page":{"limit":101}}),
            json!({"time":time,"as_of_ms":anchor,"kind":"KEY","preset":"TODAY"}),
            json!({"time":time,"as_of_ms":anchor,"kind":"KEY_CONFIG"}),
        ] {
            let (status, body, _) = send(
                router,
                request(
                    Method::POST,
                    "/api/admin/statistics/options",
                    Some(actor),
                    Some(payload),
                ),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        }
        for query in [
            "view=TOOL&page=1",
            "group_kind=PHYSICAL&page=1",
            "group_kind=UNKNOWN&group_id=1&page=1",
            "grouping=PHYSICAL&group_kind=LOGICAL&group_id=1&page=1",
            "group_id=01&page=1",
            "primary_model_id=9223372036854775808&page=1",
            "source=LIVE&page=1",
            "failure_category=SECRET&page=1",
            "view=COMPONENT&view=REQUEST&page=1",
            "view=COMPONENT&limit=50",
        ] {
            let (status, body, _) = send(
                router,
                request(
                    Method::GET,
                    &format!("/api/admin/request-records?{query}"),
                    Some(actor),
                    None,
                ),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{query}: {body}");
        }
        let (status, page, _) = send(
            router,
            request(
                Method::POST,
                "/api/admin/statistics/options",
                Some(actor),
                Some(json!({"time":time,"as_of_ms":anchor,"kind":"KEY","page":{"offset":1000}})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(page["data"]["items"], json!([]));
        assert!(
            page["data"]["total"]
                .as_str()
                .unwrap()
                .parse::<u64>()
                .unwrap()
                > 0
        );
    }
    let cached_payload = json!({"time":time,"as_of_ms":anchor,"kind":"KEY"});
    assert_eq!(
        send(
            router,
            request(
                Method::POST,
                "/api/admin/statistics/options",
                Some(manager),
                Some(cached_payload.clone())
            )
        )
        .await
        .0,
        StatusCode::OK
    );
    for (actor, expected) in [
        (Some(user), StatusCode::FORBIDDEN),
        (None, StatusCode::UNAUTHORIZED),
    ] {
        for (path, payload) in [
            ("/api/admin/statistics/today", json!({"as_of_ms":anchor})),
            ("/api/admin/statistics/lifetime", json!({"as_of_ms":anchor})),
            (
                "/api/admin/statistics/current",
                json!({"time":time,"as_of_ms":anchor}),
            ),
            (
                "/api/admin/statistics/previous",
                json!({"time":time,"as_of_ms":anchor}),
            ),
            (
                "/api/admin/statistics/models",
                json!({"time":time,"as_of_ms":anchor}),
            ),
            (
                "/api/admin/statistics/analysis",
                json!({"time":time,"as_of_ms":anchor}),
            ),
        ] {
            assert_eq!(
                send(
                    router,
                    request(Method::POST, path, Some(manager), Some(payload.clone()))
                )
                .await
                .0,
                StatusCode::OK
            );
            assert_eq!(
                send(router, request(Method::POST, path, actor, Some(payload)))
                    .await
                    .0,
                expected
            );
        }
        assert_eq!(
            send(
                router,
                request(
                    Method::POST,
                    "/api/admin/statistics/options",
                    actor,
                    Some(cached_payload.clone())
                )
            )
            .await
            .0,
            expected
        );
        assert_eq!(
            send(
                router,
                request(
                    Method::GET,
                    "/api/admin/request-records?view=COMPONENT&page=1",
                    actor,
                    None
                )
            )
            .await
            .0,
            expected
        );
    }
    assert_eq!(
        send(
            router,
            request(
                Method::GET,
                &format!("/api/admin/user/{}/keys", root.user_id),
                Some(manager),
                None
            )
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    for actor in [None, Some(admin), Some(manager), Some(user)] {
        for (method, path) in [
            (Method::POST, "/api/admin/statistics/home"),
            (Method::POST, "/api/admin/statistics/usage"),
            (Method::GET, "/api/admin/system/usage_stats"),
        ] {
            assert_eq!(
                send(router, request(method, path, actor, Some(json!({}))))
                    .await
                    .0,
                StatusCode::NOT_FOUND
            );
        }
    }
    assert_eq!(
        send(
            router,
            request(
                Method::GET,
                &format!("/api/admin/user/{}", root.user_id),
                Some(manager),
                None
            )
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let after = business_snapshot(db);
    let changes = before
        .iter()
        .filter(|row| !after.contains(row))
        .map(|row| row.split(':').next().unwrap())
        .collect::<Vec<_>>();
    assert!(
        after == before,
        "read-only routes changed tables: {changes:?}"
    );
}

#[test]
fn native_management_openapi_paths_and_references_are_closed() {
    let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
        "../../docs/openapi/manager-statistics.openapi.yaml"
    ))
    .unwrap();
    pages::assert_references(&document);
    let paths = document["paths"].as_mapping().unwrap();
    assert_eq!(paths.len(), 10);
    for path in ["home", "usage"] {
        assert!(document["paths"][format!("/api/admin/statistics/{path}")].is_null());
    }
    assert!(document["paths"]["/api/admin/system/usage_stats"].is_null());
    assert_eq!(
        document["components"]["schemas"]["Definition"]["properties"]["statistics_epoch"]["const"]
            .as_i64(),
        Some(4)
    );
    for name in [
        "FactsInput",
        "HomeInput",
        "Summary",
        "ModelsInput",
        "OptionsInput",
        "Current",
        "Previous",
        "Models",
        "Analysis",
        "Overview",
        "Home",
        "Options",
    ] {
        assert_eq!(
            document["components"]["schemas"][name]["additionalProperties"].as_bool(),
            Some(false),
            "{name}"
        );
    }
}
