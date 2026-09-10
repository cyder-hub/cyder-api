fn validate_usage_fact_contract(
    contract: &UsageFactCompatibilityContract,
    evidence: &HashMap<&str, &Evidence>,
) -> Result<(), String> {
    for (id, reference) in REQUIRED_R72_EVIDENCE {
        let item = evidence
            .get(id)
            .ok_or_else(|| format!("R7.2 requires executable evidence '{id}'"))?;
        if item.kind != EvidenceKind::Test || item.reference != reference {
            return Err(format!(
                "R7.2 evidence '{id}' must reference stable automated test '{reference}'"
            ));
        }
    }

    let required_contract_evidence = [
        "r7-2-usage-domain-registry",
        "r7-2-generation-usage-32-cells",
        "r7-2-evidence-v11",
        "r7-2-diagnostic-v3",
        "r7-2-manager-usage-contract",
        "r7-2-manager-openapi",
        "r7-2-sqlite-migration",
        "r7-2-postgres-migration",
    ];
    let required_lifecycle_evidence = [
        "r7-2-generation-usage-32-cells",
        "r7-2-http-error-usage",
        "r7-2-stream-eof-usage",
        "r7-2-client-cancel-usage",
        "r7-2-models-no-fact",
    ];
    if contract.owner != "R7.2"
        || contract.schema_version != 1
        || contract.evidence_schema_version != 13
        || contract.diagnostic_schema_version != 3
        || contract.storage != "request_record_shared_primary_key_wide_row"
        || contract.fact_source != "upstream_wire_observation_only"
        || contract
            .evidence
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            != required_contract_evidence
        || contract.lifecycle.dispatch != "exactly_one_fact_per_supported_upstream_dispatch"
        || contract.lifecycle.no_dispatch != "no_fact"
        || contract.lifecycle.complete_response != "final_last_trustworthy_observation"
        || contract.lifecycle.complete_http_error != "final_last_trustworthy_observation"
        || contract.lifecycle.abnormal_eof != "non_final_last_trustworthy_observation"
        || contract.lifecycle.client_cancel != "non_final_last_trustworthy_observation"
        || contract.lifecycle.fact_projection_boundary
            != "fact_from_upstream_wire_projection_is_separate"
        || contract
            .lifecycle
            .evidence
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            != required_lifecycle_evidence
    {
        return Err(
            "usage_fact_contract must pin the Usage V1 / Evidence V13 / Diagnostic V3 upstream-wire and lifecycle boundary"
                .to_string(),
        );
    }

    let expected_len = UsageMeter::ALL.len() + UsageDetail::ALL.len();
    if contract.fields.len() != expected_len {
        return Err(format!(
            "usage_fact_contract fields must contain exact 7+3 registry entries, found {}",
            contract.fields.len()
        ));
    }
    let mut seen = HashSet::new();
    for (index, field) in contract.fields.iter().enumerate() {
        if !seen.insert(field.key.as_str()) {
            return Err(format!("duplicate UsageFact field '{}'", field.key));
        }
        let (expected_key, expected_kind, expected_producers) = if index < UsageMeter::ALL.len() {
            let meter = UsageMeter::ALL[index];
            (
                meter.as_str(),
                UsageFieldKind::RatingMeter,
                UsageProducerProfile::ALL
                    .into_iter()
                    .filter(|profile| profile.is_meter_applicable(meter))
                    .collect::<Vec<_>>(),
            )
        } else {
            let detail = UsageDetail::ALL[index - UsageMeter::ALL.len()];
            (
                detail.as_str(),
                UsageFieldKind::NonAdditiveDetail,
                UsageProducerProfile::ALL
                    .into_iter()
                    .filter(|profile| profile.is_detail_applicable(detail))
                    .collect::<Vec<_>>(),
            )
        };
        if field.key != expected_key
            || field.kind != expected_kind
            || field.producers != expected_producers
            || field.evidence.is_empty()
        {
            return Err(format!(
                "UsageFact field '{}' must match its closed registry kind, applicability, and evidence",
                field.key
            ));
        }
        for id in &field.evidence {
            let item = evidence.get(id.as_str()).ok_or_else(|| {
                format!("UsageFact field '{}' requires evidence '{id}'", field.key)
            })?;
            if item.kind != EvidenceKind::Test {
                return Err(format!(
                    "UsageFact field '{}' evidence '{id}' must be an automated test",
                    field.key
                ));
            }
        }
    }
    Ok(())
}

