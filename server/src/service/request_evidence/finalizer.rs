use std::{
    panic::AssertUnwindSafe,
    sync::{Arc, Mutex},
};

use futures::FutureExt;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

use crate::service::{
    artifact::ArtifactCaptureHandle, metrics::process::ProcessMetrics,
    runtime::credit::CreditRuntimeLease,
};

use super::{
    DiagnosticEventV5, EvidenceAdmissionResult, EvidenceErrorCategory, EvidenceGapReason,
    EvidenceSubmission, EvidenceWriter, RequestCompletionNotifier, RequestCompletionPersistence,
    RequestEvidenceFinish, RequestRecord, RequestRecordId,
};

pub(crate) struct FrozenRequestEvidence {
    pub(crate) request_id: RequestRecordId,
    pub(crate) request_record: super::RequestRecordInput,
    pub(crate) native: Option<super::terminal_v22::NativeCaptureV22>,
    #[cfg(test)]
    pub(crate) source_api_key_version_id: Option<i64>,
    pub(crate) user_identity: Option<cyder_domain::user::UserIdentity>,
    #[cfg(test)]
    pub(crate) usage_fact: cyder_domain::usage::v2::RequestUsageFact,
    pub(crate) diagnostic_events: Vec<DiagnosticEventV5>,
    pub(crate) artifact_captures: Vec<ArtifactCaptureHandle>,
    pub(crate) credit_lease: Option<CreditRuntimeLease>,
    pub(crate) dispatch_pricing: Option<super::dispatch_pricing::FrozenEvidencePricing>,
    #[cfg(test)]
    pub(crate) billing_profiles: Vec<cyder_database::terminal_v17::BillingProfileSnapshotV17>,
    pub(crate) diagnostic_context:
        Option<cyder_domain::model_diagnostics::DiagnosticRequestContext>,
    pub(crate) completion: Option<RequestCompletionNotifier>,
    pub(crate) sensitive_content_summary:
        Option<cyder_domain::sensitive_content::SensitiveContentSummaryV1>,
}

impl FrozenRequestEvidence {
    async fn finalize(
        self,
        writer: &EvidenceWriter,
        process_metrics: &ProcessMetrics,
        shutdown: &CancellationToken,
    ) -> RequestEvidenceFinish {
        #[cfg(test)]
        let started = std::time::Instant::now();
        let FrozenRequestEvidence {
            request_id,
            request_record,
            #[cfg(test)]
            source_api_key_version_id,
            user_identity,
            #[cfg(test)]
            usage_fact,
            native,
            diagnostic_events,
            artifact_captures,
            credit_lease,
            dispatch_pricing,
            #[cfg(test)]
            billing_profiles,
            diagnostic_context,
            sensitive_content_summary,
            mut completion,
        } = self;
        let mut artifact_initial_manifests = Vec::with_capacity(artifact_captures.len());
        let mut artifact_ownership = Vec::with_capacity(artifact_captures.len());
        for capture in artifact_captures {
            let resolved = capture.resolve_for_finalization(shutdown).await;
            let (manifest, ownership) = resolved.into_parts();
            artifact_initial_manifests.push(manifest);
            artifact_ownership.extend(ownership);
        }
        #[cfg(test)]
        let capture_elapsed = started.elapsed();

        let sequence = writer.allocate_submission_sequence();
        let record_id = writer.allocate_record_id();
        let prepared = (|| -> Result<super::writer::TerminalRequestInput, super::terminal_v22::NativeTerminalErrorV22> {
            #[cfg(test)]
            if let Some(source_version) = source_api_key_version_id {
                let input = build_terminal_input_v19(
                    record_id,
                    source_version,
                    RequestRecord::try_new(request_record)
                        .map_err(|_| "invalid historical request facts")?,
                    usage_fact,
                    dispatch_pricing,
                    billing_profiles,
                    artifact_initial_manifests,
                    diagnostic_context,
                )?;
                if let Some(completion) = completion.as_mut() {
                    completion.set_envelope_v19(&input.envelope);
                }
                process_metrics.record_terminal_graph_v19(&input.envelope, &diagnostic_events);
                return match user_identity {
                    Some(identity) => {
                        Ok(
                            build_terminal_input_v20(input, identity, sensitive_content_summary)?
                                .into(),
                        )
                    }
                    None => Ok(input.into()),
                };
            }
            let identity = user_identity.ok_or("authenticated User identity missing")?;
            let input = super::terminal_v22::build_terminal_input_v22(
                record_id,
                chrono::Utc::now().timestamp_millis(),
                identity,
                request_record,
                native.ok_or("native capture is missing")?,
                dispatch_pricing,
                artifact_initial_manifests,
                diagnostic_context,
                sensitive_content_summary,
            )?;
            if let Some(completion) = completion.as_mut() {
                completion.set_terminal_v22(&input.terminal());
            }
            process_metrics.record_terminal_v22(&input.terminal(), &diagnostic_events);
            #[cfg(test)]
            writer.capture_native_input_for_test(&input);
            Ok(input.into())
        })();
        let input = match prepared {
            Ok(input) => input,
            Err(error) => {
                let category = error.category();
                let reason = error.to_string();
                #[cfg(test)]
                eprintln!("test terminal input rejected: {reason}");
                crate::error_event!(
                    "persistence.request_record_freeze_failed",
                    field = "terminal_input",
                    reason = reason
                );
                writer.complete_freeze_gap(
                    sequence,
                    &request_id,
                    EvidenceGapReason::FreezeInvalid,
                    category,
                );
                if let Some(completion) = completion.take() {
                    completion.complete(RequestCompletionPersistence::Failed {
                        reason: EvidenceGapReason::FreezeInvalid,
                        error_category: Some(category),
                    });
                }
                return RequestEvidenceFinish::InvalidSnapshot;
            }
        };
        let submission = EvidenceSubmission::with_resources(
            sequence,
            input,
            artifact_ownership,
            credit_lease,
            completion,
        );

        let finish = match writer.admit_submission(submission).await {
            EvidenceAdmissionResult::Accepted(_) => RequestEvidenceFinish::Submitted,
            EvidenceAdmissionResult::Gap { .. } => RequestEvidenceFinish::WriterRejected,
        };
        #[cfg(test)]
        if started.elapsed() > std::time::Duration::from_millis(500) {
            static LOGGED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            if LOGGED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 12 {
                eprintln!(
                    "statistics_finalizer_slow request={} capture_ms={} total_ms={}",
                    request_id.as_str(),
                    capture_elapsed.as_millis(),
                    started.elapsed().as_millis()
                );
            }
        }
        finish
    }
}

