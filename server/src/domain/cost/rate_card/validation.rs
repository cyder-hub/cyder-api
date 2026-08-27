use std::{collections::BTreeMap, fmt};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{domain::usage::UsageMeter, schema::enum_def::ModelKind};

use super::{PriceBandCandidate, RateCardConfigCandidate, ValidatedCardMetadata};

pub const MAX_NAME_CHARS: usize = 120;
pub const MAX_DESCRIPTION_CHARS: usize = 1_000;
pub const MAX_TIERS: usize = 32;
pub const MAX_TOU_WINDOWS: usize = 64;
pub const MULTIPLIER_SCALE: i64 = 1_000_000;
pub const MAX_TOU_MULTIPLIER_PPM: i64 = 10_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RateCardValidationIssueKind {
    BlankName,
    NameTooLong,
    ControlCharacter,
    DescriptionTooLong,
    NegativeRevision,
    InvalidVersionNumber,
    InvalidIdentifier,
    NegativeTimestamp,
    MissingBase,
    MissingPriceItem,
    TooManyTiers,
    TooManyPriceItems,
    TooManyTouWindows,
    InvalidBaseThreshold,
    InvalidTierThreshold,
    TierThresholdNotIncreasing,
    DuplicateMeter,
    MeterNotApplicable,
    NegativeAmount,
    InvalidPricingQuantity,
    MissingChargeTrigger,
    UnexpectedChargeTrigger,
    TierMeterSetMismatch,
    TierChargeTriggerMismatch,
    InvalidWeekday,
    InvalidTouRange,
    InvalidTouMultiplier,
    TouWindowOverlap,
}

impl RateCardValidationIssueKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BlankName => "blank_name",
            Self::NameTooLong => "name_too_long",
            Self::ControlCharacter => "control_character",
            Self::DescriptionTooLong => "description_too_long",
            Self::NegativeRevision => "negative_revision",
            Self::InvalidVersionNumber => "invalid_version_number",
            Self::InvalidIdentifier => "invalid_identifier",
            Self::NegativeTimestamp => "negative_timestamp",
            Self::MissingBase => "missing_base",
            Self::MissingPriceItem => "missing_price_item",
            Self::TooManyTiers => "too_many_tiers",
            Self::TooManyPriceItems => "too_many_price_items",
            Self::TooManyTouWindows => "too_many_tou_windows",
            Self::InvalidBaseThreshold => "invalid_base_threshold",
            Self::InvalidTierThreshold => "invalid_tier_threshold",
            Self::TierThresholdNotIncreasing => "tier_threshold_not_increasing",
            Self::DuplicateMeter => "duplicate_meter",
            Self::MeterNotApplicable => "meter_not_applicable",
            Self::NegativeAmount => "negative_amount",
            Self::InvalidPricingQuantity => "invalid_pricing_quantity",
            Self::MissingChargeTrigger => "missing_charge_trigger",
            Self::UnexpectedChargeTrigger => "unexpected_charge_trigger",
            Self::TierMeterSetMismatch => "tier_meter_set_mismatch",
            Self::TierChargeTriggerMismatch => "tier_charge_trigger_mismatch",
            Self::InvalidWeekday => "invalid_weekday",
            Self::InvalidTouRange => "invalid_tou_range",
            Self::InvalidTouMultiplier => "invalid_tou_multiplier",
            Self::TouWindowOverlap => "tou_window_overlap",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RateCardValidationIssue {
    pub kind: RateCardValidationIssueKind,
    pub path: String,
}

