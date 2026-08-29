use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use cyder_transform::TransformContext;
use cyder_transform::quality::{
    BenchmarkSummary, BenchmarkThresholds, TransformQualityReport, build_transform_quality_report,
};

const DEFAULT_THRESHOLDS_PATH: &str =
    "crates/transform/src/transform/quality/default-thresholds.json";

struct GateArgs {
    quick: bool,
    thresholds_path: PathBuf,
    report_out: Option<PathBuf>,
}

fn main() -> ExitCode {
    match run() {
        Ok(report) => {
            print_report_summary(&report);
            if report.passed {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Err(err) => {
            eprintln!("transform quality gate failed: {err}");
            ExitCode::from(1)
        }
    }
}

fn run() -> Result<TransformQualityReport, String> {
    let args = parse_args(env::args_os().skip(1).collect())?;
    let workspace_root = workspace_root();
    let thresholds_path = absolutize(&workspace_root, &args.thresholds_path);
    let threshold_bytes = fs::read(&thresholds_path).map_err(|err| {
        if err.kind() == ErrorKind::NotFound {
            format!(
                "threshold file {} is missing; add the default {} asset or pass --thresholds <path>",
                thresholds_path.display(),
                DEFAULT_THRESHOLDS_PATH
            )
        } else {
            format!("read thresholds {}: {err}", thresholds_path.display())
        }
    })?;
    let thresholds: BenchmarkThresholds = serde_json::from_slice(&threshold_bytes)
        .map_err(|err| format!("parse thresholds {}: {err}", thresholds_path.display()))?;

    let bench_json_path = temp_report_path("transform-benchmark-summary.json");
    let benchmark_summary = run_benchmark(&workspace_root, args.quick, &bench_json_path)?;
    let transform_context = TransformContext::new(Arc::new(cyder_domain::id::IdGenerator::new(0)));
    let report = build_transform_quality_report(&transform_context, benchmark_summary, &thresholds);

    if let Some(report_out) = args.report_out {
        let report_path = absolutize(&workspace_root, &report_out);
        let payload = serde_json::to_vec_pretty(&report)
            .map_err(|err| format!("serialize quality report: {err}"))?;
        if let Some(parent) = report_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("create report directory {}: {err}", parent.display()))?;
        }
        fs::write(&report_path, payload)
            .map_err(|err| format!("write report {}: {err}", report_path.display()))?;
        eprintln!(
            "Wrote transform quality report to {}",
            report_path.display()
        );
    }

    Ok(report)
}

fn parse_args(args: Vec<OsString>) -> Result<GateArgs, String> {
    let mut quick = false;
    let mut thresholds_path = PathBuf::from(DEFAULT_THRESHOLDS_PATH);
    let mut report_out = None;
    let mut index = 0;

    while index < args.len() {
        let current = args[index]
            .to_str()
            .ok_or_else(|| "non-utf8 argument is not supported".to_string())?;
        match current {
            "--quick" => {
                quick = true;
                index += 1;
            }
            "--thresholds" => {
                let Some(value) = args.get(index + 1) else {
                    return Err("--thresholds requires a path".to_string());
                };
                thresholds_path = PathBuf::from(value);
                index += 2;
            }
            "--report-out" => {
                let Some(value) = args.get(index + 1) else {
                    return Err("--report-out requires a path".to_string());
                };
                report_out = Some(PathBuf::from(value));
                index += 2;
            }
            other => {
                return Err(format!("unsupported argument: {other}"));
            }
        }
    }

    Ok(GateArgs {
        quick,
        thresholds_path,
        report_out,
    })
}

fn run_benchmark(
    workspace_root: &Path,
    quick: bool,
    json_out: &Path,
) -> Result<BenchmarkSummary, String> {
    let mut command = build_benchmark_command(workspace_root, quick, json_out);

    let status = command
        .status()
        .map_err(|err| format!("spawn cargo bench: {err}"))?;
    if !status.success() {
        return Err(format!("cargo bench exited with status {status}"));
    }

    serde_json::from_slice(
        &fs::read(json_out)
            .map_err(|err| format!("read benchmark summary {}: {err}", json_out.display()))?,
    )
    .map_err(|err| format!("parse benchmark summary {}: {err}", json_out.display()))
}

fn build_benchmark_command(workspace_root: &Path, quick: bool, json_out: &Path) -> Command {
    let mut command = Command::new("cargo");
    command.current_dir(workspace_root);
    command.args([
        "bench",
        "--locked",
        "-p",
        "cyder-transform",
        "--bench",
        "transform_benchmark",
        "--",
    ]);
    if quick {
        command.arg("--quick");
    }
    command.arg("--json-out");
    command.arg(json_out);
    command
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("transform crate should have a workspace root grandparent")
        .to_path_buf()
}

fn absolutize(root: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    }
}

fn temp_report_path(name: &str) -> PathBuf {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock before unix epoch")
        .as_millis();
    env::temp_dir().join(format!("{millis}-{name}"))
}

fn print_report_summary(report: &TransformQualityReport) {
    let passed_checks = report
        .threshold_checks
        .iter()
        .filter(|check| check.passed)
        .count();
    eprintln!(
        "Transform quality gate: replay_passed={}, contract_cases={}/{}, accounting_closed={}, benchmark_checks={}/{}",
        report.replay_summary.passed,
        report.contract_summary.passed_case_count,
        report.contract_summary.case_count,
        report.contract_summary.accounting_closed,
        passed_checks,
        report.threshold_checks.len()
    );

    for case in report
        .contract_summary
        .cases
        .iter()
        .filter(|case| !case.passed)
    {
        eprintln!(
            "transform contract regression: {} expected={}/{}/{}/{} observed={:?}/{:?}/{:?}/{:?} accounting_closed={}",
            case.contract_name,
            case.expected_phase,
            case.expected_semantic_unit,
            case.expected_outcome,
            case.expected_reason_code,
            case.observed_origin,
            case.observed_phase,
            case.observed_semantic_unit,
            case.observed_reason_code,
            case.accounting_closed,
        );
    }

    for check in report.threshold_checks.iter().filter(|check| !check.passed) {
        eprintln!(
            "benchmark regression: {}/{} -> {}",
            check.kind,
            check.scenario,
            check.failures.join("; ")
        );
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::*;

    #[test]
    fn default_thresholds_are_owned_by_the_transform_package() {
        let path = workspace_root().join(DEFAULT_THRESHOLDS_PATH);
        assert!(path.is_file(), "missing {}", path.display());
    }

    #[test]
    fn benchmark_command_targets_the_transform_package() {
        let workspace = Path::new("/workspace");
        let json_out = Path::new("/tmp/summary.json");

        let command = build_benchmark_command(workspace, true, json_out);

        assert_eq!(command.get_current_dir(), Some(workspace));
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            vec![
                OsStr::new("bench"),
                OsStr::new("--locked"),
                OsStr::new("-p"),
                OsStr::new("cyder-transform"),
                OsStr::new("--bench"),
                OsStr::new("transform_benchmark"),
                OsStr::new("--"),
                OsStr::new("--quick"),
                OsStr::new("--json-out"),
                json_out.as_os_str(),
            ]
        );

        assert_eq!(command.get_envs().count(), 0);
    }
}