fn generation_usage_projection_behavior(
    downstream: DownstreamProtocol,
    upstream: UpstreamProtocol,
) -> UsageProjectionBehavior {
    if matches!(
        (downstream, upstream),
        (DownstreamProtocol::Openai, UpstreamProtocol::Openai)
            | (DownstreamProtocol::Responses, UpstreamProtocol::Responses)
            | (DownstreamProtocol::Anthropic, UpstreamProtocol::Anthropic)
            | (DownstreamProtocol::Gemini, UpstreamProtocol::Gemini)
    ) {
        return UsageProjectionBehavior::NativePreserved;
    }
    match (downstream, upstream) {
        (DownstreamProtocol::Openai | DownstreamProtocol::Responses, _) => {
            UsageProjectionBehavior::PresentExact
        }
        (DownstreamProtocol::Gemini, UpstreamProtocol::Responses) => {
            UsageProjectionBehavior::PresentExact
        }
        _ => UsageProjectionBehavior::OmittedInexact,
    }
}

fn validate_generation_usage_cells(
    cells: &[GenerationUsageCell],
    evidence: &HashMap<&str, &Evidence>,
) -> Result<(), String> {
    let expected_count =
        DownstreamProtocol::ALL.len() * UpstreamProtocol::ALL.len() * GenerationMode::ALL.len();
    if cells.len() != expected_count {
        return Err(format!(
            "generation_usage_cells must contain exactly 4x4x2={expected_count} entries, found {}",
            cells.len()
        ));
    }
    let mut seen = HashSet::new();
    for cell in cells {
        if !seen.insert((cell.downstream, cell.upstream, cell.mode)) {
            return Err(format!(
                "duplicate generation usage cell {:?}->{:?} {:?}",
                cell.downstream, cell.upstream, cell.mode
            ));
        }
        let expected_profile =
            UsageProducerProfile::for_request(cell.upstream, RequestOperation::Generation)
                .expect("all four upstream generation wires have a Usage profile");
        if cell.producer_profile != expected_profile
            || cell.usage_fact != BaseStatus::Verified
            || cell.downstream_projection
                != generation_usage_projection_behavior(cell.downstream, cell.upstream)
            || cell.evidence != ["r7-2-generation-usage-32-cells"]
        {
            return Err(format!(
                "generation usage cell {:?}->{:?} {:?} must pin its profile, verified Fact, projection behavior, and 32-cell evidence",
                cell.downstream, cell.upstream, cell.mode
            ));
        }
        validate_assessment_evidence(
            "R7.2 generation UsageFact cell",
            true,
            &cell.evidence,
            None,
            None,
            evidence,
        )?;
    }
    for downstream in DownstreamProtocol::ALL {
        for upstream in UpstreamProtocol::ALL {
            for mode in GenerationMode::ALL {
                if !seen.contains(&(downstream, upstream, mode)) {
                    return Err(format!(
                        "missing generation usage cell {downstream:?}->{upstream:?} {mode:?}"
                    ));
                }
            }
        }
    }
    Ok(())
}

