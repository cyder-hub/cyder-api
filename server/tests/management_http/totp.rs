use crate::native_http::{application, request, send};
use axum::{
    Router,
    http::{Method, StatusCode},
};
use cyder_database::user_auth::UserTotpRepository;
use diesel::{Connection, connection::SimpleConnection};
use serde_json::{Value, json};

const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

async fn bootstrap(router: &Router) -> (i64, String) {
    let (status, value, no_store) = send(
        router,
        request(
            Method::POST,
            "/api/auth/bootstrap",
            None,
            Some(json!({"password":crate::native_http::password()})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(no_store);
    assert!(value["data"].get("refresh_token").is_none());
    (
        value["data"]["subject"]["user_id"].as_i64().unwrap(),
        value["data"]["access_token"].as_str().unwrap().into(),
    )
}
fn database() -> diesel::SqliteConnection {
    let path = std::path::PathBuf::from(std::env::var_os("CYDER_DATA_DIR").unwrap())
        .join("db/test.sqlite");
    let mut connection = diesel::SqliteConnection::establish(path.to_str().unwrap()).unwrap();
    connection.batch_execute("PRAGMA foreign_keys=ON").unwrap();
    connection
}
fn bind(user: i64) {
    use argon2::{
        Algorithm, Argon2, Params, Version,
        password_hash::{PasswordHasher, SaltString},
    };
    use cyder_api::service::secret_encryption::{
        SecretDomain, SecretEncryptionService, SensitiveSecret,
    };
    let encrypted =
        SecretEncryptionService::from_config(&cyder_api::config::CONFIG.secret_encryption)
            .encrypt_current(
                SecretDomain::UserTotp(user),
                &SensitiveSecret::new(SECRET.into()),
            )
            .unwrap();
    let hex = |value: &[u8]| {
        value
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    let verifier = Argon2::new(
        Algorithm::Argon2id,
        Version::V0x13,
        Params::new(65536, 3, 4, Some(32)).unwrap(),
    )
    .hash_password(
        b"ABCD23456789ABCDEFGH",
        &SaltString::encode_b64(b"selfconsole-salt").unwrap(),
    )
    .unwrap()
    .to_string();
    database().batch_execute(&format!("INSERT INTO user_totp(user_id,secret_ciphertext,secret_nonce,secret_key_fingerprint,last_accepted_step,enabled_at) VALUES({user},X'{}',X'{}','{}',0,{}); INSERT INTO user_totp_recovery_code(user_id,code_id,code_verifier) VALUES({user},'ABCD','{verifier}')",hex(encrypted.ciphertext()),hex(encrypted.nonce()),encrypted.key_fingerprint().as_str(),chrono::Utc::now().timestamp_millis())).unwrap();
}
fn code(secret: &str, next: bool) -> String {
    cyder_domain::auth::generate_totp_code(
        secret,
        chrono::Utc::now().timestamp() + if next { 30 } else { 0 },
    )
    .unwrap()
    .to_string()
}
async fn approval(router: &Router, access: &str, totp: bool) -> String {
    let payload = if totp {
        json!({"scope":"totp_manage","method":"totp","totp_code":code(SECRET,false)})
    } else {
        json!({"scope":"totp_manage","method":"password","password":crate::native_http::password()})
    };
    let (status, value, _) = send(
        router,
        request(
            Method::POST,
            "/api/auth/reauth",
            Some(access),
            Some(payload),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    value["data"]["approval_ticket"].as_str().unwrap().into()
}
async fn setup(router: &Router, access: &str, path: &str, ticket: &str) -> Value {
    let (status, value, no_store) = send(
        router,
        request(
            Method::POST,
            path,
            Some(access),
            Some(json!({"approval_ticket":ticket})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(no_store);
    assert!(
        value["data"]["otpauth_uri"]
            .as_str()
            .unwrap()
            .starts_with("otpauth://totp/Cyder:admin?")
    );
    assert!(value["data"].get("access_token").is_none());
    value
}
async fn confirm(router: &Router, path: &str, draft: &Value, next: bool) -> Value {
    let (status,value,no_store)=send(router,request(Method::POST,path,None,Some(json!({"setup_challenge":draft["data"]["setup_challenge"],"totp_code":code(draft["data"]["manual_secret"].as_str().unwrap(),next)})))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(no_store);
    assert_eq!(
        value["data"]["recovery_codes"].as_array().unwrap().len(),
        10
    );
    assert!(value["data"].get("refresh_token").is_none());
    value
}
#[test]
fn enrollment_and_two_stage_login_use_current_user_contracts() {
    crate::native_http::run_child("totp::enrollment_child");
}
#[test]
fn replacement_invalidates_old_access_and_replaces_recovery_material() {
    crate::native_http::run_child("totp::replacement_child");
}
#[test]
fn disabling_totp_returns_current_access_and_removes_recovery_material() {
    crate::native_http::run_child("totp::disable_child");
}
#[test]
fn recovery_is_two_stage_and_consumes_the_owned_code_once() {
    crate::native_http::run_child("totp::recovery_child");
}

#[tokio::test]
#[ignore = "exact native HTTP child; independent CONFIG process"]
async fn enrollment_child() {
    let (_database, _state, router) = application().await;
    let (user, access) = bootstrap(&router).await;
    let ticket = approval(&router, &access, false).await;
    let draft = setup(&router, &access, "/api/auth/totp/enroll/start", &ticket).await;
    let completed = confirm(&router, "/api/auth/totp/enroll/confirm", &draft, false).await;
    let (status, _, _) = send(
        &router,
        request(Method::GET, "/api/me", Some(&access), None),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let current = completed["data"]["access_token"].as_str().unwrap();
    let (status, value, _) = send(
        &router,
        request(Method::GET, "/api/auth/totp/status", Some(current), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(value["data"]["enabled"], true);
    let (status, challenge, _) = send(
        &router,
        request(
            Method::POST,
            "/api/auth/login/password",
            None,
            Some(json!({"username":"admin","password":crate::native_http::password()})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(challenge["data"]["state"], "totp_required");
    assert!(challenge["data"].get("access_token").is_none());
    let payload = json!({"login_challenge":challenge["data"]["login_challenge"],"totp_code":code(draft["data"]["manual_secret"].as_str().unwrap(),true)});
    let (status, login, _) = send(
        &router,
        request(
            Method::POST,
            "/api/auth/login/totp",
            None,
            Some(payload.clone()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(login["data"]["subject"]["user_id"], user);
    let (status, _, _) = send(
        &router,
        request(Method::POST, "/api/auth/login/totp", None, Some(payload)),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}
#[tokio::test]
#[ignore = "exact native HTTP child; independent CONFIG process"]
async fn replacement_child() {
    let (database, _state, router) = application().await;
    let (user, access) = bootstrap(&router).await;
    bind(user);
    let old_codes = UserTotpRepository::recovery_codes(&database, user)
        .await
        .unwrap();
    let ticket = approval(&router, &access, true).await;
    let draft = setup(&router, &access, "/api/auth/totp/replace/start", &ticket).await;
    assert_ne!(draft["data"]["manual_secret"], SECRET);
    let completed = confirm(&router, "/api/auth/totp/replace/confirm", &draft, true).await;
    let codes = UserTotpRepository::recovery_codes(&database, user)
        .await
        .unwrap();
    assert_eq!(codes.len(), 10);
    assert!(
        codes
            .iter()
            .all(|code| code.code_verifier != old_codes[0].code_verifier)
    );
    let (status, _, _) = send(
        &router,
        request(Method::GET, "/api/me", Some(&access), None),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, me, _) = send(
        &router,
        request(
            Method::GET,
            "/api/me",
            completed["data"]["access_token"].as_str(),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["data"]["user_id"], user);
}
#[tokio::test]
#[ignore = "exact native HTTP child; independent CONFIG process"]
async fn disable_child() {
    let (database, _state, router) = application().await;
    let (user, access) = bootstrap(&router).await;
    bind(user);
    let ticket = approval(&router, &access, true).await;
    let (status, value, _) = send(
        &router,
        request(
            Method::POST,
            "/api/auth/totp/disable",
            Some(&access),
            Some(json!({"approval_ticket":ticket})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let current = value["data"]["access_token"].as_str().unwrap();
    let (status, value, _) = send(
        &router,
        request(Method::GET, "/api/auth/totp/status", Some(current), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(value["data"]["enabled"], false);
    assert!(
        UserTotpRepository::recovery_codes(&database, user)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        UserTotpRepository::load_enabled(&database, user)
            .await
            .unwrap()
            .is_none()
    );
    let (status, _, _) = send(
        &router,
        request(Method::GET, "/api/me", Some(&access), None),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, login, _) = send(
        &router,
        request(
            Method::POST,
            "/api/auth/login/password",
            None,
            Some(json!({"username":"admin","password":crate::native_http::password()})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(login["data"]["state"], "authenticated");
}
#[tokio::test]
#[ignore = "exact native HTTP child; independent CONFIG process"]
async fn recovery_child() {
    let (database, _state, router) = application().await;
    let (user, access) = bootstrap(&router).await;
    bind(user);
    let (status,draft,no_store)=send(&router,request(Method::POST,"/api/auth/recovery/start",None,Some(json!({"username":"admin","password":crate::native_http::password(),"recovery_code":"ABCD23456789ABCDEFGH"})))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(no_store);
    assert!(draft["data"].get("access_token").is_none());
    let completed = confirm(&router, "/api/auth/recovery/confirm", &draft, false).await;
    assert_eq!(
        UserTotpRepository::recovery_codes(&database, user)
            .await
            .unwrap()
            .len(),
        10
    );
    let (status, _, _) = send(
        &router,
        request(Method::GET, "/api/me", Some(&access), None),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, me, _) = send(
        &router,
        request(
            Method::GET,
            "/api/me",
            completed["data"]["access_token"].as_str(),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["data"]["user_id"], user);
    let (status,_,_)=send(&router,request(Method::POST,"/api/auth/recovery/start",None,Some(json!({"username":"admin","password":crate::native_http::password(),"recovery_code":"ABCD23456789ABCDEFGH"})))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}
