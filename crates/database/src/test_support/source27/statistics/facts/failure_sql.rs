//! SQL projection of the closed domain classifier. Branch values are derived
//! from domain evidence; no error-body matching or legacy text inference occurs.
use cyder_domain::{
    enums::{ProxyErrorCode, RequestRecordStatus, UpstreamOutcome},
    statistics::quality::*,
};

fn category(code: Option<ProxyErrorCode>, failed: bool, http: Option<u16>) -> String {
    let value = classify_quality_failure(QualityFailureEvidence {
        status: RequestRecordStatus::Error,
        code,
        dispatched: Some(failed),
        upstream_outcome: Some(if failed {
            UpstreamOutcome::Failed
        } else {
            UpstreamOutcome::NotDispatched
        }),
        upstream_http_status: http,
        user_known: false,
        primary_model_known: false,
    })
    .expect("error has a classification")
    .category;
    serde_json::to_value(value)
        .expect("closed category")
        .as_str()
        .expect("string category")
        .to_owned()
}
fn http_case(code: Option<ProxyErrorCode>) -> String {
    let default = category(code, true, None);
    let statuses = [
        ("rd.upstream_http_status IN (401,403)", 401),
        ("rd.upstream_http_status=429", 429),
        ("rd.upstream_http_status=408", 408),
        ("rd.upstream_http_status=504", 504),
        ("rd.upstream_http_status BETWEEN 500 AND 599", 500),
        ("rd.upstream_http_status BETWEEN 400 AND 499", 400),
        ("rd.upstream_http_status BETWEEN 100 AND 399", 100),
    ];
    // Keep ordered ranges even when their value equals the default: a later
    // broad range must never reinterpret a specific contradictory status.
    let values = statuses
        .into_iter()
        .map(|(predicate, status)| (predicate, category(code, true, Some(status))))
        .collect::<Vec<_>>();
    if values.iter().all(|(_, value)| *value == default) {
        return format!("'{default}'");
    }
    format!(
        "CASE {} ELSE '{default}' END",
        values
            .into_iter()
            .map(|(predicate, value)| format!("WHEN {predicate} THEN '{value}'"))
            .collect::<Vec<_>>()
            .join(" ")
    )
}
pub(in crate::source27_statistics) fn expression() -> String {
    let proof = "cs.api_id IS NOT NULL AND rd.upstream_outcome IN ('FAILED','INDETERMINATE')";
    let branch = |code| {
        let base = category(code, false, None);
        let upstream = http_case(code);
        if upstream == format!("'{base}'") {
            upstream
        } else {
            format!("CASE WHEN {proof} THEN {upstream} ELSE '{base}' END")
        }
    };
    let codes = ProxyErrorCode::ALL
        .into_iter()
        .map(|code| {
            format!(
                "WHEN r.error_code='{}' THEN {}",
                code.as_str(),
                branch(Some(code))
            )
        })
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "CASE WHEN r.status='SUCCESS' THEN NULL WHEN r.status='CANCELLED' THEN 'CANCELLED' ELSE CASE {codes} ELSE {} END END",
        branch(None)
    )
}
