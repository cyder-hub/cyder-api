use super::limits::*;
use super::*;

fn exact(original: &str, target: Option<&str>, action: RuleAction) -> ExactRuleDraft {
    ExactRuleDraft {
        id: None,
        enabled: true,
        action,
        original: original.into(),
        replacement: target.map_or_else(Replacement::default, |text| Replacement::Custom {
            text: text.into(),
        }),
    }
}
fn compile(rules: Vec<ExactRuleDraft>) -> CompiledPolicy {
    CompiledPolicy::compile(
        SensitivePolicy::from_draft(PolicyDraft {
            exact_rules: rules,
            ..PolicyDraft::default()
        })
        .unwrap()
        .0,
    )
    .unwrap()
}
fn limits() -> TextLimits {
    TextLimits {
        max_input_bytes: 16 * 1024 * 1024,
        max_output_bytes: 16 * 1024 * 1024,
    }
}
fn protect(compiled: &CompiledPolicy, texts: &[&str]) -> ProtectionResult {
    compiled.protect(texts, limits(), || false).unwrap()
}
fn restored(map: &RestoreMap, text: &str) -> String {
    map.restore(text, limits().max_output_bytes, || false)
        .unwrap()
        .text
        .map_or_else(|| text.to_owned(), |t| t.expose().to_owned())
}

#[test]
fn sensitive_content_dense_restoration_capacity_obeys_exact_output_reservation() {
    let compiled = compile(vec![exact(
        "original-secret",
        Some("DENSE_MARKER"),
        RuleAction::Replace,
    )]);
    let mapping = protect(&compiled, &["original-secret"]).restore_map;
    let input = "DENSE_MARKER".repeat(MAX_CANDIDATES);
    let expected = "original-secret".repeat(MAX_CANDIDATES);
    let restored = mapping.restore(&input, expected.len(), || false).unwrap();
    assert_eq!(restored.restorations, MAX_CANDIDATES as u64);
    let output = restored.text.unwrap();
    assert_eq!(output.expose(), expected);
    assert!(
        output.capacity() <= expected.len(),
        "growth must stay inside the reservation"
    );
    assert_eq!(
        mapping
            .restore(&input, expected.len() - 1, || false)
            .unwrap_err(),
        ProcessingError::LimitExceeded(BudgetKind::OutputBytes)
    );
}

