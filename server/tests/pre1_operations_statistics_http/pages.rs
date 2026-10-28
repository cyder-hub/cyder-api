use super::*;
use diesel::{RunQueryDsl, sql_types::BigInt};

#[derive(diesel::QueryableByName)]
struct Scalar {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

fn scalar(db: &str, sql: String) -> i64 {
    let mut connection = diesel::SqliteConnection::establish(db).unwrap();
    diesel::sql_query(sql)
        .get_result::<Scalar>(&mut connection)
        .unwrap()
        .value
}

fn source_scope(range: &Value, filters: &Value) -> String {
    let mut scope = format!(
        "r.received_at>={} AND r.received_at<{}",
        range["start_ms"].as_i64().unwrap(),
        range["end_ms"].as_i64().unwrap()
    );
    for (field, column) in [
        ("user_id", "r.user_id"),
        ("api_key_id", "r.api_key_id"),
        ("primary_model_id", "r.model_id"),
        ("physical_model_id", "r.model_id"),
        ("provider_id", "r.provider_id"),
    ] {
        if let Some(value) = filters[field].as_str() {
            let id = value.parse::<i64>().unwrap();
            scope.push_str(&format!(" AND {column}={id}"));
        }
    }
    if filters["source"] == "FORMAL_DIAGNOSTIC" {
        scope.push_str(" AND r.request_source='ADMIN_DIAGNOSTIC'");
    }
    scope
}

fn verify_period(db: &str, period: &Value, view: &str, filters: &Value, details: bool) {
    let scope = source_scope(&period["range"], filters);
    let from = format!(
        "FROM request_record r JOIN request_record_data d ON d.request_record_id=r.record_id WHERE {scope}"
    );
    let expected = scalar(db, format!("SELECT COUNT(*) AS value {from}"));
    let totals = &period["totals"];
    assert_eq!(
        totals["requests"]["total"],
        expected.to_string(),
        "source scope {scope}"
    );
    for (field, status) in [
        ("success", "SUCCESS"),
        ("error", "ERROR"),
        ("cancelled", "CANCELLED"),
    ] {
        assert_eq!(
            totals["requests"][field],
            scalar(
                db,
                format!("SELECT COUNT(*) AS value {from} AND r.status='{status}'")
            )
            .to_string()
        );
    }
    // The production diagnostic fixture has one actual PRIMARY component per root.
    assert_eq!(totals["owner_count"], expected.to_string());
    let output = scalar(
        db,
        format!("SELECT COALESCE(SUM(d.known_output_tokens),0) AS value {from}"),
    );
    if view == "COMPONENT" && !details {
        assert_eq!(totals["tokens"]["output"]["known_samples"], "0");
        assert_eq!(totals["tokens"]["output"]["unknown_samples"], "0");
    } else {
        assert_eq!(totals["tokens"]["output"]["known_sum"], output.to_string());
    }
    let quality = &totals["quality"];
    assert_eq!(quality["scope"], "PARENT_REQUEST");
    assert!(quality.get("combination_ttft").is_none());
    if view == "REQUEST" {
        let count = scalar(
            db,
            format!(
                "SELECT COUNT(*) AS value {from} AND r.status='SUCCESS' AND r.total_duration_ms>=0"
            ),
        );
        let duration = scalar(
            db,
            format!(
                "SELECT COALESCE(SUM(r.total_duration_ms),0) AS value {from} AND r.status='SUCCESS' AND r.total_duration_ms>=0"
            ),
        );
        assert_eq!(
            quality["total_duration"]["valid_samples"],
            count.to_string()
        );
        assert_eq!(quality["total_duration"]["sum_ms"], duration.to_string());
        assert_eq!(
            quality["ttft"]["valid_samples"], "0",
            "actual non-streaming roots have no streaming TTFT"
        );
    } else {
        assert!(totals["wallet"].is_null() && totals["wallet_usd"].is_object());
        assert_eq!(quality["total_duration"]["valid_samples"], "0");
        assert_eq!(
            quality["ttft"]["valid_samples"], "0",
            "tool latency is never invented"
        );
    }
    let trend_total: u64 = period["trend"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| {
            v["totals"]["requests"]["total"]
                .as_str()
                .unwrap()
                .parse::<u64>()
                .unwrap()
        })
        .sum();
    assert_eq!(trend_total, expected as u64);
}

pub(super) async fn verify(
    router: &Router,
    db: &str,
    actor: &str,
    range: &Value,
    definition: &Value,
    filters: Value,
) {
    for view in ["REQUEST", "COMPONENT"] {
        for grouping in ["PHYSICAL", "LOGICAL"] {
            let payload = json!({"range":range,"view":view,"grouping":grouping,"filters":filters,"model_page":{"limit":1},"order":"REQUESTS","include_usage_details":true,"expected_definition":definition});
            let mut reference = None;
            for metric in ["VALUATION", "COST", "WALLET_DEBIT"] {
                let mut input = payload.clone();
                input["metric"] = json!(metric);
                let (status, response, no_store) = send(
                    router,
                    request(
                        Method::POST,
                        "/api/admin/statistics/usage",
                        Some(actor),
                        Some(input),
                    ),
                )
                .await;
                assert_eq!(status, StatusCode::OK, "{response}");
                assert!(no_store);
                assert_wire("PageEnvelope", &response);
                let page = &response["data"];
                assert_eq!(page["view"], view);
                assert_eq!(page["grouping"], grouping);
                assert_eq!(page["definition"], *definition);
                verify_period(
                    db,
                    &page["current"],
                    view,
                    &filters,
                    page["include_usage_details"].as_bool().unwrap(),
                );
                verify_period(
                    db,
                    &page["previous"],
                    view,
                    &filters,
                    page["include_usage_details"].as_bool().unwrap(),
                );
                assert_eq!(
                    page["previous"]["range"]["end_ms"],
                    page["current"]["range"]["start_ms"]
                );
                assert!(
                    page["current"]["trend"].as_array().unwrap().len()
                        + page["previous"]["trend"].as_array().unwrap().len()
                        <= 1000
                );
                assert_eq!(page["models"]["total"], 1);
                let row = &page["models"]["items"][0];
                assert_eq!(
                    row["current"], page["current"]["totals"],
                    "one group includes the same actual request set"
                );
                if grouping == "PHYSICAL" {
                    assert_eq!(
                        row["group"],
                        json!({"kind":"PHYSICAL","id":filters["physical_model_id"]})
                    );
                } else {
                    assert_eq!(row["group"], json!({"kind":"PHYSICAL_DIRECT","id":null}));
                }
                assert!(page["comparison"]["comparable"].as_bool().unwrap());
                assert!(page["current"]["query_complete"].as_bool().unwrap());
                assert!(page.get("snapshot_revision").is_none());
                assert!(page["current"].get("projection").is_none());
                assert!(page["comparison"]["requests"]["relative"].is_null());
                assert_eq!(
                    page["comparison"]["requests"]["unavailable"],
                    "ZERO_BASELINE"
                );
                if let Some(old) = &reference {
                    assert_eq!(
                        &page["current"]["totals"], old,
                        "selected measure cannot change base totals"
                    );
                }
                reference = Some(page["current"]["totals"].clone());
            }
            let mut offset = payload.clone();
            offset["model_page"]["offset"] = json!(100);
            let (status, page, _) = send(
                router,
                request(
                    Method::POST,
                    "/api/admin/statistics/usage",
                    Some(actor),
                    Some(offset),
                ),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{page}");
            assert_eq!(page["data"]["models"]["items"], json!([]));
            assert_eq!(page["data"]["models"]["total"], 1);
            assert_eq!(page["data"]["current"]["totals"], reference.unwrap());
            let (status, home, no_store) = send(
                router,
                request(
                    Method::POST,
                    "/api/admin/statistics/home",
                    Some(actor),
                    Some(json!({"view":view,"grouping":grouping,"model_page":if view=="REQUEST" {json!({})} else {json!({"offset":0})},"expected_definition":definition})),
                ),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{home}");
            assert!(no_store);
            assert_wire("PageEnvelope", &home);
            verify_period(
                db,
                &home["data"]["current"],
                view,
                &json!({}),
                home["data"]["include_usage_details"].as_bool().unwrap(),
            );
            verify_period(
                db,
                &home["data"]["previous"],
                view,
                &json!({}),
                home["data"]["include_usage_details"].as_bool().unwrap(),
            );
            assert_eq!(home["data"]["models"]["limit"], 5);
            assert_eq!(
                home["data"]["resources"],
                json!({
                    "providers": scalar(db, "SELECT COUNT(*) AS value FROM provider WHERE deleted_at IS NULL".into()),
                    "models": scalar(db, "SELECT COUNT(*) AS value FROM model WHERE deleted_at IS NULL".into()),
                    "logical_models": scalar(db, "SELECT COUNT(*) AS value FROM logical_model WHERE deleted_at IS NULL".into()),
                    "rate_cards": scalar(db, "SELECT COUNT(*) AS value FROM rate_card WHERE archived_at IS NULL".into()),
                    "user_groups": scalar(db, "SELECT COUNT(*) AS value FROM user_group WHERE deleted_at IS NULL".into()),
                    "users": scalar(db, "SELECT COUNT(*) AS value FROM users".into()),
                    "enabled_users": scalar(db, "SELECT COUNT(*) AS value FROM users WHERE is_enabled=TRUE".into())
                })
            );
        }
    }
    for filters in [
        json!({"physical_model_id":filters["physical_model_id"],"provider_id":i64::MAX.to_string()}),
        json!({"api_key_id":i64::MAX.to_string()}),
        json!({"source":"TRAFFIC"}),
        json!({"source":"UNKNOWN"}),
        json!({"failure_category":"NETWORK"}),
        json!({"status":"ERROR"}),
    ] {
        let (status, page, _) = send(
            router,
            request(
                Method::POST,
                "/api/admin/statistics/usage",
                Some(actor),
                Some(json!({"range":range,"filters":filters})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(page["data"]["current"]["totals"]["requests"]["total"], "0");
    }
    for (path, payload) in [
        ("/api/admin/statistics/usage", json!({"range":range})),
        ("/api/admin/statistics/home", json!({})),
    ] {
        assert_eq!(
            send(
                router,
                request(Method::POST, path, Some(actor), Some(payload.clone()))
            )
            .await
            .0,
            StatusCode::OK
        );
        let mut prior = payload;
        prior["expected_definition"] =
            json!({"statistics_epoch":2,"quality_version":1,"histogram_version":1});
        let (status, conflict, _) = send(
            router,
            request(Method::POST, path, Some(actor), Some(prior)),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
        assert_eq!(conflict["code"], 1260);
        assert_eq!(conflict["symbol"], "STATISTICS_DEFINITION_CONFLICT");
        assert_eq!(conflict["definition"], *definition);
    }
    for (path, payload) in [
        (
            "/api/admin/statistics/usage",
            json!({"range":range,"filters":{"wallet_filters":{}}}),
        ),
        (
            "/api/admin/statistics/usage",
            json!({"range":range,"filters":{"cost_filters":{}}}),
        ),
        (
            "/api/admin/statistics/usage",
            json!({"range":range,"filters":{"model_id":"1","physical_model_id":"1"}}),
        ),
        (
            "/api/admin/statistics/usage",
            json!({"range":range,"model_page":{"limit":101}}),
        ),
        (
            "/api/admin/statistics/home",
            json!({"metric":"WALLET_DEBIT"}),
        ),
        (
            "/api/admin/statistics/home",
            json!({"filters":{"user_id":"1"}}),
        ),
    ] {
        let (status, response, _) = send(
            router,
            request(Method::POST, path, Some(actor), Some(payload)),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{response}");
    }
}

pub(super) fn assert_references(document: &serde_yaml::Value) {
    fn walk(value: &serde_yaml::Value, document: &serde_yaml::Value) {
        if let Some(mapping) = value.as_mapping() {
            if let Some(reference) = value["$ref"].as_str() {
                let target = reference.strip_prefix("#/components/").unwrap();
                let mut node = &document["components"];
                for part in target.split('/') {
                    node = &node[part];
                }
                assert!(!node.is_null(), "unresolved reference {reference}");
            }
            for v in mapping.values() {
                walk(v, document);
            }
        } else if let Some(sequence) = value.as_sequence() {
            for v in sequence {
                walk(v, document);
            }
        }
    }
    walk(document, document);
}

pub(super) fn assert_wire(name: &str, value: &Value) {
    let document: Value = serde_json::to_value(
        serde_yaml::from_str::<serde_yaml::Value>(include_str!(
            "../../../docs/openapi/manager-statistics.openapi.yaml"
        ))
        .unwrap(),
    )
    .unwrap();
    validate(
        &document["components"]["schemas"][name],
        value,
        &document,
        "$",
    )
    .unwrap_or_else(|error| panic!("{name}: {error}"));
}

// Check the structural keywords used by these closed response DTOs against real HTTP output.
fn validate(schema: &Value, value: &Value, document: &Value, path: &str) -> Result<(), String> {
    let error = || format!("{path}: schema {schema}, value {value}");
    if let Some(reference) = schema["$ref"].as_str() {
        return validate(
            document
                .pointer(reference.strip_prefix('#').unwrap())
                .ok_or_else(error)?,
            value,
            document,
            path,
        );
    }
    if let Some(variants) = schema["oneOf"].as_array() {
        if variants
            .iter()
            .filter(|s| validate(s, value, document, path).is_ok())
            .count()
            != 1
        {
            return Err(error());
        }
    }
    if let Some(expected) = schema.get("const") {
        if value != expected {
            return Err(error());
        }
    }
    if let Some(allowed) = schema["enum"].as_array() {
        if !allowed.contains(value) {
            return Err(error());
        }
    }
    let matches = |kind: &str| match kind {
        "null" => value.is_null(),
        "string" => value.is_string(),
        "integer" => value.as_i64().is_some() || value.as_u64().is_some(),
        "boolean" => value.is_boolean(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        _ => false,
    };
    if let Some(kind) = schema["type"].as_str() {
        if !matches(kind) {
            return Err(error());
        }
    }
    if let Some(kinds) = schema["type"].as_array() {
        if !kinds.iter().any(|k| matches(k.as_str().unwrap())) {
            return Err(error());
        }
    }
    if let Some(object) = value.as_object() {
        if let Some(required) = schema["required"].as_array() {
            for key in required {
                if !object.contains_key(key.as_str().unwrap()) {
                    return Err(error());
                }
            }
        }
        for (key, v) in object {
            if let Some(s) = schema["properties"].get(key) {
                validate(s, v, document, &format!("{path}.{key}"))?;
            } else if schema["additionalProperties"] == false {
                return Err(error());
            } else if schema["additionalProperties"].is_object() {
                validate(
                    &schema["additionalProperties"],
                    v,
                    document,
                    &format!("{path}.{key}"),
                )?;
            }
        }
    }
    if let Some(array) = value.as_array() {
        if let Some(max) = schema["maxItems"].as_u64() {
            if array.len() as u64 > max {
                return Err(error());
            }
        }
        if let Some(item) = schema.get("items") {
            for (i, v) in array.iter().enumerate() {
                validate(item, v, document, &format!("{path}[{i}]"))?;
            }
        }
    }
    if let Some(number) = value.as_f64() {
        if schema["minimum"].as_f64().is_some_and(|min| number < min)
            || schema["maximum"].as_f64().is_some_and(|max| number > max)
        {
            return Err(error());
        }
    }
    if let Some(text) = value.as_str() {
        if schema["maxLength"]
            .as_u64()
            .is_some_and(|max| text.len() as u64 > max)
        {
            return Err(error());
        }
        if let Some(pattern) = schema["pattern"].as_str() {
            let digits = if pattern.starts_with("^-?") {
                text.strip_prefix('-').unwrap_or(text)
            } else {
                text
            };
            if digits.is_empty()
                || !digits.bytes().all(|b| b.is_ascii_digit())
                || (digits.len() > 1 && digits.starts_with('0'))
                || (pattern == "^[1-9][0-9]*$" && digits == "0")
            {
                return Err(error());
            }
        }
    }
    Ok(())
}
