//! Synthetic data only. Policy compilation is outside the per-request samples.
#[path = "support/measure.rs"]
mod measure;
use cyder_domain::sensitive_content::*;
use serde_json::json;
use std::hint::black_box;
#[global_allocator]
static ALLOCATOR: measure::TrackingAllocator = measure::TrackingAllocator;

fn compiled(count: usize, length: DigestLength) -> CompiledPolicy {
    let exact_rules = (0..count)
        .map(|i| ExactRuleDraft {
            id: None,
            enabled: true,
            action: RuleAction::Replace,
            original: SensitiveText::new(format!("synthetic-benchmark-original-{i:03}")),
            replacement: Replacement::Hash {
                config: HashConfig {
                    digest_length: length,
                    ..Default::default()
                },
            },
        })
        .collect();
    CompiledPolicy::compile(
        SensitivePolicy::from_draft(PolicyDraft {
            exact_rules,
            ..Default::default()
        })
        .unwrap()
        .0,
    )
    .unwrap()
}
fn main() {
    let limit = TextLimits {
        max_input_bytes: 100 * 1024 * 1024,
        max_output_bytes: 100 * 1024 * 1024,
    };
    let mut results = Vec::new();
    for count in [0, 10, 100] {
        let policy = compiled(count, DigestLength::Sixteen);
        for size in [1024, 1024 * 1024, 16 * 1024 * 1024, 100 * 1024 * 1024] {
            let input = "x".repeat(size);
            results.push(measure::measure(
                &format!("scan-no-hit-{count}"),
                size,
                || {
                    let result = policy
                        .protect(&[black_box(input.as_str())], limit, || false)
                        .unwrap();
                    assert_eq!(result.stats.candidates, 0);
                    assert!(result.texts.iter().all(Option::is_none));
                    black_box(result);
                },
            ));
        }
    }
    for length in [
        DigestLength::Eight,
        DigestLength::Sixteen,
        DigestLength::SixtyFour,
    ] {
        let policy = compiled(100, length);
        let original = "synthetic-benchmark-original-000";
        let input = (original.to_owned() + " ").repeat(1024);
        results.push(measure::measure(
            &format!("repeat-hash-{}", length.bytes()),
            input.len(),
            || {
                let protected = policy.protect(&[&input], limit, || false).unwrap();
                assert_eq!(protected.stats.replacements, 1024);
                assert_eq!(protected.restore_map.len(), 1);
                let restored = protected
                    .restore_map
                    .restore(
                        protected.texts[0].as_ref().unwrap().expose(),
                        limit.max_output_bytes,
                        || false,
                    )
                    .unwrap();
                assert_eq!(restored.text.as_ref().unwrap().expose(), input);
                assert_eq!(restored.restorations, 1024);
                black_box(restored);
            },
        ));
    }
    let dense = CompiledPolicy::compile(
        SensitivePolicy::from_draft(PolicyDraft {
            exact_rules: vec![ExactRuleDraft {
                id: None,
                enabled: true,
                action: RuleAction::Replace,
                original: ":".into(),
                replacement: Replacement::Custom { text: "!".into() },
            }],
            ..Default::default()
        })
        .unwrap()
        .0,
    )
    .unwrap();
    for count in [65_536, 65_537] {
        let input = ":".repeat(count);
        results.push(measure::measure(
            &format!("candidate-boundary-{count}"),
            count,
            || {
                let result = dense.protect(&[&input], limit, || false);
                if count == 65_536 {
                    assert_eq!(result.unwrap().stats.replacements, count as u64);
                } else {
                    assert!(matches!(
                        result.unwrap_err().error,
                        ProcessingError::LimitExceeded(BudgetKind::Candidates)
                    ));
                }
            },
        ));
    }
    println!("{}",serde_json::to_string_pretty(&json!({"environment":measure::environment(),"text_limit_bytes":limit.max_input_bytes,
        "scope":"domain text scan/restore; 100 MiB is text, not an HTTP JSON body; policy compilation excluded", "results":results})).unwrap());
}