#[cfg(test)]
fn build_terminal_input_v20(
    graph: cyder_database::terminal_v19::TerminalRequestInputV19,
    user_identity: cyder_domain::user::UserIdentity,
    sensitive_content_summary: Option<cyder_domain::sensitive_content::SensitiveContentSummaryV1>,
) -> Result<cyder_database::terminal_v20::TerminalRequestInputV20, &'static str> {
    use cyder_domain::request_evidence::{
        v19::EvidenceEnvelopeV19Input,
        v20::{EvidenceEnvelopeV20, EvidenceEnvelopeV20Input},
    };
    let source = &graph.envelope;
    let envelope = EvidenceEnvelopeV20::try_new(EvidenceEnvelopeV20Input {
        user_identity,
        graph: EvidenceEnvelopeV19Input {
            request_record: source.request_record().clone(),
            usage_fact: source.usage_fact().clone(),
            rating_context: source.rating_context().cloned(),
            cost_fact: source.cost_fact().cloned(),
            terminal_credit: source.terminal_credit().cloned(),
            diagnostics: source.diagnostics().to_vec(),
            artifact_initial_manifests: source.artifact_initial_manifests().to_vec(),
        },
    })
    .map_err(|_| "invalid V20 evidence graph")?;
    Ok(cyder_database::terminal_v20::TerminalRequestInputV20 {
        graph,
        envelope,
        sensitive_content_summary: sensitive_content_summary
            .as_ref()
            .map(cyder_database::sensitive_content::PreparedSensitiveContentSummaryV1::try_new)
            .transpose()
            .map_err(|_| "invalid sensitive content summary")?,
    })
}

