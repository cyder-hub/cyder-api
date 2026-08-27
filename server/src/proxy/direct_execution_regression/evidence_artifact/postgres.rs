use super::*;

#[test]
#[ignore = "requires a destructive dedicated PostgreSQL 17 database"]
fn postgres_proxy_persists_request_record_by_canonical_id() {
    const POSTGRES_SMOKE_URL_ENV: &str = "CYDER_R1_POSTGRES_MIGRATION_SMOKE_URL";
    const POSTGRES_SMOKE_DATABASE: &str = "cyder_r1_migration_smoke";
    let database_url = std::env::var(POSTGRES_SMOKE_URL_ENV).unwrap_or_else(|_| {
        panic!("{POSTGRES_SMOKE_URL_ENV} must point to the dedicated PostgreSQL smoke database")
    });
    TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        POSTGRES_SMOKE_DATABASE,
        "postgres",
    );
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("PostgreSQL proxy integration runtime should build");
    runtime.block_on(async move {
        let fixture = fixtures()
            .into_iter()
            .find(|(name, _)| *name == "openai")
            .map(|(_, fixture)| fixture)
            .expect("OpenAI fixture");
        let context = TestDatabase::new_postgres(&database_url).await;
        let upstream =
            TestUpstream::spawn_json(StatusCode::OK, fixture.non_stream.upstream_response.clone())
                .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let request_id = canonical_request_id(&response);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("PostgreSQL proxy response should drain");
        router.app_state.flush_request_records().await;

        let record =
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
                .await
                .expect("PostgreSQL proxy request should persist by canonical request ID");
        assert_request_record_common(&router, &fixture, &record);
        assert_eq!(record.status, RequestRecordStatus::Success);
        assert_eq!(record.terminal_stage, ExecutionStage::DownstreamSend);
        assert_eq!(record.visibility, ResponseVisibility::HeadersCommitted);
        assert_eq!(record.stream_mode, RequestStreamMode::NonStreaming);
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.shutdown().await;
    });
}

