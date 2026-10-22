//! Owned Source28 sessions through real Current29 startup and HTTP boundaries.
use super::*;
use cyder_database::{
    test_support::source28,
    user_auth::{NewUserSession, RefreshRotation, UserSessionRepository},
};
use diesel::{Connection, connection::SimpleConnection};
use sha2::{Digest, Sha256};

// The fixture issues authentic pre-upgrade tokens with the shipped codec.
#[allow(dead_code)]
#[path = "../../src/service/auth/tokens.rs"]
mod tokens;

const USER: i64 = 33003;
const KEY: i64 = 33004;
const API_SECRET: &str = "sk-phase2-upgrade-synthetic-credential";
const OLD_OPERATION: &str = "00000000-0000-4000-8000-000000033003";

fn digest(db: &cyder_database::TestDatabase, sql: &str) -> String {
    format!("{:x}", Sha256::digest(source28::rows(db, sql).join("\n")))
}
const IDENTITIES: &str = "SELECT json_array(id,username,nickname,role,is_enabled,password_verifier,credential_epoch,credential_revision) AS value FROM users ORDER BY id";
const KEYS: &str = "SELECT json_array(k.id,k.user_id,k.is_enabled,k.expires_at,k.revision,c.id,c.api_key_hash,c.key_mask,c.revoked_at) AS value FROM api_key k JOIN api_key_credential c ON c.api_key_id=k.id ORDER BY k.id,c.id";