#[cfg(test)]
fn build_terminal_input_v21(
    record_id: i64,
    user_identity: cyder_domain::user::UserIdentity,
    record: RequestRecord,
    usage_fact: cyder_domain::usage::v2::RequestUsageFact,
    dispatch_pricing: Option<super::dispatch_pricing::FrozenEvidencePricing>,
    billing_profiles: Vec<cyder_database::terminal_v17::BillingProfileSnapshotV17>,
    artifact_initial_manifests: Vec<cyder_domain::request_evidence::ArtifactInitialManifestV4>,
    diagnostic_context: Option<cyder_domain::model_diagnostics::DiagnosticRequestContext>,
    sensitive_content_summary: Option<cyder_domain::sensitive_content::SensitiveContentSummaryV1>,
) -> Result<cyder_database::terminal_v21::TerminalRequestInputV21, &'static str> {
    use cyder_database::terminal_v21::{ChannelSnapshotInputV21, TerminalRequestInputV21};
    use cyder_domain::{
        cost::rating::v7::rate_cost_fact_v7,
        credit::{
            AccountCurrency,
            settlement_v3::{CreditSettlementAccountV3, TerminalCreditSettlementDraftV3},
        },
        enums::{ActualResponseMode, ExecutionStage, RequestRecordStatus},
        request_evidence::{
            v17::{
                CreditAccountSnapshotV17, EvidenceDiagnosticCodeV17, EvidenceDiagnosticV17,
                EvidenceTerminalStageV17, EvidenceTerminalStatusV17, EvidenceTerminalV17,
                ExecutionSnapshotV17, RequestRecordV17,
            },
            v21::{
                CapturedCredentialIdentityV21, CapturedProviderCredentialV21, EvidenceEnvelopeV21,
                EvidenceEnvelopeV21Input,
            },
        },
        usage::v2::{UsageFactCompleteness, UsageFactFinality},
    };

    let facts = record.facts();
    if let Some(context) = &diagnostic_context {
        if context.request_id() != &facts.request_id
            || context.selection().operation() != facts.operation
            || context.selection().is_stream()
                != (facts.stream_mode == cyder_domain::enums::RequestStreamMode::Streaming)
        {
            return Err("diagnostic context does not match request facts");
        }
        if let Some(selected) = facts
            .target
            .as_ref()
            .and_then(|target| target.channel_api.as_ref())
        {
            if selected.diagnostic_selection() != Some(context.selection()) {
                return Err("diagnostic context does not match selected channel proof");
            }
        }
    } else if facts
        .target
        .as_ref()
        .and_then(|target| target.channel_api.as_ref())
        .is_some_and(|selected| {
            selected.selection_reason()
                == cyder_domain::request_evidence::ChannelApiSelectionReason::AdminDiagnostic
        })
    {
        return Err("ADMIN_DIAGNOSTIC selection is missing request context");
    }
    let dispatched = facts.timing.upstream_request_sent_after_ms.is_some();
    let downstream_formed = facts.actual_response_mode != ActualResponseMode::NotFormed;
    let terminal_status = match facts.outcome.status {
        RequestRecordStatus::Success => EvidenceTerminalStatusV17::Succeeded,
        RequestRecordStatus::Cancelled => EvidenceTerminalStatusV17::Cancelled,
        RequestRecordStatus::Error if !dispatched => EvidenceTerminalStatusV17::Rejected,
        RequestRecordStatus::Error
            if facts.outcome.stage == ExecutionStage::DownstreamSend && downstream_formed =>
        {
            EvidenceTerminalStatusV17::DeliveryFailed
        }
        RequestRecordStatus::Error => EvidenceTerminalStatusV17::Failed,
    };
    let terminal_stage = if !dispatched {
        match facts.outcome.stage {
            ExecutionStage::Receive | ExecutionStage::Authentication => {
                EvidenceTerminalStageV17::Admission
            }
            ExecutionStage::Parse => EvidenceTerminalStageV17::Parse,
            _ => EvidenceTerminalStageV17::PreDispatch,
        }
    } else {
        match facts.outcome.stage {
            ExecutionStage::DownstreamSend => EvidenceTerminalStageV17::DownstreamDelivery,
            ExecutionStage::Transform => EvidenceTerminalStageV17::Transform,
            _ => EvidenceTerminalStageV17::Upstream,
        }
    };

    let (usage_fact, rating_context, cost_fact, terminal_credit, execution, channel) = if dispatched
    {
        let pricing = dispatch_pricing
            .ok_or("dispatched request is missing pricing")?
            .into_current_terminal()?;
        let usage = usage_fact;
        let cost = rate_cost_fact_v7(&usage, &pricing.rating).map_err(|_| "V7 rating failed")?;
        let credit = pricing
            .credit
            .as_ref()
            .map(|credit| {
                let account_currency = AccountCurrency::try_from(credit.currency.clone())
                    .map_err(|_| "unsupported credit account currency")?;
                Ok::<_, &'static str>(CreditAccountSnapshotV17 {
                    api_key_id: credit.api_key_id,
                    credit_account_id: credit.account_id,
                    account_currency,
                    verified_at: credit.verified_at,
                })
            })
            .transpose()?;
        let terminal_credit = TerminalCreditSettlementDraftV3::from_cost_fact_v7(
            &cost,
            &pricing.rating,
            credit.as_ref().map(|credit| CreditSettlementAccountV3 {
                api_key_id: facts.api_key.id,
                credit_account_id: credit.credit_account_id,
                account_currency: credit.account_currency,
            }),
        )
        .map_err(|_| "V3 credit settlement failed")?;
        let selected = facts
            .target
            .as_ref()
            .and_then(|target| target.channel_api.as_ref())
            .ok_or("dispatched request is missing selected channel")?;
        let upstream = facts
            .upstream
            .as_ref()
            .ok_or("dispatched request is missing upstream identity")?;
        let credential = selected
            .provider_credential()
            .ok_or("dispatched request is missing credential snapshot")?;
        let identity = selected.identity();
        let request_url = upstream
            .request_url
            .as_ref()
            .ok_or("dispatched request is missing upstream URL")?;
        let channel = ChannelSnapshotInputV21 {
            provider_version_id: identity.provider_version_id(),
            provider_credential_id: credential.id(),
            credential_form: match credential.credential_form() {
                cyder_domain::channel::ChannelCredentialForm::ApiKey => "API_KEY",
                cyder_domain::channel::ChannelCredentialForm::VertexServiceAccount => {
                    "VERTEX_SERVICE_ACCOUNT"
                }
            }
            .to_string(),
            selection_reason: selected.selection_reason().as_str().to_owned(),
            rules_version: i64::from(identity.rules_version().0),
            actual_upstream_method: upstream
                .method
                .clone()
                .ok_or("dispatched request is missing upstream method")?,
            actual_upstream_url: request_url.value().to_owned(),
            actual_upstream_url_truncated: request_url.truncated(),
            actual_upstream_url_original_bytes: i64::try_from(request_url.original_bytes())
                .unwrap_or(i64::MAX),
        };
        let execution = ExecutionSnapshotV17 {
            actual_api: identity.api(),
            request_contract: identity.request_contract(),
            components: pricing
                .rating
                .components()
                .iter()
                .map(|component| component.identity.clone())
                .collect(),
            credit,
            dispatched_at: pricing.rating.pricing_at(),
        };
        (
            usage,
            Some(pricing.rating),
            Some(cost),
            terminal_credit,
            Some(execution),
            Some(channel),
        )
    } else {
        if dispatch_pricing.is_some() || !billing_profiles.is_empty() {
            return Err("pre-dispatch request contains dispatch pricing");
        }
        (
            cyder_domain::usage::v2::RequestUsageFact::not_applicable(),
            None,
            None,
            None,
            None,
            None,
        )
    };

    let request_record = RequestRecordV17::try_new(RequestRecordV17 {
        request_id: facts.request_id.clone(),
        api_key_id: facts.api_key.id,
        operation: facts.operation,
        downstream_protocol: facts.downstream_protocol,
        execution,
        terminal: EvidenceTerminalV17 {
            status: terminal_status,
            stage: terminal_stage,
            downstream_formed,
        },
    })
    .map_err(|_| "invalid V17 request record")?;

    let mut diagnostics = Vec::new();
    let component_id = request_record
        .execution
        .as_ref()
        .and_then(|execution| execution.components.first())
        .map(|component| component.component_id);
    let mut push_diagnostic = |code| {
        diagnostics.push(EvidenceDiagnosticV17 {
            sequence: u16::try_from(diagnostics.len() + 1).unwrap_or(u16::MAX),
            code,
            component_id,
            selector: None,
        });
    };
    if usage_fact.completeness() == UsageFactCompleteness::Partial {
        push_diagnostic(EvidenceDiagnosticCodeV17::UsageIncomplete);
    }
    match terminal_status {
        EvidenceTerminalStatusV17::DeliveryFailed => {
            push_diagnostic(EvidenceDiagnosticCodeV17::DeliveryFailed)
        }
        EvidenceTerminalStatusV17::Cancelled => {
            push_diagnostic(EvidenceDiagnosticCodeV17::ClientCancelled)
        }
        _ => {}
    }
    if artifact_initial_manifests.iter().any(|manifest| {
        manifest.capture_outcome()
            == cyder_domain::request_evidence::ArtifactCaptureOutcomeV4::Failed
    }) {
        push_diagnostic(EvidenceDiagnosticCodeV17::ArtifactCaptureFailed);
    }

    let credentials = CapturedCredentialIdentityV21 {
        api_key_credential_id: facts.api_key.credential_id,
        provider: channel
            .as_ref()
            .map(|channel| -> Result<_, &'static str> {
                Ok(CapturedProviderCredentialV21 {
                    provider_id: request_record
                        .execution
                        .as_ref()
                        .and_then(|e| {
                            e.components.iter().find(|c| {
                                c.role == cyder_domain::usage::v2::UsageComponentRole::Primary
                            })
                        })
                        .ok_or("channel lacks primary component")?
                        .provider_id,
                    provider_version_id: channel.provider_version_id,
                    provider_credential_id: channel.provider_credential_id,
                    credential_form: serde_json::from_value(serde_json::Value::String(
                        channel.credential_form.clone(),
                    ))
                    .map_err(|_| "invalid captured credential form")?,
                })
            })
            .transpose()?,
    };
    let envelope = EvidenceEnvelopeV21::try_new(EvidenceEnvelopeV21Input {
        user_identity,
        credentials,
        request_record,
        usage_fact,
        rating_context,
        cost_fact,
        terminal_credit,
        diagnostics,
        artifact_initial_manifests,
    })
    .map_err(|_| "invalid V21 evidence graph")?;

    let error = facts.outcome.error.as_ref();
    let requested_model_name = facts
        .requested_model_name
        .clone()
        .or_else(|| {
            facts
                .target
                .as_ref()
                .map(|target| target.model.name.clone())
        })
        .unwrap_or_else(|| "unresolved".to_string());
    let persisted_at = chrono::Utc::now()
        .timestamp_millis()
        .max(facts.timing.completed_at);
    let diagnostic_context = diagnostic_context
        .as_ref()
        .map(|context| {
            cyder_database::model_diagnostics::PreparedRequestDiagnosticContextV1::try_new(
                context,
                persisted_at,
            )
            .map_err(|_| "invalid diagnostic request context")
        })
        .transpose()?;
    Ok(TerminalRequestInputV21 {
        record_id,
        client_request_id: facts.client_request_id.clone(),
        client_ip: facts.client_ip.clone(),
        logical_model_id: facts.logical_model.as_ref().map(|value| value.id),
        logical_model_version_id: facts.logical_model.as_ref().map(|value| value.version_id),
        requested_model_name,
        base_requested_model_name: facts.base_requested_model_name.clone(),
        resolved_patch_suffix: facts.resolved_patch_suffix.clone(),
        requested_model_namespace: match record.requested_model_namespace() {
            cyder_domain::request_evidence::RequestedModelNamespace::Physical => "PHYSICAL",
            cyder_domain::request_evidence::RequestedModelNamespace::Logical => "LOGICAL",
        }
        .to_string(),
        requested_model_variant: match record.requested_model_variant() {
            cyder_domain::request_evidence::RequestedModelVariant::Base => "BASE",
            cyder_domain::request_evidence::RequestedModelVariant::Suffix => "SUFFIX",
        }
        .to_string(),
        visibility: facts.outcome.visibility.as_str().to_owned(),
        upstream_outcome: facts.upstream_outcome.as_str().to_owned(),
        actual_response_mode: facts.actual_response_mode.as_str().to_owned(),
        error_code: error.map(|value| value.code.as_str().to_owned()),
        received_at: facts.timing.received_at,
        persisted_at,
        total_duration_ms: facts.timing.total_duration_ms,
        upstream_request_sent_after_ms: facts.timing.upstream_request_sent_after_ms,
        first_response_body_after_ms: facts.timing.first_response_body_after_ms,
        first_token_after_ms: facts.timing.first_token_after_ms,
        upstream_request_sent_at: facts.timing.upstream_request_sent_at,
        upstream_response_headers_after_ms: facts.timing.upstream_response_headers_after_ms,
        upstream_first_body_chunk_after_ms: facts.timing.upstream_first_body_chunk_after_ms,
        max_upstream_response_idle_ms: facts.timing.max_upstream_response_idle_ms,
        downstream_route_id: facts
            .downstream_request_url
            .as_ref()
            .map(|value| value.value().to_owned())
            .unwrap_or_else(|| "unknown".to_string()),
        upstream_http_status: facts
            .upstream
            .as_ref()
            .and_then(|value| value.http_status)
            .map(i64::from),
        downstream_http_status: facts.downstream_http_status.map(i64::from),
        error_http_status: error.map(|value| i64::from(value.http_status)),
        timeout_phase: error
            .and_then(|value| value.timeout_phase)
            .map(|value| value.as_str().to_owned()),
        retry_after_seconds: error
            .and_then(|value| value.retry_after_seconds)
            .map(|value| i64::try_from(value).unwrap_or(i64::MAX)),
        error_summary: error.map(|value| value.summary().to_owned()),
        error_summary_truncated: error.map(|value| value.summary_truncated()),
        error_summary_original_bytes: error
            .map(|value| i64::try_from(value.summary_original_bytes()).unwrap_or(i64::MAX)),
        channel,
        diagnostic_context,
        billing_profiles,
        envelope,
        sensitive_content_summary: sensitive_content_summary
            .as_ref()
            .map(cyder_database::sensitive_content::PreparedSensitiveContentSummaryV1::try_new)
            .transpose()
            .map_err(|_| "invalid sensitive content summary")?,
    })
}