fn validate_generation_cells(
    cells: &[GenerationCell],
    evidence: &HashMap<&str, &Evidence>,
) -> Result<(), String> {
    let expected_count = DownstreamProtocol::ALL.len() * UpstreamProtocol::ALL.len();
    if cells.len() != expected_count {
        return Err(format!(
            "generation_cells must contain exactly 4x4={expected_count} entries, found {}",
            cells.len()
        ));
    }

    let gemini_advanced = cells
        .iter()
        .filter(|cell| cell.upstream == UpstreamProtocol::Gemini)
        .flat_map(|cell| cell.advanced.entries())
        .map(|(_, assessment)| assessment.status)
        .collect::<Vec<_>>();
    let gemini_full = gemini_advanced
        .iter()
        .filter(|status| **status == AdvancedStatus::Full)
        .count();
    let gemini_controlled_loss = gemini_advanced
        .iter()
        .filter(|status| **status == AdvancedStatus::ControlledLoss)
        .count();
    if gemini_advanced.len() != 16 || (gemini_full, gemini_controlled_loss) != (4, 12) {
        return Err(format!(
            "R3.19 Gemini advanced column must contain exactly 4 full and 12 controlled_loss cells, found {gemini_full} full and {gemini_controlled_loss} controlled_loss"
        ));
    }

    let mut seen = HashSet::new();
    for cell in cells {
        if !seen.insert((cell.downstream, cell.upstream)) {
            return Err(format!(
                "duplicate generation cell {:?}->{:?}",
                cell.downstream, cell.upstream
            ));
        }
        let owner = generation_owner(cell.upstream);
        for (dimension, assessment) in cell.base.entries() {
            validate_assessment_evidence(
                &format!("{:?}->{:?} {dimension}", cell.downstream, cell.upstream),
                assessment.status == BaseStatus::Verified,
                &assessment.evidence,
                assessment.owner.as_deref(),
                Some(owner),
                evidence,
            )?;
        }
        for (dimension, assessment) in cell.advanced.entries() {
            validate_assessment_evidence(
                &format!("{:?}->{:?} {dimension}", cell.downstream, cell.upstream),
                assessment.status != AdvancedStatus::NotVerified,
                &assessment.evidence,
                assessment.owner.as_deref(),
                Some(owner),
                evidence,
            )?;
            if assessment.status == AdvancedStatus::ExplicitReject
                && !assessment.evidence.iter().any(|id| {
                    evidence
                        .get(id.as_str())
                        .is_some_and(|item| item.kind == EvidenceKind::Test)
                })
            {
                return Err(format!(
                    "{:?}->{:?} {dimension} explicit_reject requires automated test evidence",
                    cell.downstream, cell.upstream
                ));
            }
        }
        validate_initial_generation_truth(cell)?;
    }

    for downstream in DownstreamProtocol::ALL {
        for upstream in UpstreamProtocol::ALL {
            if !seen.contains(&(downstream, upstream)) {
                return Err(format!(
                    "missing generation cell {:?}->{:?}",
                    downstream, upstream
                ));
            }
        }
    }
    Ok(())
}