#[test]
fn sensitive_content_prefix_projection_matches_whole_restore_for_overlapping_markers() {
    let compiled = compile(vec![
        exact("first-secret", Some("PUBLIC_A"), RuleAction::Replace),
        exact("second-secret", Some("PUBLIC_A_LONG"), RuleAction::Replace),
        exact("left-secret", Some("abcdefgh"), RuleAction::Replace),
        exact("overlap-secret", Some("fghijklmnop"), RuleAction::Replace),
        exact(
            "unicode-secret",
            Some("😀_PUBLIC_MARKER"),
            RuleAction::Replace,
        ),
    ]);
    let result = protect(
        &compiled,
        &["first-secret second-secret left-secret overlap-secret unicode-secret"],
    );
    let map = &result.restore_map;
    for source in [
        "PUBLIC_A_LONG PUBLIC_A",
        "abcdefgh",
        "fghijklmnop",
        "😀_PUBLIC_MARKER",
        "unknown PUBLIC_A_L",
    ] {
        for split in (0..=source.len()).filter(|s| source.is_char_boundary(*s)) {
            let first = map
                .restore_prefix(&source[..split], false, 4096, || false)
                .unwrap();
            assert!(split - first.consumed_bytes <= map.max_target_bytes() - 1);
            let first_text = first
                .text
                .as_ref()
                .map_or(&source[..first.consumed_bytes], SensitiveText::expose);
            let remainder = format!(
                "{}{}",
                &source[first.consumed_bytes..split],
                &source[split..]
            );
            let second = map.restore(&remainder, 4096, || false).unwrap();
            let second_text = second
                .text
                .as_ref()
                .map_or(remainder.as_str(), SensitiveText::expose);
            assert_eq!(format!("{first_text}{second_text}"), restored(map, source));
        }
    }
}
#[test]
fn sensitive_content_prefix_visit_is_nonrecursive_cancellable_and_budgeted() {
    let compiled = compile(vec![
        exact("PUBLIC_MARKER", Some("SECOND_MARKER"), RuleAction::Replace),
        exact("other-secret", Some("PUBLIC_MARKER"), RuleAction::Replace),
    ]);
    let result = protect(&compiled, &["PUBLIC_MARKER other-secret"]);
    let map = &result.restore_map;
    assert_eq!(restored(map, "SECOND_MARKER"), "PUBLIC_MARKER");
    assert_eq!(
        map.restore_prefix("SECOND_MARKER", false, 1, || false)
            .unwrap_err(),
        ProcessingError::LimitExceeded(BudgetKind::OutputBytes)
    );
    assert_eq!(
        map.restore_prefix("SECOND_MARKER", false, 100, || true)
            .unwrap_err(),
        ProcessingError::Cancelled
    );
    let mut count = 0;
    let result = map
        .visit_prefix(
            "SECOND_MARKER",
            true,
            || false,
            |range, original| {
                assert_eq!(range, 0..13);
                assert_eq!(original, Some("PUBLIC_MARKER"));
                count += 1;
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(count, 1);
    assert_eq!(result.restorations, 1);
    assert_eq!(result.consumed_bytes, 13);
}
fn preset_policy(id: PresetId) -> CompiledPolicy {
    let mut draft = PolicyDraft::default();
    draft.presets[id as usize].enabled = true;
    CompiledPolicy::compile(SensitivePolicy::from_draft(draft).unwrap().0).unwrap()
}

#[test]
fn disabled_and_no_match_paths_preserve_all_fields_without_mapping_automata() {
    let mut rule = exact("original-secret", None, RuleAction::Replace);
    rule.enabled = false;
    let compiled = compile(vec![rule]);
    assert!(!compiled.has_exact_matcher());
    let output = protect(&compiled, &["original-secret", "unrelated"]);
    assert!(output.texts.iter().all(Option::is_none));
    assert!(output.restore_map.is_empty());
    assert_eq!(output.stats, ProtectionStats::default());
    let enabled = compile(vec![exact("original-secret", None, RuleAction::Replace)]);
    let output = protect(&enabled, &["unrelated"]);
    assert_eq!(output.texts.len(), 1);
    assert!(output.texts[0].is_none());
    assert!(output.restore_map.is_empty());
}

#[test]
fn compilation_reservation_covers_maximum_and_suffix_dense_sparse_automata() {
    let maximal = (0..100)
        .map(|i| {
            exact(
                &format!("{i:03}{}", "x".repeat(253)),
                None,
                RuleAction::Replace,
            )
        })
        .collect::<Vec<_>>();
    let suffix_dense = (0..100)
        .map(|i| exact(&"a".repeat(8 + i), None, RuleAction::Replace))
        .collect::<Vec<_>>();
    for rules in [maximal, suffix_dense] {
        let policy = SensitivePolicy::from_draft(PolicyDraft {
            exact_rules: rules,
            ..PolicyDraft::default()
        })
        .unwrap()
        .0;
        let reservation = CompiledPolicy::compilation_reservation_bytes(&policy).unwrap();
        let compiled = CompiledPolicy::compile(policy).unwrap();
        assert!(compiled.has_exact_matcher());
        assert!(compiled.memory_usage() <= reservation);
        assert!(reservation < MAX_SNAPSHOT_BYTES);
    }
}

#[test]
fn literal_matching_is_case_sensitive_does_not_normalize_and_is_unit_scoped() {
    let compiled = compile(vec![
        exact("SecretABC", Some("case-target"), RuleAction::Replace),
        exact("é", Some("accent-target"), RuleAction::Replace),
    ]);
    let result = protect(
        &compiled,
        &["xSecretABCy secretabc e\u{301}", "é", "Secret", "ABC"],
    );
    assert_eq!(
        result.texts[0].as_ref().unwrap().expose(),
        "xcase-targety secretabc e\u{301}"
    );
    assert_eq!(result.texts[1].as_ref().unwrap().expose(), "accent-target");
    assert!(result.texts[2].is_none() && result.texts[3].is_none());
    assert_eq!(result.stats.candidates, 2);
}

#[test]
fn block_in_a_later_unit_precedes_earlier_replacement_conflict() {
    let compiled = compile(vec![
        exact("abcdefgh", None, RuleAction::Replace),
        exact("efghijkl", None, RuleAction::Replace),
        exact("deny-secret", None, RuleAction::Block),
    ]);
    let failure = compiled
        .protect(&["abcdefghijkl", "deny-secret"], limits(), || false)
        .unwrap_err();
    assert_eq!(failure.error, ProcessingError::Blocked);
    assert_eq!(failure.stats.candidates, 3);
    assert_eq!(failure.stats.replacements, 0);
    assert_eq!(failure.stats.mappings, 0);
}

#[test]
fn larger_ranges_win_and_exact_rules_win_equal_preset_ranges() {
    let compiled = compile(vec![
        exact("abcdefgh", Some("inner-target"), RuleAction::Replace),
        exact("xxabcdefghyy", Some("outer-target"), RuleAction::Replace),
    ]);
    let result = protect(&compiled, &["xxabcdefghyy"]);
    assert_eq!(result.texts[0].as_ref().unwrap().expose(), "outer-target");
    assert_eq!(result.stats.candidates, 2);
    assert_eq!(result.stats.replacements, 1);
    assert_eq!(result.restore_map.len(), 1);
    assert_eq!(
        restored(&result.restore_map, "inner-target outer-target"),
        "inner-target xxabcdefghyy"
    );

    let token = format!("glpat-{}", "a".repeat(20));
    let mut draft = PolicyDraft::default();
    draft.presets[PresetId::GitlabToken as usize].enabled = true;
    draft
        .exact_rules
        .push(exact(&token, Some("exact-target"), RuleAction::Replace));
    let compiled = CompiledPolicy::compile(SensitivePolicy::from_draft(draft).unwrap().0).unwrap();
    let result = protect(&compiled, &[&token]);
    assert_eq!(result.texts[0].as_ref().unwrap().expose(), "exact-target");
    assert_eq!(result.stats.candidates, 2);
    assert_eq!(result.stats.replacements, 1);
}

#[test]
fn crossing_ranges_and_same_rule_self_overlap_refuse_the_request() {
    let compiled = compile(vec![
        exact("abcdefgh", None, RuleAction::Replace),
        exact("efghijkl", None, RuleAction::Replace),
    ]);
    assert_eq!(
        compiled
            .protect(&["abcdefghijkl"], limits(), || false)
            .unwrap_err()
            .error,
        ProcessingError::RuleConflict
    );
    let compiled = compile(vec![exact("abababab", None, RuleAction::Replace)]);
    let failure = compiled
        .protect(&["ababababab"], limits(), || false)
        .unwrap_err();
    assert_eq!(failure.error, ProcessingError::RuleConflict);
    assert_eq!(failure.stats.candidates, 2);
    let compiled = preset_policy(PresetId::GitlabToken);
    let text = format!("glpat-glpat-{}", "a".repeat(20));
    let failure = compiled.protect(&[&text], limits(), || false).unwrap_err();
    assert_eq!(failure.error, ProcessingError::RuleConflict);
    assert_eq!(failure.stats.candidates, 2);
}

#[test]
fn containment_resolution_precedes_conflicts_among_suppressed_inner_ranges() {
    let compiled = compile(vec![
        exact("abcdefghijkl", Some("outer-target"), RuleAction::Replace),
        exact("abcdefgh", None, RuleAction::Replace),
        exact("efghijkl", None, RuleAction::Replace),
    ]);
    let result = protect(&compiled, &["abcdefghijkl"]);
    assert_eq!(result.texts[0].as_ref().unwrap().expose(), "outer-target");
    assert_eq!(result.stats.candidates, 3);
    assert_eq!(result.stats.replacements, 1);
}

#[test]
fn preset_equal_range_ties_follow_fixed_catalog_priority() {
    use super::replacement::{Candidate, resolve};
    let selected = resolve(vec![
        Candidate {
            start: 0,
            end: 8,
            rule: 4,
            priority: 5,
        },
        Candidate {
            start: 0,
            end: 8,
            rule: 2,
            priority: 3,
        },
    ])
    .unwrap();
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].rule, 2);
}

