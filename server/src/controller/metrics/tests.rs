use super::{
    MetricsReconciliationRequest, MetricsRepairRequest, reconciliation_params, repair_params,
};
use crate::controller::ManagerApiError;

#[test]
fn reconciliation_params_require_explicit_range() {
    let err = reconciliation_params(
        MetricsReconciliationRequest {
            start_time: 2,
            end_time: 1,
            limit: Some(10),
            dry_run: None,
        },
        true,
    )
    .expect_err("range should be rejected");

    match err {
        ManagerApiError::ParamInvalid(Some(message)) => {
            assert!(message.contains("start_time must be before end_time"));
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn reconciliation_preview_forces_dry_run() {
    let params = reconciliation_params(
        MetricsReconciliationRequest {
            start_time: 1,
            end_time: 2,
            limit: None,
            dry_run: Some(false),
        },
        true,
    )
    .expect("params should build");

    assert!(params.dry_run);
    assert_eq!(params.limit, 500);
}

#[test]
fn repair_defaults_to_dry_run() {
    let params = repair_params(MetricsRepairRequest {
        start_time: 1,
        end_time: 2,
        limit: Some(10),
        dry_run: None,
    })
    .expect("repair params should build");

    assert!(params.dry_run);
    assert_eq!(params.limit, 10);
}