impl RateCardValidationIssue {
    pub fn new(kind: RateCardValidationIssueKind, path: impl Into<String>) -> Self {
        Self {
            kind,
            path: path.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("invalid Rate Card configuration: {summary}")]
pub struct RateCardValidationIssues {
    issues: Vec<RateCardValidationIssue>,
    summary: String,
}

impl RateCardValidationIssues {
    fn from_vec(issues: Vec<RateCardValidationIssue>) -> Self {
        debug_assert!(!issues.is_empty());
        let summary = issues
            .iter()
            .map(|issue| format!("{} at {}", issue.kind.as_str(), issue.path))
            .collect::<Vec<_>>()
            .join(", ");
        Self { issues, summary }
    }

    pub fn issues(&self) -> &[RateCardValidationIssue] {
        &self.issues
    }

    pub fn contains(&self, kind: RateCardValidationIssueKind, path: &str) -> bool {
        self.issues
            .iter()
            .any(|issue| issue.kind == kind && issue.path == path)
    }
}

impl From<RateCardValidationIssue> for RateCardValidationIssues {
    fn from(issue: RateCardValidationIssue) -> Self {
        Self::from_vec(vec![issue])
    }
}

impl fmt::Display for RateCardValidationIssueKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

pub fn validate_card_metadata(
    name: impl Into<String>,
    description: Option<String>,
) -> Result<ValidatedCardMetadata, RateCardValidationIssues> {
    let name = name.into();
    let name_key = name.trim().to_lowercase();
    let mut issues = Vec::new();

    if name_key.is_empty() {
        push(&mut issues, RateCardValidationIssueKind::BlankName, "name");
    }
    if name.chars().count() > MAX_NAME_CHARS {
        push(
            &mut issues,
            RateCardValidationIssueKind::NameTooLong,
            "name",
        );
    }
    if name.chars().any(char::is_control) {
        push(
            &mut issues,
            RateCardValidationIssueKind::ControlCharacter,
            "name",
        );
    }

    let description = description.and_then(|value| {
        if value.trim().is_empty() {
            None
        } else {
            Some(value)
        }
    });
    if let Some(description) = &description {
        if description.chars().count() > MAX_DESCRIPTION_CHARS {
            push(
                &mut issues,
                RateCardValidationIssueKind::DescriptionTooLong,
                "description",
            );
        }
        if description.chars().any(char::is_control) {
            push(
                &mut issues,
                RateCardValidationIssueKind::ControlCharacter,
                "description",
            );
        }
    }

    finish(issues)?;
    Ok(ValidatedCardMetadata::new(name, name_key, description))
}

pub const fn applicable_meters(model_kind: ModelKind) -> &'static [UsageMeter] {
    match model_kind {
        ModelKind::Chat => &UsageMeter::ALL,
        ModelKind::Embedding | ModelKind::Rerank => &[
            UsageMeter::TokenUncachedInput,
            UsageMeter::RequestCount,
            UsageMeter::ImageInputCount,
        ],
    }
}

pub const fn applicable_input_token_meters(model_kind: ModelKind) -> &'static [UsageMeter] {
    match model_kind {
        ModelKind::Chat => &UsageMeter::INPUT_TOKEN_METERS,
        ModelKind::Embedding | ModelKind::Rerank => &[UsageMeter::TokenUncachedInput],
    }
}

pub fn is_meter_applicable(model_kind: ModelKind, meter: UsageMeter) -> bool {
    applicable_meters(model_kind).contains(&meter)
}

pub fn validate_draft_config(
    model_kind: ModelKind,
    candidate: &RateCardConfigCandidate,
) -> Result<(), RateCardValidationIssues> {
    validate_config(model_kind, candidate, false)
}

pub fn validate_published_config(
    model_kind: ModelKind,
    candidate: &RateCardConfigCandidate,
) -> Result<(), RateCardValidationIssues> {
    validate_config(model_kind, candidate, true)
}

fn validate_config(
    model_kind: ModelKind,
    candidate: &RateCardConfigCandidate,
    require_publishable: bool,
) -> Result<(), RateCardValidationIssues> {
    let mut issues = Vec::new();
    if candidate.effective_from.is_some_and(|value| value < 0) {
        push(
            &mut issues,
            RateCardValidationIssueKind::NegativeTimestamp,
            "effective_from",
        );
    }
    if candidate.tiers.len() > MAX_TIERS {
        push(
            &mut issues,
            RateCardValidationIssueKind::TooManyTiers,
            "tiers",
        );
    }
    if candidate.tou_windows.len() > MAX_TOU_WINDOWS {
        push(
            &mut issues,
            RateCardValidationIssueKind::TooManyTouWindows,
            "tou_windows",
        );
    }

    match &candidate.base {
        Some(base) => validate_band(model_kind, base, "base", true, &mut issues),
        None if require_publishable || !candidate.tiers.is_empty() => push(
            &mut issues,
            RateCardValidationIssueKind::MissingBase,
            "base",
        ),
        None => {}
    }

    let mut last_threshold = 0;
    for (index, tier) in candidate.tiers.iter().enumerate() {
        let path = format!("tiers[{index}]");
        validate_band(model_kind, tier, &path, false, &mut issues);
        if tier.min_total_input_tokens <= 0 {
            push(
                &mut issues,
                RateCardValidationIssueKind::InvalidTierThreshold,
                format!("{path}.min_total_input_tokens"),
            );
        } else if tier.min_total_input_tokens <= last_threshold {
            push(
                &mut issues,
                RateCardValidationIssueKind::TierThresholdNotIncreasing,
                format!("{path}.min_total_input_tokens"),
            );
        }
        last_threshold = tier.min_total_input_tokens;
    }

    if let Some(base) = &candidate.base {
        for (index, tier) in candidate.tiers.iter().enumerate() {
            validate_tier_parity(base, tier, index, &mut issues);
        }
        if require_publishable && base.items.is_empty() {
            push(
                &mut issues,
                RateCardValidationIssueKind::MissingPriceItem,
                "base.items",
            );
        }
    }

    validate_tou_windows(candidate, &mut issues);
    finish(issues)
}

