use super::presets::{DEFAULT_SUFFIX, EXACT_DEFAULT_PREFIX};
use super::*;
use serde_json::json;

fn exact(original: &str, replacement: Replacement) -> ExactRuleDraft {
    ExactRuleDraft {
        id: None,
        enabled: true,
        action: RuleAction::Replace,
        original: original.into(),
        replacement,
    }
}
fn policy_with(
    rules: Vec<ExactRuleDraft>,
) -> Result<(SensitivePolicy, Vec<PolicyWarning>), PolicyError> {
    SensitivePolicy::from_draft(PolicyDraft {
        exact_rules: rules,
        ..PolicyDraft::default()
    })
}
fn custom(text: &str) -> Replacement {
    Replacement::Custom { text: text.into() }
}

#[test]
fn defaults_are_closed_disabled_presets_and_enabled_exact_hash() {
    let policy = SensitivePolicy::empty();
    assert!(!policy.is_enabled());
    assert!(policy.exact_rules().is_empty());
    assert!(policy.excluded_provider_ids().is_empty());
    assert_eq!(preset_catalog().len(), 7);
    for (index, rule) in policy.presets().iter().enumerate() {
        assert_eq!(rule.rule_id, PresetId::ALL[index]);
        assert!(!rule.enabled);
        assert_eq!(rule.action, RuleAction::Replace);
        assert_eq!(rule.hash.digest_length, DigestLength::Sixteen);
    }
    let draft: ExactRuleDraft =
        serde_json::from_value(json!({"original":"sensitive example"})).unwrap();
    assert!(draft.enabled);
    assert_eq!(draft.action, RuleAction::Replace);
    assert_eq!(draft.replacement, Replacement::default());
}

#[test]
fn hash_uses_unsalted_sha256_and_all_five_lengths() {
    for length in DigestLength::ALL {
        let config = HashConfig {
            digest_length: length,
            ..HashConfig::default()
        };
        let target = config.target("abc", None).unwrap();
        let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(
            target.expose(),
            format!(
                "{EXACT_DEFAULT_PREFIX}{}{DEFAULT_SUFFIX}",
                &digest[..length.bytes()]
            )
        );
        assert_eq!(serde_json::to_value(length).unwrap(), json!(length.bytes()));
    }
    for invalid in [0, 7, 9, 15, 17, 63, 65, 255] {
        assert!(DigestLength::try_from(invalid).is_err());
    }
    assert!(serde_json::from_value::<DigestLength>(json!(256)).is_err());
}

#[test]
fn affixes_use_whole_pair_and_preserve_whitespace() {
    for preset in std::iter::once(None).chain(PresetId::ALL.into_iter().map(Some)) {
        for (prefix, suffix, expected) in [
            ("", "", None),
            ("X", "", Some(("X", ""))),
            ("", "Y", Some(("", "Y"))),
            (" ", "\t", Some((" ", "\t"))),
        ] {
            let config = HashConfig {
                prefix: prefix.into(),
                suffix: suffix.into(),
                ..HashConfig::default()
            };
            let default_prefix =
                preset.map_or(EXACT_DEFAULT_PREFIX, |id| id.descriptor().default_prefix);
            assert_eq!(
                config.effective_affixes(preset),
                expected.unwrap_or((default_prefix, DEFAULT_SUFFIX))
            );
        }
    }
}

#[test]
fn mode_fields_are_mutually_exclusive_and_unknown_fields_fail() {
    for value in [
        json!({"mode":"CUSTOM","text":"valid target","prefix":"x"}),
        json!({"mode":"HASH","text":"forged target"}),
        json!({"mode":"HASH","digest_length":12}),
        json!({"mode":"OTHER"}),
    ] {
        assert!(serde_json::from_value::<Replacement>(value).is_err());
    }
    let value: Replacement =
        serde_json::from_value(json!({"mode":"HASH","prefix":"P","suffix":"","digest_length":32}))
            .unwrap();
    assert!(matches!(value, Replacement::Hash { .. }));
    let mut value = serde_json::to_value(PolicyDraft::default()).unwrap();
    value["user_id"] = json!(1);
    assert!(serde_json::from_value::<PolicyDraft>(value).is_err());
}

