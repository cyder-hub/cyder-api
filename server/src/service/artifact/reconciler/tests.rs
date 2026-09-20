use super::*;

#[test]
fn reconciler_drain_report_defaults_to_incomplete_without_work() {
    let report = ArtifactReconcilerDrainReport::default();
    assert!(!report.completed);
    assert_eq!(report.completed_count, 0);
}