fn validate_initial_generation_truth(cell: &GenerationCell) -> Result<(), String> {
    let verified_cell = matches!(
        cell.upstream,
        UpstreamProtocol::Responses | UpstreamProtocol::Anthropic | UpstreamProtocol::Gemini
    ) || matches!(
        (cell.downstream, cell.upstream),
        (DownstreamProtocol::Openai, UpstreamProtocol::Openai)
            | (DownstreamProtocol::Responses, UpstreamProtocol::Openai)
            | (DownstreamProtocol::Anthropic, UpstreamProtocol::Openai)
            | (DownstreamProtocol::Gemini, UpstreamProtocol::Openai)
    );
    let base_statuses = cell.base.entries().map(|(_, assessment)| assessment.status);
    if verified_cell {
        if !base_statuses
            .into_iter()
            .all(|status| status == BaseStatus::Verified)
        {
            return Err(format!(
                "representative cell {:?}->{:?} must have all six base dimensions verified",
                cell.downstream, cell.upstream
            ));
        }
    } else if base_statuses
        .into_iter()
        .any(|status| status == BaseStatus::Verified)
    {
        return Err(format!(
            "cell {:?}->{:?} lacks direct-execution evidence and cannot be verified",
            cell.downstream, cell.upstream
        ));
    }

    if cell.upstream == UpstreamProtocol::Openai {
        for (dimension, assessment) in cell.advanced.entries() {
            let expected_status = expected_openai_advanced_status(cell.downstream, dimension);
            let expected_evidence = expected_openai_advanced_evidence(cell.downstream, dimension);
            if assessment.status != expected_status
                || assessment
                    .evidence
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    != expected_evidence
            {
                return Err(format!(
                    "R3.16 advanced cell {:?}->OpenAI {dimension} must be {:?} with its exact executable main/diagnostic/rejection evidence",
                    cell.downstream, expected_status
                ));
            }
        }
    } else if cell.upstream == UpstreamProtocol::Responses {
        for (dimension, assessment) in cell.base.entries() {
            let expected_evidence = expected_responses_base_evidence(cell.downstream, dimension);
            if assessment.status != BaseStatus::Verified
                || assessment
                    .evidence
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    != expected_evidence
            {
                return Err(format!(
                    "R3.17 base cell {:?}->Responses {dimension} must be verified with its exact direct-execution evidence",
                    cell.downstream
                ));
            }
        }
        for (dimension, assessment) in cell.advanced.entries() {
            let expected_status = expected_responses_advanced_status(cell.downstream, dimension);
            let expected_evidence =
                expected_responses_advanced_evidence(cell.downstream, dimension);
            if assessment.status != expected_status
                || assessment
                    .evidence
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    != expected_evidence
            {
                return Err(format!(
                    "R3.17 advanced cell {:?}->Responses {dimension} must be {:?} with its exact executable main/diagnostic/rejection evidence",
                    cell.downstream, expected_status
                ));
            }
        }
    } else if cell.upstream == UpstreamProtocol::Anthropic {
        for (dimension, assessment) in cell.base.entries() {
            let expected_evidence = expected_anthropic_base_evidence(cell.downstream, dimension);
            if assessment.status != BaseStatus::Verified
                || assessment
                    .evidence
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    != expected_evidence
            {
                return Err(format!(
                    "R3.18 base cell {:?}->Anthropic {dimension} must be verified with its exact direct-execution evidence",
                    cell.downstream
                ));
            }
        }
        for (dimension, assessment) in cell.advanced.entries() {
            let expected_status = expected_anthropic_advanced_status(cell.downstream, dimension);
            let expected_evidence =
                expected_anthropic_advanced_evidence(cell.downstream, dimension);
            if assessment.status != expected_status
                || assessment
                    .evidence
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    != expected_evidence
            {
                return Err(format!(
                    "R3.18 advanced cell {:?}->Anthropic {dimension} must be {:?} with its exact executable main/rejection evidence",
                    cell.downstream, expected_status
                ));
            }
        }
    } else if cell.upstream == UpstreamProtocol::Gemini {
        for (dimension, assessment) in cell.base.entries() {
            let expected_evidence = expected_gemini_base_evidence(cell.downstream, dimension);
            if assessment.status != BaseStatus::Verified
                || assessment
                    .evidence
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    != expected_evidence
            {
                return Err(format!(
                    "R3.19 base cell {:?}->Gemini {dimension} must be verified with its exact direct-execution evidence",
                    cell.downstream
                ));
            }
        }
        for (dimension, assessment) in cell.advanced.entries() {
            let expected_status = expected_gemini_advanced_status(cell.downstream);
            let expected_evidence = expected_gemini_advanced_evidence(cell.downstream, dimension);
            if assessment.status != expected_status
                || assessment
                    .evidence
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    != expected_evidence
            {
                return Err(format!(
                    "R3.19 advanced cell {:?}->Gemini {dimension} must be {:?} with its exact executable main/rejection evidence",
                    cell.downstream, expected_status
                ));
            }
        }
    } else if !cell
        .advanced
        .entries()
        .into_iter()
        .all(|(_, assessment)| assessment.status == AdvancedStatus::NotVerified)
    {
        return Err(format!(
            "advanced dimensions outside the completed OpenAI, Responses, Anthropic, and Gemini upstream columns for {:?}->{:?} must remain not_verified",
            cell.downstream, cell.upstream
        ));
    }
    Ok(())
}