#[test]
fn exact_text_limits_count_utf8_bytes_and_do_not_trim_or_normalize() {
    for text in ["", "a", "abc1234"] {
        assert!(policy_with(vec![exact(text, Replacement::default())]).is_err());
        assert!(policy_with(vec![exact("valid original", custom(text))]).is_err());
    }
    for text in [
        "abcdefgh",
        "敏感",
        "       ",
        "  preserved  ",
        "é",
        "e\u{301}",
    ] {
        let (policy, _) = policy_with(vec![exact(text, custom("accepted target"))]).unwrap();
        assert_eq!(policy.exact_rules()[0].original.expose(), text);
    }
    for text in ["a".repeat(256), format!("{}a", "敏".repeat(85))] {
        assert!(policy_with(vec![exact(&text, custom(&text))]).is_ok());
        assert_eq!(
            policy_with(vec![exact(&(text.clone() + "a"), Replacement::default())]).unwrap_err(),
            PolicyError::OriginalTooLarge
        );
        assert_eq!(
            policy_with(vec![exact("valid original", custom(&(text + "a")))]).unwrap_err(),
            PolicyError::TargetTooLarge
        );
    }
    assert!(
        policy_with(vec![
            exact("é", Replacement::default()),
            exact("e\u{301}", Replacement::default())
        ])
        .is_ok()
    );
}

#[test]
fn low_complexity_and_contained_original_warn_without_rejection() {
    for (text, expected) in [
        ("敏感", WarningCode::ShortUnicode),
        ("        ", WarningCode::AllWhitespace),
        ("abababab", WarningCode::FewDistinctCharacters),
        ("abcdefgh", WarningCode::AllLetters),
        ("12345678", WarningCode::AllDigits),
    ] {
        let (policy, warnings) = policy_with(vec![exact(text, custom(text))]).unwrap();
        assert_eq!(policy.validation_warnings(), warnings);
        let decoded =
            SensitivePolicy::decode(&serde_json::to_vec(&policy.stored_body()).unwrap()).unwrap();
        assert_eq!(decoded.validation_warnings(), warnings);
        assert!(
            warnings
                .iter()
                .any(|w| w.code == expected && w.field == WarningField::Original)
        );
        assert!(
            warnings
                .iter()
                .any(|w| w.code == expected && w.field == WarningField::CustomTarget)
        );
        assert!(
            warnings
                .iter()
                .any(|w| w.code == WarningCode::TargetContainsOriginal)
        );
    }
}

#[test]
fn final_target_and_affix_limits_are_checked_even_for_disabled_rules() {
    let mut config = HashConfig {
        prefix: "p".repeat(128).as_str().into(),
        suffix: "s".repeat(112).as_str().into(),
        ..HashConfig::default()
    };
    assert_eq!(
        config
            .target("valid original", None)
            .unwrap()
            .expose()
            .len(),
        256
    );
    config.suffix = "s".repeat(113).as_str().into();
    assert_eq!(config.validate(None), Err(PolicyError::TargetTooLarge));
    config.suffix = "".into();
    config.prefix = "p".repeat(129).as_str().into();
    assert_eq!(config.validate(None), Err(PolicyError::AffixTooLarge));
    config.prefix = "敏".repeat(43).as_str().into();
    assert_eq!(config.validate(None), Err(PolicyError::AffixTooLarge));
    let mut draft = PolicyDraft::default();
    draft.presets[0].hash = config;
    assert!(SensitivePolicy::from_draft(draft).is_err());
}

#[test]
fn exact_rule_capacity_has_no_aggregate_text_quota() {
    let rules = (0..100)
        .map(|i| {
            exact(
                &format!("{i:03}{}", "x".repeat(253)),
                custom(&"y".repeat(256)),
            )
        })
        .collect::<Vec<_>>();
    assert!(policy_with(rules.clone()).is_ok());
    let mut extra = rules;
    extra.push(exact("extra original", Replacement::default()));
    assert_eq!(policy_with(extra).unwrap_err(), PolicyError::TooManyRules);
}