fn validate_band(
    model_kind: ModelKind,
    band: &PriceBandCandidate,
    path: &str,
    base: bool,
    issues: &mut Vec<RateCardValidationIssue>,
) {
    if base && band.min_total_input_tokens != 0 {
        push(
            issues,
            RateCardValidationIssueKind::InvalidBaseThreshold,
            format!("{path}.min_total_input_tokens"),
        );
    }
    if band.items.len() > UsageMeter::ALL.len() {
        push(
            issues,
            RateCardValidationIssueKind::TooManyPriceItems,
            format!("{path}.items"),
        );
    }

    let mut seen = [false; UsageMeter::ALL.len()];
    for (index, item) in band.items.iter().enumerate() {
        let item_path = format!("{path}.items[{index}]");
        if seen[item.meter.index()] {
            push(
                issues,
                RateCardValidationIssueKind::DuplicateMeter,
                format!("{item_path}.meter"),
            );
        }
        seen[item.meter.index()] = true;
        if !is_meter_applicable(model_kind, item.meter) {
            push(
                issues,
                RateCardValidationIssueKind::MeterNotApplicable,
                format!("{item_path}.meter"),
            );
        }
        if item.amount_picos < 0 {
            push(
                issues,
                RateCardValidationIssueKind::NegativeAmount,
                format!("{item_path}.amount_picos"),
            );
        }
        if item.pricing_quantity <= 0 {
            push(
                issues,
                RateCardValidationIssueKind::InvalidPricingQuantity,
                format!("{item_path}.pricing_quantity"),
            );
        }
        match (item.meter, item.charge_trigger) {
            (UsageMeter::RequestCount, None) => push(
                issues,
                RateCardValidationIssueKind::MissingChargeTrigger,
                format!("{item_path}.charge_trigger"),
            ),
            (UsageMeter::RequestCount, Some(_)) | (_, None) => {}
            (_, Some(_)) => push(
                issues,
                RateCardValidationIssueKind::UnexpectedChargeTrigger,
                format!("{item_path}.charge_trigger"),
            ),
        }
    }
}

fn validate_tier_parity(
    base: &PriceBandCandidate,
    tier: &PriceBandCandidate,
    tier_index: usize,
    issues: &mut Vec<RateCardValidationIssue>,
) {
    let meters = |band: &PriceBandCandidate| {
        band.items
            .iter()
            .map(|item| (item.meter, item.charge_trigger))
            .collect::<BTreeMap<_, _>>()
    };
    let base_meters = meters(base);
    let tier_meters = meters(tier);
    if base_meters.keys().ne(tier_meters.keys()) {
        push(
            issues,
            RateCardValidationIssueKind::TierMeterSetMismatch,
            format!("tiers[{tier_index}].items"),
        );
    }
    if base_meters.get(&UsageMeter::RequestCount) != tier_meters.get(&UsageMeter::RequestCount) {
        push(
            issues,
            RateCardValidationIssueKind::TierChargeTriggerMismatch,
            format!("tiers[{tier_index}].items.request.count.charge_trigger"),
        );
    }
}