fn expected_responses_base_evidence(
    downstream: DownstreamProtocol,
    dimension: &str,
) -> Vec<&'static str> {
    let success = match downstream {
        DownstreamProtocol::Openai => "r3-17-openai-base",
        DownstreamProtocol::Responses => "r3-17-responses-base",
        DownstreamProtocol::Anthropic => "r3-17-anthropic-base",
        DownstreamProtocol::Gemini => "r3-17-gemini-base",
    };
    match dimension {
        "non_stream_text" | "stream_text" => vec![success, "r3-17-materializer"],
        "usage" | "normal_termination" => vec![success, "r3-17-terminal-usage"],
        "upstream_error" => vec![
            "r3-17-http-error",
            "r3-17-stream-terminal-error",
            "r3-17-stream-eof",
            "r3-17-body-limit",
        ],
        "cancellation" => vec!["r3-17-cancellation"],
        _ => unreachable!("base dimensions are closed"),
    }
}

fn expected_responses_advanced_status(
    downstream: DownstreamProtocol,
    dimension: &str,
) -> AdvancedStatus {
    match (downstream, dimension) {
        (DownstreamProtocol::Openai, "tools" | "multimodal" | "structured_output")
        | (DownstreamProtocol::Responses, _)
        | (DownstreamProtocol::Anthropic, "tools" | "multimodal") => AdvancedStatus::Full,
        _ => AdvancedStatus::ControlledLoss,
    }
}

fn expected_responses_advanced_evidence(
    downstream: DownstreamProtocol,
    dimension: &str,
) -> Vec<&'static str> {
    let cell = match (downstream, dimension) {
        (DownstreamProtocol::Openai, "tools") => "r3-17-openai-tools-cell",
        (DownstreamProtocol::Responses, "tools") => "r3-17-responses-tools-cell",
        (DownstreamProtocol::Anthropic, "tools") => "r3-17-anthropic-tools-cell",
        (DownstreamProtocol::Gemini, "tools") => "r3-17-gemini-tools-cell",
        (DownstreamProtocol::Openai, "reasoning") => "r3-17-openai-reasoning-cell",
        (DownstreamProtocol::Responses, "reasoning") => "r3-17-responses-reasoning-cell",
        (DownstreamProtocol::Anthropic, "reasoning") => "r3-17-anthropic-reasoning-cell",
        (DownstreamProtocol::Gemini, "reasoning") => "r3-17-gemini-reasoning-cell",
        (DownstreamProtocol::Openai, "multimodal") => "r3-17-openai-multimodal-cell",
        (DownstreamProtocol::Responses, "multimodal") => "r3-17-responses-multimodal-cell",
        (DownstreamProtocol::Anthropic, "multimodal") => "r3-17-anthropic-multimodal-cell",
        (DownstreamProtocol::Gemini, "multimodal") => "r3-17-gemini-multimodal-cell",
        (DownstreamProtocol::Openai, "structured_output") => "r3-17-openai-structured-cell",
        (DownstreamProtocol::Responses, "structured_output") => "r3-17-responses-structured-cell",
        (DownstreamProtocol::Anthropic, "structured_output") => "r3-17-anthropic-structured-cell",
        (DownstreamProtocol::Gemini, "structured_output") => "r3-17-gemini-structured-cell",
        _ => unreachable!("advanced dimensions are a closed four-by-four matrix"),
    };
    if expected_responses_advanced_status(downstream, dimension) == AdvancedStatus::ControlledLoss {
        let rejection = match dimension {
            "tools" => "r3-17-tools-reject",
            "reasoning" => "r3-17-reasoning-reject",
            "multimodal" => "r3-17-multimodal-reject",
            "structured_output" => "r3-17-structured-reject",
            _ => unreachable!("advanced dimensions are closed"),
        };
        vec![cell, rejection]
    } else {
        vec![cell]
    }
}