#[cfg(test)]
fn build_terminal_input_v19(
    record_id: i64,
    source_api_key_version_id: i64,
    record: RequestRecord,
    usage_fact: cyder_domain::usage::v2::RequestUsageFact,
    dispatch_pricing: Option<super::dispatch_pricing::FrozenEvidencePricing>,
    billing_profiles: Vec<cyder_database::terminal_v17::BillingProfileSnapshotV17>,
    artifact_initial_manifests: Vec<cyder_domain::request_evidence::ArtifactInitialManifestV4>,
    diagnostic_context: Option<cyder_domain::model_diagnostics::DiagnosticRequestContext>,
) -> Result<cyder_database::terminal_v19::TerminalRequestInputV19, &'static str> {
    use cyder_database::terminal_v19::{ChannelSnapshotInputV17, TerminalRequestInputV19};
    use cyder_domain::{
        cost::rating::v6::rate_cost_fact_v6,
        credit::{
            AccountCurrency,
            settlement_v3::{CreditSettlementAccountV3, TerminalCreditSettlementDraftV3},
        },
        enums::{ActualResponseMode, ExecutionStage, RequestRecordStatus},
        request_evidence::{
            v17::{
                CreditAccountSnapshotV17, EvidenceDiagnosticCodeV17, EvidenceDiagnosticV17,
                EvidenceTerminalStageV17, EvidenceTerminalStatusV17, EvidenceTerminalV17,
                ExecutionSnapshotV17, RequestRecordV17,
            },
            v19::{EvidenceEnvelopeV19, EvidenceEnvelopeV19Input},
        },
        usage::v2::{UsageFactCompleteness, UsageFactFinality},
    };

    let facts = record.facts();
    if let Some(context) = &diagnostic_context {
        if context.request_id() != &facts.request_id
            || context.selection().operation() != facts.operation
            || context.selection().is_stream()
                != (facts.stream_mode == cyder_domain::enums::RequestStreamMode::Streaming)
        {
            return Err("diagnostic context does not match request facts");
        }
        if let Some(selected) = facts
            .target
            .as_ref()
            .and_then(|target| target.channel_api.as_ref())
        {
            if selected.diagnostic_selection() != Some(context.selection()) {
                return Err("diagnostic context does not match selected channel proof");
            }
        }
    } else if facts
        .target
        .as_ref()
        .and_then(|target| target.channel_api.as_ref())
        .is_some_and(|selected| {
            selected.selection_reason()
                == cyder_domain::request_evidence::ChannelApiSelectionReason::AdminDiagnostic
        })
    {
        return Err("ADMIN_DIAGNOSTIC selection is missing request context");
    }
    let dispatched = facts.timing.upstream_request_sent_after_ms.is_some();
    let downstream_formed = facts.actual_response_mode != ActualResponseMode::NotFormed;
    let terminal_status = match facts.outcome.status {
        RequestRecordStatus::Success => EvidenceTerminalStatusV17::Succeeded,
        RequestRecordStatus::Cancelled => EvidenceTerminalStatusV17::Cancelled,
        RequestRecordStatus::Error if !dispatched => EvidenceTerminalStatusV17::Rejected,
        RequestRecordStatus::Error
            if facts.outcome.stage == ExecutionStage::DownstreamSend && downstream_formed =>
        {
            EvidenceTerminalStatusV17::DeliveryFailed
        }
        RequestRecordStatus::Error => EvidenceTerminalStatusV17::Failed,
    };
    let terminal_stage = if !dispatched {
        match facts.outcome.stage {
            ExecutionStage::Receive | ExecutionStage::Authentication => {
                EvidenceTerminalStageV17::Admission
            }
            ExecutionStage::Parse => EvidenceTerminalStageV17::Parse,
            _ => EvidenceTerminalStageV17::PreDispatch,
        }
    } else {
        match facts.outcome.stage {
            ExecutionStage::DownstreamSend => EvidenceTerminalStageV17::DownstreamDelivery,
            ExecutionStage::Transform => EvidenceTerminalStageV17::Transform,
            _ => EvidenceTerminalStageV17::Upstream,
        }
    };

    let (usage_fact, rating_context, cost_fact, terminal_credit, execution, channel) = if dispatched
    {
        let pricing = dispatch_pricing
            .ok_or("dispatched request is missing pricing")?
            .into_source_terminal()?;
        let usage = usage_fact;
        let cost = rate_cost_fact_v6(&usage, &pricing.rating).map_err(|_| "V6 rating failed")?;
        let credit = pricing
            .credit
            .as_ref()
            .map(|credit| {
                let account_currency = AccountCurrency::try_from(credit.currency.clone())
                    .map_err(|_| "unsupported credit account currency")?;
                Ok::<_, &'static str>(CreditAccountSnapshotV17 {
                    api_key_id: credit.api_key_id,
                    credit_account_id: credit.account_id,
                    account_currency,
                    verified_at: credit.verified_at,
                })
            })
            .transpose()?;
        let terminal_credit = TerminalCreditSettlementDraftV3::from_cost_fact(
            &cost,
            &pricing.rating,
            credit.as_ref().map(|credit| CreditSettlementAccountV3 {
                api_key_id: facts.api_key.id,
                credit_account_id: credit.credit_account_id,
                account_currency: credit.account_currency,
            }),
        )
        .map_err(|_| "V3 credit settlement failed")?;
        let selected = facts
            .target
            .as_ref()
            .and_then(|target| target.channel_api.as_ref())
            .ok_or("dispatched request is missing selected channel")?;
        let upstream = facts
            .upstream
            .as_ref()
            .ok_or("dispatched request is missing upstream identity")?;
        let credential = selected
            .provider_credential()
            .ok_or("dispatched request is missing credential snapshot")?;
        let identity = selected.identity();
        let request_url = upstream
            .request_url
            .as_ref()
            .ok_or("dispatched request is missing upstream URL")?;
        let channel = ChannelSnapshotInputV17 {
            provider_version_id: identity.provider_version_id(),
            provider_credential_id: credential.id(),
            credential_form: match credential.credential_form() {
                cyder_domain::channel::ChannelCredentialForm::ApiKey => "API_KEY",
                cyder_domain::channel::ChannelCredentialForm::VertexServiceAccount => {
                    "VERTEX_SERVICE_ACCOUNT"
                }
            }
            .to_string(),
            credential_key_prefix: credential
                .historical_redaction()
                .ok_or("Source credential redaction missing")?
                .0
                .to_owned(),
            credential_key_last4: credential
                .historical_redaction()
                .ok_or("Source credential redaction missing")?
                .1
                .to_owned(),
            selection_reason: selected.selection_reason().as_str().to_owned(),
            rules_version: i64::from(identity.rules_version().0),
            actual_upstream_method: upstream
                .method
                .clone()
                .ok_or("dispatched request is missing upstream method")?,
            actual_upstream_url: request_url.value().to_owned(),
            actual_upstream_url_truncated: request_url.truncated(),
            actual_upstream_url_original_bytes: i64::try_from(request_url.original_bytes())
                .unwrap_or(i64::MAX),
        };
        let execution = ExecutionSnapshotV17 {
            actual_api: identity.api(),
            request_contract: identity.request_contract(),
            components: pricing
                .rating
                .components()
                .iter()
                .map(|component| component.identity.clone())
                .collect(),
            credit,
            dispatched_at: pricing.rating.pricing_at(),
        };
        (
            usage,
            Some(pricing.rating),
            Some(cost),
            terminal_credit,
            Some(execution),
            Some(channel),
        )
    } else {
        if dispatch_pricing.is_some() || !billing_profiles.is_empty() {
            return Err("pre-dispatch request contains dispatch pricing");
        }
        (
            cyder_domain::usage::v2::RequestUsageFact::not_applicable(),
            None,
            None,
            None,
            None,
            None,
        )
    };

    let request_record = RequestRecordV17::try_new(RequestRecordV17 {
        request_id: facts.request_id.clone(),
        api_key_id: facts.api_key.id,
        operation: facts.operation,
        downstream_protocol: facts.downstream_protocol,
        execution,
        terminal: EvidenceTerminalV17 {
            status: terminal_status,
            stage: terminal_stage,
            downstream_formed,
        },
    })
    .map_err(|_| "invalid V17 request record")?;

    let mut diagnostics = Vec::new();
    let component_id = request_record
        .execution
        .as_ref()
        .and_then(|execution| execution.components.first())
        .map(|component| component.component_id);
    let mut push_diagnostic = |code| {
        diagnostics.push(EvidenceDiagnosticV17 {
            sequence: u16::try_from(diagnostics.len() + 1).unwrap_or(u16::MAX),
            code,
            component_id,
            selector: None,
        });
    };
    if usage_fact.completeness() == UsageFactCompleteness::Partial {
        push_diagnostic(EvidenceDiagnosticCodeV17::UsageIncomplete);
    }
    match terminal_status {
        EvidenceTerminalStatusV17::DeliveryFailed => {
            push_diagnostic(EvidenceDiagnosticCodeV17::DeliveryFailed)
        }
        EvidenceTerminalStatusV17::Cancelled => {
            push_diagnostic(EvidenceDiagnosticCodeV17::ClientCancelled)
        }
        _ => {}
    }
    if artifact_initial_manifests.iter().any(|manifest| {
        manifest.capture_outcome()
            == cyder_domain::request_evidence::ArtifactCaptureOutcomeV4::Failed
    }) {
        push_diagnostic(EvidenceDiagnosticCodeV17::ArtifactCaptureFailed);
    }

    let envelope = EvidenceEnvelopeV19::try_new(EvidenceEnvelopeV19Input {
        request_record,
        usage_fact,
        rating_context,
        cost_fact,
        terminal_credit,
        diagnostics,
        artifact_initial_manifests,
    })
    .map_err(|_| "invalid V19 evidence graph")?;

    let error = facts.outcome.error.as_ref();
    let requested_model_name = facts
        .requested_model_name
        .clone()
        .or_else(|| {
            facts
                .target
                .as_ref()
                .map(|target| target.model.name.clone())
        })
        .unwrap_or_else(|| "unresolved".to_string());
    let persisted_at = chrono::Utc::now()
        .timestamp_millis()
        .max(facts.timing.completed_at);
    let diagnostic_context = diagnostic_context
        .as_ref()
        .map(|context| {
            cyder_database::model_diagnostics::PreparedRequestDiagnosticContextV1::try_new(
                context,
                persisted_at,
            )
            .map_err(|_| "invalid diagnostic request context")
        })
        .transpose()?;
    Ok(TerminalRequestInputV19 {
        record_id,
        api_key_version_id: source_api_key_version_id,
        api_key_credential_id: facts.api_key.credential_id,
        client_request_id: facts.client_request_id.clone(),
        client_ip: facts.client_ip.clone(),
        logical_model_id: facts.logical_model.as_ref().map(|value| value.id),
        logical_model_version_id: facts.logical_model.as_ref().map(|value| value.version_id),
        requested_model_name,
        base_requested_model_name: facts.base_requested_model_name.clone(),
        resolved_patch_suffix: facts.resolved_patch_suffix.clone(),
        requested_model_namespace: match record.requested_model_namespace() {
            cyder_domain::request_evidence::RequestedModelNamespace::Physical => "PHYSICAL",
            cyder_domain::request_evidence::RequestedModelNamespace::Logical => "LOGICAL",
        }
        .to_string(),
        requested_model_variant: match record.requested_model_variant() {
            cyder_domain::request_evidence::RequestedModelVariant::Base => "BASE",
            cyder_domain::request_evidence::RequestedModelVariant::Suffix => "SUFFIX",
        }
        .to_string(),
        visibility: facts.outcome.visibility.as_str().to_owned(),
        upstream_outcome: facts.upstream_outcome.as_str().to_owned(),
        actual_response_mode: facts.actual_response_mode.as_str().to_owned(),
        error_code: error.map(|value| value.code.as_str().to_owned()),
        received_at: facts.timing.received_at,
        persisted_at,
        total_duration_ms: facts.timing.total_duration_ms,
        upstream_request_sent_after_ms: facts.timing.upstream_request_sent_after_ms,
        first_response_body_after_ms: facts.timing.first_response_body_after_ms,
        first_token_after_ms: facts.timing.first_token_after_ms,
        upstream_request_sent_at: facts.timing.upstream_request_sent_at,
        upstream_response_headers_after_ms: facts.timing.upstream_response_headers_after_ms,
        upstream_first_body_chunk_after_ms: facts.timing.upstream_first_body_chunk_after_ms,
        max_upstream_response_idle_ms: facts.timing.max_upstream_response_idle_ms,
        downstream_route_id: facts
            .downstream_request_url
            .as_ref()
            .map(|value| value.value().to_owned())
            .unwrap_or_else(|| "unknown".to_string()),
        upstream_http_status: facts
            .upstream
            .as_ref()
            .and_then(|value| value.http_status)
            .map(i64::from),
        downstream_http_status: facts.downstream_http_status.map(i64::from),
        error_http_status: error.map(|value| i64::from(value.http_status)),
        timeout_phase: error
            .and_then(|value| value.timeout_phase)
            .map(|value| value.as_str().to_owned()),
        retry_after_seconds: error
            .and_then(|value| value.retry_after_seconds)
            .map(|value| i64::try_from(value).unwrap_or(i64::MAX)),
        error_summary: error.map(|value| value.summary().to_owned()),
        error_summary_truncated: error.map(|value| value.summary_truncated()),
        error_summary_original_bytes: error
            .map(|value| i64::try_from(value.summary_original_bytes()).unwrap_or(i64::MAX)),
        channel,
        diagnostic_context,
        billing_profiles,
        envelope,
    })
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct EvidenceFinalizationSnapshot {
    pub(crate) accepting: bool,
    pub(crate) capacity: usize,
    pub(crate) active: usize,
    pub(crate) active_high_water: usize,
    pub(crate) submitted: u64,
    pub(crate) completed: u64,
    pub(crate) writer_rejected: u64,
    pub(crate) rejected: u64,
    pub(crate) panicked: u64,
}

