fn validate_utilities(
    utilities: &[UtilityContract],
    evidence: &HashMap<&str, &Evidence>,
) -> Result<(), String> {
    let expected = expected_utility_shapes();
    if utilities.len() != expected.len() {
        return Err(format!(
            "utilities must contain {} entries, found {}",
            expected.len(),
            utilities.len()
        ));
    }
    let mut names = HashSet::new();
    for utility in utilities {
        if !names.insert(utility.name.as_str()) {
            return Err(format!("duplicate utility '{}'", utility.name));
        }
        let exposed = utility.exposed_on.iter().copied().collect::<HashSet<_>>();
        let not_exposed = utility
            .not_exposed_on
            .iter()
            .copied()
            .collect::<HashSet<_>>();
        if exposed.len() != utility.exposed_on.len()
            || not_exposed.len() != utility.not_exposed_on.len()
            || !exposed.is_disjoint(&not_exposed)
            || exposed.union(&not_exposed).copied().collect::<HashSet<_>>()
                != DownstreamProtocol::ALL.into_iter().collect()
        {
            return Err(format!(
                "utility '{}' exposed_on and not_exposed_on must partition all downstream protocols",
                utility.name
            ));
        }
        let shape = UtilityShape::from(utility);
        if !expected.contains(&shape) {
            return Err(format!(
                "utility '{}' differs from the runtime utility contract",
                utility.name
            ));
        }
        let is_complete = utility.verification.status == UtilityVerificationStatus::Verified;
        validate_assessment_evidence(
            &format!("utility {} verification", utility.name),
            is_complete,
            &utility.verification.evidence,
            utility.verification.owner.as_deref(),
            if is_complete {
                None
            } else {
                Some(utility_owner(utility))
            },
            evidence,
        )?;
        let required_usage_evidence = match utility.name.as_str() {
            "models" => "r7-2-models-no-fact",
            "embeddings" => "r7-2-embedding-usage",
            "rerank" => "r7-2-rerank-usage",
            "countTokens" => "r7-2-count-tokens-usage",
            _ => unreachable!("utility shapes are closed"),
        };
        if !utility
            .verification
            .evidence
            .iter()
            .any(|id| id == required_usage_evidence)
        {
            return Err(format!(
                "utility '{}' must pin its R7.2 UsageFact evidence '{required_usage_evidence}'",
                utility.name
            ));
        }
        if utility.name == "countTokens"
            && utility
                .verification
                .evidence
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                != vec![
                    "r3-19-count-tokens",
                    "r3-19-count-tokens-reject",
                    "r3-19-route-boundary",
                    "r7-2-count-tokens-usage",
                ]
        {
            return Err(
                "R3.19 countTokens utility must use its exact success, incompatible-source rejection, and public-surface evidence"
                    .to_string(),
            );
        }
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct UtilityShape {
    name: String,
    route_suffix: String,
    method: String,
    exposed_on: Vec<DownstreamProtocol>,
    not_exposed_on: Vec<DownstreamProtocol>,
    execution: UtilityExecution,
    allowed_upstreams: Vec<UpstreamProtocol>,
    incompatible_upstream_behavior: IncompatibleUpstreamBehavior,
    usage_fact_behavior: UtilityUsageFactBehavior,
    verification_status: UtilityVerificationStatus,
}

impl From<&UtilityContract> for UtilityShape {
    fn from(value: &UtilityContract) -> Self {
        Self {
            name: value.name.clone(),
            route_suffix: value.route_suffix.clone(),
            method: value.method.clone(),
            exposed_on: value.exposed_on.clone(),
            not_exposed_on: value.not_exposed_on.clone(),
            execution: value.execution,
            allowed_upstreams: value.allowed_upstreams.clone(),
            incompatible_upstream_behavior: value.incompatible_upstream_behavior,
            usage_fact_behavior: value.usage_fact_behavior,
            verification_status: value.verification.status,
        }
    }
}

fn expected_utility_shapes() -> Vec<UtilityShape> {
    vec![
        UtilityShape {
            name: "models".to_string(),
            route_suffix: "/models".to_string(),
            method: "GET".to_string(),
            exposed_on: DownstreamProtocol::ALL.to_vec(),
            not_exposed_on: vec![],
            execution: UtilityExecution::Local,
            allowed_upstreams: vec![],
            incompatible_upstream_behavior: IncompatibleUpstreamBehavior::NotApplicable,
            usage_fact_behavior: UtilityUsageFactBehavior::AbsentNotDispatched,
            verification_status: UtilityVerificationStatus::Verified,
        },
        UtilityShape {
            name: "embeddings".to_string(),
            route_suffix: "/embeddings".to_string(),
            method: "POST".to_string(),
            exposed_on: vec![DownstreamProtocol::Openai],
            not_exposed_on: vec![
                DownstreamProtocol::Responses,
                DownstreamProtocol::Anthropic,
                DownstreamProtocol::Gemini,
            ],
            execution: UtilityExecution::Upstream,
            allowed_upstreams: vec![UpstreamProtocol::Openai],
            incompatible_upstream_behavior: IncompatibleUpstreamBehavior::PreSendReject,
            usage_fact_behavior: UtilityUsageFactBehavior::DispatchedBillable,
            verification_status: UtilityVerificationStatus::Verified,
        },
        UtilityShape {
            name: "rerank".to_string(),
            route_suffix: "/rerank".to_string(),
            method: "POST".to_string(),
            exposed_on: vec![DownstreamProtocol::Openai],
            not_exposed_on: vec![
                DownstreamProtocol::Responses,
                DownstreamProtocol::Anthropic,
                DownstreamProtocol::Gemini,
            ],
            execution: UtilityExecution::Upstream,
            allowed_upstreams: vec![UpstreamProtocol::Openai],
            incompatible_upstream_behavior: IncompatibleUpstreamBehavior::PreSendReject,
            usage_fact_behavior: UtilityUsageFactBehavior::DispatchedBillable,
            verification_status: UtilityVerificationStatus::Verified,
        },
        UtilityShape {
            name: "countTokens".to_string(),
            route_suffix: "/models/{model}:countTokens".to_string(),
            method: "POST".to_string(),
            exposed_on: vec![DownstreamProtocol::Gemini],
            not_exposed_on: vec![
                DownstreamProtocol::Openai,
                DownstreamProtocol::Responses,
                DownstreamProtocol::Anthropic,
            ],
            execution: UtilityExecution::Upstream,
            allowed_upstreams: vec![UpstreamProtocol::Gemini],
            incompatible_upstream_behavior: IncompatibleUpstreamBehavior::PreSendReject,
            usage_fact_behavior: UtilityUsageFactBehavior::DispatchedNotBillable,
            verification_status: UtilityVerificationStatus::Verified,
        },
    ]
}

