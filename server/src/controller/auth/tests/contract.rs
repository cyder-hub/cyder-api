use super::*;

#[tokio::test]
async fn auth_http_error_enums_have_stable_codes_statuses_and_retry_headers() {
    for (response, expected_retry_after) in [
        (LoginHttpError::SourceRateLimited(37).into_response(), "37"),
        (LoginHttpError::GlobalRateLimited(23).into_response(), "23"),
        (ManagerTotpHttpError::StepReplayed(19).into_response(), "19"),
        (ManagerTotpHttpError::StepStale(17).into_response(), "17"),
        (
            ManagerTotpHttpError::SourceRateLimited(13).into_response(),
            "13",
        ),
        (
            ManagerTotpHttpError::GlobalRateLimited(11).into_response(),
            "11",
        ),
    ] {
        assert_eq!(
            response
                .headers()
                .get(header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok()),
            Some(expected_retry_after)
        );
    }

    let cases = [
        (
            BootstrapHttpError::AlreadyInitialized.into_response(),
            409,
            1401,
            false,
        ),
        (
            BootstrapHttpError::InvalidRequest.into_response(),
            422,
            1402,
            false,
        ),
        (BootstrapHttpError::Busy.into_response(), 429, 1403, true),
        (
            BootstrapHttpError::Unavailable.into_response(),
            503,
            1404,
            false,
        ),
        (
            BootstrapHttpError::Storage.into_response(),
            503,
            1405,
            false,
        ),
        (
            LoginHttpError::Uninitialized.into_response(),
            409,
            1411,
            false,
        ),
        (
            LoginHttpError::InvalidPassword.into_response(),
            401,
            1412,
            false,
        ),
        (LoginHttpError::Busy.into_response(), 429, 1413, true),
        (
            LoginHttpError::SourceRateLimited(37).into_response(),
            429,
            1417,
            true,
        ),
        (
            LoginHttpError::GlobalRateLimited(23).into_response(),
            429,
            1418,
            true,
        ),
        (
            LoginHttpError::Unavailable.into_response(),
            503,
            1414,
            false,
        ),
        (LoginHttpError::Storage.into_response(), 503, 1415, false),
        (
            LoginHttpError::InvalidRequest.into_response(),
            422,
            1416,
            false,
        ),
        (
            LoginHttpError::ManagerTotpUnavailable.into_response(),
            503,
            1479,
            false,
        ),
        (
            ManagerTotpHttpError::Required.into_response(),
            428,
            1471,
            false,
        ),
        (
            ManagerTotpHttpError::Invalid.into_response(),
            401,
            1472,
            false,
        ),
        (
            ManagerTotpHttpError::StepReplayed(19).into_response(),
            409,
            1473,
            true,
        ),
        (
            ManagerTotpHttpError::StepStale(17).into_response(),
            409,
            1474,
            true,
        ),
        (
            ManagerTotpHttpError::SourceRateLimited(13).into_response(),
            429,
            1475,
            true,
        ),
        (
            ManagerTotpHttpError::GlobalRateLimited(11).into_response(),
            429,
            1476,
            true,
        ),
        (
            ManagerTotpHttpError::ChallengeInvalidOrExpired.into_response(),
            401,
            1477,
            false,
        ),
        (
            ManagerTotpHttpError::ChallengeAttemptsExhausted.into_response(),
            429,
            1478,
            false,
        ),
        (
            ManagerTotpHttpError::Unavailable.into_response(),
            503,
            1479,
            false,
        ),
        (
            ManagerTotpHttpError::StateConflict.into_response(),
            409,
            1480,
            false,
        ),
        (
            ManagerTotpHttpError::CurrentPasswordInvalid.into_response(),
            401,
            1481,
            false,
        ),
        (
            ManagerTotpHttpError::RecoveryCredentialsInvalid.into_response(),
            401,
            1482,
            false,
        ),
        (ManagerTotpHttpError::Busy.into_response(), 429, 1483, true),
        (
            ManagerTotpHttpError::Storage.into_response(),
            503,
            1484,
            false,
        ),
        (
            ManagerTotpHttpError::RequestInvalid.into_response(),
            422,
            1485,
            false,
        ),
        (
            RotatePasswordHttpError::InvalidCurrentPassword.into_response(),
            401,
            1421,
            false,
        ),
        (
            RotatePasswordHttpError::InvalidNewPassword.into_response(),
            422,
            1422,
            false,
        ),
        (
            RotatePasswordHttpError::SamePassword.into_response(),
            422,
            1423,
            false,
        ),
        (
            RotatePasswordHttpError::Busy.into_response(),
            429,
            1424,
            true,
        ),
        (
            RotatePasswordHttpError::EpochConflict.into_response(),
            409,
            1425,
            false,
        ),
        (
            RotatePasswordHttpError::Unavailable.into_response(),
            503,
            1426,
            false,
        ),
        (AccessHttpError::Invalid.into_response(), 401, 1441, false),
        (
            AccessHttpError::Unavailable.into_response(),
            503,
            1443,
            false,
        ),
        (AccessHttpError::Replay.into_response(), 401, 1444, false),
        (
            LogoutHttpError::InvalidCredential.into_response(),
            401,
            1433,
            false,
        ),
        (
            LogoutHttpError::Unavailable.into_response(),
            503,
            1451,
            false,
        ),
        (
            AccessGuardError::MissingAuthorization.into_response(),
            401,
            1431,
            false,
        ),
        (
            AccessGuardError::InvalidToken.into_response(),
            401,
            1432,
            false,
        ),
        (
            AccessGuardError::CredentialMismatch.into_response(),
            401,
            1433,
            false,
        ),
        (
            AccessGuardError::CredentialUnavailable.into_response(),
            503,
            1434,
            false,
        ),
        (
            AccessGuardError::SessionInvalid.into_response(),
            401,
            1435,
            false,
        ),
        (
            AccessGuardError::SessionUnavailable.into_response(),
            503,
            1436,
            false,
        ),
    ];

    for (response, expected_status, expected_code, retry) in cases {
        assert_eq!(response.status().as_u16(), expected_status);
        assert_eq!(response.headers().contains_key(header::RETRY_AFTER), retry);
        let body = response_json(response).await;
        assert_eq!(body["code"].as_u64(), Some(expected_code));
    }
}

