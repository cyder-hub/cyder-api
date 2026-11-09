use super::{dataset::Dataset, http::Application, seed::Fixture};
use crate::{Job, Scenario, save, summary};
use axum::http::Method;
use serde_json::{Value, json};
use std::time::Instant;

#[derive(Clone)]
struct Call {
    method: Method,
    path: String,
    body: Option<Value>,
    personal: bool,
}
impl Call {
    fn get(path: impl Into<String>, personal: bool) -> Self {
        Self {
            method: Method::GET,
            path: path.into(),
            body: None,
            personal,
        }
    }
    fn post(path: impl Into<String>, body: Value, personal: bool) -> Self {
        Self {
            method: Method::POST,
            path: path.into(),
            body: Some(body),
            personal,
        }
    }
    async fn execute(&self, app: &Application, admin: &str, user: &str) -> Result<Value, String> {
        app.call(
            self.method.clone(),
            &self.path,
            Some(if self.personal { user } else { admin }),
            self.body.clone(),
        )
        .await
    }
}

fn admin(case: &str, anchor: i64) -> Call {
    let mut body = json!({"time":{"kind":"PRESET","preset":"LAST_SEVEN_DAYS"},"as_of_ms":anchor,"view":"REQUEST","filters":{}});
    let block = case.split('.').nth(1).unwrap();
    if case.ends_with(".component") {
        body["view"] = json!("COMPONENT");
    }
    if case.starts_with("admin.models.") {
        let recipe = case.split('.').nth(2).unwrap();
        let fields: Vec<_> = recipe.split('-').collect();
        body["grouping"] = json!(fields[0].to_uppercase());
        body["order"] = json!(match fields[1] {
            "tokens" => "TOTAL_TOKENS",
            "requests" => "REQUESTS",
            "pricing" => "PRICING",
            "cost" => "COST",
            "wallet" => "WALLET",
            _ => panic!("ranking"),
        });
        body["direction"] = json!(if fields.last() == Some(&"asc") {
            "ASC"
        } else {
            "DESC"
        });
        body["page"] = json!({"limit":50,"offset":0});
    }
    if case.starts_with("admin.options.") {
        body["kind"] = json!(case.split('.').nth(2).unwrap().to_uppercase());
        body["search"] = json!("");
        body["page"] = json!({"limit":50,"offset":0});
    }
    if block == "today" || block == "lifetime" {
        body = json!({"as_of_ms":anchor});
    }
    if block == "resolve-range" {
        body = json!({"time":{"kind":"PRESET","preset":"LAST_SEVEN_DAYS"},"as_of_ms":anchor});
    }
    if block == "context" || block == "overview" {
        return Call::get(format!("/api/admin/statistics/{block}"), false);
    }
    if block == "current"
        || block == "analysis"
        || block == "models"
        || block == "options"
        || block == "previous"
        || block == "today"
        || block == "lifetime"
        || block == "resolve-range"
    {
    } else {
        panic!("unknown block {block}");
    }
    Call::post(format!("/api/admin/statistics/{block}"), body, false)
}