fn validate_tou_windows(
    candidate: &RateCardConfigCandidate,
    issues: &mut Vec<RateCardValidationIssue>,
) {
    for (index, window) in candidate.tou_windows.iter().enumerate() {
        let path = format!("tou_windows[{index}]");
        if !(1..=7).contains(&window.weekday) {
            push(
                issues,
                RateCardValidationIssueKind::InvalidWeekday,
                format!("{path}.weekday"),
            );
        }
        if !(0..=1_440).contains(&window.start_minute)
            || !(0..=1_440).contains(&window.end_minute)
            || window.start_minute >= window.end_minute
        {
            push(
                issues,
                RateCardValidationIssueKind::InvalidTouRange,
                format!("{path}.start_minute"),
            );
        }
        if !(0..=MAX_TOU_MULTIPLIER_PPM).contains(&window.multiplier_ppm) {
            push(
                issues,
                RateCardValidationIssueKind::InvalidTouMultiplier,
                format!("{path}.multiplier_ppm"),
            );
        }
    }

    for current in 0..candidate.tou_windows.len() {
        let window = &candidate.tou_windows[current];
        if !(1..=7).contains(&window.weekday)
            || window.start_minute < 0
            || window.end_minute > 1_440
            || window.start_minute >= window.end_minute
        {
            continue;
        }
        for previous in 0..current {
            let other = &candidate.tou_windows[previous];
            if window.weekday == other.weekday
                && window.start_minute < other.end_minute
                && other.start_minute < window.end_minute
            {
                push(
                    issues,
                    RateCardValidationIssueKind::TouWindowOverlap,
                    format!("tou_windows[{current}]"),
                );
                break;
            }
        }
    }
}

fn push(
    issues: &mut Vec<RateCardValidationIssue>,
    kind: RateCardValidationIssueKind,
    path: impl Into<String>,
) {
    issues.push(RateCardValidationIssue::new(kind, path));
}