#[test]
fn duplicate_originals_and_ids_are_rejected_including_disabled_entries() {
    let first = exact("valid original", Replacement::default());
    let mut second = first.clone();
    second.enabled = false;
    assert_eq!(
        policy_with(vec![first, second]).unwrap_err(),
        PolicyError::DuplicateOriginal
    );
    let mut first = exact("first original", Replacement::default());
    first.id = Some(ExactRuleId::new());
    let mut second = exact("other original", Replacement::default());
    second.id = first.id.clone();
    assert_eq!(
        policy_with(vec![first, second]).unwrap_err(),
        PolicyError::DuplicateRuleId
    );
    for invalid in [
        "text-secret",
        "00000000-0000-0000-0000-000000000000",
        "A562311E-3A74-43F3-B687-563C937E0F05",
    ] {
        assert!(ExactRuleId::try_from(invalid.to_owned()).is_err());
    }
}

#[test]
fn provider_exclusions_use_positive_unique_stable_ids() {
    for ids in [vec![0], vec![-1], vec![1, 1]] {
        assert_eq!(
            SensitivePolicy::from_draft(PolicyDraft {
                excluded_provider_ids: ids,
                ..PolicyDraft::default()
            })
            .unwrap_err(),
            PolicyError::InvalidProviders
        );
    }
    let (policy, _) = SensitivePolicy::from_draft(PolicyDraft {
        excluded_provider_ids: vec![8, 3],
        ..PolicyDraft::default()
    })
    .unwrap();
    assert!(policy.excludes(3));
    assert!(!policy.excludes(9));
    assert_eq!(policy.excluded_provider_ids(), &[3, 8]);
}

#[test]
fn stored_policy_derives_targets_and_rule_ids_survive_round_trip() {
    let (policy, _) = policy_with(vec![
        exact("stored synthetic secret", Replacement::default()),
        exact("other synthetic secret", custom("stored target")),
    ])
    .unwrap();
    let bytes = serde_json::to_vec(&policy.stored_body()).unwrap();
    assert_eq!(SensitivePolicy::decode(&bytes).unwrap(), policy);
    assert_eq!(
        SensitivePolicy::from_draft(policy.draft()).unwrap().0,
        policy
    );
    let mut forged = serde_json::to_value(&policy.stored_body()).unwrap();
    forged["exact_rules"][0]["final_target"] = json!("forged target");
    assert_eq!(
        SensitivePolicy::decode(&serde_json::to_vec(&forged).unwrap()).unwrap_err(),
        PolicyError::InvalidPayload
    );
}

#[test]
fn all_sensitive_debug_and_errors_hide_original_target_and_affixes() {
    let (policy, warnings) = policy_with(vec![exact(
        "unique-secret-original",
        Replacement::Hash {
            config: HashConfig {
                prefix: "unique-secret-prefix".into(),
                suffix: "unique-secret-suffix".into(),
                ..HashConfig::default()
            },
        },
    )])
    .unwrap();
    let debug = format!("{policy:?} {warnings:?} {:?}", policy.draft());
    for secret in [
        "unique-secret-original",
        "unique-secret-prefix",
        "unique-secret-suffix",
        policy.exact_rules()[0].final_target.expose(),
    ] {
        assert!(!debug.contains(secret));
    }
    let error = SensitivePolicy::decode(b"{secret}").unwrap_err();
    assert!(!format!("{error:?} {error}").contains("{secret}"));
}

fn token_cases() -> Vec<(PresetId, String)> {
    let mut cases = vec![
        (
            PresetId::OpenaiApiKey,
            format!("sk-{}T3BlbkFJ{}", "a".repeat(20), "b".repeat(20)),
        ),
        (
            PresetId::AnthropicApiKey,
            format!("sk-ant-api03-{}AA", "a".repeat(93)),
        ),
        (PresetId::GoogleApiKey, format!("AIza{}", "a".repeat(35))),
        (PresetId::GithubToken, format!("ghp_{}", "a".repeat(36))),
        (
            PresetId::GithubToken,
            format!("github_pat_{}", "a".repeat(82)),
        ),
        (PresetId::GitlabToken, format!("glpat-{}", "a".repeat(20))),
    ];
    for prefix in ["proj", "svcacct", "admin"] {
        for left in [58, 74] {
            for right in [58, 74] {
                cases.push((
                    PresetId::OpenaiApiKey,
                    format!(
                        "sk-{prefix}-{}T3BlbkFJ{}",
                        "a".repeat(left),
                        "b".repeat(right)
                    ),
                ));
            }
        }
    }
    for prefix in ["A3TA", "AKIA", "ASIA", "ABIA", "ACCA"] {
        cases.push((
            PresetId::AwsAccessKeyId,
            format!("{prefix}{}", "A".repeat(16)),
        ));
    }
    cases
}

