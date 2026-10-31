use super::*;
use crate::{
    config::MetricsConfig,
    service::metrics::{QueryReadTestGate, current_test_database},
};
use std::time::Duration;
#[tokio::test]
async fn legacy_management_reads_share_fact_admission_and_never_reuse_results() {
    let database = current_test_database("legacy-management-admission.sqlite").await;
    let metrics = Arc::new(MetricsService::new(
        database.runtime(),
        MetricsConfig::default(),
    ));
    let gate = QueryReadTestGate::new();
    metrics.set_statistics_query_test_gate(Some(gate.clone()));
    let mut reads = Vec::new();
    for kind in 0..4 {
        let owner = metrics.clone();
        reads.push(tokio::spawn(async move {
            match kind {
                0 => {
                    owner.management_overview().await.unwrap();
                }
                1 => {
                    owner.management_dashboard(0, 1).await.unwrap();
                }
                2 => {
                    owner.provider_runtime(0, 1).await.unwrap();
                }
                _ => {
                    owner.admin_statistics_overview().await.unwrap();
                }
            }
        }));
    }
    tokio::time::timeout(Duration::from_secs(2), async {
        while metrics.statistics_query_test_snapshot() != (4, 2) || gate.entered() != 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    gate.release();
    tokio::time::timeout(Duration::from_secs(2), async {
        while gate.entered() != 4 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    gate.release();
    for read in reads {
        read.await.unwrap();
    }
    metrics.set_statistics_query_test_gate(None);
    assert_eq!(metrics.statistics_query_test_started(), 4);
    for _ in 0..2 {
        metrics.request_stats(0, 1).await.unwrap();
    }
    assert_eq!(metrics.statistics_query_test_started(), 6);
    metrics.close_query_reads();
    assert!(matches!(
        metrics.management_overview().await,
        Err(super::super::MetricsError::ReadBusy)
    ));
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn every_block_uses_one_fresh_shared_admission_slot() {
    let database = current_test_database("management-block-admission.sqlite").await;
    let metrics = Arc::new(MetricsService::new(
        database.runtime(),
        MetricsConfig::default(),
    ));
    let gate = QueryReadTestGate::new();
    metrics.set_statistics_query_test_gate(Some(gate.clone()));
    let timezone = StatisticsTimezone::parse("UTC").unwrap();
    let now = chrono::Utc::now().timestamp_millis();
    let mut reads = Vec::new();
    for block in [
        AdminBlock::Current,
        AdminBlock::Current,
        AdminBlock::Previous,
        AdminBlock::Models,
        AdminBlock::Analysis,
        AdminBlock::Options,
    ] {
        let owner = metrics.clone();
        reads.push(tokio::spawn(async move {
            let input = AdminFactsInput {
                kind: (block == AdminBlock::Options).then_some(OptionKind::Key),
                ..Default::default()
            };
            owner
                .admin_statistics_block(block, input, timezone, now)
                .await
                .unwrap()
        }));
    }
    for today in [true, false] {
        let owner = metrics.clone();
        reads.push(tokio::spawn(async move {
            owner
                .admin_statistics_home(today, Default::default(), timezone, now)
                .await
                .unwrap()
        }));
    }
    let owner = metrics.clone();
    reads.push(tokio::spawn(async move {
        owner.admin_statistics_overview().await.unwrap()
    }));
    tokio::time::timeout(Duration::from_secs(3), async {
        while metrics.statistics_query_test_snapshot() != (9, 2) || gate.entered() != 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    for entered in [4, 6, 8, 9] {
        gate.release();
        tokio::time::timeout(Duration::from_secs(3), async {
            while gate.entered() < entered {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(metrics.statistics_query_test_snapshot().1 <= 2);
    }
    gate.release();
    let a = reads.remove(0).await.unwrap();
    let b = reads.remove(0).await.unwrap();
    assert!(
        !Arc::ptr_eq(&a, &b),
        "equal requests own distinct reads and results"
    );
    for read in reads {
        read.await.unwrap();
    }
    assert_eq!(metrics.statistics_query_test_started(), 9);
    assert_eq!(metrics.statistics_query_test_snapshot(), (0, 0));
    metrics.set_statistics_query_test_gate(None);
    database.runtime().close_and_drain().await;
}

#[test]
fn block_inputs_are_closed_and_definition_conflicts_precede_admission() {
    let zone = StatisticsTimezone::parse("UTC").unwrap();
    let now = 1_793_361_600_000;
    for (block, body) in [
        (
            AdminBlock::Current,
            serde_json::json!({"grouping":"PROVIDER"}),
        ),
        (
            AdminBlock::Previous,
            serde_json::json!({"page":{"limit":20}}),
        ),
        (
            AdminBlock::Analysis,
            serde_json::json!({"view":"COMPONENT"}),
        ),
        (AdminBlock::Models, serde_json::json!({"kind":"USER"})),
        (
            AdminBlock::Previous,
            serde_json::json!({"time":{"kind":"CUSTOM","start_local":"2026-01-01T00:00:00","end_local":"2026-01-02T00:00:00"}}),
        ),
    ] {
        let input: AdminFactsInput = serde_json::from_value(body).unwrap();
        assert!(input.scope(block, zone, now).is_err());
    }
    for body in [
        serde_json::json!({"range":{"start_ms":0,"end_ms":1}}),
        serde_json::json!({"metric":"COST"}),
        serde_json::json!({"filters":{"model_id":"1"}}),
        serde_json::json!({"filters":{"api_key_id":"01"}}),
    ] {
        assert!(serde_json::from_value::<AdminFactsInput>(body).is_err());
    }
    let mut input = AdminFactsInput::default();
    input.expected_definition = Some(AdminStatisticsDefinition {
        statistics_epoch: 3,
        ..AdminStatisticsDefinition::CURRENT
    });
    assert!(matches!(
        input.scope(AdminBlock::Current, zone, now),
        Err(AdminStatisticsError::DefinitionConflict(_))
    ));
}

#[tokio::test]
async fn lifetime_epoch_cutoff_does_not_depend_on_local_today_resolution() {
    let database = current_test_database("management-lifetime-epoch.sqlite").await;
    let metrics = Arc::new(MetricsService::new(
        database.runtime(),
        MetricsConfig::default(),
    ));
    let input = AdminHomeInput {
        as_of_ms: Some(0),
        ..Default::default()
    };
    let value = metrics
        .admin_statistics_home(
            false,
            input,
            StatisticsTimezone::parse("America/New_York").unwrap(),
            1000,
        )
        .await
        .unwrap();
    assert_eq!(value["summary"]["requests"]["total"], "0");
    assert_eq!(value["scope"], "RETAINED_HISTORY");
    assert!(value["range"].is_null());
    assert_eq!(metrics.statistics_query_test_started(), 1);
    database.runtime().close_and_drain().await;
}