fn expected_anthropic_base_evidence(
    downstream: DownstreamProtocol,
    dimension: &str,
) -> Vec<&'static str> {
    let success = match downstream {
        DownstreamProtocol::Openai => "r3-18-openai-base",
        DownstreamProtocol::Responses => "r3-18-responses-base",
        DownstreamProtocol::Anthropic => "r3-18-anthropic-base",
        DownstreamProtocol::Gemini => "r3-18-gemini-base",
    };
    let upstream_error = match downstream {
        DownstreamProtocol::Openai => "r3-18-openai-upstream-error",
        DownstreamProtocol::Responses => "r3-18-responses-upstream-error",
        DownstreamProtocol::Anthropic => "r3-18-anthropic-upstream-error",
        DownstreamProtocol::Gemini => "r3-18-gemini-upstream-error",
    };
    match dimension {
        "non_stream_text" | "stream_text" => vec![success, "r3-18-materializer"],
        "usage" | "normal_termination" => vec![success, "r3-18-stream-success-terminal"],
        "upstream_error" => vec![
            upstream_error,
            "r3-18-stream-terminal-error",
            "r3-18-stream-eof",
            "r3-18-non-stream-fail-closed",
        ],
        "cancellation" => vec!["r3-18-cancellation"],
        _ => unreachable!("base dimensions are closed"),
    }
}

fn expected_anthropic_advanced_status(
    downstream: DownstreamProtocol,
    dimension: &str,
) -> AdvancedStatus {
    match (downstream, dimension) {
        (
            DownstreamProtocol::Openai
            | DownstreamProtocol::Responses
            | DownstreamProtocol::Anthropic,
            "tools",
        )
        | (DownstreamProtocol::Anthropic, "reasoning" | "multimodal" | "structured_output") => {
            AdvancedStatus::Full
        }
        _ => AdvancedStatus::ControlledLoss,
    }
}

fn expected_anthropic_advanced_evidence(
    downstream: DownstreamProtocol,
    dimension: &str,
) -> Vec<&'static str> {
    let cell = match (downstream, dimension) {
        (DownstreamProtocol::Openai, "tools") => "r3-18-openai-tools-cell",
        (DownstreamProtocol::Responses, "tools") => "r3-18-responses-tools-cell",
        (DownstreamProtocol::Anthropic, "tools") => "r3-18-anthropic-tools-cell",
        (DownstreamProtocol::Gemini, "tools") => "r3-18-gemini-tools-cell",
        (DownstreamProtocol::Openai, "reasoning") => "r3-18-openai-reasoning-cell",
        (DownstreamProtocol::Responses, "reasoning") => "r3-18-responses-reasoning-cell",
        (DownstreamProtocol::Anthropic, "reasoning") => "r3-18-anthropic-reasoning-cell",
        (DownstreamProtocol::Gemini, "reasoning") => "r3-18-gemini-reasoning-cell",
        (DownstreamProtocol::Openai, "multimodal") => "r3-18-openai-multimodal-cell",
        (DownstreamProtocol::Responses, "multimodal") => "r3-18-responses-multimodal-cell",
        (DownstreamProtocol::Anthropic, "multimodal") => "r3-18-anthropic-multimodal-cell",
        (DownstreamProtocol::Gemini, "multimodal") => "r3-18-gemini-multimodal-cell",
        (DownstreamProtocol::Openai, "structured_output") => "r3-18-openai-structured-cell",
        (DownstreamProtocol::Responses, "structured_output") => "r3-18-responses-structured-cell",
        (DownstreamProtocol::Anthropic, "structured_output") => "r3-18-anthropic-structured-cell",
        (DownstreamProtocol::Gemini, "structured_output") => "r3-18-gemini-structured-cell",
        _ => unreachable!("advanced dimensions are a closed four-by-four matrix"),
    };
    if expected_anthropic_advanced_status(downstream, dimension) == AdvancedStatus::ControlledLoss {
        let rejection = match dimension {
            "tools" => "r3-18-tools-reject",
            "reasoning" => "r3-18-reasoning-reject",
            "multimodal" => "r3-18-multimodal-reject",
            "structured_output" => "r3-18-structured-reject",
            _ => unreachable!("advanced dimensions are closed"),
        };
        vec![cell, rejection]
    } else {
        vec![cell]
    }
}