fn finish(issues: Vec<RateCardValidationIssue>) -> Result<(), RateCardValidationIssues> {
    if issues.is_empty() {
        Ok(())
    } else {
        Err(RateCardValidationIssues::from_vec(issues))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::cost::rate_card::{
        BindingExpectation, ChargeTrigger, Revision, ValidatedDraftConfig, ValidatedPublishedConfig,
    };

    fn item(
        meter: UsageMeter,
        amount_picos: i64,
        charge_trigger: Option<ChargeTrigger>,
    ) -> super::super::PriceItemCandidate {
        super::super::PriceItemCandidate {
            meter,
            amount_picos,
            pricing_quantity: 1_000_000,
            charge_trigger,
        }
    }

    fn band(threshold: i64, items: Vec<super::super::PriceItemCandidate>) -> PriceBandCandidate {
        PriceBandCandidate {
            min_total_input_tokens: threshold,
            items,
        }
    }

    fn valid_chat_candidate() -> RateCardConfigCandidate {
        RateCardConfigCandidate {
            effective_from: Some(1_800_000_000_000),
            base: Some(band(
                0,
                vec![
                    item(UsageMeter::TokenUncachedInput, 1_000, None),
                    item(UsageMeter::TokenCacheRead, 500, None),
                    item(
                        UsageMeter::RequestCount,
                        20,
                        Some(ChargeTrigger::UpstreamSuccess),
                    ),
                ],
            )),
            tiers: vec![band(
                10_000,
                vec![
                    item(UsageMeter::TokenUncachedInput, 900, None),
                    item(UsageMeter::TokenCacheRead, 450, None),
                    item(
                        UsageMeter::RequestCount,
                        10,
                        Some(ChargeTrigger::UpstreamSuccess),
                    ),
                ],
            )],
            tou_windows: vec![super::super::TouWindowCandidate {
                weekday: 1,
                start_minute: 0,
                end_minute: 60,
                multiplier_ppm: MULTIPLIER_SCALE,
            }],
        }
    }

    fn assert_issue(
        result: Result<(), RateCardValidationIssues>,
        kind: RateCardValidationIssueKind,
        path: &str,
    ) {
        let error = result.unwrap_err();
        assert!(error.contains(kind, path), "unexpected issues: {error:?}");
    }

    #[test]
    fn metadata_preserves_display_name_and_builds_casefolded_trimmed_key() {
        let metadata = validate_card_metadata(" 共享 CHAT 价格 ", Some("operator copy".into()))
            .expect("metadata should be valid");
        assert_eq!(metadata.name(), " 共享 CHAT 价格 ");
        assert_eq!(metadata.name_key(), "共享 chat 价格");
        assert_eq!(metadata.description(), Some("operator copy"));
        assert_eq!(
            validate_card_metadata("ok", Some("  ".into()))
                .unwrap()
                .description(),
            None
        );
    }

    #[test]
    fn metadata_enforces_unicode_lengths_blank_and_control_boundaries() {
        let max_name = "界".repeat(MAX_NAME_CHARS);
        assert!(validate_card_metadata(max_name, None).is_ok());
        let long_name = "界".repeat(MAX_NAME_CHARS + 1);
        assert!(
            validate_card_metadata(long_name, None)
                .unwrap_err()
                .contains(RateCardValidationIssueKind::NameTooLong, "name")
        );
        assert!(
            validate_card_metadata(" \t ", None)
                .unwrap_err()
                .contains(RateCardValidationIssueKind::BlankName, "name")
        );
        assert!(
            validate_card_metadata("bad\nname", None)
                .unwrap_err()
                .contains(RateCardValidationIssueKind::ControlCharacter, "name")
        );
        assert!(validate_card_metadata("ok", Some("界".repeat(MAX_DESCRIPTION_CHARS))).is_ok());
        assert!(
            validate_card_metadata("ok", Some("界".repeat(MAX_DESCRIPTION_CHARS + 1)))
                .unwrap_err()
                .contains(
                    RateCardValidationIssueKind::DescriptionTooLong,
                    "description"
                )
        );
    }

    #[test]
    fn model_kind_applicability_uses_only_the_fixed_seven_usage_meters() {
        assert_eq!(applicable_meters(ModelKind::Chat), UsageMeter::ALL);
        let restricted = [
            UsageMeter::TokenUncachedInput,
            UsageMeter::RequestCount,
            UsageMeter::ImageInputCount,
        ];
        assert_eq!(applicable_meters(ModelKind::Embedding), restricted);
        assert_eq!(applicable_meters(ModelKind::Rerank), restricted);
        assert_eq!(
            applicable_input_token_meters(ModelKind::Chat),
            UsageMeter::INPUT_TOKEN_METERS
        );
        assert_eq!(
            applicable_input_token_meters(ModelKind::Embedding),
            [UsageMeter::TokenUncachedInput]
        );
    }

    #[test]
    fn empty_draft_is_valid_but_publish_requires_nonempty_base() {
        let empty = RateCardConfigCandidate::empty();
        assert!(ValidatedDraftConfig::try_new(ModelKind::Chat, empty.clone()).is_ok());
        let error = ValidatedPublishedConfig::try_new(ModelKind::Chat, empty).unwrap_err();
        assert!(error.contains(RateCardValidationIssueKind::MissingBase, "base"));

        let candidate = RateCardConfigCandidate {
            base: Some(band(0, Vec::new())),
            ..RateCardConfigCandidate::empty()
        };
        assert!(ValidatedDraftConfig::try_new(ModelKind::Chat, candidate.clone()).is_ok());
        assert!(
            ValidatedPublishedConfig::try_new(ModelKind::Chat, candidate)
                .unwrap_err()
                .contains(RateCardValidationIssueKind::MissingPriceItem, "base.items")
        );
    }

    #[test]
    fn published_candidate_accepts_zero_price_and_all_integer_extremes() {
        let candidate = RateCardConfigCandidate {
            effective_from: Some(i64::MAX),
            base: Some(band(
                0,
                vec![item(UsageMeter::TokenUncachedInput, i64::MAX, None)],
            )),
            tiers: Vec::new(),
            tou_windows: vec![super::super::TouWindowCandidate {
                weekday: 7,
                start_minute: 0,
                end_minute: 1_440,
                multiplier_ppm: MAX_TOU_MULTIPLIER_PPM,
            }],
        };
        assert!(ValidatedPublishedConfig::try_new(ModelKind::Chat, candidate).is_ok());

        let zero = RateCardConfigCandidate {
            base: Some(band(0, vec![item(UsageMeter::TokenUncachedInput, 0, None)])),
            ..RateCardConfigCandidate::empty()
        };
        assert!(ValidatedPublishedConfig::try_new(ModelKind::Chat, zero).is_ok());
    }

    #[test]
    fn amounts_quantities_thresholds_and_timestamps_reject_invalid_edges() {
        let mut candidate = valid_chat_candidate();
        candidate.effective_from = Some(-1);
        candidate.base.as_mut().unwrap().items[0].amount_picos = -1;
        candidate.base.as_mut().unwrap().items[1].pricing_quantity = 0;
        candidate.tiers[0].min_total_input_tokens = 0;
        let error = validate_draft_config(ModelKind::Chat, &candidate).unwrap_err();
        for (kind, path) in [
            (
                RateCardValidationIssueKind::NegativeTimestamp,
                "effective_from",
            ),
            (
                RateCardValidationIssueKind::NegativeAmount,
                "base.items[0].amount_picos",
            ),
            (
                RateCardValidationIssueKind::InvalidPricingQuantity,
                "base.items[1].pricing_quantity",
            ),
            (
                RateCardValidationIssueKind::InvalidTierThreshold,
                "tiers[0].min_total_input_tokens",
            ),
        ] {
            assert!(error.contains(kind, path), "missing {kind:?} at {path}");
        }
    }

    #[test]
    fn tier_thresholds_are_positive_unique_and_strictly_increasing() {
        let mut candidate = valid_chat_candidate();
        let same_items = candidate.tiers[0].items.clone();
        candidate.tiers.push(band(10_000, same_items.clone()));
        candidate.tiers.push(band(9_999, same_items));
        let error = validate_draft_config(ModelKind::Chat, &candidate).unwrap_err();
        assert!(error.contains(
            RateCardValidationIssueKind::TierThresholdNotIncreasing,
            "tiers[1].min_total_input_tokens"
        ));
        assert!(error.contains(
            RateCardValidationIssueKind::TierThresholdNotIncreasing,
            "tiers[2].min_total_input_tokens"
        ));
    }

    #[test]
    fn tier_requires_exact_base_meter_and_request_trigger_parity() {
        let mut candidate = valid_chat_candidate();
        candidate.tiers[0].items.pop();
        assert_issue(
            validate_draft_config(ModelKind::Chat, &candidate),
            RateCardValidationIssueKind::TierMeterSetMismatch,
            "tiers[0].items",
        );

        let mut candidate = valid_chat_candidate();
        candidate.tiers[0].items[2].charge_trigger = Some(ChargeTrigger::UpstreamDispatched);
        assert_issue(
            validate_draft_config(ModelKind::Chat, &candidate),
            RateCardValidationIssueKind::TierChargeTriggerMismatch,
            "tiers[0].items.request.count.charge_trigger",
        );
    }

    #[test]
    fn meter_uniqueness_applicability_and_trigger_rules_are_closed() {
        let mut duplicate = valid_chat_candidate();
        duplicate
            .base
            .as_mut()
            .unwrap()
            .items
            .push(item(UsageMeter::TokenUncachedInput, 1, None));
        assert_issue(
            validate_draft_config(ModelKind::Chat, &duplicate),
            RateCardValidationIssueKind::DuplicateMeter,
            "base.items[3].meter",
        );

        let embedding = RateCardConfigCandidate {
            base: Some(band(0, vec![item(UsageMeter::TokenOutput, 1, None)])),
            ..RateCardConfigCandidate::empty()
        };
        assert_issue(
            validate_draft_config(ModelKind::Embedding, &embedding),
            RateCardValidationIssueKind::MeterNotApplicable,
            "base.items[0].meter",
        );

        let request_without_trigger = RateCardConfigCandidate {
            base: Some(band(0, vec![item(UsageMeter::RequestCount, 1, None)])),
            ..RateCardConfigCandidate::empty()
        };
        assert_issue(
            validate_draft_config(ModelKind::Rerank, &request_without_trigger),
            RateCardValidationIssueKind::MissingChargeTrigger,
            "base.items[0].charge_trigger",
        );

        let token_with_trigger = RateCardConfigCandidate {
            base: Some(band(
                0,
                vec![item(
                    UsageMeter::TokenUncachedInput,
                    1,
                    Some(ChargeTrigger::UpstreamSuccess),
                )],
            )),
            ..RateCardConfigCandidate::empty()
        };
        assert_issue(
            validate_draft_config(ModelKind::Chat, &token_with_trigger),
            RateCardValidationIssueKind::UnexpectedChargeTrigger,
            "base.items[0].charge_trigger",
        );
    }

    #[test]
    fn tou_uses_utc_half_open_non_overlapping_rows_and_allows_adjacency() {
        let mut candidate = valid_chat_candidate();
        candidate
            .tou_windows
            .push(super::super::TouWindowCandidate {
                weekday: 1,
                start_minute: 60,
                end_minute: 120,
                multiplier_ppm: 0,
            });
        assert!(validate_draft_config(ModelKind::Chat, &candidate).is_ok());

        candidate
            .tou_windows
            .push(super::super::TouWindowCandidate {
                weekday: 1,
                start_minute: 119,
                end_minute: 180,
                multiplier_ppm: MAX_TOU_MULTIPLIER_PPM,
            });
        assert_issue(
            validate_draft_config(ModelKind::Chat, &candidate),
            RateCardValidationIssueKind::TouWindowOverlap,
            "tou_windows[2]",
        );
    }

    #[test]
    fn tou_rejects_cross_midnight_invalid_day_and_multiplier_edges() {
        let mut candidate = valid_chat_candidate();
        candidate.tou_windows = vec![
            super::super::TouWindowCandidate {
                weekday: 0,
                start_minute: 1_200,
                end_minute: 60,
                multiplier_ppm: -1,
            },
            super::super::TouWindowCandidate {
                weekday: 8,
                start_minute: -1,
                end_minute: 1_441,
                multiplier_ppm: MAX_TOU_MULTIPLIER_PPM + 1,
            },
        ];
        let error = validate_draft_config(ModelKind::Chat, &candidate).unwrap_err();
        for (kind, path) in [
            (
                RateCardValidationIssueKind::InvalidWeekday,
                "tou_windows[0].weekday",
            ),
            (
                RateCardValidationIssueKind::InvalidTouRange,
                "tou_windows[0].start_minute",
            ),
            (
                RateCardValidationIssueKind::InvalidTouMultiplier,
                "tou_windows[0].multiplier_ppm",
            ),
            (
                RateCardValidationIssueKind::InvalidWeekday,
                "tou_windows[1].weekday",
            ),
        ] {
            assert!(error.contains(kind, path));
        }
    }

    #[test]
    fn collection_caps_are_enforced_at_exact_boundaries() {
        let base_item = item(UsageMeter::TokenUncachedInput, 1, None);
        let tiers = (1..=MAX_TIERS)
            .map(|threshold| band(threshold as i64, vec![base_item.clone()]))
            .collect::<Vec<_>>();
        let windows = (0..MAX_TOU_WINDOWS)
            .map(|index| super::super::TouWindowCandidate {
                weekday: (index / 10 + 1) as i16,
                start_minute: ((index % 10) * 60) as i16,
                end_minute: ((index % 10 + 1) * 60) as i16,
                multiplier_ppm: MULTIPLIER_SCALE,
            })
            .collect::<Vec<_>>();
        let candidate = RateCardConfigCandidate {
            base: Some(band(0, vec![base_item.clone()])),
            tiers,
            tou_windows: windows,
            ..RateCardConfigCandidate::empty()
        };
        assert!(validate_draft_config(ModelKind::Chat, &candidate).is_ok());

        let mut too_many = candidate;
        too_many.tiers.push(band(33, vec![base_item.clone()]));
        too_many.tou_windows.push(super::super::TouWindowCandidate {
            weekday: 7,
            start_minute: 600,
            end_minute: 660,
            multiplier_ppm: MULTIPLIER_SCALE,
        });
        let error = validate_draft_config(ModelKind::Chat, &too_many).unwrap_err();
        assert!(error.contains(RateCardValidationIssueKind::TooManyTiers, "tiers"));
        assert!(error.contains(
            RateCardValidationIssueKind::TooManyTouWindows,
            "tou_windows"
        ));
    }

    #[test]
    fn revisions_version_numbers_and_binding_expectations_reject_invalid_values() {
        assert_eq!(Revision::new(0).unwrap().get(), 0);
        assert!(Revision::new(-1).is_err());
        let expectation = BindingExpectation::Bound {
            revision: Revision::new(i64::MAX).unwrap(),
        };
        assert_eq!(
            serde_json::to_value(expectation).unwrap(),
            serde_json::json!({"kind": "BOUND", "revision": i64::MAX})
        );
        assert!(
            serde_json::from_value::<BindingExpectation>(
                serde_json::json!({"kind": "BOUND", "revision": -1})
            )
            .is_err()
        );
        assert!(super::super::VersionNumber::new(0).is_err());
        assert_eq!(super::super::VersionNumber::new(1).unwrap().get(), 1);
    }
}