#[test]
#[ignore = "requires the destructive dedicated R4.2 PostgreSQL 17 database"]
fn postgres_saturated_writer_preserves_four_protocol_response_contracts() {
    use diesel::connection::SimpleConnection;

    const DATABASE_URL_ENV: &str = "CYDER_R42_POSTGRES_URL";
    const DATABASE_NAME: &str = "cyder_r42_migration_test";
    const DATABASE_USER: &str = "cyder_r42_test";
    const ADVISORY_LOCK_ID: i64 = 4_200_043;

    let database_url = std::env::var(DATABASE_URL_ENV).unwrap_or_else(|_| {
        panic!("{DATABASE_URL_ENV} must point to the dedicated R4.2 PostgreSQL 17 database")
    });
    let version = TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        DATABASE_NAME,
        DATABASE_USER,
    );
    assert!(version.starts_with("170"));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("PostgreSQL saturated proxy runtime should build");
    runtime.block_on(async move {
        let database = TestDatabase::new_postgres_with_config(
            &database_url,
            6,
            DatabaseIoConfig::default(),
        )
        .await;
        {
            let mut startup = database.startup_connection();
            let crate::database::startup::StartupDatabaseBackend::Postgres(connection) =
                startup.backend_mut()
            else {
                panic!("PostgreSQL saturated proxy test opened the wrong backend")
            };
            connection
                .batch_execute(&format!(
                    "CREATE FUNCTION evidence_proxy_advisory_gate() RETURNS trigger LANGUAGE plpgsql AS $$
                     BEGIN
                         PERFORM pg_advisory_xact_lock({ADVISORY_LOCK_ID});
                         RETURN NEW;
                     END $$;
                     CREATE TRIGGER evidence_proxy_advisory_gate_trigger
                         BEFORE INSERT ON request_record
                         FOR EACH ROW EXECUTE FUNCTION evidence_proxy_advisory_gate();"
                ))
                .expect("PostgreSQL saturated proxy gate should install");
        }

        for (case_index, (name, fixture)) in fixtures().into_iter().enumerate() {
            let upstream = TestUpstream::spawn(ScriptedReply::Json {
                status: StatusCode::OK,
                body: fixture.non_stream.upstream_response.clone(),
            })
            .await;
            let mut router = RouterFixture::new(database.clone(), &fixture, &upstream.base_url).await;
            router.app_state.evidence_writer().close_and_drain().await;
            let mut app_state = (*router.app_state).clone();
            let sink: Arc<dyn RequestRecordPersistedSink> =
                app_state.test_persisted_sink().clone();
            *app_state.evidence_writer_mut_for_test() = Arc::new(EvidenceWriter::with_config_and_sink(
                database.runtime(),
                EvidenceWriterConfig {
                    queue_capacity: 1,
                    max_admission_waiters: 1,
                    admission_wait_timeout_ms: 5_000,
                    max_buffered_bytes: 1024 * 1024,
                    ..EvidenceWriterConfig::default()
                },
                sink,
            ));
            *app_state.evidence_finalizer_mut_for_test() = Arc::new(
                crate::service::request_evidence::EvidenceFinalizer::new(
                    Arc::clone(&app_state.evidence_writer()),
                    8,
                ),
            );
            router.app_state = Arc::new(app_state);
            let writer = Arc::clone(&router.app_state.evidence_writer());

            let advisory_lock = TestPostgresAdvisoryLock::acquire(
                database_url.clone(),
                ADVISORY_LOCK_ID,
            )
            .await;

            for item_index in 0..6 {
                let request_id = format!(
                    "{:08x}-0000-4000-8000-{:012x}",
                    0x9000_0000_u32 + case_index as u32,
                    case_index * 16 + item_index
                );
                let handle = RequestEvidenceHandle::try_new(
                    Arc::clone(&writer),
                    RequestEvidenceStart {
                        request_id,
                        client_request_id: None,
                        api_key: ApiKeySnapshot {
                            id: router.downstream_api_key_id,
                            name: router.downstream_key_name.clone(),
                            key_prefix: "cyde".to_string(),
                            key_last4: "test".to_string(),
                        },
                        client_ip: Some("127.0.0.1".to_string()),
                        operation: RequestOperation::ModelsList,
                        downstream_protocol: DownstreamProtocol::Openai,
                        stream_mode: RequestStreamMode::NonStreaming,
                        downstream_method: "GET".to_string(),
                        downstream_request_url: normalize_url("/ai/openai/v1/models"),
                        received_at: 1_700_000_010_000
                            + i64::try_from(case_index * 16 + item_index).unwrap(),
                        received_instant: Instant::now(),
                    },
                )
                .expect("PostgreSQL saturation prefill handle should construct");
                assert_eq!(
                    handle.finish_success(ResponseVisibility::HeadersCommitted),
                    RequestEvidenceFinish::Submitted
                );
                match item_index {
                    0..=3 => {
                        wait_for_evidence_writer_gauges(&writer, item_index + 1, 0, 0).await;
                    }
                    4 => wait_for_evidence_writer_gauges(&writer, 4, 1, 0).await,
                    5 => wait_for_evidence_writer_gauges(&writer, 4, 1, 1).await,
                    _ => unreachable!(),
                }
            }

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;
            assert_eq!(
                response.status().as_u16(),
                fixture.non_stream.downstream_status,
                "{name}: saturated PostgreSQL downstream status"
            );
            assert!(
                response
                    .headers()
                    .get(CONTENT_TYPE)
                    .and_then(|value| value.to_str().ok())
                    .is_some_and(
                        |value| value.starts_with(&fixture.non_stream.downstream_content_type)
                    ),
                "{name}: saturated PostgreSQL downstream content type"
            );
            let request_id = assert_downstream_request_identity(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("saturated PostgreSQL response body should read");
            let actual: Value = serde_json::from_slice(&body)
                .expect("saturated PostgreSQL response should remain JSON");
            assert_eq!(
                normalized(actual),
                normalized(fixture.non_stream.downstream_response.clone()),
                "{name}: saturated PostgreSQL response body"
            );
            let captured = upstream.requests().await;
            assert_upstream(
                name,
                &fixture,
                &captured,
                &fixture.request.upstream_path,
                fixture.request.upstream_query.as_deref(),
                &fixture.request.upstream,
                &router.requested_model(),
                &request_id,
            );
            assert!(
                RequestRecordRepository::get_by_request_id(
                    &router.app_state.database(),
                    &request_id,
                )
                .await
                .is_err(),
                "{name}: saturated admission gap must not fabricate a RequestRecord"
            );
            let saturated = writer.snapshot();
            assert_eq!(saturated.in_flight, 4, "{name}");
            assert_eq!(saturated.queue_depth, 1, "{name}");
            assert_eq!(saturated.admission_waiters, 1, "{name}");
            assert_eq!(saturated.gap_total, 1, "{name}");
            assert_eq!(
                saturated.gaps_by_reason[&EvidenceGapReason::AdmissionWaitersFull],
                1,
                "{name}"
            );

            advisory_lock.release().await;
            let report = writer.close_and_drain().await;
            assert_eq!(report.inserted, 6, "{name}");
            assert_eq!(report.gaps, 1, "{name}");
            assert_eq!(upstream.requests().await.len(), 1, "{name}");
            upstream.shutdown().await;
        }

        {
            let mut startup = database.startup_connection();
            let crate::database::startup::StartupDatabaseBackend::Postgres(connection) =
                startup.backend_mut()
            else {
                panic!("PostgreSQL saturated proxy cleanup opened the wrong backend")
            };
            connection
                .batch_execute(
                    "DROP TRIGGER evidence_proxy_advisory_gate_trigger ON request_record;
                     DROP FUNCTION evidence_proxy_advisory_gate();",
                )
                .expect("PostgreSQL saturated proxy gate should clean up");
        }
        database.runtime().close_and_drain().await;
    });
}