fn expected_gemini_base_evidence(
    downstream: DownstreamProtocol,
    _dimension: &str,
) -> Vec<&'static str> {
    vec![match downstream {
        DownstreamProtocol::Openai => "r3-19-openai-base",
        DownstreamProtocol::Responses => "r3-19-responses-base",
        DownstreamProtocol::Anthropic => "r3-19-anthropic-base",
        DownstreamProtocol::Gemini => "r3-19-gemini-base",
    }]
}

fn expected_gemini_advanced_status(downstream: DownstreamProtocol) -> AdvancedStatus {
    if downstream == DownstreamProtocol::Gemini {
        AdvancedStatus::Full
    } else {
        AdvancedStatus::ControlledLoss
    }
}

fn expected_gemini_advanced_evidence(
    downstream: DownstreamProtocol,
    dimension: &str,
) -> Vec<&'static str> {
    let cell = match (downstream, dimension) {
        (DownstreamProtocol::Openai, "tools") => "r3-19-openai-tools-cell",
        (DownstreamProtocol::Responses, "tools") => "r3-19-responses-tools-cell",
        (DownstreamProtocol::Anthropic, "tools") => "r3-19-anthropic-tools-cell",
        (DownstreamProtocol::Gemini, "tools") => "r3-19-gemini-tools-cell",
        (DownstreamProtocol::Openai, "reasoning") => "r3-19-openai-reasoning-cell",
        (DownstreamProtocol::Responses, "reasoning") => "r3-19-responses-reasoning-cell",
        (DownstreamProtocol::Anthropic, "reasoning") => "r3-19-anthropic-reasoning-cell",
        (DownstreamProtocol::Gemini, "reasoning") => "r3-19-gemini-reasoning-cell",
        (DownstreamProtocol::Openai, "multimodal") => "r3-19-openai-multimodal-cell",
        (DownstreamProtocol::Responses, "multimodal") => "r3-19-responses-multimodal-cell",
        (DownstreamProtocol::Anthropic, "multimodal") => "r3-19-anthropic-multimodal-cell",
        (DownstreamProtocol::Gemini, "multimodal") => "r3-19-gemini-multimodal-cell",
        (DownstreamProtocol::Openai, "structured_output") => "r3-19-openai-structured-cell",
        (DownstreamProtocol::Responses, "structured_output") => "r3-19-responses-structured-cell",
        (DownstreamProtocol::Anthropic, "structured_output") => "r3-19-anthropic-structured-cell",
        (DownstreamProtocol::Gemini, "structured_output") => "r3-19-gemini-structured-cell",
        _ => unreachable!("advanced dimensions are a closed four-by-four matrix"),
    };
    if expected_gemini_advanced_status(downstream) == AdvancedStatus::ControlledLoss {
        let rejection = match dimension {
            "tools" => "r3-19-tools-reject",
            "reasoning" => "r3-19-reasoning-reject",
            "multimodal" => "r3-19-multimodal-reject",
            "structured_output" => "r3-19-structured-reject",
            _ => unreachable!("advanced dimensions are closed"),
        };
        vec![cell, rejection]
    } else {
        vec![cell]
    }
}

fn expected_openai_advanced_status(
    downstream: DownstreamProtocol,
    dimension: &str,
) -> AdvancedStatus {
    match (downstream, dimension) {
        (DownstreamProtocol::Openai, _) => AdvancedStatus::Full,
        (DownstreamProtocol::Responses, "structured_output") => AdvancedStatus::Full,
        _ => AdvancedStatus::ControlledLoss,
    }
}

