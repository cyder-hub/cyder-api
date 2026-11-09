use super::*;

#[derive(Default)]
struct StreamNativeUsageReducers {
    images: Option<cyder_transform::images::NativeImagesStreamReducer>,
    newapi_images: Option<cyder_transform::newapi_images::NewApiImagesStreamReducer>,
    cliproxyapi_images: Option<cyder_transform::cliproxyapi_images::CliproxyapiImagesStreamReducer>,
    openrouter_images: Option<cyder_transform::openrouter_images::OpenrouterImagesStreamReducer>,
    gemini: Option<cyder_transform::gemini_images::GeminiNativeImageReducer>,
    hosted_tool: Option<cyder_transform::responses_image_tool::ResponsesImageToolReducer>,
    xai_tool: bool,
    newapi_gemini_images: bool,
    admitted_gemini_images: bool,
    applied: bool,
}

impl StreamNativeUsageReducers {
    fn new(
        response_mode: ProxyResponseMode,
        channel_api: cyder_domain::channel::ChannelApiIdentity,
    ) -> Self {
        match response_mode {
            ProxyResponseMode::Images {
                cliproxyapi: true, ..
            } => Self {
                cliproxyapi_images: Some(Default::default()),
                ..Default::default()
            },
            ProxyResponseMode::Images {
                openrouter: true, ..
            } => Self {
                openrouter_images: Some(Default::default()),
                ..Default::default()
            },
            ProxyResponseMode::Images { newapi: true, .. } => Self {
                newapi_images: Some(Default::default()),
                ..Default::default()
            },
            ProxyResponseMode::Images {
                bridge_to_gemini: false,
                cliproxyapi: false,
                ..
            } => Self {
                images: Some(Default::default()),
                ..Default::default()
            },
            ProxyResponseMode::Conversation {
                native_image_output,
                hosted_image_tool,
                upstream_protocol,
                ..
            } => Self {
                gemini: (native_image_output && upstream_protocol == UpstreamProtocol::Gemini)
                    .then(Default::default),
                hosted_tool: hosted_image_tool.then(Default::default),
                xai_tool: hosted_image_tool
                    && matches!(
                        channel_api.channel_type,
                        cyder_domain::channel::ChannelType::Xai
                            | cyder_domain::channel::ChannelType::NewApi
                    ),
                newapi_gemini_images: upstream_protocol == UpstreamProtocol::Gemini
                    && channel_api.channel_type == cyder_domain::channel::ChannelType::NewApi,
                admitted_gemini_images: native_image_output,
                ..Default::default()
            },
            _ => Self::default(),
        }
    }