struct EvidenceFinalizationState {
    accepting: bool,
    active: usize,
    active_high_water: usize,
    submitted: u64,
    completed: u64,
    writer_rejected: u64,
    rejected: u64,
    panicked: u64,
}

pub(crate) struct EvidenceFinalizer {
    writer: Arc<EvidenceWriter>,
    process_metrics: Arc<ProcessMetrics>,
    #[cfg(test)]
    capacity: usize,
    slots: Arc<Semaphore>,
    shutdown: CancellationToken,
    state: Mutex<EvidenceFinalizationState>,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    changed: tokio::sync::Notify,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct EvidenceFinalizerDrainReport {
    pub(crate) completed: bool,
    pub(crate) timed_out: bool,
    pub(crate) completed_count: usize,
    pub(crate) aborted: usize,
    pub(crate) unfinished: usize,
    pub(crate) gaps: u64,
}

impl EvidenceFinalizer {
    #[cfg(test)]
    pub(crate) fn new(writer: Arc<EvidenceWriter>, capacity: usize) -> Self {
        Self::new_with_process_metrics(writer, capacity, Arc::new(ProcessMetrics::new(false)))
    }

    pub(crate) fn new_with_process_metrics(
        writer: Arc<EvidenceWriter>,
        capacity: usize,
        process_metrics: Arc<ProcessMetrics>,
    ) -> Self {
        let capacity = capacity.max(1);
        Self {
            writer,
            process_metrics,
            #[cfg(test)]
            capacity,
            slots: Arc::new(Semaphore::new(capacity)),
            shutdown: CancellationToken::new(),
            state: Mutex::new(EvidenceFinalizationState {
                accepting: true,
                active: 0,
                active_high_water: 0,
                submitted: 0,
                completed: 0,
                writer_rejected: 0,
                rejected: 0,
                panicked: 0,
            }),
            tasks: Mutex::new(Vec::new()),
            changed: tokio::sync::Notify::new(),
        }
    }