async fn prepare(
    s: &Scenario,
    fixture: &Fixture,
    dataset: &Dataset,
    app: &Application,
    admin_token: &str,
    user_token: &str,
) -> Result<Vec<Call>, String> {
    let case = s.parameters["case"].as_str().unwrap();
    if case == "parallel.current-analysis" {
        return Ok(vec![
            admin("admin.current.request", fixture.anchor),
            admin("admin.analysis.request", fixture.anchor),
        ]);
    }
    if case.starts_with("admin.") {
        return Ok(vec![admin(case, fixture.anchor)]);
    }
    if case.starts_with("records.detail.") {
        let tools = case.rsplit('-').next().unwrap().parse::<usize>().unwrap();
        return Ok(vec![Call::get(
            format!("/api/admin/request-records/{}", dataset.details[&tools]),
            false,
        )]);
    }
    if case.starts_with("records.") {
        let base = "/api/admin/request-records?page=1&page_size=50";
        let user = &fixture.users[dataset.selected_user];
        let model = &fixture.models[dataset.selected_model];
        let path = match case {
            "records.page.first" => base.into(),
            "records.page.second" => {
                let first = Call::get(base, false)
                    .execute(app, admin_token, user_token)
                    .await?;
                format!(
                    "/api/admin/request-records?page=2&page_size=50&snapshot_at={}",
                    first["snapshot_at"].as_i64().unwrap()
                )
            }
            "records.filter.user-key" => {
                format!("{base}&user_id={}&api_key_id={}", user.id, user.keys[0].id)
            }
            "records.filter.provider-model" => format!(
                "{base}&provider_id={}&model_id={}",
                model.provider_id, model.id
            ),
            "records.filter.logical" => format!(
                "{base}&logical_model_id={}",
                fixture.logical[dataset.selected_logical].0
            ),
            "records.filter.error" => format!("{base}&status=ERROR"),
            "records.filter.tool-model" => format!(
                "{base}&has_tool=true&tool_model_id={}",
                fixture.models[4].id
            ),
            _ => panic!("record case"),
        };
        return Ok(vec![Call::get(path, false)]);
    }
    if case.starts_with("self.context.") {
        return Ok(vec![Call::get(
            format!(
                "/api/me/statistics/context?preset=LAST_SEVEN_DAYS&kind={}&search=&limit=20&offset=0",
                case.split('.').nth(2).unwrap().to_uppercase()
            ),
            true,
        )]);
    }
    if matches!(case, "self.today" | "self.lifetime") {
        return Ok(vec![Call::get(
            format!("/api/me/statistics/{}", case.split('.').nth(1).unwrap()),
            true,
        )]);
    }
    if matches!(case, "self.records.first" | "self.records.next") {
        let first = Call::get("/api/me/request-records?limit=50", true);
        if case.ends_with("first") {
            return Ok(vec![first]);
        }
        let response = first.execute(app, admin_token, user_token).await?;
        let cursor = response["next_cursor"]
            .as_str()
            .ok_or_else(|| "personal cursor missing".to_string())?;
        let query = serde_urlencoded::to_string([("limit", "50"), ("cursor", cursor)]).unwrap();
        return Ok(vec![Call::get(
            format!("/api/me/request-records?{query}"),
            true,
        )]);
    }
    let mut body = json!({"time":{"kind":"PRESET","preset":"LAST_SEVEN_DAYS"},"as_of_ms":fixture.anchor,"filters":{}});
    let block = case.split('.').nth(1).unwrap();
    if block == "resolve" {
        body = json!({"time":{"kind":"PRESET","preset":"LAST_SEVEN_DAYS"}});
    }
    if block == "models" {
        let recipe = case.split('.').nth(2).unwrap();
        let fields: Vec<_> = recipe.split('-').collect();
        body["grouping"] = json!(fields[0].to_uppercase());
        body["order"] = json!(match fields[1] {
            "requests" => "REQUESTS",
            "tokens" => "TOTAL_TOKENS",
            "wallet" => "WALLET_DEBIT",
            _ => panic!("self rank"),
        });
        body["page"] = json!({"limit":50,"offset":0});
    }
    Ok(vec![Call::post(
        format!("/api/me/statistics/{block}"),
        body,
        true,
    )])
}

fn number(value: &Value) -> Option<usize> {
    value
        .as_u64()
        .map(|n| n as usize)
        .or_else(|| value.as_str().and_then(|s| s.parse().ok()))
}
fn verify(case: &str, response: &Value, dataset: &Dataset, fixture: &Fixture) -> Value {
    if response.get("query_complete").is_some() {
        assert_eq!(response["query_complete"], true);
    }
    if case == "records.page.first" || case == "records.page.second" {
        assert_eq!(number(&response["total"]), Some(dataset.count));
        assert_eq!(response["items"].as_array().unwrap().len(), 50);
    }
    if case == "records.filter.error" {
        assert_eq!(number(&response["total"]), Some(dataset.count * 15 / 100));
    }
    if case == "admin.current.request" {
        assert_eq!(
            number(&response["summary"]["requests"]["total"]),
            Some(dataset.count / 2)
        );
    }
    if case.starts_with("admin.current.") {
        let expected = dataset.expected_money(fixture);
        for (measure, currencies) in expected {
            let actual = response["summary"]["money"][&measure]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| {
                    (
                        row["currency"].as_str().unwrap().to_owned(),
                        (
                            row["amount_picos"].as_str().unwrap().to_owned(),
                            row["usd_amount_picos"].as_str().unwrap().to_owned(),
                        ),
                    )
                })
                .collect::<std::collections::BTreeMap<_, _>>();
            assert_eq!(
                actual, currencies,
                "saved {measure} money must match the independent fixed-quantity oracle"
            );
        }
    }
    if case == "self.current" {
        let expected = dataset
            .records
            .iter()
            .filter(|r| r["user_index"] == dataset.selected_user && r["range"] == "current")
            .count();
        assert_eq!(number(&response["requests"]["total"]), Some(expected));
        assert_eq!(
            number(&response["summary"]["request_count"]),
            Some(expected)
        );
    }
    // The retained first response lets the fixture oracle audit exact integer strings and actual ranges.
    json!({"passed":true,"query_complete":response.get("query_complete"),"actual_time":response.get("time"),"as_of_ms":response.get("as_of_ms")})
}

