use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::benchmark::BenchmarkSummary;
use super::contracts::{TransformContractSummary, build_transform_contract_summary};
use super::replay::{ReplayRegressionSummary, build_stage2_replay_regression_summary_with_options};
use crate::TransformContext;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransformQualityReport {
    pub replay_summary: ReplayRegressionSummary,
    pub contract_summary: TransformContractSummary,
    pub benchmark_summary: BenchmarkSummary,
    pub passed: bool,
}
pub fn build_transform_quality_report(
    context: &TransformContext,
    benchmark_summary: BenchmarkSummary,
) -> TransformQualityReport {
    let replay_summary = build_stage2_replay_regression_summary_with_options(context, true);
    let contract_summary = build_transform_contract_summary(context);
    let passed = replay_summary.passed && contract_summary.passed;

    TransformQualityReport {
        replay_summary,
        contract_summary,
        benchmark_summary,
        passed,
    }
}

pub fn write_transform_quality_report(
    path: &Path,
    report: &TransformQualityReport,
) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|err| format!("create report directory {}: {err}", parent.display()))?;
    }
    let payload = serde_json::to_vec_pretty(report)
        .map_err(|err| format!("serialize transform quality report: {err}"))?;
    fs::write(path, payload).map_err(|err| format!("write report {}: {err}", path.display()))
}