pub(super) async fn verify(generator: Arc<IdGenerator>) {
    let source = source28::empty_sqlite("phase2-session-cutover.sqlite").await;
    let now_ms = chrono::Utc::now().timestamp_millis();
    let now = now_ms / 1000;
    let admin_password = verifier(ADMIN_PASSWORD);
    let user_password = verifier(USER_PASSWORD);
    let mut conn = diesel::SqliteConnection::establish(source.database_url()).unwrap();
    conn.batch_execute(&format!(
        "INSERT INTO users(id,username,nickname,role,is_enabled,revision,password_verifier,credential_epoch,credential_revision,created_at,updated_at) SELECT 33001,'admin','admin','admin',TRUE,0,'{admin_password}','00000000-0000-4000-8000-000000033001',1,{now_ms},{now_ms} WHERE NOT EXISTS(SELECT 1 FROM users WHERE role='admin');
         UPDATE users SET password_verifier='{admin_password}',credential_epoch='00000000-0000-4000-8000-000000033001',credential_revision=1,is_enabled=TRUE WHERE role='admin';
         INSERT INTO users(id,username,nickname,role,is_enabled,revision,password_verifier,credential_epoch,credential_revision,created_at,updated_at) VALUES(33002,'cutover_manager','cutover_manager','manager',TRUE,0,'{user_password}','00000000-0000-4000-8000-000000033002',1,{now_ms},{now_ms}),(33003,'cutover_user','cutover_user','user',TRUE,0,'{user_password}','00000000-0000-4000-8000-000000033003',1,{now_ms},{now_ms}),(33006,'cutover_disabled','cutover_disabled','user',FALSE,0,'{user_password}','00000000-0000-4000-8000-000000033006',1,{now_ms},{now_ms});
         INSERT INTO user_admission_policy(user_id,revision,created_at,updated_at) SELECT id,0,{now_ms},{now_ms} FROM users WHERE NOT EXISTS(SELECT 1 FROM user_admission_policy p WHERE p.user_id=users.id);
         INSERT INTO credit_account(id,user_id,currency_code,status,revision,created_at,updated_at) SELECT id+100000,id,'USD','OPEN',0,{now_ms},{now_ms} FROM users WHERE NOT EXISTS(SELECT 1 FROM credit_account a WHERE a.user_id=users.id);
         INSERT INTO credit_balance_projection(credit_account_id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at) SELECT id,1,250000000,0,0,{now_ms} FROM credit_account WHERE NOT EXISTS(SELECT 1 FROM credit_balance_projection b WHERE b.credit_account_id=credit_account.id);
         INSERT INTO credit_adjustment_receipt(operation_id,credit_account_id,operation,requested_amount_picos,applied_delta_picos,resulting_available_amount_picos,balance_revision,reason,created_at) SELECT '{OLD_OPERATION}',id,'ADD',250000000,250000000,250000000,1,'synthetic old command',{now_ms} FROM credit_account WHERE user_id={USER};
         INSERT INTO credit_transaction(id,credit_account_id,kind,amount_picos,manager_operation_id,created_at) SELECT 33007,id,'MANUAL_ADD',250000000,'{OLD_OPERATION}',{now_ms} FROM credit_account WHERE user_id={USER};
         INSERT INTO api_key(id,user_id,name,is_enabled,revision,created_at,updated_at) VALUES({KEY},{USER},'retained-key',TRUE,0,{now_ms},{now_ms});
         INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,created_at) VALUES(33005,{KEY},'{}','sk-phase2…credential',{now_ms});",
        cyder_domain::api_key::hash_api_key(API_SECRET),
    )).unwrap();
    drop(conn);
    let identities = digest(&source, IDENTITIES);
    let keys = digest(&source, KEYS);
    let codec = tokens::UserJwtCodec::new(JWT_ROOT.as_bytes());
    let mut old = Vec::new();
    for name in ["admin", "cutover_manager", "cutover_user"] {
        let values = source28::rows(
            &source,
            &format!(
                "SELECT json_array(id,credential_epoch) AS value FROM users WHERE username='{name}'"
            ),
        );
        let fields: Value = serde_json::from_str(&values[0]).unwrap();
        let id = fields[0].as_i64().unwrap();
        let epoch = fields[1].as_str().unwrap();
        let session = UserSessionRepository::create(
            &source.runtime(),
            id,
            epoch.into(),
            now_ms,
            NewUserSession {
                refresh_jti: uuid::Uuid::new_v4().to_string(),
                signing_key_id: codec.key_id().into(),
                idle_expires_at: now_ms + 86400000,
                absolute_expires_at: now_ms + 172800000,
            },
        )
        .await
        .unwrap()
        .unwrap();
        assert!(
            UserSessionRepository::validate_context(
                &source.runtime(),
                id,
                session.id,
                epoch,
                codec.key_id(),
                now_ms
            )
            .await
            .unwrap()
            .is_some()
        );
        let access = codec.issue_access(id, session.id, epoch, now).unwrap();
        let mediator = codec
            .issue_mediator(id, session.id, epoch, now, now + 172800)
            .unwrap();
        let refresh = codec
            .issue_refresh(
                id,
                session.id,
                &session.current_refresh_jti,
                1,
                epoch,
                now,
                now + 172800,
            )
            .unwrap();
        assert_eq!(
            codec.decode_access(&access, now).unwrap().session_id,
            session.id
        );
        old.push((name.to_owned(), session, access, mediator, refresh));
    }
    source28::assert_boundary(&source);
    assert_eq!(
        source28::rows(
            &source,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_adjustment_receipt"
        ),
        ["1"]
    );
    assert!(source.runtime().close_and_drain().await.completed);
    let db_url = source.database_url();
    drop(
        StartupDatabaseConnection::establish_with_id_generator(
            db_url,
            Duration::from_secs(5),
            &generator,
        )
        .unwrap(),
    );
    let database = Arc::new(
        DatabaseRuntime::connect(
            db_url,
            2,
            DatabaseIoConfig::default(),
            Arc::clone(&generator),
        )
        .await
        .unwrap(),
    );
    let control = cyder_database::fx_rate::v2::FxRateRepositoryV2::control(&database)
        .await
        .unwrap();
    cyder_database::fx_rate::v2::FxRateRepositoryV2::toggle(
        &database,
        control.pair(),
        false,
        chrono::Utc::now().timestamp_millis(),
    )
    .await
    .unwrap();
    assert_eq!(digest(&source, IDENTITIES), identities);
    assert_eq!(digest(&source, KEYS), keys);
    assert_eq!(
        source28::rows(
            &source,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_adjustment_receipt"
        ),
        ["0"]
    );
    assert_eq!(
        source28::rows(
            &source,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction"
        ),
        ["0"]
    );
    let state = Arc::new(AppState::new(Arc::clone(&database), Arc::clone(&generator)).await);
    let router = create_application_router(
        Arc::clone(&state),
        Arc::new(ClientIdentityResolver::new(&CONFIG.client_identity)),
    )
    .with_state(Arc::clone(&state));
    for (name, session, access, mediator, refresh) in &old {
        assert_eq!(
            codec
                .decode_access(access, chrono::Utc::now().timestamp())
                .unwrap()
                .session_id,
            session.id,
            "still signed and unexpired"
        );
        assert_eq!(
            send(&router, request(Method::GET, "/api/me", Some(access), None))
                .await
                .0,
            StatusCode::UNAUTHORIZED,
            "old {name} access"
        );
        let mut renew = request(Method::POST, "/api/auth/access", None, None);
        renew
            .headers_mut()
            .insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
        renew.headers_mut().insert(
            header::COOKIE,
            format!("cyder_session_dev={mediator}").parse().unwrap(),
        );
        assert_eq!(
            send(&router, renew).await.0,
            StatusCode::UNAUTHORIZED,
            "old {name} browser refresh"
        );
        let claims = codec
            .decode_refresh(refresh, chrono::Utc::now().timestamp())
            .unwrap();
        assert!(matches!(
            UserSessionRepository::rotate_refresh(
                &database,
                claims.user_id,
                claims.session_id,
                &claims.refresh_jti,
                claims.refresh_generation,
                &claims.credential_epoch,
                codec.key_id(),
                uuid::Uuid::new_v4().to_string(),
                chrono::Utc::now().timestamp_millis(),
                now_ms + 86400000
            )
            .await
            .unwrap(),
            RefreshRotation::Invalid
        ));
    }
    let adjustment_path = format!("/api/admin/user/{USER}/wallet/adjustments");
    let old_body = json!({"operation_id":OLD_OPERATION,"operation":"ADD","amount_micros":250,"reason":"synthetic old command"});
    assert_eq!(
        send(
            &router,
            request(
                Method::POST,
                &adjustment_path,
                Some(&old[0].2),
                Some(old_body)
            )
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        source28::rows(
            &source,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_adjustment_receipt"
        ),
        ["0"]
    );
    let mut fresh = Vec::new();
    for name in ["admin", "cutover_manager", "cutover_user"] {
        let password = if name == "admin" {
            ADMIN_PASSWORD
        } else {
            USER_PASSWORD
        };
        let (status, login, _) = send(
            &router,
            request(
                Method::POST,
                "/api/auth/login/password",
                None,
                Some(json!({"username":name,"password":password})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "fresh {name} login");
        let access = login["data"]["access_token"].as_str().unwrap().to_owned();
        assert_eq!(
            send(
                &router,
                request(Method::GET, "/api/me", Some(&access), None)
            )
            .await
            .0,
            StatusCode::OK
        );
        fresh.push(access);
    }
    let mut key_request = request(Method::GET, "/ai/models", Some(API_SECRET), None);
    key_request
        .headers_mut()
        .insert(header::ACCEPT, "application/json".parse().unwrap());
    assert_eq!(
        send(&router, key_request).await.0,
        StatusCode::OK,
        "retained proxy Key remains usable"
    );
    let new_operation = uuid::Uuid::new_v4().to_string();
    assert_ne!(new_operation, OLD_OPERATION);
    let body = json!({"operation_id":new_operation,"operation":"ADD","amount_micros":1,"reason":"fresh explicit command"});
    for created in [true, false] {
        let (status, result, _) = send(
            &router,
            request(
                Method::POST,
                &adjustment_path,
                Some(&fresh[0]),
                Some(body.clone()),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "new adjustment");
        assert_eq!(result["data"]["created"], created);
        assert_eq!(result["data"]["applied_delta_picos"], "1000000");
    }
    assert_eq!(
        source28::rows(
            &source,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction"
        ),
        ["1"]
    );
    state.shutdown_persistence().await;
    assert!(database.close_and_drain().await.completed);
    drop(
        StartupDatabaseConnection::establish_with_id_generator(
            db_url,
            Duration::from_secs(5),
            &generator,
        )
        .unwrap(),
    );
    let database = Arc::new(
        DatabaseRuntime::connect(
            db_url,
            2,
            DatabaseIoConfig::default(),
            Arc::clone(&generator),
        )
        .await
        .unwrap(),
    );
    let state = Arc::new(AppState::new(Arc::clone(&database), generator).await);
    let router = create_application_router(
        Arc::clone(&state),
        Arc::new(ClientIdentityResolver::new(&CONFIG.client_identity)),
    )
    .with_state(Arc::clone(&state));
    for access in &fresh {
        assert_eq!(
            send(&router, request(Method::GET, "/api/me", Some(access), None))
                .await
                .0,
            StatusCode::OK,
            "routine restart retains new sessions"
        );
    }
    assert_eq!(
        source28::rows(
            &source,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction"
        ),
        ["1"]
    );
    let wallet = cyder_database::credit_account::v2::WalletRepositoryV2::get(&database, USER)
        .await
        .unwrap();
    assert_eq!(
        wallet.amounts().available(),
        1000000,
        "routine restart does not clear new money"
    );
    assert_eq!(digest(&source, IDENTITIES), identities);
    assert_eq!(digest(&source, KEYS), keys);
    state.shutdown_persistence().await;
    assert!(database.close_and_drain().await.completed);
}