#[test]
fn replacement_is_stable_deduplicated_and_never_rescans_generated_text() {
    let compiled = compile(vec![
        exact("secret-original", None, RuleAction::Replace),
        exact(
            "other-original",
            Some("prefix-other-original"),
            RuleAction::Replace,
        ),
    ]);
    let first = protect(
        &compiled,
        &["secret-original secret-original", "other-original"],
    );
    let second = protect(
        &compiled,
        &["secret-original secret-original", "other-original"],
    );
    assert_eq!(first.texts, second.texts);
    assert_eq!(first.restore_map.len(), 2);
    assert_eq!(first.stats.replacements, 3);
    assert_eq!(
        first.texts[1].as_ref().unwrap().expose(),
        "prefix-other-original"
    );
    assert_eq!(
        restored(
            &first.restore_map,
            first.texts[0].as_ref().unwrap().expose()
        ),
        "secret-original secret-original"
    );
}

#[test]
fn exact_and_regex_hash_share_the_same_digest_function_and_preserve_delimiters() {
    let token = format!("glpat-{}", "a".repeat(20));
    let mut draft = PolicyDraft::default();
    let config = HashConfig {
        prefix: "common-prefix-".into(),
        suffix: "-suffix".into(),
        digest_length: DigestLength::ThirtyTwo,
    };
    draft.presets[PresetId::GitlabToken as usize].enabled = true;
    draft.presets[PresetId::GitlabToken as usize].hash = config.clone();
    let regex = CompiledPolicy::compile(SensitivePolicy::from_draft(draft).unwrap().0).unwrap();
    let exact = compile(vec![ExactRuleDraft {
        replacement: Replacement::Hash { config },
        ..exact(&token, None, RuleAction::Replace)
    }]);
    let input = format!("{token}; {token} \n");
    let regex_result = protect(&regex, &[&input]);
    let exact_result = protect(&exact, &[&input]);
    assert_eq!(regex_result.texts, exact_result.texts);
    assert_eq!(
        restored(
            &regex_result.restore_map,
            regex_result.texts[0].as_ref().unwrap().expose()
        ),
        input
    );
}