    pub(crate) fn submit(self: &Arc<Self>, frozen: FrozenRequestEvidence) -> RequestEvidenceFinish {
        let request_id = frozen.request_id.clone();
        let runtime = match tokio::runtime::Handle::try_current() {
            Ok(runtime) => runtime,
            Err(_) => return self.reject(frozen, request_id),
        };
        let permit = match Arc::clone(&self.slots).try_acquire_owned() {
            Ok(permit) => permit,
            Err(_) => return self.reject(frozen, request_id),
        };
        let mut tasks = self
            .tasks
            .lock()
            .expect("Evidence finalization task registry lock poisoned");
        tasks.retain(|task| !task.is_finished());
        {
            let mut state = self
                .state
                .lock()
                .expect("Evidence finalization state lock poisoned");
            if !state.accepting {
                drop(state);
                return self.reject(frozen, request_id);
            }
            state.active = state.active.saturating_add(1);
            state.active_high_water = state.active_high_water.max(state.active);
            state.submitted = state.submitted.saturating_add(1);
        }
        self.writer.mark_finalization_started();
        let registry = Arc::clone(self);
        let task = runtime.spawn(async move {
            let guard = FinalizationGuard::new(Arc::clone(&registry), permit);
            let result = AssertUnwindSafe(frozen.finalize(
                &registry.writer,
                &registry.process_metrics,
                &registry.shutdown,
            ))
            .catch_unwind()
            .await;
            match result {
                Ok(finish) => registry.record_finish(finish),
                Err(_) => {
                    registry.record_panic(&request_id);
                    crate::error_event!("persistence.request_evidence_finalization_panicked");
                }
            }
            drop(guard);
        });
        tasks.push(task);
        RequestEvidenceFinish::Submitted
    }

