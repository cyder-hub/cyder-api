//! Frozen Source16 terminal fixtures; never compiled into product serve.
use super::RequestRecord;

pub(super) fn build_terminal_input_v20(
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

pub(super) fn build_terminal_input_v19(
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