#[test]
fn every_token_format_has_positive_near_negative_and_delimiter_coverage() {
    for (id, token) in token_cases() {
        for delimiter in ["", " ", "\n", "\r\n", "\"", "'", ";", "\\n", "\\r", "`"] {
            let input = format!("prefix {token}{delimiter}");
            let capture = id
                .patterns()
                .iter()
                .find_map(|p| p.captures(&input))
                .unwrap_or_else(|| panic!("missing {id:?} format"));
            assert_eq!(capture.get(1).unwrap().as_str(), token);
        }
        let shorter = &token[..token.len() - 1];
        assert!(
            id.patterns().iter().all(|p| !p.is_match(shorter)),
            "short token accepted for {id:?}"
        );
        let bad = token.replacen(token.chars().next().unwrap(), "!", 1);
        assert!(
            id.patterns().iter().all(|p| !p.is_match(&bad)),
            "bad prefix accepted for {id:?}"
        );
    }
    let unicode = format!("AIza{}", "é".repeat(35));
    assert!(!PresetId::GoogleApiKey.patterns()[0].is_match(&unicode));
    let aws_bad = format!("AKIA{}1", "A".repeat(15));
    assert!(!PresetId::AwsAccessKeyId.patterns()[0].is_match(&aws_bad));
}

#[test]
fn private_keys_require_paired_labels_and_never_swallow_neighbor_blocks() {
    for label in [
        "RSA PRIVATE KEY",
        "EC PRIVATE KEY",
        "DSA PRIVATE KEY",
        "PRIVATE KEY",
        "ENCRYPTED PRIVATE KEY",
        "OPENSSH PRIVATE KEY",
        "PGP PRIVATE KEY BLOCK",
    ] {
        for newline in ["\n", "\r\n"] {
            let block = format!(
                "-----BEGIN {label}-----{newline}synthetic-key-body{newline}-----END {label}-----"
            );
            let input = format!("before {block} {block} after");
            let matches = PresetId::PrivateKey
                .patterns()
                .iter()
                .flat_map(|p| p.captures_iter(&input).map(|c| c.get(1).unwrap()))
                .collect::<Vec<_>>();
            assert_eq!(matches.len(), 2);
            assert!(matches.iter().all(|m| m.as_str() == block));
            let malformed = format!(
                "-----BEGIN {label}-----{newline}synthetic{newline}-----END PUBLIC KEY-----{block}"
            );
            let matches = PresetId::PrivateKey
                .patterns()
                .iter()
                .flat_map(|p| p.captures_iter(&malformed).map(|c| c.get(1).unwrap()))
                .collect::<Vec<_>>();
            assert_eq!(matches.len(), 1);
            assert_eq!(matches[0].as_str(), block);
            assert!(
                PresetId::PrivateKey
                    .patterns()
                    .iter()
                    .all(|p| !p.is_match(&format!(
                        "-----BEGIN {label}-----\nsynthetic\n-----END PUBLIC KEY-----"
                    )))
            );
        }
    }
}

fn summary_input() -> SensitiveContentSummaryInput {
    SensitiveContentSummaryInput {
        request_id: crate::request_evidence::RequestRecordId::parse(
            "a562311e-3a74-43f3-b687-563c937e0f05",
        )
        .unwrap(),
        user_id: 1,
        provider_id: Some(2),
        policy_revision: Some(0),
        status: EvaluationStatus::Evaluated,
        candidates: 0,
        replacements: 0,
        mappings: 0,
        restorations: 0,
        failure_reason: None,
        rules: vec![],
    }
}

