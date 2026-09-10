use super::*;
use crate::{
    proxy::cancellation::DispatchPermissionTestHook,
    service::lifecycle::{CriticalTaskFault, ShutdownCause, TaskFailureCategory, TaskId},
};
use cyder_database::usage_fact::UsageFactRepository;

#[test]
fn shutdown_first_dispatch_barrier_makes_zero_upstream_calls_for_four_protocols() {
    for (name, fixture) in fixtures() {
        let case_name = format!("dispatch-fence-shutdown-first-{name}");
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Json {
                status: StatusCode::OK,
                body: fixture.non_stream.upstream_response.clone(),
            })
            .await;
            let router = Arc::new(RouterFixture::new(context, &fixture, &upstream.base_url).await);
            let credit_before = configure_metered_ready_router(&router).await;
            let lifecycle = router.app_state.proxy_lifecycle();
            let hook = DispatchPermissionTestHook::default();
            let cancellation =
                ProxyCancellationContext::new().with_dispatch_permission_test_hook(hook.clone());
            let mut task = tokio::spawn({
                let router = Arc::clone(&router);
                let fixture = fixture.clone();
                async move {
                    router
                        .send_with_cancellation(
                            &fixture,
                            false,
                            &fixture.request.downstream,
                            cancellation,
                        )
                        .await
                }
            });

            tokio::select! {
                _ = hook.wait_until_reached() => {}
                result = &mut task => {
                    let response = result.expect("shutdown-first request should join");
                    let status = response.status();
                    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                        .await
                        .expect("early response body should be readable");
                    panic!(
                        "{case_name}: request completed before reaching dispatch barrier: \
                         status={status}, body={}",
                        String::from_utf8_lossy(&body),
                    );
                }
                _ = tokio::time::sleep(WAIT_TIMEOUT) => {
                    task.abort();
                    panic!("{case_name}: request did not reach dispatch barrier before deadline");
                }
            }
            lifecycle.begin_shutdown(ShutdownCause::ExternalSignal);
            hook.release();

            let response = tokio::time::timeout(WAIT_TIMEOUT, &mut task)
                .await
                .expect("shutdown-first request should finish before deadline")
                .expect("shutdown-first request should join");
            assert_eq!(
                response.status(),
                StatusCode::SERVICE_UNAVAILABLE,
                "{case_name}"
            );
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("shutdown response body should be readable");
            assert_eq!(upstream.requests().await.len(), 0, "{case_name}");

            let record = router.wait_for_record(RequestRecordStatus::Cancelled).await;
            assert_eq!(
                record.error_code.as_deref(),
                Some("gateway_shutdown_error"),
                "{case_name}"
            );
            assert_eq!(
                record.upstream_outcome,
                UpstreamOutcome::NotDispatched,
                "{case_name}"
            );
            assert_eq!(record.terminal_stage, ExecutionStage::Connect, "{case_name}");
            assert_eq!(record.visibility, ResponseVisibility::NotVisible, "{case_name}");
            assert_eq!(
                record.downstream_http_status,
                Some(i32::from(StatusCode::SERVICE_UNAVAILABLE.as_u16())),
                "{case_name}"
            );
            assert_eq!(record.upstream_request_sent_after_ms, None, "{case_name}");
            assert!(
                UsageFactRepository::load_for_request_record(
                    &router.app_state.database(),
                    record.internal_record_id(),
                )
                .await
                .expect("shutdown-first UsageFact query should succeed")
                .is_none(),
                "{case_name}: permission rejection must not create UsageFact"
            );
            assert!(
                CostFactRepository::load(
                    &router.app_state.database(),
                    record.internal_record_id(),
                )
                .await
                .expect("shutdown-first CostFact query should succeed")
                .is_none(),
                "{case_name}: permission rejection must not create CostFact"
            );
            assert!(
                CreditAccountRepository::load_settlement_by_request(
                    &router.app_state.database(),
                    record.internal_record_id(),
                )
                .await
                .expect("shutdown-first settlement query should succeed")
                .is_none(),
                "{case_name}: permission rejection must not create CreditSettlement"
            );
            let credit_after =
                CreditAccountRepository::load(&router.app_state.database(), credit_before.id)
                    .await
                    .expect("shutdown-first CreditAccount query should succeed")
                    .expect("shutdown-first CreditAccount should remain present");
            assert_eq!(
                credit_after.projection.revision, credit_before.projection.revision,
                "permission rejection must not settle or mutate the account"
            );
            assert_eq!(
                credit_after.projection.available_amount_picos,
                credit_before.projection.available_amount_picos,
                "permission rejection must release the provisional credit lease"
            );
            let runtime = router
                .app_state
                .credit_runtime()
                .snapshot(credit_before.id)
                .await
                .expect("shutdown-first credit runtime query should succeed")
                .expect("shutdown-first credit runtime should remain published");
            assert_eq!(runtime.in_flight_count, 0);
            let artifacts = RequestRecordRepository::get_artifacts_by_request_id(
                &router.app_state.database(),
                &record.request_id,
            )
            .await
            .expect("shutdown-first Artifact metadata should load");
            assert_eq!(artifacts.len(), 3, "{case_name}");
            assert_eq!(
                artifacts[0].initial_manifest.artifact_kind(),
                ArtifactKindV4::DownstreamRequest,
                "{case_name}"
            );
            assert_eq!(
                artifacts[1].initial_manifest.artifact_kind(),
                ArtifactKindV4::UpstreamRequest,
                "{case_name}"
            );
            assert_eq!(
                artifacts[2].initial_manifest.artifact_kind(),
                ArtifactKindV4::DownstreamResponse,
                "{case_name}"
            );
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1, "{case_name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn permission_first_dispatch_barrier_makes_one_call_for_four_protocols() {
    for (name, fixture) in fixtures() {
        let case_name = format!("dispatch-fence-permission-first-{name}");
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let (upstream, gate) = TestUpstream::spawn_gated_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = Arc::new(RouterFixture::new(context, &fixture, &upstream.base_url).await);
            let credit_before = configure_metered_ready_router(&router).await;
            let lifecycle = router.app_state.proxy_lifecycle();
            let mut task = tokio::spawn({
                let router = Arc::clone(&router);
                let fixture = fixture.clone();
                async move {
                    router
                        .send(&fixture, false, &fixture.request.downstream)
                        .await
                }
            });

            gate.wait_arrived().await;
            lifecycle.begin_shutdown(ShutdownCause::CriticalTask(CriticalTaskFault {
                task_id: TaskId::RequestEvidencePersistence,
                category: TaskFailureCategory::Panic,
            }));

            let response = tokio::time::timeout(WAIT_TIMEOUT, &mut task)
                .await
                .expect("permission-first request should finish before deadline")
                .expect("permission-first request should join");
            assert_eq!(
                response.status(),
                StatusCode::SERVICE_UNAVAILABLE,
                "{case_name}"
            );
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("permission-first shutdown body should be readable");
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");

            let record = router.wait_for_record(RequestRecordStatus::Cancelled).await;
            assert_eq!(record.error_code.as_deref(), Some("gateway_shutdown_error"));
            assert_eq!(record.upstream_outcome, UpstreamOutcome::Indeterminate);
            assert_eq!(record.terminal_stage, ExecutionStage::Connect, "{case_name}");
            assert_eq!(record.visibility, ResponseVisibility::NotVisible, "{case_name}");
            assert_eq!(
                record.downstream_http_status,
                Some(i32::from(StatusCode::SERVICE_UNAVAILABLE.as_u16())),
                "{case_name}"
            );
            assert!(record.upstream_request_sent_after_ms.is_some());
            assert!(
                UsageFactRepository::load_for_request_record(
                    &router.app_state.database(),
                    record.internal_record_id(),
                )
                .await
                .expect("permission-first UsageFact query should succeed")
                .is_some(),
                "permission-first dispatch must retain its UsageFact"
            );
            assert!(
            CostFactRepository::load(
                &router.app_state.database(),
                record.internal_record_id(),
            )
            .await
            .expect("permission-first CostFact query should succeed")
            .is_some(),
            "permission-first dispatch must execute normal rating"
        );
            assert!(
                CreditAccountRepository::load_settlement_by_request(
                    &router.app_state.database(),
                    record.internal_record_id(),
                )
                .await
                .expect("permission-first settlement query should succeed")
                .is_some(),
                "permission-first dispatch must execute normal settlement"
            );
            assert_metered_terminal_settlement_applied(&router, &record, &credit_before).await;
            router.wait_for_api_key_lease_release().await;

            let artifacts = RequestRecordRepository::get_artifacts_by_request_id(
                &router.app_state.database(),
                &record.request_id,
            )
            .await
            .expect("permission-first Artifact metadata should load");
            assert_eq!(artifacts.len(), 3, "{case_name}");
            assert_eq!(
                artifacts[0].initial_manifest.artifact_kind(),
                ArtifactKindV4::DownstreamRequest,
                "{case_name}"
            );
            assert_eq!(
                artifacts[1].initial_manifest.artifact_kind(),
                ArtifactKindV4::UpstreamRequest,
                "{case_name}"
            );
            assert_eq!(
                artifacts[2].initial_manifest.artifact_kind(),
                ArtifactKindV4::DownstreamResponse,
                "{case_name}"
            );
            assert_eq!(router.request_records().await.len(), 1, "{case_name}");

            gate.release();
            upstream.shutdown().await;
        });
    }
}