#[test]
fn manager_auth_openapi_matches_routes_dtos_and_error_codes() {
    let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
        "../../../../../docs/openapi/manager-auth.openapi.yaml"
    ))
    .expect("manager auth OpenAPI should parse");
    assert_eq!(document["openapi"].as_str(), Some("3.1.0"));
    assert_eq!(document["info"]["version"].as_str(), Some("1.0.0-pre.6"));
    assert_eq!(
        document["x-cyder-default-cache-control"].as_str(),
        Some("no-store")
    );
    assert_eq!(
        document["x-cyder-refresh-family"]["browserVisible"].as_bool(),
        Some(false)
    );
    assert_eq!(
        document["x-cyder-mediator-cookie"]["productionName"].as_str(),
        Some("__Secure-cyder_manager_session")
    );
    assert_eq!(
        document["x-cyder-mediator-cookie"]["loopbackDevelopmentName"].as_str(),
        Some("cyder_manager_session_dev")
    );
    assert_eq!(
        document["x-cyder-access-guard-error-codes"]
            .as_sequence()
            .expect("access guard codes should be a sequence")
            .iter()
            .map(|value| value.as_u64().expect("access guard code should be numeric"))
            .collect::<Vec<_>>(),
        vec![1431, 1432, 1433, 1434, 1435, 1436]
    );

    let expected = [
        ("/ai/manager/api/auth/bootstrap/status", "get", vec![1404]),
        (
            "/ai/manager/api/auth/bootstrap",
            "post",
            vec![1401, 1402, 1403, 1404, 1405, 1461],
        ),
        (
            "/ai/manager/api/auth/login/password",
            "post",
            vec![1411, 1412, 1413, 1414, 1415, 1416, 1417, 1418, 1461, 1479],
        ),
        (
            "/ai/manager/api/auth/login/totp",
            "post",
            vec![
                1461, 1472, 1473, 1474, 1475, 1476, 1477, 1478, 1479, 1480, 1483, 1484, 1485,
            ],
        ),
        (
            "/ai/manager/api/auth/reauth",
            "post",
            vec![
                1431, 1432, 1433, 1434, 1435, 1436, 1441, 1461, 1472, 1473, 1474, 1475, 1476, 1479,
                1480, 1481, 1483, 1484, 1485, 1492,
            ],
        ),
        (
            "/ai/manager/api/auth/recovery/start",
            "post",
            vec![1461, 1475, 1476, 1479, 1482, 1483, 1484, 1485],
        ),
        (
            "/ai/manager/api/auth/recovery/confirm",
            "post",
            vec![
                1461, 1472, 1473, 1474, 1475, 1476, 1477, 1478, 1479, 1480, 1483, 1484, 1485,
            ],
        ),
        (
            "/ai/manager/api/auth/totp/status",
            "get",
            vec![1431, 1432, 1433, 1434, 1435, 1436, 1441, 1461, 1479, 1480],
        ),
        (
            "/ai/manager/api/auth/totp/enroll/start",
            "post",
            vec![
                1431, 1432, 1433, 1434, 1435, 1436, 1441, 1461, 1475, 1476, 1479, 1480, 1481, 1483,
                1484, 1485,
            ],
        ),
        (
            "/ai/manager/api/auth/totp/enroll/confirm",
            "post",
            vec![
                1431, 1432, 1433, 1434, 1435, 1436, 1441, 1461, 1472, 1473, 1474, 1475, 1476, 1477,
                1478, 1479, 1480, 1483, 1484, 1485,
            ],
        ),
        (
            "/ai/manager/api/auth/totp/replace/start",
            "post",
            vec![
                1431, 1432, 1433, 1434, 1435, 1436, 1441, 1461, 1471, 1472, 1473, 1474, 1475, 1476,
                1479, 1480, 1481, 1483, 1484, 1485,
            ],
        ),
        (
            "/ai/manager/api/auth/totp/replace/confirm",
            "post",
            vec![
                1431, 1432, 1433, 1434, 1435, 1436, 1441, 1461, 1472, 1473, 1474, 1475, 1476, 1477,
                1478, 1479, 1480, 1483, 1484, 1485,
            ],
        ),
        (
            "/ai/manager/api/auth/totp/disable",
            "post",
            vec![
                1431, 1432, 1433, 1434, 1435, 1436, 1441, 1461, 1471, 1472, 1473, 1474, 1475, 1476,
                1479, 1480, 1481, 1483, 1484, 1485,
            ],
        ),
        (
            "/ai/manager/api/auth/password/rotate",
            "post",
            vec![
                1421, 1422, 1423, 1424, 1425, 1426, 1431, 1432, 1433, 1434, 1435, 1436, 1441, 1461,
                1471, 1472, 1473, 1474, 1475, 1476, 1479, 1480, 1484, 1485,
            ],
        ),
        (
            "/ai/manager/api/auth/access",
            "post",
            vec![1441, 1443, 1444, 1461],
        ),
        ("/ai/manager/api/auth/logout", "post", vec![1451, 1461]),
        (
            "/ai/manager/api/auth/logout_all",
            "post",
            vec![
                1431, 1432, 1433, 1434, 1435, 1436, 1441, 1461, 1471, 1472, 1473, 1474, 1475, 1476,
                1479, 1480, 1481, 1483, 1484, 1485,
            ],
        ),
    ];
    for (path, method, error_codes) in expected {
        let operation = &document["paths"][path][method];
        assert!(
            operation.is_mapping(),
            "operation should exist for {method} {path}"
        );
        let actual = operation["x-cyder-error-codes"]
            .as_sequence()
            .expect("error code extension should be a sequence")
            .iter()
            .map(|value| value.as_u64().expect("error code should be numeric"))
            .collect::<Vec<_>>();
        assert_eq!(actual, error_codes);
    }

    assert_eq!(
        document["components"]["schemas"]["PasswordRequest"]["required"]
            .as_sequence()
            .expect("password required fields")
            .len(),
        1
    );
    assert_eq!(
        document["components"]["schemas"]["RotatePasswordRequest"]["required"]
            .as_sequence()
            .expect("rotate required fields")
            .len(),
        2
    );
    assert!(
        document["paths"]["/ai/manager/api/auth/login"].is_null(),
        "removed single-stage login route must not exist"
    );
    assert!(
        document["paths"]["/ai/manager/api/auth/refresh_token"].is_null(),
        "legacy public refresh route must not exist"
    );
    assert!(
        document["components"]["securitySchemes"]["managerRefreshToken"].is_null(),
        "legacy refresh security scheme must not exist"
    );
    assert_eq!(
        document["components"]["schemas"]["AuthAccess"]["required"]
            .as_sequence()
            .expect("AuthAccess required fields")
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect::<Vec<_>>(),
        vec!["access_token", "totp_state", "reauth"]
    );
    assert!(
        document["components"]["schemas"]["AuthAccess"]["properties"]["refresh_token"].is_null()
    );
    assert_eq!(
        document["components"]["schemas"]["TotpCode"]["pattern"].as_str(),
        Some("^[0-9]{6}$")
    );
    assert_eq!(
        document["components"]["parameters"]["ManagerTotpCode"]["name"].as_str(),
        Some("X-Cyder-TOTP-Code")
    );
    assert_eq!(
        document["components"]["parameters"]["SensitiveManagerTotpCode"]["required"].as_bool(),
        Some(false)
    );
    assert_eq!(
        document["x-cyder-secret-governance-reauth"]["fixedLifetimeSeconds"].as_u64(),
        Some(SECRET_GOVERNANCE_REAUTH_TTL_SEC as u64)
    );
    assert_eq!(
        document["components"]["schemas"]["ManagerReauthStatus"]["properties"]["scope"]["const"]
            .as_str(),
        Some("secret_governance")
    );
    assert_eq!(
        document["components"]["schemas"]["ManagerReauthRequest"]["discriminator"]["propertyName"]
            .as_str(),
        Some("method")
    );
    assert_eq!(
        document["x-cyder-auth-body-limit-bytes"].as_u64(),
        Some(AUTH_BODY_LIMIT_BYTES as u64)
    );
    assert_eq!(
        document["paths"]["/ai/manager/api/auth/login/password"]["post"]["responses"]["200"]
            ["$ref"]
            .as_str(),
        Some("#/components/responses/LoginPasswordResult")
    );
    assert_eq!(
        document["paths"]["/ai/manager/api/auth/recovery/start"]["post"]["responses"]["200"]
            ["$ref"]
            .as_str(),
        Some("#/components/responses/RecoverySetupWithMediatorCookieDeletion")
    );
    assert_eq!(
        document["paths"]["/ai/manager/api/auth/logout"]["post"]["responses"]["200"]["$ref"]
            .as_str(),
        Some("#/components/responses/EmptyWithMediatorCookieDeletion")
    );
    assert_eq!(
        document["paths"]["/ai/manager/api/auth/logout_all"]["post"]["responses"]["200"]["$ref"]
            .as_str(),
        Some("#/components/responses/LogoutAllWithMediatorCookieDeletion")
    );
    assert_eq!(
        document["paths"]["/ai/manager/api/auth/logout_all"]["post"]["requestBody"]["content"]
            ["application/json"]["schema"]["$ref"]
            .as_str(),
        Some("#/components/schemas/CurrentPasswordRequest")
    );
}