    fn observe_event(&mut self, event: &SseEvent) -> Result<(), TransformFailure> {
        if event.data.trim() == "[DONE]" {
            if let Some(reducer) = self.newapi_images.as_mut() {
                reducer.observe_done_sentinel().map_err(|_| {
                    cyder_transform::transform_failure(
                        cyder_domain::request_evidence::TransformFailureOrigin::UpstreamPayload,
                        cyder_domain::request_evidence::TransformPhase::StreamDecode,
                        TransformSemanticUnit::StreamError,
                        cyder_domain::request_evidence::TransformReasonCode::InvalidProtocolShape,
                        None,
                    )
                })?;
            }
            return Ok(());
        }
        if self.xai_tool {
            let valid = serde_json::from_str::<serde_json::Value>(&event.data)
                .ok()
                .is_some_and(|value| {
                    cyder_transform::responses_image_tool::validate_xai_image_tool_stream_event(
                        &value,
                    )
                    .is_ok()
                });
            if !valid {
                return Err(cyder_transform::transform_failure(
                    cyder_domain::request_evidence::TransformFailureOrigin::UpstreamPayload,
                    cyder_domain::request_evidence::TransformPhase::StreamDecode,
                    TransformSemanticUnit::StreamError,
                    cyder_domain::request_evidence::TransformReasonCode::InvalidProtocolShape,
                    Some(cyder_transform::TransformSafeSummary::from_bytes(
                        event.data.as_bytes(),
                    )),
                ));
            }
        }
        if self.newapi_gemini_images {
            let valid = serde_json::from_str::<serde_json::Value>(&event.data)
                .ok()
                .and_then(|value| {
                    cyder_transform::gemini_images::validate_newapi_gemini_images(&value).ok()
                })
                .is_some_and(|count| count == 0 || self.admitted_gemini_images);
            if !valid {
                return Err(cyder_transform::transform_failure(
                    cyder_domain::request_evidence::TransformFailureOrigin::UpstreamPayload,
                    cyder_domain::request_evidence::TransformPhase::StreamDecode,
                    TransformSemanticUnit::StreamError,
                    cyder_domain::request_evidence::TransformReasonCode::InvalidProtocolShape,
                    Some(cyder_transform::TransformSafeSummary::from_bytes(
                        event.data.as_bytes(),
                    )),
                ));
            }
        }
        if let Some(reducer) = self.newapi_images.as_mut() {
            reducer.observe_event(event.data.as_bytes()).map_err(|_| {
                cyder_transform::transform_failure(
                    cyder_domain::request_evidence::TransformFailureOrigin::UpstreamPayload,
                    cyder_domain::request_evidence::TransformPhase::StreamDecode,
                    TransformSemanticUnit::StreamError,
                    cyder_domain::request_evidence::TransformReasonCode::InvalidProtocolShape,
                    Some(cyder_transform::TransformSafeSummary::from_bytes(
                        event.data.as_bytes(),
                    )),
                )
            })?;
        }
        if let Some(reducer) = self.images.as_mut() {
            let _ = reducer.observe_json(event.data.as_bytes());
        }
        if let Some(reducer) = self.cliproxyapi_images.as_mut() {
            let _ = reducer.observe_json(event.data.as_bytes());
        }
        if let Some(reducer) = self.openrouter_images.as_mut() {
            match serde_json::from_str::<serde_json::Value>(&event.data).map_err(|_| {
                cyder_transform::transform_failure(
                    cyder_domain::request_evidence::TransformFailureOrigin::UpstreamPayload,
                    cyder_domain::request_evidence::TransformPhase::StreamDecode,
                    TransformSemanticUnit::StreamError,
                    cyder_domain::request_evidence::TransformReasonCode::InvalidProtocolShape,
                    Some(cyder_transform::TransformSafeSummary::from_bytes(
                        event.data.as_bytes(),
                    )),
                )
            })? {
                // The platform's stream-level `error` frame ends the operation
                // without a result; it is not an image event.
                value if value.get("error").is_some() => reducer.observe_error_event(),
                value => {
                    reducer.observe_event(&value).map_err(|_| {
                        cyder_transform::transform_failure(
                            cyder_domain::request_evidence::TransformFailureOrigin::UpstreamPayload,
                            cyder_domain::request_evidence::TransformPhase::StreamDecode,
                            TransformSemanticUnit::StreamError,
                            cyder_domain::request_evidence::TransformReasonCode::InvalidProtocolShape,
                            Some(cyder_transform::TransformSafeSummary::from_bytes(
                                event.data.as_bytes(),
                            )),
                        )
                    })?;
                }
            }
        }
        let parsed = serde_json::from_str::<serde_json::Value>(&event.data).ok();
        if let (Some(reducer), Some(value)) = (self.gemini.as_mut(), parsed.as_ref())
            && value.get("candidates").is_some()
        {
            let _ = reducer.observe_chunk(value);
        }
        if let (Some(reducer), Some(value)) = (self.hosted_tool.as_mut(), parsed.as_ref()) {
            let relevant = value
                .get("type")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|kind| {
                    kind.starts_with("response.image_generation_call.")
                        || matches!(
                            kind,
                            "response.completed"
                                | "response.incomplete"
                                | "response.failed"
                                | "response.error"
                        )
                });
            if relevant {
                let _ = reducer.observe_stream_event(value);
            }
        }
        Ok(())
    }

    /// The platform reported an in-stream application failure for the image
    /// operation: the delivered frames are real, the operation is not.
    fn openrouter_images_failed(&self) -> bool {
        self.openrouter_images
            .as_ref()
            .is_some_and(|reducer| reducer.failed())
    }

    fn newapi_images_failed(&self) -> bool {
        self.newapi_images
            .as_ref()
            .is_some_and(|reducer| reducer.failed())
    }

    fn newapi_images_incomplete(&self) -> bool {
        self.newapi_images
            .as_ref()
            .is_some_and(|reducer| !reducer.valid_terminal())
    }

    async fn apply_once(&mut self, evidence_context: &Arc<TokioMutex<RequestEvidenceContext>>) {
        if self.applied {
            return;
        }
        self.applied = true;
        let evidence = evidence_context.lock().await.evidence.clone();
        let primary = evidence.usage_component_identity(1);
        let primary_spec = evidence.component_image_spec(1);
        let primary_observation = match (
            self.images.as_ref(),
            self.cliproxyapi_images.as_ref(),
            self.openrouter_images.as_ref(),
            self.gemini.as_ref(),
            primary,
        ) {
            (Some(reducer), _, _, _, Some(identity)) => reducer
                .usage_observation(identity, primary_spec.as_ref())
                .ok(),
            (_, Some(reducer), _, _, Some(identity)) => reducer
                .usage_observation(identity, primary_spec.as_ref())
                .ok(),
            (_, _, Some(reducer), _, Some(identity)) => reducer
                .usage_observation(identity, primary_spec.as_ref())
                .ok(),
            (_, _, _, Some(reducer), Some(identity)) => reducer.usage_observation(identity).ok(),
            _ => None,
        };
        let primary_observation = primary_observation.or_else(|| {
            self.newapi_images.as_ref().and_then(|reducer| {
                evidence.usage_component_identity(1).and_then(|identity| {
                    reducer
                        .usage_observation(identity, primary_spec.as_ref())
                        .ok()
                })
            })
        });
        if let Some(observation) = primary_observation
            && !evidence.apply_native_usage_component(observation)
        {
            crate::warn_event!(
                "usage.native_stream_component_not_applied",
                reason = "identity_mismatch_duplicate_or_terminal",
            );
        }
        if let Some(reducer) = self.hosted_tool.as_ref() {
            let observation = evidence.usage_component_identity(2).and_then(|identity| {
                reducer
                    .usage_observation(identity, evidence.component_image_spec(2).as_ref())
                    .ok()
            });
            if let Some(observation) = observation
                && !evidence.apply_native_usage_component(observation)
            {
                crate::warn_event!(
                    "usage.hosted_image_tool_stream_component_not_applied",
                    reason = "identity_mismatch_duplicate_or_terminal",
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn run_guarded_stream_worker(
    app_state: Arc<AppState>,
    cancellation: ProxyCancellationContext,
    coordinator: ProxyTerminationCoordinator,
    evidence_context: Arc<TokioMutex<RequestEvidenceContext>>,
    public_model_identity: Option<String>,
    channel_api: cyder_domain::channel::ChannelApiIdentity,
    response: reqwest::Response,
    url: String,
    status_code: StatusCode,
    mut user_request_lease: UserRequestLeaseFinalizer,
    downstream_protocol: DownstreamProtocol,
    upstream_protocol: UpstreamProtocol,
    response_mode: ProxyResponseMode,
    proxy_timeouts: ProxyTimeoutConfig,
    sse_response_limits: SseResponseConfig,
    response_visibility: ResponseVisibilityTracker,
    response_committed: oneshot::Receiver<StreamingResponseArtifactSessions>,
    sender: mpsc::Sender<BodyFrame>,
    request_id: RequestId,
    log_id: i64,
    worker_completed: oneshot::Sender<()>,
) {
    let worker_completion = StreamWorkerCompletion(Some(worker_completed));
    let _sensitive_release = crate::proxy::runtime::sensitive_content::SensitiveContentReleaseGuard(
        evidence_context.lock().await.sensitive_content.clone(),
    );
    run_guarded_stream_worker_body(
        app_state,
        cancellation,
        coordinator,
        evidence_context,
        public_model_identity,
        channel_api,
        response,
        url,
        status_code,
        &mut user_request_lease,
        downstream_protocol,
        upstream_protocol,
        response_mode,
        proxy_timeouts,
        sse_response_limits,
        response_visibility,
        response_committed,
        sender,
        request_id,
        log_id,
    )
    .await;
    complete_stream_worker_after(user_request_lease.release(), worker_completion).await;
}

async fn complete_stream_worker_after<F>(cleanup: F, completion: StreamWorkerCompletion)
where
    F: std::future::Future<Output = ()>,
{
    cleanup.await;
    drop(completion);
}

#[allow(clippy::too_many_arguments)]
async fn run_guarded_stream_worker_body(
    app_state: Arc<AppState>,
    cancellation: ProxyCancellationContext,
    coordinator: ProxyTerminationCoordinator,
    evidence_context: Arc<TokioMutex<RequestEvidenceContext>>,
    public_model_identity: Option<String>,
    channel_api: cyder_domain::channel::ChannelApiIdentity,
    response: reqwest::Response,
    url: String,
    status_code: StatusCode,
    user_request_lease: &mut UserRequestLeaseFinalizer,
    downstream_protocol: DownstreamProtocol,
    upstream_protocol: UpstreamProtocol,
    response_mode: ProxyResponseMode,
    proxy_timeouts: ProxyTimeoutConfig,
    sse_response_limits: SseResponseConfig,
    response_visibility: ResponseVisibilityTracker,
    response_committed: oneshot::Receiver<StreamingResponseArtifactSessions>,
    sender: mpsc::Sender<BodyFrame>,
    request_id: RequestId,
    log_id: i64,
) {
    let stream_artifact_sessions = match response_committed.await {
        Ok(sessions) => sessions,
        Err(_) => {
            user_request_lease.release().await;
            return;
        }
    };
    let StreamingResponseArtifactSessions {
        upstream_response,
        downstream_response,
    } = stream_artifact_sessions;
    let mut upstream_capture = StreamResponseArtifactCapture::new(upstream_response);
    let mut downstream_capture = DownstreamResponseArtifactCapture::new(
        downstream_response,
        sse_response_limits.downstream_body_limit_bytes,
    );
    let sensitive_context = evidence_context.lock().await.sensitive_content.clone();
    let mut sensitive = match sensitive_context
        .map(|context| {
            crate::proxy::runtime::sensitive_content::SensitiveContentStreamRestoration::new(
                context,
                downstream_protocol,
                &sse_response_limits,
            )
        })
        .transpose()
    {
        Ok(sensitive) => sensitive,
        Err(proxy_error) => {
            upstream_capture.finish_partial(ArtifactPartialReason::ExecutionInterrupted);
            finalize_guarded_transform_failure(
                &app_state,
                &cancellation,
                &coordinator,
                &sender,
                &mut downstream_capture,
                &evidence_context,
                &url,
                status_code,
                &response_visibility,
                user_request_lease,
                downstream_protocol,
                &request_id,
                &proxy_error,
            )
            .await;
            return;
        }
    };
    debug_assert!(
        response_visibility.current() >= ResponseVisibility::HeadersCommitted,
        "guarded stream worker must not consume upstream bytes before downstream headers commit"
    );

    let mut stream = response.bytes_stream();
    let mut transformer = if channel_api.definition().is_ok_and(|api| {
        api.implements_operation(cyder_domain::enums::RequestOperation::Conversation)
    }) {
        StreamTransformer::new_for_channel_api(
            app_state.transform_context(),
            &channel_api,
            downstream_protocol,
            public_model_identity.as_deref(),
        )
        .expect("materialized generation API has a validated stream usage profile")
    } else {
        StreamTransformer::new_with_public_model_identity(
            app_state.transform_context(),
            upstream_protocol,
            downstream_protocol,
            public_model_identity.as_deref(),
        )
    };
    let mut parser = SseParser::new(sse_response_limits.clone());
    let mut native_usage = StreamNativeUsageReducers::new(response_mode, channel_api);
    let mut upstream_body_limit =
        SseBodyLimitCounter::new(sse_response_limits.upstream_body_limit_bytes);
    let mut saw_nonempty_raw_body = false;
    let mut downstream_terminal_observed = false;
    let mut deferred_terminal_frames = Vec::new();
    let mut active_read_deadline = None;

    loop {
        let wait_started_at = Instant::now();
        let (read_timeout, read_phase) = if saw_nonempty_raw_body {
            (proxy_timeouts.response_idle(), TimeoutPhase::ResponseIdle)
        } else {
            (proxy_timeouts.first_byte(), TimeoutPhase::FirstByte)
        };
        let read_deadline =
            *active_read_deadline.get_or_insert_with(|| wait_started_at + read_timeout);
        let watchdog = coordinator.arm_total_watchdog(
            cancellation
                .total_deadline()
                .expect("proxy total deadline must be initialized before guarded Body"),
        );
        let read_result = tokio::select! {
            biased;
            cause = cancellation.cancelled() => {
                let partial_reason = match cause {
                    crate::service::lifecycle::RequestCancellationCause::ClientDisconnected => {
                        ArtifactPartialReason::ClientCancelled
                    }
                    crate::service::lifecycle::RequestCancellationCause::GatewayShutdown => {
                        ArtifactPartialReason::ShutdownInterrupted
                    }
                };
                upstream_capture.finish_partial(partial_reason);
                downstream_capture.finish_partial(partial_reason);
                sync_stream_usage_to_evidence_context(
                    &evidence_context,
                    &mut transformer,
                    false,
                )
                .await;
                snapshot_and_record_stream_transform_summary_once(&evidence_context, &transformer).await;
                return;
            },
            result = timeout_at(read_deadline, stream.next()) => match result {
                Ok(Some(Ok(chunk))) => Ok(Some(chunk)),
                Ok(Some(Err(error))) => {
                    if error.is_timeout() {
                        Err(ProxyError::upstream_timeout(
                            read_phase,
                            ExecutionStage::UpstreamResponse,
                            response_visibility.current(),
                            format!("LLM stream transport failed during {read_phase:?}"),
                        ))
                    } else {
                        Err(ProxyError::gateway(
                            ProxyErrorCode::UpstreamResponseError,
                            ExecutionStage::UpstreamResponse,
                            response_visibility.current(),
                            None,
                            format!("LLM stream transport failed: {error}"),
                        ))
                    }
                }
                Ok(None) => Ok(None),
                Err(_) => Err(ProxyError::upstream_timeout(
                    read_phase,
                    ExecutionStage::UpstreamResponse,
                    response_visibility.current(),
                    format!("LLM stream timed out during the {read_phase:?} phase"),
                )),
            },
            watchdog_result = watchdog.wait() => match watchdog_timeout_phase(
                watchdog_result,
                &cancellation,
                &coordinator,
            ) {
                Some(phase) => Err(ProxyError::upstream_timeout(
                    phase,
                    ExecutionStage::UpstreamResponse,
                    response_visibility.current(),
                    format!("LLM stream exceeded the {phase:?} timeout"),
                )),
                None => {
                    let partial_reason = match cancellation.cancellation_cause() {
                        Some(crate::service::lifecycle::RequestCancellationCause::ClientDisconnected) => {
                            ArtifactPartialReason::ClientCancelled
                        }
                        Some(crate::service::lifecycle::RequestCancellationCause::GatewayShutdown) => {
                            ArtifactPartialReason::ShutdownInterrupted
                        }
                        None => ArtifactPartialReason::ExecutionInterrupted,
                    };
                    upstream_capture.finish_partial(partial_reason);
                    downstream_capture.finish_partial(partial_reason);
                    snapshot_and_record_stream_transform_summary_once(&evidence_context, &transformer).await;
                    return;
                }
            },
        };

        let at_eof = matches!(read_result, Ok(None));
        let mut upstream_limit_exceeded = false;
        let mut next_item = match read_result {
            Ok(Some(chunk)) => {
                let received_at = Instant::now();
                cancellation.timing().observe_upstream_raw_chunk(
                    &chunk,
                    Utc::now().timestamp_millis(),
                    wait_started_at,
                    received_at,
                );
                if !chunk.is_empty() {
                    saw_nonempty_raw_body = true;
                    active_read_deadline = None;
                }

                let decision = upstream_body_limit.take_prefix(chunk.len());
                upstream_limit_exceeded = decision.limit_exceeded;
                let allowed_chunk = chunk.slice(..decision.accepted_prefix_bytes);
                let allowed_chunk = match validate_stream_chunk(
                    allowed_chunk,
                    sse_response_limits.buffer_limit_bytes,
                    &response_visibility,
                ) {
                    Ok(chunk) => chunk,
                    Err(failure) => {
                        let proxy_error = ProxyError::gateway(
                            ProxyErrorCode::UpstreamResponseError,
                            ExecutionStage::UpstreamResponse,
                            failure.response_visibility.current(),
                            None,
                            failure.operator_message,
                        );
                        parser.finish_abnormally();
                        upstream_capture
                            .finish_partial(partial_reason_for_proxy_error(&proxy_error));
                        snapshot_and_record_stream_transform_summary_once(
                            &evidence_context,
                            &transformer,
                        )
                        .await;
                        finalize_guarded_stream_failure(
                            &app_state,
                            &cancellation,
                            &coordinator,
                            &sender,
                            &mut downstream_capture,
                            &evidence_context,
                            &url,
                            status_code,
                            &response_visibility,
                            user_request_lease,
                            &proxy_error,
                        )
                        .await;
                        return;
                    }
                };
                if !allowed_chunk.is_empty() {
                    transformer.record_entry();
                    evidence_context
                        .lock()
                        .await
                        .evidence
                        .record_transform_run_fact(
                            cyder_transform::TransformSide::Response,
                            cyder_transform::TransformRunFact::Entered,
                        );
                }
                parser
                    .feed_raw(&allowed_chunk)
                    .map(|record| record.map(SseNormalFinishItem::Record))
            }
            Ok(None) => parser.finish_raw(),
            Err(proxy_error) => {
                parser.finish_abnormally();
                upstream_capture.finish_partial(partial_reason_for_proxy_error(&proxy_error));
                snapshot_and_record_stream_transform_summary_once(&evidence_context, &transformer)
                    .await;
                finalize_guarded_stream_failure(
                    &app_state,
                    &cancellation,
                    &coordinator,
                    &sender,
                    &mut downstream_capture,
                    &evidence_context,
                    &url,
                    status_code,
                    &response_visibility,
                    user_request_lease,
                    &proxy_error,
                )
                .await;
                return;
            }
        };

        loop {
            let item = match next_item {
                Ok(Some(item)) => item,
                Ok(None) => break,
                Err(parse_error) => {
                    parser.finish_abnormally();
                    upstream_capture.finish_partial(ArtifactPartialReason::ExecutionInterrupted);
                    let proxy_error = upstream_stream_error(
                        ProxyErrorCode::UpstreamResponseError,
                        &response_visibility,
                        format!("SSE response parsing failed: {parse_error}"),
                    );
                    if matches!(
                        parse_error,
                        crate::utils::sse::SseParseError::InvalidUtf8
                            | crate::utils::sse::SseParseError::FeedAfterFinish
                    ) {
                        let failure = cyder_transform::transform_failure(
                            cyder_domain::request_evidence::TransformFailureOrigin::UpstreamPayload,
                            cyder_domain::request_evidence::TransformPhase::StreamDecode,
                            cyder_domain::request_evidence::TransformSemanticUnit::StreamFrame,
                            cyder_domain::request_evidence::TransformReasonCode::SourceDecodeFailed,
                            None,
                        );
                        snapshot_and_record_stream_transform_failure_once(
                            &evidence_context,
                            &transformer,
                            &failure,
                        )
                        .await;
                    } else {
                        snapshot_and_record_stream_transform_summary_once(
                            &evidence_context,
                            &transformer,
                        )
                        .await;
                    }
                    finalize_guarded_stream_failure(
                        &app_state,
                        &cancellation,
                        &coordinator,
                        &sender,
                        &mut downstream_capture,
                        &evidence_context,
                        &url,
                        status_code,
                        &response_visibility,
                        user_request_lease,
                        &proxy_error,
                    )
                    .await;
                    return;
                }
            };

            let (raw, frame) = match item {
                SseNormalFinishItem::Record(SseRawRecord { raw, frame }) => (raw, Some(frame)),
                SseNormalFinishItem::Tail(tail) => {
                    debug_assert!(at_eof, "SSE tail is only available at normal EOF");
                    (tail, None)
                }
            };
            if let Err(proxy_error) = upstream_capture
                .append_when_available(raw, &cancellation, &response_visibility)
                .await
            {
                parser.finish_abnormally();
                downstream_capture.finish_partial(partial_reason_for_proxy_error(&proxy_error));
                sync_stream_usage_to_evidence_context(&evidence_context, &mut transformer, false)
                    .await;
                snapshot_and_record_stream_transform_summary_once(&evidence_context, &transformer)
                    .await;
                finalize_guarded_stream_failure(
                    &app_state,
                    &cancellation,
                    &coordinator,
                    &sender,
                    &mut downstream_capture,
                    &evidence_context,
                    &url,
                    status_code,
                    &response_visibility,
                    user_request_lease,
                    &proxy_error,
                )
                .await;
                return;
            }
            let Some(frame) = frame else {
                next_item = parser.finish_raw();
                continue;
            };

            if let SseFrame::Event(event) = frame {
                let source_done = matches!(response_mode, ProxyResponseMode::Conversation { .. })
                    && upstream_protocol == UpstreamProtocol::Openai
                    && is_sse_done_sentinel(&event);
                let transform_output = match native_usage
                    .observe_event(&event)
                    .and_then(|()| transformer.transform_event_with_observation(event))
                {
                    Ok(output) => output,
                    Err(failure) => {
                        parser.finish_abnormally();
                        if transformer.source_termination().is_some()
                            || failure.semantic_unit == TransformSemanticUnit::StreamError
                        {
                            upstream_capture.finish_complete();
                        } else {
                            upstream_capture
                                .finish_partial(ArtifactPartialReason::ExecutionInterrupted);
                        }
                        let proxy_error = transform_failure_to_proxy_error(
                            &failure,
                            response_visibility.current(),
                        );
                        snapshot_and_record_stream_transform_failure_once(
                            &evidence_context,
                            &transformer,
                            &failure,
                        )
                        .await;
                        if native_usage.newapi_images_failed() {
                            native_usage.apply_once(&evidence_context).await;
                        }
                        sync_stream_usage_to_evidence_context(
                            &evidence_context,
                            &mut transformer,
                            false,
                        )
                        .await;
                        if matches!(
                            transformer.source_termination(),
                            Some(SourceStreamTermination::Failed)
                        ) || failure.semantic_unit == TransformSemanticUnit::StreamError
                        {
                            sync_stream_usage_to_evidence_context(
                                &evidence_context,
                                &mut transformer,
                                true,
                            )
                            .await;
                            evidence_context
                                .lock()
                                .await
                                .evidence
                                .record_upstream_outcome(
                                    cyder_domain::enums::UpstreamOutcome::Failed,
                                );
                        }
                        finalize_guarded_transform_failure(
                            &app_state,
                            &cancellation,
                            &coordinator,
                            &sender,
                            &mut downstream_capture,
                            &evidence_context,
                            &url,
                            status_code,
                            &response_visibility,
                            user_request_lease,
                            downstream_protocol,
                            &request_id,
                            &proxy_error,
                        )
                        .await;
                        return;
                    }
                };
                let meaningful_output_observed = transform_output.value.meaningful_output_observed;
                let transformed_events = transform_output.value.events;
                sync_stream_usage_to_evidence_context(&evidence_context, &mut transformer, false)
                    .await;
                // Generic OpenAI has no declared channel usage profile. Its
                // validated DONE still ends the source: entering the EOF exit
                // after sending it can produce a second terminal target frame
                // and strand finalization when the completed Body rejects it.
                let source_termination = transformer
                    .source_termination()
                    .or_else(|| source_done.then_some(SourceStreamTermination::Succeeded));
                if let Some(source_termination) = source_termination {
                    transformer.record_completion();
                    native_usage.apply_once(&evidence_context).await;
                    sync_stream_usage_to_evidence_context(
                        &evidence_context,
                        &mut transformer,
                        true,
                    )
                    .await;
                    evidence_context
                        .lock()
                        .await
                        .evidence
                        .record_upstream_outcome(match source_termination {
                            SourceStreamTermination::Succeeded => {
                                cyder_domain::enums::UpstreamOutcome::Succeeded
                            }
                            SourceStreamTermination::Failed => {
                                cyder_domain::enums::UpstreamOutcome::Failed
                            }
                        });
                }
                if source_termination.is_some() && !upstream_limit_exceeded {
                    upstream_capture.finish_complete();
                }
                let transformed_events = match sensitive.as_mut() {
                    Some(sensitive) => match sensitive
                        .process(
                            app_state.sensitive_content().as_ref(),
                            transformed_events,
                            false,
                            &cancellation,
                            response_visibility.current(),
                        )
                        .await
                    {
                        Ok(events) => events,
                        Err(proxy_error) => {
                            parser.finish_abnormally();
                            if source_termination.is_some() {
                                upstream_capture.finish_complete();
                            } else {
                                upstream_capture
                                    .finish_partial(ArtifactPartialReason::ExecutionInterrupted);
                            }
                            snapshot_and_record_stream_transform_summary_once(
                                &evidence_context,
                                &transformer,
                            )
                            .await;
                            finalize_guarded_transform_failure(
                                &app_state,
                                &cancellation,
                                &coordinator,
                                &sender,
                                &mut downstream_capture,
                                &evidence_context,
                                &url,
                                status_code,
                                &response_visibility,
                                user_request_lease,
                                downstream_protocol,
                                &request_id,
                                &proxy_error,
                            )
                            .await;
                            return;
                        }
                    },
                    None => {
                        crate::proxy::runtime::sensitive_content::RestoredEvents(transformed_events)
                    }
                };
                if source_termination.is_some() {
                    if let Some(sensitive) = &mut sensitive {
                        sensitive.close();
                    }
                }
                let transformed_event_count = transformed_events.0.len();
                let produced_terminal_event_index = source_termination
                    .is_some()
                    .then(|| transformed_event_count.checked_sub(1))
                    .flatten();
                for (event_index, transformed_event) in transformed_events.into_iter().enumerate() {
                    let downstream_openai_done =
                        is_downstream_openai_done_event(downstream_protocol, &transformed_event);
                    let downstream_event_terminal =
                        is_downstream_terminal_event(downstream_protocol, &transformed_event);
                    downstream_terminal_observed |= downstream_event_terminal;
                    let downstream_done_sentinel = is_sse_done_sentinel(&transformed_event);
                    let transformed_chunk = transformed_event.to_bytes().freeze();
                    let chunk_is_nonempty = !transformed_chunk.is_empty();
                    let downstream_terminal = produced_terminal_event_index == Some(event_index)
                        || downstream_done_sentinel;
                    if let Err(proxy_error) = downstream_capture
                        .append_event_when_available(
                            &transformed_chunk,
                            downstream_terminal,
                            &cancellation,
                            &response_visibility,
                        )
                        .await
                    {
                        parser.finish_abnormally();
                        upstream_capture
                            .finish_partial(partial_reason_for_proxy_error(&proxy_error));
                        snapshot_and_record_stream_transform_summary_once(
                            &evidence_context,
                            &transformer,
                        )
                        .await;
                        finalize_guarded_stream_failure(
                            &app_state,
                            &cancellation,
                            &coordinator,
                            &sender,
                            &mut downstream_capture,
                            &evidence_context,
                            &url,
                            status_code,
                            &response_visibility,
                            user_request_lease,
                            &proxy_error,
                        )
                        .await;
                        return;
                    }
                    let defer_success = source_termination != Some(SourceStreamTermination::Failed)
                        && !native_usage.openrouter_images_failed()
                        && !native_usage.newapi_images_failed()
                        && (downstream_terminal
                            || downstream_event_terminal
                            || !deferred_terminal_frames.is_empty());
                    let delivery = if defer_success {
                        deferred_terminal_frames.push((transformed_chunk, downstream_terminal));
                        Ok(())
                    } else if downstream_terminal {
                        send_terminal_body_event(
                            &sender,
                            transformed_chunk,
                            &cancellation,
                            &coordinator,
                        )
                        .await
                    } else {
                        send_body_frame(&sender, Ok(transformed_chunk), &cancellation, &coordinator)
                            .await
                    };
                    if let Err(delivery_error) = delivery {
                        let partial_reason = partial_reason_for_delivery_error(delivery_error);
                        upstream_capture.finish_partial(partial_reason);
                        downstream_capture.finish_partial(partial_reason);
                        let proxy_error = match delivery_error {
                            FrameDeliveryError::ClientCancelled
                            | FrameDeliveryError::DownstreamDropped => {
                                snapshot_and_record_stream_transform_summary_once(
                                    &evidence_context,
                                    &transformer,
                                )
                                .await;
                                cancellation.cancel_now(
                                    "downstream stopped consuming the guarded stream body",
                                );
                                return;
                            }
                            FrameDeliveryError::GatewayShutdown => return,
                            FrameDeliveryError::Timeout { phase } => ProxyError::upstream_timeout(
                                phase,
                                ExecutionStage::DownstreamSend,
                                response_visibility.current(),
                                format!("guarded stream body exceeded the {phase:?} timeout"),
                            ),
                        };
                        snapshot_and_record_stream_transform_summary_once(
                            &evidence_context,
                            &transformer,
                        )
                        .await;
                        coordinator.try_terminate_error(&proxy_error);
                        finalize_streaming_error_and_release(
                            &app_state,
                            &cancellation,
                            &coordinator,
                            &evidence_context,
                            &url,
                            status_code,
                            user_request_lease,
                            &proxy_error,
                        )
                        .await;
                        return;
                    }
                    if chunk_is_nonempty {
                        let delivered_at = tokio::time::Instant::now();
                        let delivered_wall_clock_ms = Utc::now().timestamp_millis();
                        cancellation
                            .timing()
                            .mark_first_response_body(delivered_wall_clock_ms, delivered_at);
                        if meaningful_output_observed {
                            cancellation
                                .timing()
                                .mark_first_token(delivered_wall_clock_ms, delivered_at);
                        }
                    }
                    if downstream_openai_done && !upstream_limit_exceeded {
                        // The `[DONE]` sentinel ends an images stream before the
                        // transformer reports a source termination; the native
                        // reducers still own the delivered facts.
                        native_usage.apply_once(&evidence_context).await;
                        sync_stream_usage_to_evidence_context(
                            &evidence_context,
                            &mut transformer,
                            true,
                        )
                        .await;
                        upstream_capture.finish_complete();
                        downstream_capture.finish_complete();
                        finalize_guarded_stream_success(
                            &app_state,
                            &cancellation,
                            &coordinator,
                            &evidence_context,
                            transformer,
                            &url,
                            status_code,
                            user_request_lease,
                            &sender,
                            deferred_terminal_frames,
                        )
                        .await;
                        return;
                    }
                }
                if !upstream_limit_exceeded {
                    match source_termination {
                        Some(SourceStreamTermination::Succeeded) => {
                            if downstream_terminal_observed {
                                downstream_capture.finish_complete();
                            } else {
                                downstream_capture
                                    .finish_partial(ArtifactPartialReason::ExecutionInterrupted);
                            }
                            finalize_guarded_stream_success(
                                &app_state,
                                &cancellation,
                                &coordinator,
                                &evidence_context,
                                transformer,
                                &url,
                                status_code,
                                user_request_lease,
                                &sender,
                                deferred_terminal_frames,
                            )
                            .await;
                            return;
                        }
                        Some(SourceStreamTermination::Failed) => {
                            if downstream_terminal_observed {
                                downstream_capture.finish_complete();
                            } else {
                                downstream_capture
                                    .finish_partial(ArtifactPartialReason::ExecutionInterrupted);
                            }
                            let proxy_error = upstream_stream_error(
                                ProxyErrorCode::UpstreamResponseError,
                                &response_visibility,
                                "Upstream stream reported an application failure",
                            );
                            snapshot_and_record_stream_transform_summary_once(
                                &evidence_context,
                                &transformer,
                            )
                            .await;
                            sync_stream_usage_to_evidence_context(
                                &evidence_context,
                                &mut transformer,
                                true,
                            )
                            .await;
                            evidence_context
                                .lock()
                                .await
                                .evidence
                                .record_upstream_outcome(
                                    cyder_domain::enums::UpstreamOutcome::Failed,
                                );
                            coordinator.try_terminate_error(&proxy_error);
                            finalize_streaming_error_and_release(
                                &app_state,
                                &cancellation,
                                &coordinator,
                                &evidence_context,
                                &url,
                                status_code,
                                user_request_lease,
                                &proxy_error,
                            )
                            .await;
                            return;
                        }
                        None => {}
                    }
                }
            }

            if native_usage.openrouter_images_failed() || native_usage.newapi_images_failed() {
                // The platform reported an application failure inside the
                // stream. Its terminal error frame has already been forwarded,
                // so the attempt is recorded as failed rather than succeeding on
                // a stream that never delivered an image.
                native_usage.apply_once(&evidence_context).await;
                sync_stream_usage_to_evidence_context(&evidence_context, &mut transformer, true)
                    .await;
                evidence_context
                    .lock()
                    .await
                    .evidence
                    .record_upstream_outcome(cyder_domain::enums::UpstreamOutcome::Failed);
                if !upstream_limit_exceeded {
                    upstream_capture.finish_complete();
                }
                if downstream_terminal_observed {
                    downstream_capture.finish_complete();
                } else {
                    downstream_capture.finish_partial(ArtifactPartialReason::ExecutionInterrupted);
                }
                snapshot_and_record_stream_transform_summary_once(&evidence_context, &transformer)
                    .await;
                let proxy_error = upstream_stream_error(
                    ProxyErrorCode::UpstreamResponseError,
                    &response_visibility,
                    "Upstream stream reported an application failure",
                );
                coordinator.try_terminate_error(&proxy_error);
                finalize_streaming_error_and_release(
                    &app_state,
                    &cancellation,
                    &coordinator,
                    &evidence_context,
                    &url,
                    status_code,
                    user_request_lease,
                    &proxy_error,
                )
                .await;
                return;
            }

            next_item = if at_eof {
                parser.finish_raw()
            } else {
                parser
                    .feed_raw(&[])
                    .map(|record| record.map(SseNormalFinishItem::Record))
            };
        }
        if upstream_limit_exceeded {
            parser.finish_abnormally();
            upstream_capture.finish_partial(ArtifactPartialReason::BodyLimitExceeded);
            let proxy_error = upstream_stream_error(
                ProxyErrorCode::UpstreamResponseError,
                &response_visibility,
                format!(
                    "SSE upstream application body exceeded {} bytes",
                    sse_response_limits.upstream_body_limit_bytes
                ),
            );
            snapshot_and_record_stream_transform_summary_once(&evidence_context, &transformer)
                .await;
            finalize_guarded_stream_failure(
                &app_state,
                &cancellation,
                &coordinator,
                &sender,
                &mut downstream_capture,
                &evidence_context,
                &url,
                status_code,
                &response_visibility,
                user_request_lease,
                &proxy_error,
            )
            .await;
            return;
        }
        if at_eof {
            upstream_capture.finish_complete();
            break;
        }
    }

    if cancellation.is_cancelled() {
        downstream_capture.finish_partial(ArtifactPartialReason::ClientCancelled);
        snapshot_and_record_stream_transform_summary_once(&evidence_context, &transformer).await;
        return;
    }
    if native_usage.newapi_images_incomplete() {
        let proxy_error = upstream_stream_error(
            ProxyErrorCode::UpstreamResponseError,
            &response_visibility,
            "New API Images stream ended without a usable terminal image",
        );
        snapshot_and_record_stream_transform_summary_once(&evidence_context, &transformer).await;
        finalize_guarded_stream_failure(
            &app_state,
            &cancellation,
            &coordinator,
            &sender,
            &mut downstream_capture,
            &evidence_context,
            &url,
            status_code,
            &response_visibility,
            user_request_lease,
            &proxy_error,
        )
        .await;
        return;
    }
    if let Err(failure) = transformer.validate_source_termination() {
        sync_stream_usage_to_evidence_context(&evidence_context, &mut transformer, false).await;
        let proxy_error = transform_failure_to_proxy_error(&failure, response_visibility.current());
        snapshot_and_record_stream_transform_failure_once(
            &evidence_context,
            &transformer,
            &failure,
        )
        .await;
        finalize_guarded_transform_failure(
            &app_state,
            &cancellation,
            &coordinator,
            &sender,
            &mut downstream_capture,
            &evidence_context,
            &url,
            status_code,
            &response_visibility,
            user_request_lease,
            downstream_protocol,
            &request_id,
            &proxy_error,
        )
        .await;
        return;
    }
    sync_stream_usage_to_evidence_context(&evidence_context, &mut transformer, true).await;
    native_usage.apply_once(&evidence_context).await;
    evidence_context
        .lock()
        .await
        .evidence
        .record_upstream_outcome(cyder_domain::enums::UpstreamOutcome::Succeeded);
    let mut eof_events = match transformer.finalize_source_eof_events() {
        Ok(success) => success.value,
        Err(failure) => {
            let proxy_error =
                transform_failure_to_proxy_error(&failure, response_visibility.current());
            snapshot_and_record_stream_transform_failure_once(
                &evidence_context,
                &transformer,
                &failure,
            )
            .await;
            finalize_guarded_transform_failure(
                &app_state,
                &cancellation,
                &coordinator,
                &sender,
                &mut downstream_capture,
                &evidence_context,
                &url,
                status_code,
                &response_visibility,
                user_request_lease,
                downstream_protocol,
                &request_id,
                &proxy_error,
            )
            .await;
            return;
        }
    };
    transformer.record_completion();
    // Keep the legacy Gemini/OpenAI EOF sentinel inside the same restoration
    // and byte/frame budget boundary as every other downstream event.
    if downstream_protocol == DownstreamProtocol::Openai
        && upstream_protocol == UpstreamProtocol::Gemini
        && !eof_events
            .iter()
            .any(|event| is_downstream_openai_done_event(downstream_protocol, event))
    {
        crate::debug_event!(
            "proxy.stream_done_synthesized",
            request_id = &request_id,
            log_id = log_id,
            downstream_protocol = format!("{downstream_protocol:?}"),
            upstream_protocol = format!("{upstream_protocol:?}"),
        );
        eof_events.push(SseEvent {
            data: "[DONE]".into(),
            ..Default::default()
        });
    }
    let eof_events = match sensitive.as_mut() {
        Some(sensitive) => match sensitive
            .process(
                app_state.sensitive_content().as_ref(),
                eof_events,
                true,
                &cancellation,
                response_visibility.current(),
            )
            .await
        {
            Ok(events) => events,
            Err(proxy_error) => {
                snapshot_and_record_stream_transform_summary_once(&evidence_context, &transformer)
                    .await;
                finalize_guarded_transform_failure(
                    &app_state,
                    &cancellation,
                    &coordinator,
                    &sender,
                    &mut downstream_capture,
                    &evidence_context,
                    &url,
                    status_code,
                    &response_visibility,
                    user_request_lease,
                    downstream_protocol,
                    &request_id,
                    &proxy_error,
                )
                .await;
                return;
            }
        },
        None => crate::proxy::runtime::sensitive_content::RestoredEvents(eof_events),
    };
    if let Some(sensitive) = &mut sensitive {
        sensitive.close();
    }
    for event in eof_events {
        downstream_terminal_observed |= is_downstream_terminal_event(downstream_protocol, &event);
        let downstream_terminal = is_sse_done_sentinel(&event);
        let event_bytes = event.to_bytes().freeze();
        if let Err(proxy_error) = downstream_capture
            .append_event_when_available(
                &event_bytes,
                downstream_terminal,
                &cancellation,
                &response_visibility,
            )
            .await
        {
            snapshot_and_record_stream_transform_summary_once(&evidence_context, &transformer)
                .await;
            finalize_guarded_stream_failure(
                &app_state,
                &cancellation,
                &coordinator,
                &sender,
                &mut downstream_capture,
                &evidence_context,
                &url,
                status_code,
                &response_visibility,
                user_request_lease,
                &proxy_error,
            )
            .await;
            return;
        }
        let delivery = if downstream_terminal
            || is_downstream_terminal_event(downstream_protocol, &event)
            || !deferred_terminal_frames.is_empty()
        {
            deferred_terminal_frames.push((event_bytes, downstream_terminal));
            Ok(())
        } else {
            send_body_frame(&sender, Ok(event_bytes), &cancellation, &coordinator).await
        };
        if let Err(delivery_error) = delivery {
            downstream_capture.finish_partial(partial_reason_for_delivery_error(delivery_error));
            match delivery_error {
                FrameDeliveryError::ClientCancelled | FrameDeliveryError::DownstreamDropped => {
                    snapshot_and_record_stream_transform_summary_once(
                        &evidence_context,
                        &transformer,
                    )
                    .await;
                    cancellation.cancel_now("downstream stopped consuming the guarded stream body");
                }
                FrameDeliveryError::GatewayShutdown => {}
                FrameDeliveryError::Timeout { phase } => {
                    let proxy_error = ProxyError::upstream_timeout(
                        phase,
                        ExecutionStage::DownstreamSend,
                        response_visibility.current(),
                        format!("guarded stream body exceeded the {phase:?} timeout"),
                    );
                    snapshot_and_record_stream_transform_summary_once(
                        &evidence_context,
                        &transformer,
                    )
                    .await;
                    coordinator.try_terminate_error(&proxy_error);
                    finalize_streaming_error_and_release(
                        &app_state,
                        &cancellation,
                        &coordinator,
                        &evidence_context,
                        &url,
                        status_code,
                        user_request_lease,
                        &proxy_error,
                    )
                    .await;
                }
            }
            return;
        }
    }
    if downstream_terminal_observed {
        downstream_capture.finish_complete();
    } else {
        downstream_capture.finish_partial(ArtifactPartialReason::ExecutionInterrupted);
    }
    // A stream may legally end at EOF without an explicit terminator frame. A
    // native reducer only applies once its own terminal stage was observed, and
    // applying twice is a no-op, so the delivered facts are still recorded.
    native_usage.apply_once(&evidence_context).await;
    sync_stream_usage_to_evidence_context(&evidence_context, &mut transformer, true).await;
    finalize_guarded_stream_success(
        &app_state,
        &cancellation,
        &coordinator,
        &evidence_context,
        transformer,
        &url,
        status_code,
        user_request_lease,
        &sender,
        deferred_terminal_frames,
    )
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn worker_completion_waits_for_owned_cleanup() {
        let (release_cleanup, cleanup_released) = oneshot::channel();
        let (completed, mut worker_completed) = oneshot::channel();
        let task = tokio::spawn(complete_stream_worker_after(
            async move {
                cleanup_released
                    .await
                    .expect("cleanup gate should remain owned");
            },
            StreamWorkerCompletion(Some(completed)),
        ));

        tokio::task::yield_now().await;
        assert!(matches!(
            worker_completed.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ));

        release_cleanup
            .send(())
            .expect("cleanup should still be waiting");
        task.await.expect("completion ordering task should join");
        worker_completed
            .await
            .expect("worker completion must follow cleanup");
    }
}