#[test]
fn custom_collisions_fail_before_any_output_is_published() {
    let compiled = compile(vec![
        exact("first-secret", Some("shared-target"), RuleAction::Replace),
        exact("second-secret", Some("shared-target"), RuleAction::Replace),
    ]);
    let failure = compiled
        .protect(&["first-secret", "second-secret"], limits(), || false)
        .unwrap_err();
    assert_eq!(failure.error, ProcessingError::ReplacementCollision);
    assert_eq!(failure.stats.replacements, 0);
    assert_eq!(failure.stats.mappings, 0);
}

#[test]
fn restore_uses_only_actual_request_mappings_and_keeps_unknown_or_shortened_targets() {
    let compiled = compile(vec![
        exact("first-secret", Some("first-target"), RuleAction::Replace),
        exact("second-secret", Some("second-target"), RuleAction::Replace),
    ]);
    let first = protect(&compiled, &["first-secret"]);
    let second = protect(&compiled, &["second-secret"]);
    assert_eq!(
        restored(
            &first.restore_map,
            "first-target second-target first-targe FIRST-TARGET"
        ),
        "first-secret second-target first-targe FIRST-TARGET"
    );
    assert_eq!(
        restored(&second.restore_map, "first-target second-target"),
        "first-target second-secret"
    );
    assert_eq!(
        restored(&RestoreMap::default(), "first-target"),
        "first-target"
    );
}

#[test]
fn custom_target_ambiguity_is_accepted_and_every_occurrence_is_restored() {
    let compiled = compile(vec![exact(
        "first-secret",
        Some("public-target"),
        RuleAction::Replace,
    )]);
    let result = protect(&compiled, &["first-secret public-target"]);
    assert_eq!(
        result.texts[0].as_ref().unwrap().expose(),
        "public-target public-target"
    );
    assert_eq!(
        restored(
            &result.restore_map,
            "public-target public-target public-target"
        ),
        "first-secret first-secret first-secret"
    );
    assert_eq!(
        result
            .restore_map
            .restore("public-target public-target public-target", 1024, || false)
            .unwrap()
            .restorations,
        3
    );
}