    fn reject(
        &self,
        mut frozen: FrozenRequestEvidence,
        request_id: RequestRecordId,
    ) -> RequestEvidenceFinish {
        if let Some(completion) = frozen.completion.take() {
            completion.complete(RequestCompletionPersistence::Failed {
                reason: EvidenceGapReason::AdmissionTaskUnavailable,
                error_category: Some(EvidenceErrorCategory::RuntimeQueueFull),
            });
        }
        let sequence = self.writer.allocate_submission_sequence();
        self.writer.complete_freeze_gap(
            sequence,
            &request_id,
            EvidenceGapReason::AdmissionTaskUnavailable,
            EvidenceErrorCategory::RuntimeQueueFull,
        );
        let mut state = self
            .state
            .lock()
            .expect("Evidence finalization state lock poisoned");
        state.rejected = state.rejected.saturating_add(1);
        RequestEvidenceFinish::WriterRejected
    }

    fn record_finish(&self, finish: RequestEvidenceFinish) {
        let mut state = self
            .state
            .lock()
            .expect("Evidence finalization state lock poisoned");
        state.completed = state.completed.saturating_add(1);
        if finish == RequestEvidenceFinish::WriterRejected {
            state.writer_rejected = state.writer_rejected.saturating_add(1);
        }
    }

