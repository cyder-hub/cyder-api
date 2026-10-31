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

fn verify_summary(db: &str, summary: &Value, range: &Value, filters: &Value) {
    let scope = source_scope(range, filters);
    let from = format!(
        "FROM request_record r JOIN request_record_data d ON d.request_record_id=r.record_id WHERE {scope}"
    );
    assert_eq!(
        summary["requests"]["total"],
        scalar(db, format!("SELECT COUNT(*) AS value {from}")).to_string()
    );
    for (field, status) in [
        ("success", "SUCCESS"),
        ("error", "ERROR"),
        ("cancelled", "CANCELLED"),
    ] {
        assert_eq!(
            summary["requests"][field],
            scalar(
                db,
                format!("SELECT COUNT(*) AS value {from} AND r.status='{status}'")
            )
            .to_string()
        );
    }
    assert_eq!(
        summary["usage"]["output"]["known_sum"],
        scalar(
            db,
            format!("SELECT COALESCE(SUM(d.primary_output_tokens),0) AS value {from}")
        )
        .to_string()
    );
    for (field, predicate, original, currency) in [
        (
            "pricing",
            "1=1",
            "primary_amount_picos",
            "primary_pricing_currency_code",
        ),
        (
            "cost",
            "(d.accounting_flags & 1)<>0",
            "primary_amount_picos",
            "primary_pricing_currency_code",
        ),
        (
            "wallet",
            "d.primary_wallet_amount_picos>0",
            "primary_wallet_amount_picos",
            "wallet_currency_code",
        ),
    ] {
        let amounts = summary["money"][field].as_array().unwrap();
        let usd = amounts
            .iter()
            .map(|v| {
                v["usd_amount_picos"]
                    .as_str()
                    .unwrap()
                    .parse::<i64>()
                    .unwrap()
            })
            .sum::<i64>();
        assert_eq!(
            usd,
            scalar(
                db,
                format!(
                    "SELECT COALESCE(SUM(d.primary_usd_amount_picos),0) AS value {from} AND {predicate}"
                )
            )
        );
        for row in amounts {
            let currency = row["currency"].as_str().unwrap();
            assert!(["USD", "CNY"].contains(&currency));
            assert_eq!(row["amount_picos"],scalar(db,format!("SELECT COALESCE(SUM(d.{original}),0) AS value {from} AND {predicate} AND d.{currency_column}='{currency}'",currency_column=match field {"wallet"=>"wallet_currency_code",_=>"primary_pricing_currency_code"})).to_string());
        }
        let _ = currency;
    }
}
pub(super) async fn verify(
    router: &Router,
    db: &str,
    actor: &str,
    anchor: i64,
    definition: &Value,
    filters: Value,
) {
    let common = json!({"time":{"kind":"PRESET","preset":"LAST_TWENTY_FOUR_HOURS"},"as_of_ms":anchor,"filters":filters,"expected_definition":definition});
    for view in ["REQUEST", "COMPONENT"] {
        let mut input = common.clone();
        input["view"] = json!(view);
        let (status, current, no_store) = send(
            router,
            request(
                Method::POST,
                "/api/admin/statistics/current",
                Some(actor),
                Some(input.clone()),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{current}");
        assert!(no_store);
        assert_wire("CurrentEnvelope", &current);
        let data = &current["data"];
        assert_eq!(data["view"], view);
        assert_eq!(data["definition"], *definition);
        verify_summary(db, &data["summary"], &data["time"]["current"], &filters);
        assert_eq!(data["performance"].is_null(), view == "COMPONENT");
        let trend = data["trend"].as_array().unwrap();
        assert!(trend.len() <= 1000);
        assert_eq!(
            trend
                .iter()
                .map(|b| b["summary"]["requests"]["total"]
                    .as_str()
                    .unwrap()
                    .parse::<u64>()
                    .unwrap())
                .sum::<u64>()
                .to_string(),
            data["summary"]["requests"]["total"]
        );
        let (status, previous, _) = send(
            router,
            request(
                Method::POST,
                "/api/admin/statistics/previous",
                Some(actor),
                Some(input.clone()),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{previous}");
        assert_wire("PreviousEnvelope", &previous);
        verify_summary(
            db,
            &previous["data"]["summary"],
            &data["time"]["previous"],
            &filters,
        );
        assert!(
            previous["data"].get("trend").is_none()
                && previous["data"].get("performance").is_none()
        );
        for grouping in ["PROVIDER", "PHYSICAL", "LOGICAL"] {
            for order in ["REQUESTS", "TOTAL_TOKENS", "PRICING", "COST", "WALLET"] {
                for direction in ["ASC", "DESC"] {
                    let mut model = input.clone();
                    model["grouping"] = json!(grouping);
                    model["order"] = json!(order);
                    model["direction"] = json!(direction);
                    model["page"] = json!({"limit":20});
                    let (status, models, _) = send(
                        router,
                        request(
                            Method::POST,
                            "/api/admin/statistics/models",
                            Some(actor),
                            Some(model.clone()),
                        ),
                    )
                    .await;
                    assert_eq!(status, StatusCode::OK, "{models}");
                    assert_wire("ModelsEnvelope", &models);
                    assert_eq!(models["data"]["total"], "1");
                    assert_eq!(models["data"]["items"][0]["current"], data["summary"]);
                    assert!(
                        models["data"].get("summary").is_none()
                            && models["data"].get("trend").is_none()
                    );
                    model["page"]["offset"] = json!(100);
                    let (status, page, _) = send(
                        router,
                        request(
                            Method::POST,
                            "/api/admin/statistics/models",
                            Some(actor),
                            Some(model),
                        ),
                    )
                    .await;
                    assert_eq!(status, StatusCode::OK);
                    assert_eq!(page["data"]["total"], "1");
                    assert_eq!(page["data"]["items"], json!([]));
                }
            }
        }
        let (status, analysis, _) = send(
            router,
            request(
                Method::POST,
                "/api/admin/statistics/analysis",
                Some(actor),
                Some(input),
            ),
        )
        .await;
        assert_eq!(
            status,
            if view == "REQUEST" {
                StatusCode::OK
            } else {
                StatusCode::BAD_REQUEST
            },
            "{analysis}"
        );
        if view == "REQUEST" {
            assert_wire("AnalysisEnvelope", &analysis);
            assert_eq!(analysis["data"]["quality"]["ttft"]["valid_samples"], "0");
            let range = &data["time"]["current"];
            let scope = source_scope(range, &filters);
            assert_eq!(analysis["data"]["quality"]["total_duration"]["sum_ms"],scalar(db,format!("SELECT COALESCE(SUM(r.total_duration_ms),0) AS value FROM request_record r WHERE {scope} AND r.status='SUCCESS'")).to_string());
        }
    }
    for (path, name, body) in [
        ("overview", "OverviewEnvelope", None),
        ("today", "HomeEnvelope", Some(json!({"as_of_ms":anchor}))),
        ("lifetime", "HomeEnvelope", Some(json!({"as_of_ms":anchor}))),
    ] {
        let (status, result, no_store) = send(
            router,
            request(
                if body.is_some() {
                    Method::POST
                } else {
                    Method::GET
                },
                &format!("/api/admin/statistics/{path}"),
                Some(actor),
                body,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{result}");
        assert!(no_store);
        assert_wire(name, &result);
        assert!(
            result["data"].get("models").is_none()
                && result["data"].get("trend").is_none()
                && result["data"].get("performance").is_none()
        );
    }
    let custom = json!({"kind":"CUSTOM","start_local":"2026-01-01T00:00:00","end_local":"2026-01-02T00:00:00"});
    for (path, body) in [
        ("previous", json!({"time":custom})),
        ("current", json!({"metric":"COST"})),
        ("current", json!({"include_usage_details":true})),
        ("models", json!({"page":{"limit":5}})),
        ("current", json!({"range":{"start_ms":0,"end_ms":1000}})),
        ("today", json!({"view":"COMPONENT"})),
        ("lifetime", json!({"time":custom})),
    ] {
        let (status, result, _) = send(
            router,
            request(
                Method::POST,
                &format!("/api/admin/statistics/{path}"),
                Some(actor),
                Some(body),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{result}");
    }
    let mut error = common;
    error["filters"]["status"] = json!("ERROR");
    let (status, analysis, _) = send(
        router,
        request(
            Method::POST,
            "/api/admin/statistics/analysis",
            Some(actor),
            Some(error),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        analysis["data"]["quality"]["total_duration"]["valid_samples"],
        "0"
    );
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