pub async fn run(job: &Job) -> Result<Value, String> {
    let parameters = &job.scenarios[0].parameters;
    let fixture = Fixture::new(parameters["db"].as_str().unwrap(), job.anchor_ms).await;
    let dataset = Dataset::seed(
        &fixture,
        parameters["count"].as_u64().unwrap() as usize,
        &job.output,
    )
    .await;
    let app = Application::new(&fixture).await;
    let login = Instant::now();
    let mut admin_token = app.login(&fixture, 0).await;
    let mut user_token = app.login(&fixture, dataset.selected_user).await;
    let preparation_ns = login.elapsed().as_nanos();
    let mut authenticated_at = Instant::now();
    let mut results = vec![];
    for scenario in &job.scenarios {
        crate::begin_scenario(job, &results, scenario);
        let mut samples = vec![];
        let mut first = Value::Null;
        let (warmup, count) = if job.check() { (0, 1) } else { (3, 31) };
        for index in 0..warmup + count {
            let prep = Instant::now();
            if authenticated_at.elapsed().as_secs() >= 300 {
                admin_token = app.login(&fixture, 0).await;
                user_token = app.login(&fixture, dataset.selected_user).await;
                authenticated_at = Instant::now();
            }
            let calls = prepare(
                scenario,
                &fixture,
                &dataset,
                &app,
                &admin_token,
                &user_token,
            )
            .await?;
            let prepare_ns = prep.elapsed().as_nanos();
            let scope = super::observation::scope(&fixture.database);
            let begin = Instant::now();
            let observed = scope
                .run(async {
                    let value = if calls.len() == 2 {
                        let read_a = async {
                            let start = Instant::now();
                            let r = calls[0].execute(&app, &admin_token, &user_token).await;
                            (r, start.elapsed().as_nanos())
                        };
                        let read_b = async {
                            let start = Instant::now();
                            let r = calls[1].execute(&app, &admin_token, &user_token).await;
                            (r, start.elapsed().as_nanos())
                        };
                        let (a, b) = tokio::join!(read_a, read_b);
                        json!({"current":a.0?,"analysis":b.0?,"independent_read_ns":[a.1,b.1]})
                    } else {
                        calls[0].execute(&app, &admin_token, &user_token).await?
                    };
                    Ok::<Value, String>(value)
                })
                .await?;
            let elapsed = begin.elapsed().as_nanos();
            let case = scenario.parameters["case"].as_str().unwrap();
            let oracle = if calls.len() == 2 {
                json!({"current":verify("admin.current.request",&observed["current"],&dataset,&fixture),"analysis":verify("admin.analysis.request",&observed["analysis"],&dataset,&fixture)})
            } else {
                verify(case, &observed, &dataset, &fixture)
            };
            if first.is_null() {
                first = observed.clone();
            }
            let phase = if job.check() {
                "sample"
            } else if index == 0 {
                "first_read"
            } else if index <= warmup {
                "warmup"
            } else {
                "sample"
            };
            samples.push(json!({"index":index,"phase":phase,"status":"success","elapsed_ns":elapsed,"database_observation":scope.finish_caller(),"prepare_ns":prepare_ns,"operations":1,"reads_per_operation":calls.len(),"unit":if calls.len()==2{"combination_ns"}else{"read_ns"},"independent_read_ns":observed.get("independent_read_ns"),"oracle":oracle}));
            crate::retain_sample(job, scenario, samples.last().unwrap());
        }
        results.push(json!({"id":scenario.id,"status":"completed","entry":"current authenticated HTTP router; no TCP transport","database_observation_limits":{"calling_task_only":true,"detached_shared_statistics_owner_included":false,"whole_read_sql_count":null,"whole_read_sql_duration_ns":null},"preparation_ns":preparation_ns,"fixture":"fixture.json","first_response":first,"samples":samples,"summary":summary(&samples,if scenario.parameters["case"]=="parallel.current-analysis"{"read_combination"}else{"read"})}));
        save(
            job.output.join("results.json"),
            &json!({"scenarios":results}),
        );
    }
    app.close().await;
    fixture.close().await;
    Ok(json!({"scenarios":results}))
}