    fn record_panic(&self, request_id: &RequestRecordId) {
        let sequence = self.writer.allocate_submission_sequence();
        self.writer.complete_freeze_gap(
            sequence,
            request_id,
            EvidenceGapReason::AdmissionTaskUnavailable,
            EvidenceErrorCategory::Invariant,
        );
        let mut state = self
            .state
            .lock()
            .expect("Evidence finalization state lock poisoned");
        state.panicked = state.panicked.saturating_add(1);
    }

    fn complete_active(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Evidence finalization state lock poisoned");
        state.active = state.active.saturating_sub(1);
        drop(state);
        self.writer.mark_finalization_completed();
        self.changed.notify_waiters();
    }

    pub(crate) async fn flush(&self) {
        self.wait_until_idle().await;
    }

    #[cfg(test)]
    pub(crate) async fn close_and_drain(&self) -> EvidenceFinalizerDrainReport {
        self.close_and_drain_until(tokio::time::Instant::now() + self.writer.drain_overdue_after())
            .await
    }

    pub(crate) async fn close_and_drain_until(
        &self,
        deadline: tokio::time::Instant,
    ) -> EvidenceFinalizerDrainReport {
        let tasks = {
            let mut tasks = self
                .tasks
                .lock()
                .expect("Evidence finalization task registry lock poisoned");
            let mut state = self
                .state
                .lock()
                .expect("Evidence finalization state lock poisoned");
            state.accepting = false;
            std::mem::take(&mut *tasks)
        };
        self.shutdown.cancel();
        let task_count = tasks.len();
        let mut report = EvidenceFinalizerDrainReport::default();
        let mut retained = Vec::new();
        let mut tasks = tasks.into_iter();
        while let Some(mut task) = tasks.next() {
            match tokio::time::timeout_at(deadline, &mut task).await {
                Ok(_) => report.completed_count = report.completed_count.saturating_add(1),
                Err(_) => {
                    task.abort();
                    report.aborted = report.aborted.saturating_add(1);
                    retained.push(task);
                    for task in tasks {
                        task.abort();
                        report.aborted = report.aborted.saturating_add(1);
                        retained.push(task);
                    }
                    report.timed_out = true;
                    break;
                }
            }
        }
        self.tasks
            .lock()
            .expect("Evidence finalization task registry lock poisoned")
            .extend(retained);
        let state = self
            .state
            .lock()
            .expect("Evidence finalization state lock poisoned");
        report.unfinished = state.active.max(report.aborted);
        report.gaps = state
            .writer_rejected
            .saturating_add(state.rejected)
            .saturating_add(state.panicked);
        report.completed =
            !report.timed_out && report.completed_count == task_count && report.unfinished == 0;
        report
    }

    #[cfg(test)]
    fn spawn_pending_finalization_for_test(self: &Arc<Self>, started: Arc<tokio::sync::Notify>) {
        let permit = Arc::clone(&self.slots)
            .try_acquire_owned()
            .expect("test finalization slot should be available");
        let mut tasks = self
            .tasks
            .lock()
            .expect("Evidence finalization task registry lock poisoned");
        {
            let mut state = self
                .state
                .lock()
                .expect("Evidence finalization state lock poisoned");
            assert!(state.accepting, "test task requires open admission");
            state.active = state.active.saturating_add(1);
            state.submitted = state.submitted.saturating_add(1);
        }
        self.writer.mark_finalization_started();
        let registry = Arc::clone(self);
        tasks.push(tokio::spawn(async move {
            let _guard = FinalizationGuard::new(registry, permit);
            started.notify_one();
            std::future::pending::<()>().await;
        }));
    }

    async fn wait_until_idle(&self) {
        loop {
            let changed = self.changed.notified();
            if self
                .state
                .lock()
                .expect("Evidence finalization state lock poisoned")
                .active
                == 0
            {
                return;
            }
            changed.await;
        }
    }

    #[cfg(test)]
    pub(crate) fn snapshot(&self) -> EvidenceFinalizationSnapshot {
        let state = self
            .state
            .lock()
            .expect("Evidence finalization state lock poisoned");
        EvidenceFinalizationSnapshot {
            accepting: state.accepting,
            capacity: self.capacity,
            active: state.active,
            active_high_water: state.active_high_water,
            submitted: state.submitted,
            completed: state.completed,
            writer_rejected: state.writer_rejected,
            rejected: state.rejected,
            panicked: state.panicked,
        }
    }
}

struct FinalizationGuard {
    registry: Arc<EvidenceFinalizer>,
    _permit: OwnedSemaphorePermit,
}

impl FinalizationGuard {
    fn new(registry: Arc<EvidenceFinalizer>, permit: OwnedSemaphorePermit) -> Self {
        Self {
            registry,
            _permit: permit,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_database::TestDatabase;

    #[tokio::test]
    async fn expired_deadline_aborts_owned_finalization_and_repeat_reaps_it() {
        let database =
            TestDatabase::new_sqlite_default("evidence-finalizer-expired-drain.sqlite").await;
        let writer = Arc::new(EvidenceWriter::new(database.runtime()));
        let finalizer = Arc::new(EvidenceFinalizer::new(Arc::clone(&writer), 1));
        let started = Arc::new(tokio::sync::Notify::new());
        finalizer.spawn_pending_finalization_for_test(Arc::clone(&started));
        started.notified().await;

        let first = finalizer
            .close_and_drain_until(tokio::time::Instant::now())
            .await;
        assert!(!first.completed);
        assert_eq!(first.completed_count, 0);
        assert!(first.timed_out);
        assert_eq!(first.aborted, 1);
        assert_eq!(first.unfinished, 1);

        while finalizer.snapshot().active != 0 {
            tokio::task::yield_now().await;
        }
        let repeated = finalizer
            .close_and_drain_until(tokio::time::Instant::now() + std::time::Duration::from_secs(1))
            .await;
        assert!(repeated.completed);
        assert_eq!(repeated.completed_count, 1);
        assert_eq!(repeated.unfinished, 0);
        writer.close_and_drain().await;
    }
}

impl Drop for FinalizationGuard {
    fn drop(&mut self) {
        self.registry.complete_active();
    }
}