#[test]
fn restoration_is_leftmost_longest_and_does_not_recursively_restore_generated_originals() {
    let compiled = compile(vec![
        exact("first-secret", Some(":"), RuleAction::Replace),
        exact("second-secret", Some("::"), RuleAction::Replace),
    ]);
    let result = protect(&compiled, &["first-secret second-secret"]);
    assert_eq!(
        restored(&result.restore_map, ":: :"),
        "second-secret first-secret"
    );
    let compiled = compile(vec![
        exact(
            "first-secret",
            Some("!very-long-marker!"),
            RuleAction::Replace,
        ),
        exact("second-secret", Some("long-"), RuleAction::Replace),
    ]);
    let result = protect(&compiled, &["first-secret second-secret"]);
    assert_eq!(
        restored(&result.restore_map, "!very-long-marker!"),
        "first-secret"
    );
    let compiled = compile(vec![
        exact(
            "upstream-original",
            Some("next-target"),
            RuleAction::Replace,
        ),
        exact("next-target", Some("final-target"), RuleAction::Replace),
    ]);
    let result = protect(&compiled, &["upstream-original next-target"]);
    assert_eq!(
        restored(&result.restore_map, "final-target next-target"),
        "next-target upstream-original"
    );
}

#[test]
fn all_valid_utf8_boundaries_in_full_texts_are_preserved() {
    let compiled = compile(vec![exact(
        "原文🙂",
        Some("目标🙂文本"),
        RuleAction::Replace,
    )]);
    let result = protect(&compiled, &["起原文🙂末"]);
    assert_eq!(result.texts[0].as_ref().unwrap().expose(), "起目标🙂文本末");
    assert_eq!(
        restored(&result.restore_map, "起目标🙂文本末目标🙂文本"),
        "起原文🙂末原文🙂"
    );
}

#[test]
fn candidate_budget_counts_all_overlaps_and_repetitions_before_growth() {
    let compiled = compile(vec![exact(":", Some("~"), RuleAction::Replace)]);
    let at_limit = ":".repeat(MAX_CANDIDATES);
    let result = protect(&compiled, &[&at_limit]);
    assert_eq!(result.stats.candidates, MAX_CANDIDATES as u64);
    assert_eq!(result.stats.replacements, MAX_CANDIDATES as u64);
    assert_eq!(result.restore_map.len(), 1);
    let over = at_limit + ":";
    let failure = compiled.protect(&[&over], limits(), || false).unwrap_err();
    assert_eq!(
        failure.error,
        ProcessingError::LimitExceeded(BudgetKind::Candidates)
    );
    assert_eq!(failure.stats.candidates, MAX_CANDIDATES as u64);
    assert_eq!(failure.stats.replacements, 0);
    let first = ":".repeat(MAX_CANDIDATES - 1);
    assert!(compiled.protect(&[&first, ":"], limits(), || false).is_ok());
    assert_eq!(
        compiled
            .protect(&[&first, "::"], limits(), || false)
            .unwrap_err()
            .error,
        ProcessingError::LimitExceeded(BudgetKind::Candidates)
    );
}

#[test]
fn mapping_count_budget_accepts_4096_and_refuses_4097_distinct_targets() {
    let compiled = preset_policy(PresetId::GitlabToken);
    let tokens = (0..MAX_MAPPINGS)
        .map(|i| format!("glpat-{i:020}"))
        .collect::<Vec<_>>();
    let text = tokens.join(" ");
    let result = protect(&compiled, &[&text]);
    assert_eq!(result.restore_map.len(), MAX_MAPPINGS);
    let over = format!("{text} glpat-{:020}", MAX_MAPPINGS);
    let failure = compiled.protect(&[&over], limits(), || false).unwrap_err();
    assert_eq!(
        failure.error,
        ProcessingError::LimitExceeded(BudgetKind::Mappings)
    );
    assert_eq!(failure.stats.replacements, 0);
}