#[test]
fn safe_summary_round_trip_and_closed_fields() {
    let summary = SensitiveContentSummary::try_new(summary_input()).unwrap();
    let canonical = summary.canonical_payload().unwrap();
    let decoded = SensitiveContentSummary::decode(&canonical).unwrap();
    assert_eq!(summary, decoded);
    assert_eq!(canonical, decoded.canonical_payload().unwrap());
    for field in [
        "original",
        "target",
        "prefix",
        "description",
        "label",
        "hit",
    ] {
        let mut value = serde_json::to_value(&summary).unwrap();
        value[field] = json!("synthetic secret");
        assert!(SensitiveContentSummary::decode(&serde_json::to_string(&value).unwrap()).is_err());
    }
    let mut input = summary_input();
    input.status = EvaluationStatus::Blocked;
    input.failure_reason = Some(FailureReason::Blocked);
    assert!(SensitiveContentSummary::try_new(input).is_err());
    let mut input = summary_input();
    input.candidates = 1;
    input.rules = vec![RuleSummary {
        rule_id: RuleId::Preset(PresetId::PrivateKey),
        action: RuleAction::Block,
        candidates: 1,
        replacements: 0,
    }];
    input.status = EvaluationStatus::Blocked;
    input.failure_reason = Some(FailureReason::Blocked);
    assert!(SensitiveContentSummary::try_new(input).is_ok());
    assert!(serde_json::from_value::<RuleId>(json!({"kind":"EXACT", "id":"secret-text"})).is_err());
}

#[test]
fn sensitive_content_summary_exact_rule_and_payload_boundaries_are_closed() {
    use super::limits::{MAX_SUMMARY_BYTES, MAX_SUMMARY_RULES};
    let mut input = summary_input();
    input.rules = PresetId::ALL
        .into_iter()
        .map(|id| RuleSummary {
            rule_id: RuleId::Preset(id),
            action: RuleAction::Replace,
            candidates: 0,
            replacements: 0,
        })
        .chain((0..100).map(|_| RuleSummary {
            rule_id: RuleId::Exact(ExactRuleId::new()),
            action: RuleAction::Replace,
            candidates: 0,
            replacements: 0,
        }))
        .collect();
    assert_eq!(input.rules.len(), MAX_SUMMARY_RULES);
    let summary = SensitiveContentSummary::try_new(input.clone()).unwrap();
    let canonical = summary.canonical_payload().unwrap();
    assert!(canonical.len() < MAX_SUMMARY_BYTES);
    assert_eq!(
        SensitiveContentSummary::decode(&canonical).unwrap(),
        summary
    );
    input.rules.push(RuleSummary {
        rule_id: RuleId::Exact(ExactRuleId::new()),
        action: RuleAction::Replace,
        candidates: 0,
        replacements: 0,
    });
    assert!(matches!(
        SensitiveContentSummary::try_new(input),
        Err(SummaryError::TooLarge)
    ));
    // Closed 107-rule summaries cannot fill 64 KiB. At the byte ceiling valid
    // JSON padding is still rejected as noncanonical; +1 rejects before decode.
    let padded = format!(
        "{canonical}{}",
        " ".repeat(MAX_SUMMARY_BYTES - canonical.len())
    );
    assert_eq!(padded.len(), MAX_SUMMARY_BYTES);
    assert!(matches!(
        SensitiveContentSummary::decode(&padded),
        Err(SummaryError::NonCanonical)
    ));
    assert!(matches!(
        SensitiveContentSummary::decode(&(padded + " ")),
        Err(SummaryError::TooLarge)
    ));
}

