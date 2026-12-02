//! Development-only measurements; no product command or historical comparator.
use futures::FutureExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::PathBuf, time::Instant};

mod baseline_support;
use baseline_support::pricing;

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    id: String,
    group: String,
    parameters: Value,
    sampling: Value,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Job {
    key: String,
    group: String,
    scenarios: Vec<Scenario>,
    run_kind: String,
    output: PathBuf,
    anchor_ms: i64,
    timezone: String,
    private_root: Option<PathBuf>,
}
impl Job {
    fn check(&self) -> bool {
        self.run_kind == "check"
    }
    fn validate(&self) {
        assert!(matches!(self.run_kind.as_str(), "check" | "baseline"));
        assert!(!self.scenarios.is_empty());
        assert!(
            self.anchor_ms > 0
                && self.anchor_ms % 1000 == 0
                && self.anchor_ms <= chrono::Utc::now().timestamp_millis()
        );
        assert_eq!(self.timezone, "Asia/Shanghai");
        assert!(self.output.is_absolute() && self.output.is_dir());
        for s in &self.scenarios {
            assert_eq!(s.group, self.group);
            assert!(s.id.starts_with(&format!("{}/", self.group)));
        }
    }
}

pub fn save(path: impl AsRef<std::path::Path>, value: &Value) {
    let path = path.as_ref();
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, serde_json::to_vec_pretty(value).unwrap()).unwrap();
    std::fs::rename(temp, path).unwrap();
}
pub fn begin_scenario(job: &Job, completed: &[Value], scenario: &Scenario) {
    std::fs::write(job.output.join("active-samples.jsonl"), []).unwrap();
    save(
        job.output.join("results.json"),
        &json!({"scenarios":completed,"active_id":scenario.id}),
    );
}

pub fn retain_sample(job: &Job, scenario: &Scenario, sample: &Value) {
    use std::io::Write;
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _lock = LOCK.lock().unwrap();
    let mut line = serde_json::to_vec(&json!({"id":scenario.id,"sample":sample})).unwrap();
    line.push(b'\n');
    std::fs::OpenOptions::new()
        .append(true)
        .open(job.output.join("active-samples.jsonl"))
        .unwrap()
        .write_all(&line)
        .unwrap();
}

pub fn summary(samples: &[Value], kind: &str) -> Value {
    let mut times: Vec<f64> = samples
        .iter()
        .filter(|v| v["phase"] == "sample" && v["status"] == "success")
        .map(|v| {
            v["elapsed_ns"].as_f64().unwrap()
                / if kind == "batch" {
                    v["operations"].as_f64().unwrap()
                } else {
                    1.0
                }
        })
        .collect();
    times.sort_by(f64::total_cmp);
    let at = |fraction: f64| {
        times
            .get(((times.len() as f64 * fraction).ceil() as usize).saturating_sub(1))
            .copied()
    };
    let median = if times.is_empty() {
        None
    } else {
        Some((times[(times.len() - 1) / 2] + times[times.len() / 2]) / 2.0)
    };
    json!({"unit":if kind=="batch"{"batch_mean_ns_per_operation"}else if kind=="read_combination"{"ns_per_two_read_combination"}else{"ns"}, "sample_kind":kind,"samples":times.len(),"min":times.first(),"median":median,"max":times.last(),
        "operations_per_second":if kind=="batch"{median.map(|ns|1e9/ns)}else{None},
        "p50":if kind=="operation" {at(0.5)} else {None},"p95":if kind=="operation" {at(0.95)} else {None},"p99":if kind=="operation" {at(0.99)} else {None},
        "database_observation_present":samples.iter().any(|s|s.get("database_observation").is_some()),"unavailable":{"allocation_count":null},
        "process_peak_resident_kib":cyder_database::test_support::process_peak_resident_kib()})
}

fn main() -> std::process::ExitCode {
    let args: Vec<_> = std::env::args().collect();
    if args.len() != 3 || args[1] != "--job" {
        eprintln!("expected --job INPUT.json");
        return std::process::ExitCode::from(2);
    }
    let job: Job = match std::fs::read(&args[2])
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
    {
        Some(job) => job,
        None => return std::process::ExitCode::from(2),
    };
    job.validate();
    let mut private = baseline_support::configuration(&job);
    save(job.output.join("results.json"), &json!({"scenarios":[]}));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let begin = Instant::now();
    let result = runtime.block_on(
        std::panic::AssertUnwindSafe(async {
            match job.group.as_str() {
                "pricing-evidence" => pricing::run(&job).await,
                "transform" => baseline_support::transform::run(&job).await,
                "records-statistics" => baseline_support::records::run(&job).await,
                "wallet-admission" => baseline_support::wallet::run(&job).await,
                "gateway-artifact" => baseline_support::gateway::run(&job).await,
                "frontend" => {
                    baseline_support::frontend_host::run(&job, private.listener.take().unwrap())
                        .await
                }
                _ => Err("measurement implementation is incomplete".to_string()),
            }
        })
        .catch_unwind(),
    );
    let (status, results) = match result {
        Ok(Ok(results)) => (0, results),
        failure @ (Ok(Err(_)) | Err(_)) => {
            let message = match failure {
                Ok(Err(message)) => Some(message),
                _ => None,
            };
            let prior: Value = std::fs::read(job.output.join("results.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or_else(|| json!({"scenarios":[]}));
            let completed = prior["scenarios"].as_array().unwrap();
            let partial: Vec<Value> =
                std::fs::read_to_string(job.output.join("active-samples.jsonl"))
                    .unwrap_or_default()
                    .lines()
                    .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                    .filter(|value| value["id"] == prior["active_id"])
                    .map(|value| value["sample"].clone())
                    .collect();
            (
                1,
                json!({"failure":{"kind":"correctness_or_execution_failure","message":message},"scenarios":job.scenarios.iter().map(|s|completed.iter().find(|r|r["id"]==s.id).cloned().unwrap_or_else(||json!({"id":s.id,"status":if prior["active_id"]==s.id{"failed"}else{"not_completed"},"samples":if prior["active_id"]==s.id{partial.clone()}else{vec![]},"failure":{"kind":"correctness_or_execution_failure"}}))).collect::<Vec<_>>()}),
            )
        }
    };
    let mut results = results;
    results["elapsed_ms"] = json!(begin.elapsed().as_millis());
    results["run_kind"] = json!(job.run_kind);
    results["job_key"] = json!(job.key);
    results["process_peak_resident_kib"] =
        json!(cyder_database::test_support::process_peak_resident_kib());
    results["memory_limits"] =
        json!({"application_peak_includes_preparation":true,"external_database_process_peak":null});
    save(job.output.join("results.json"), &results);
    drop(runtime);
    drop(private);
    std::process::ExitCode::from(status)
}
