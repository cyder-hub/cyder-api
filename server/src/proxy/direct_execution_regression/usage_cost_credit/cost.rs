use super::*;

#[test]
fn r3_19_gemini_reported_total_mismatch_omits_usage_and_degrades_only_fact() {
    let (_, fixture) = gemini_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Openai)
        .expect("OpenAI to Gemini total mismatch fixture");
    run_case("r3-19-gemini-total-mismatch", move |context| async move {
        let upstream = TestUpstream::spawn_json(
            StatusCode::OK,
            json!({
                "candidates":[{"index":0,"content":{"role":"model","parts":[
                    {"text":"ok"}
                ]},"finishReason":"STOP"}],
                "usageMetadata":{
                    "promptTokenCount":11,
                    "candidatesTokenCount":7,
                    "thoughtsTokenCount":2,
                    "toolUsePromptTokenCount":1,
                    "totalTokenCount":999
                }
            }),
        )
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("total mismatch response should read");
        let body: Value = serde_json::from_slice(&body).expect("OpenAI response JSON");
        assert!(body.get("usage").is_none());
        assert_eq!(upstream.requests().await.len(), 1);
        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_gemini_usage_fact_values(
            &router,
            &log,
            [UsageValue::Unavailable; 3],
            [UsageValue::Unavailable; 3],
            UsageFinality::Final,
            "r3-19-gemini-total-mismatch",
        )
        .await;
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn cost_analysis_background_reconciliation_and_rebuild_preserve_concurrent_proxy_responses() {
    let (_name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(
        "cost-analysis-background-proxy",
        move |context| async move {
            let original = serde_json::to_vec(&fixture.non_stream.upstream_response).unwrap();
            let upstream = TestUpstream::spawn(ScriptedReply::Raw {
                status: StatusCode::OK,
                content_type: Some("application/json".to_string()),
                content_encoding: None,
                body: original.clone(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let baseline = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;
            assert_eq!(baseline.status(), StatusCode::OK);
            assert_eq!(
                axum::body::to_bytes(baseline.into_body(), usize::MAX)
                    .await
                    .unwrap()
                    .as_ref(),
                original.as_slice(),
            );
            router.wait_for_record(RequestRecordStatus::Success).await;

            assert_eq!(
                router
                    .app_state
                    .cost_analysis()
                    .status()
                    .await
                    .unwrap()
                    .mode,
                CostAnalysisProjectionMode::RebuildFailed,
                "a clean R5.4 schema must require one explicit initial projection rebuild"
            );
            router
                .app_state
                .cost_analysis()
                .rebuild_to_completion_for_test()
                .await
                .expect("initial explicit Cost projection rebuild should complete");

            let now = chrono::Utc::now().timestamp_millis();
            let reconciliation = router.app_state.cost_analysis().run_reconciliation(
                CostAnalysisReconciliationRequest {
                    range: CostAnalysisTimeRange::try_new(now - 60_000, now + 60_000).unwrap(),
                    limit: 100,
                },
            );
            let reconciliation_responses = async {
                futures::future::join_all(
                    (0..8).map(|_| router.send(&fixture, false, &fixture.request.downstream)),
                )
                .await
            };
            let (reconciliation_result, responses) =
                tokio::join!(reconciliation, reconciliation_responses);
            reconciliation_result.expect("background reconciliation should complete");
            for response in responses {
                assert_eq!(response.status(), StatusCode::OK);
                let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("concurrent reconciliation proxy body should read");
                assert_eq!(body.as_ref(), original.as_slice());
            }
            router.app_state.flush_request_records().await;

            let rebuild = router.app_state.cost_analysis().start_rebuild();
            let rebuild_responses = async {
                futures::future::join_all(
                    (0..8).map(|_| router.send(&fixture, false, &fixture.request.downstream)),
                )
                .await
            };
            let (rebuild_result, responses) = tokio::join!(rebuild, rebuild_responses);
            rebuild_result.expect("background rebuild should start");
            for response in responses {
                assert_eq!(response.status(), StatusCode::OK);
                let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("concurrent rebuild proxy body should read");
                assert_eq!(body.as_ref(), original.as_slice());
            }

            timeout(WAIT_TIMEOUT, async {
                loop {
                    if router
                        .app_state
                        .cost_analysis()
                        .status()
                        .await
                        .unwrap()
                        .mode
                        == CostAnalysisProjectionMode::Ready
                    {
                        break;
                    }
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("background rebuild should finish");
            router.app_state.flush_request_records().await;
            let writer = router.app_state.evidence_writer().snapshot();
            assert_eq!(writer.conflicts, 0);
            assert_eq!(writer.already_persisted, 0);
            assert_eq!(writer.inserted.saturating_add(writer.gap_total), 17);
            assert!(writer.inserted > 0);
            let inserted = i64::try_from(writer.inserted).unwrap();
            router
                .app_state
                .cost_analysis()
                .run_reconciliation(CostAnalysisReconciliationRequest {
                    range: CostAnalysisTimeRange::try_new(now - 60_000, now + 60_000).unwrap(),
                    limit: 100,
                })
                .await
                .expect("post-load reconciliation should converge persisted records");
            let state = CostAnalysisRepository::load_state(
                router.app_state.database().as_ref(),
                DatabaseWorkload::Foreground,
            )
            .await
            .unwrap();
            let validation = CostAnalysisRepository::validate_rebuild(
                router.app_state.database().as_ref(),
                state.active_epoch,
                DatabaseWorkload::Foreground,
            )
            .await
            .unwrap();
            assert_eq!(validation.source_count, inserted);
            assert_eq!(validation.projection_count, inserted);
            assert_eq!(validation.inconsistent_count, 0);
            assert_eq!(validation.orphan_gap_count, 0);
            let analysis = router
                .app_state
                .cost_analysis()
                .query(
                    CostAnalysisQueryRequest {
                        scope: CostAnalysisScopeRequest {
                            range: CostAnalysisTimeRange::try_new(
                                now.saturating_sub(86_400_000),
                                now.saturating_add(86_400_000),
                            )
                            .unwrap(),
                            timezone: Some("UTC".into()),
                            filters: CostAnalysisFilter::default(),
                        },
                        interval: CostAnalysisInterval::Hour,
                        top_n: 5,
                    },
                    CostAnalysisTimezone::parse("UTC").unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                analysis.request_coverage.total_request_count,
                writer.inserted
            );
            assert_eq!(upstream.requests().await.len(), 17);
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        },
    );
}

#[test]
fn openrouter_invalid_reported_cost_does_not_change_response_or_local_cost() {
    assert_openai_compatible_terminal_choice_usage(
        "openrouter-openai-compatible-invalid-reported-cost",
        json!({
            "id": "gen-invalid-cost",
            "object": "chat.completion.chunk",
            "created": 1787536475,
            "model": "openai/gpt-5.6-luna",
            "choices": [{
                "index": 0,
                "delta": {"content": "", "role": "assistant"},
                "finish_reason": "stop"
            }],
            "usage": {
                "prompt_tokens": 18,
                "completion_tokens": 13,
                "total_tokens": 31,
                "cost": "invalid-provider-cost",
                "prompt_tokens_details": {"cached_tokens": 0},
                "completion_tokens_details": {"reasoning_tokens": 0}
            }
        }),
        ReportedCostProfile::OpenrouterUsageCostUsd,
        ReportedCostState::Invalid,
        18,
        13,
        0,
    );
}