#[test]
fn sensitive_hit_only_retention_requires_observed_rules_and_policy() {
    let no_hit = SensitiveContentSummary::try_new(summary_input()).unwrap();
    assert!(!no_hit.has_rule_hits());
    let mut input = summary_input();
    input.candidates = 1;
    input.rules = vec![RuleSummary {
        rule_id: RuleId::Preset(PresetId::PrivateKey),
        action: RuleAction::Replace,
        candidates: 1,
        replacements: 0,
    }];
    assert!(
        SensitiveContentSummary::try_new(input.clone())
            .unwrap()
            .has_rule_hits()
    );
    input.policy_revision = None;
    assert!(
        !SensitiveContentSummary::try_new(input.clone())
            .unwrap()
            .has_rule_hits()
    );
    input.policy_revision = Some(1);
    input.status = EvaluationStatus::Disabled;
    assert!(SensitiveContentSummary::try_new(input).is_err());
    let mut wrong = serde_json::to_value(no_hit).unwrap();
    wrong["unexpected_schema_field"] = json!(2);
    assert!(SensitiveContentSummary::decode(&serde_json::to_string(&wrong).unwrap()).is_err());
}

#[test]
fn stored_policy_has_three_roots_required_exact_ids_and_no_derived_targets() {
    let (policy, _) = policy_with(vec![exact(
        "synthetic secret input",
        Replacement::default(),
    )])
    .unwrap();
    let value = serde_json::to_value(policy.stored_body()).unwrap();
    let fields: std::collections::BTreeSet<_> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        fields,
        ["presets", "exact_rules", "excluded_provider_ids"]
            .into_iter()
            .collect()
    );
    let fields: std::collections::BTreeSet<_> = value["exact_rules"][0]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        fields,
        ["id", "enabled", "action", "original", "replacement"]
            .into_iter()
            .collect()
    );
    let api = serde_json::to_value(&policy).unwrap();
    assert_eq!(
        api["exact_rules"][0]["final_target"],
        policy.exact_rules()[0].final_target.expose()
    );
    for field in ["presets", "exact_rules", "excluded_provider_ids"] {
        let mut missing = value.clone();
        missing.as_object_mut().unwrap().remove(field);
        assert!(SensitivePolicy::decode(&serde_json::to_vec(&missing).unwrap()).is_err());
    }
    for mutation in [
        |v: &mut serde_json::Value| {
            v["exact_rules"][0].as_object_mut().unwrap().remove("id");
        },
        |v: &mut serde_json::Value| v["exact_rules"][0]["id"] = serde_json::Value::Null,
        |v: &mut serde_json::Value| v["exact_rules"][0]["final_target"] = json!("forged"),
        |v: &mut serde_json::Value| v["unexpected_format_field"] = serde_json::Value::Null,
        |v: &mut serde_json::Value| v["presets"][0] = json!(["private_key", false, "REPLACE", {}]),
    ] {
        let mut invalid = value.clone();
        mutation(&mut invalid);
        assert!(SensitivePolicy::decode(&serde_json::to_vec(&invalid).unwrap()).is_err());
    }
    let json = serde_json::to_string(&value).unwrap();
    let duplicate = json.replacen(
        "\"excluded_provider_ids\":[]",
        "\"excluded_provider_ids\":[],\"excluded_provider_ids\":[]",
        1,
    );
    assert_ne!(duplicate, json);
    assert!(SensitivePolicy::decode(duplicate.as_bytes()).is_err());
}

#[test]
fn sensitive_summary_has_eleven_explicit_fields_and_real_policy_revision() {
    let mut input = summary_input();
    input.policy_revision = Some(42);
    let summary = SensitiveContentSummary::try_new(input).unwrap();
    let value = serde_json::to_value(&summary).unwrap();
    let keys: std::collections::BTreeSet<_> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, "request_id user_id provider_id policy_revision status candidates replacements mappings restorations failure_reason rules".split_whitespace().collect());
    assert_eq!(value["policy_revision"], 42);
    assert!(value["failure_reason"].is_null());
    assert_eq!(value["rules"], json!([]));
    for field in ["unexpected_schema_field", "unexpected_catalog_field"] {
        let mut invalid = value.clone();
        invalid[field] = serde_json::Value::Null;
        let payload = crate::canonical::CanonicalJsonCodec::try_new(65536, 32)
            .unwrap()
            .encode(&invalid)
            .unwrap();
        assert!(
            SensitiveContentSummary::decode(std::str::from_utf8(payload.as_slice()).unwrap())
                .is_err()
        );
    }
    assert!(SensitiveContentSummary::decode("[]").is_err());
}