fn expected_openai_advanced_evidence(
    downstream: DownstreamProtocol,
    dimension: &str,
) -> Vec<&'static str> {
    match (downstream, dimension) {
        (DownstreamProtocol::Openai, "tools") => vec!["r3-16-tools-direct"],
        (DownstreamProtocol::Openai, "reasoning") => vec!["r3-16-reasoning-direct"],
        (DownstreamProtocol::Openai, "multimodal") => vec!["r3-16-multimodal-direct"],
        (DownstreamProtocol::Openai, "structured_output") => {
            vec!["r3-16-structured-direct"]
        }
        (DownstreamProtocol::Responses, "tools")
        | (DownstreamProtocol::Anthropic, "tools")
        | (DownstreamProtocol::Gemini, "tools") => vec![
            "r3-16-tools-direct",
            "r3-16-tools-cross-wire-transform",
            "r3-16-tools-stable-results",
            "r3-16-tools-reject",
        ],
        (DownstreamProtocol::Responses, "reasoning") => vec![
            "r3-16-reasoning-direct",
            "r3-16-reasoning-responses-diagnostic",
            "r3-16-reasoning-responses-reject",
        ],
        (DownstreamProtocol::Anthropic, "reasoning") => vec![
            "r3-16-reasoning-direct",
            "r3-16-reasoning-anthropic-diagnostic",
        ],
        (DownstreamProtocol::Gemini, "reasoning") => vec![
            "r3-16-reasoning-direct",
            "r3-16-reasoning-gemini-diagnostic",
            "r3-16-reasoning-conflict-reject",
        ],
        (DownstreamProtocol::Responses, "multimodal") => vec![
            "r3-16-multimodal-direct",
            "r3-16-multimodal-responses-diagnostic",
            "r3-16-multimodal-reject",
        ],
        (DownstreamProtocol::Anthropic, "multimodal") => vec![
            "r3-16-multimodal-direct",
            "r3-16-multimodal-anthropic-diagnostic",
            "r3-16-multimodal-reject",
        ],
        (DownstreamProtocol::Gemini, "multimodal") => vec![
            "r3-16-multimodal-direct",
            "r3-16-multimodal-gemini-diagnostic",
            "r3-16-multimodal-reject",
        ],
        (DownstreamProtocol::Responses, "structured_output") => vec![
            "r3-16-structured-direct",
            "r3-16-structured-responses-transform",
        ],
        (DownstreamProtocol::Anthropic, "structured_output") => vec![
            "r3-16-structured-direct",
            "r3-16-structured-anthropic-diagnostic",
            "r3-16-structured-reject",
        ],
        (DownstreamProtocol::Gemini, "structured_output") => vec![
            "r3-16-structured-direct",
            "r3-16-structured-gemini-diagnostic",
            "r3-16-structured-reject",
        ],
        _ => unreachable!("advanced dimensions are a closed four-by-four matrix"),
    }
}

fn generation_owner(upstream: UpstreamProtocol) -> &'static str {
    match upstream {
        UpstreamProtocol::Openai => "R3.16",
        UpstreamProtocol::Responses => "R3.17",
        UpstreamProtocol::Anthropic => "R3.18",
        UpstreamProtocol::Gemini => "R3.19",
    }
}

fn utility_owner(utility: &UtilityContract) -> &'static str {
    match utility.allowed_upstreams.first().copied() {
        Some(UpstreamProtocol::Openai) => "R3.16",
        Some(UpstreamProtocol::Responses) => "R3.17",
        Some(UpstreamProtocol::Anthropic) => "R3.18",
        Some(UpstreamProtocol::Gemini) => "R3.19",
        None => "R3.21",
    }
}

fn validate_assessment_evidence(
    label: &str,
    is_complete: bool,
    ids: &[String],
    owner: Option<&str>,
    expected_owner: Option<&str>,
    evidence: &HashMap<&str, &Evidence>,
) -> Result<(), String> {
    if ids.is_empty() {
        return Err(format!("{label} must reference evidence"));
    }
    for id in ids {
        if !evidence.contains_key(id.as_str()) {
            return Err(format!("{label} references unknown evidence '{id}'"));
        }
    }
    if is_complete {
        if owner.is_some() {
            return Err(format!("{label} is complete and must not have an owner"));
        }
        if !ids.iter().any(|id| {
            evidence
                .get(id.as_str())
                .is_some_and(|item| item.kind == EvidenceKind::Test)
        }) {
            return Err(format!("{label} complete status requires test evidence"));
        }
    } else if owner != expected_owner {
        return Err(format!(
            "{label} must be owned by {}, found {:?}",
            expected_owner.unwrap_or("an explicit owner"),
            owner
        ));
    }
    Ok(())
}