#[test]
fn mapping_byte_budget_accepts_8mib_and_refuses_one_more_byte_of_long_private_key() {
    let compiled = preset_policy(PresetId::PrivateKey);
    let prefix = "-----BEGIN PRIVATE KEY-----\n";
    let suffix = "\n-----END PRIVATE KEY-----";
    let marker_bytes = HashConfig::default()
        .target("test", Some(PresetId::PrivateKey))
        .unwrap()
        .expose()
        .len();
    let body = "A".repeat(MAX_MAPPING_BYTES - marker_bytes - prefix.len() - suffix.len());
    let text = format!("{prefix}{body}{suffix}");
    let result = protect(&compiled, &[&text]);
    assert_eq!(result.restore_map.mapping_bytes(), MAX_MAPPING_BYTES);
    assert!(result.restore_map.memory_usage() >= MAX_MAPPING_BYTES);
    let over = format!("{prefix}{body}A{suffix}");
    let failure = compiled.protect(&[&over], limits(), || false).unwrap_err();
    assert_eq!(
        failure.error,
        ProcessingError::LimitExceeded(BudgetKind::MappingBytes)
    );
}

#[test]
fn request_and_response_output_limits_check_final_sizes_before_growth() {
    let compiled = compile(vec![exact(":", Some("larger-target"), RuleAction::Replace)]);
    let limited = TextLimits {
        max_input_bytes: 1,
        max_output_bytes: 13,
    };
    let result = compiled.protect(&[":"], limited, || false).unwrap();
    assert_eq!(result.texts[0].as_ref().unwrap().expose().len(), 13);
    assert_eq!(
        compiled
            .protect(
                &[":"],
                TextLimits {
                    max_output_bytes: 12,
                    ..limited
                },
                || false
            )
            .unwrap_err()
            .error,
        ProcessingError::LimitExceeded(BudgetKind::OutputBytes)
    );
    assert_eq!(
        compiled
            .protect(&["::"], limited, || false)
            .unwrap_err()
            .error,
        ProcessingError::LimitExceeded(BudgetKind::InputBytes)
    );
    assert_eq!(
        result
            .restore_map
            .restore("larger-target", 1, || false)
            .unwrap()
            .text
            .unwrap()
            .expose(),
        ":"
    );
    let compiled = compile(vec![exact(
        "a".repeat(256).as_str(),
        Some(":"),
        RuleAction::Replace,
    )]);
    let result = protect(&compiled, &["a".repeat(256).as_str()]);
    assert_eq!(
        result
            .restore_map
            .restore(":", 256, || false)
            .unwrap()
            .text
            .unwrap()
            .expose()
            .len(),
        256
    );
    assert_eq!(
        result.restore_map.restore(":", 255, || false).unwrap_err(),
        ProcessingError::LimitExceeded(BudgetKind::OutputBytes)
    );
    assert_eq!(
        result
            .restore_map
            .restore("unknown", 6, || false)
            .unwrap_err(),
        ProcessingError::LimitExceeded(BudgetKind::OutputBytes)
    );
}

#[test]
fn cancellation_discards_partial_work_and_debug_never_reveals_mappings() {
    let compiled = compile(vec![exact(
        "first-secret",
        Some("first-target"),
        RuleAction::Replace,
    )]);
    let count = std::cell::Cell::new(0);
    let failure = compiled
        .protect(&["first-secret first-secret"], limits(), || {
            count.set(count.get() + 1);
            count.get() >= 4
        })
        .unwrap_err();
    assert_eq!(failure.error, ProcessingError::Cancelled);
    assert_eq!(failure.stats.replacements, 0);
    let result = protect(&compiled, &["first-secret"]);
    assert_eq!(
        result
            .restore_map
            .restore("first-target", 1024, || true)
            .unwrap_err(),
        ProcessingError::Cancelled
    );
    let debug = format!("{compiled:?} {result:?}");
    assert!(!debug.contains("first-secret"));
    assert!(!debug.contains("first-target"));
    assert!(compiled.memory_usage() > compiled.policy().memory_usage());
}
