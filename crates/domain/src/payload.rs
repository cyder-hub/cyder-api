//! Fixed byte budgets for new persisted JSON payloads.

use serde::Serialize;
use thiserror::Error;

use crate::canonical::{
    CanonicalJsonBytes, CanonicalJsonCodec, CanonicalJsonError, MAX_CANONICAL_JSON_DEPTH,
};

pub const MAX_DIAGNOSTIC_PAYLOAD_BYTES: usize = 256 * 1024;
pub const MAX_ARTIFACT_MANIFEST_PAYLOAD_BYTES: usize = 16 * 1024;
pub const MAX_COST_FACT_DETAIL_BYTES: usize = 64 * 1024;
pub const MAX_ANALYSIS_MEASURE_DETAIL_BYTES: usize = 32 * 1024;
pub const MAX_PORTABLE_RECEIPT_BYTES: usize = 16 * 1024;
pub const MAX_ANALYSIS_GAPS: usize = 64;
pub const MAX_ANALYSIS_SAFE_MESSAGE_CHARS: usize = 512;

pub const MAX_REQUEST_PATCH_RULES: usize = 128;
pub const MAX_REQUEST_PATCH_VALUE_BYTES: usize = 64 * 1024;
pub const MAX_REQUEST_PATCH_JSON_DEPTH: usize = 16;
pub const MAX_REQUEST_PATCH_TARGET_BYTES: usize = 1_024;
pub const MAX_REQUEST_PATCH_DESCRIPTION_CHARS: usize = 500;

const MAX_JSON_ESCAPE_BYTES_PER_INPUT_BYTE: usize = 6;
const MAX_REQUEST_PATCH_RULE_CANONICAL_BYTES: usize = 256
    + MAX_REQUEST_PATCH_VALUE_BYTES
    + MAX_REQUEST_PATCH_TARGET_BYTES * MAX_JSON_ESCAPE_BYTES_PER_INPUT_BYTE
    + MAX_REQUEST_PATCH_DESCRIPTION_CHARS * MAX_JSON_ESCAPE_BYTES_PER_INPUT_BYTE;
pub const MAX_REQUEST_PATCH_PAYLOAD_BYTES: usize =
    512 + MAX_REQUEST_PATCH_RULES * MAX_REQUEST_PATCH_RULE_CANONICAL_BYTES;

const MAX_PRICING_ITEMS_PER_BAND: usize = 7;
const MAX_PRICING_PRICE_ITEM_CANONICAL_BYTES: usize = 256;
const MAX_PRICING_BAND_CANONICAL_BYTES: usize =
    128 + MAX_PRICING_ITEMS_PER_BAND * MAX_PRICING_PRICE_ITEM_CANONICAL_BYTES;
const MAX_PRICING_PROFILES: usize = 2;
const MAX_PRICING_ENVELOPE_CANONICAL_BYTES: usize = 1_024;
const MAX_PRICING_SCHEDULE_METADATA_CANONICAL_BYTES: usize = 2_048;
const MAX_PRICING_WINDOW_CANONICAL_BYTES: usize = 384;
pub const MAX_PRICING_PAYLOAD_BYTES: usize = MAX_PRICING_ENVELOPE_CANONICAL_BYTES
    + MAX_PRICING_PROFILES
        * (1 + crate::cost::rate_card::MAX_PRICE_TIERS)
        * MAX_PRICING_BAND_CANONICAL_BYTES
    + MAX_PRICING_SCHEDULE_METADATA_CANONICAL_BYTES
    + crate::cost::rate_card::MAX_SCHEDULE_WINDOWS * MAX_PRICING_WINDOW_CANONICAL_BYTES;

/// Frozen historical payload budget; not a current cost collection capability.
pub const MAX_REPORTED_COST_PAYLOAD_BYTES: usize = 1_024
    + crate::cost::rating::history::MAX_REPORTED_COST_RAW_SCALAR_CHARS
        * MAX_JSON_ESCAPE_BYTES_PER_INPUT_BYTE
    + crate::cost::rating::history::MAX_REPORTED_COST_ERROR_CODE_CHARS
        * MAX_JSON_ESCAPE_BYTES_PER_INPUT_BYTE
    + crate::cost::rating::history::MAX_REPORTED_COST_DETAILS_BYTES
        * MAX_JSON_ESCAPE_BYTES_PER_INPUT_BYTE;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PayloadKind {
    Diagnostic,
    ArtifactManifest,
    CostFactDetail,
    AnalysisMeasureDetail,
    PortableReceipt,
    RequestPatch,
    Pricing,
    ReportedCost,
}

impl PayloadKind {
    pub const fn max_bytes(self) -> usize {
        match self {
            Self::Diagnostic => MAX_DIAGNOSTIC_PAYLOAD_BYTES,
            Self::ArtifactManifest => MAX_ARTIFACT_MANIFEST_PAYLOAD_BYTES,
            Self::CostFactDetail => MAX_COST_FACT_DETAIL_BYTES,
            Self::AnalysisMeasureDetail => MAX_ANALYSIS_MEASURE_DETAIL_BYTES,
            Self::PortableReceipt => MAX_PORTABLE_RECEIPT_BYTES,
            Self::RequestPatch => MAX_REQUEST_PATCH_PAYLOAD_BYTES,
            Self::Pricing => MAX_PRICING_PAYLOAD_BYTES,
            Self::ReportedCost => MAX_REPORTED_COST_PAYLOAD_BYTES,
        }
    }

    pub const fn max_depth(self) -> usize {
        MAX_CANONICAL_JSON_DEPTH
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundedPayload {
    kind: PayloadKind,
    canonical: CanonicalJsonBytes,
}

impl BoundedPayload {
    pub fn try_from_json(kind: PayloadKind, input: &[u8]) -> Result<Self, BoundedPayloadError> {
        let canonical =
            CanonicalJsonCodec::try_new(kind.max_bytes(), kind.max_depth())?.canonicalize(input)?;
        Ok(Self { kind, canonical })
    }

    pub fn try_encode<T: Serialize + ?Sized>(
        kind: PayloadKind,
        value: &T,
    ) -> Result<Self, BoundedPayloadError> {
        let canonical =
            CanonicalJsonCodec::try_new(kind.max_bytes(), kind.max_depth())?.encode(value)?;
        Ok(Self { kind, canonical })
    }

    pub const fn kind(&self) -> PayloadKind {
        self.kind
    }

    pub fn canonical_bytes(&self) -> &[u8] {
        self.canonical.as_slice()
    }

    pub const fn canonical(&self) -> &CanonicalJsonBytes {
        &self.canonical
    }

    pub const fn len(&self) -> usize {
        self.canonical.len()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum BoundedPayloadError {
    #[error(transparent)]
    Canonical(#[from] CanonicalJsonError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AnalysisMeasureBoundError {
    #[error("analysis measure contains more than 64 gaps")]
    TooManyGaps,
    #[error("analysis gap safe message contains more than 512 characters")]
    SafeMessageTooLong,
}

pub fn validate_analysis_measure_bounds(
    gap_count: usize,
    safe_message: Option<&str>,
) -> Result<(), AnalysisMeasureBoundError> {
    if gap_count > MAX_ANALYSIS_GAPS {
        return Err(AnalysisMeasureBoundError::TooManyGaps);
    }
    if safe_message.is_some_and(|message| message.chars().count() > MAX_ANALYSIS_SAFE_MESSAGE_CHARS)
    {
        return Err(AnalysisMeasureBoundError::SafeMessageTooLong);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cost::rate_card::{
            ChargeTrigger, DaySelectorV1, PriceBandV1, PriceItemV1, PriceProfileV1,
            PricingPayloadV1, ScheduleWindowV1, ScheduledPricingV1, ValidatedPricingPayloadV1,
        },
        enums::ModelKind,
        usage::UsageMeter,
    };

    const ALL_KINDS: [PayloadKind; 8] = [
        PayloadKind::Diagnostic,
        PayloadKind::ArtifactManifest,
        PayloadKind::CostFactDetail,
        PayloadKind::AnalysisMeasureDetail,
        PayloadKind::PortableReceipt,
        PayloadKind::RequestPatch,
        PayloadKind::Pricing,
        PayloadKind::ReportedCost,
    ];

    fn ascii_string(encoded_bytes: usize) -> Vec<u8> {
        serde_json::to_vec(&"x".repeat(encoded_bytes - 2)).unwrap()
    }

    fn utf8_string(encoded_bytes: usize) -> Vec<u8> {
        let content_bytes = encoded_bytes - 2;
        let mut value = "界".repeat(content_bytes / 3);
        value.push_str(&"x".repeat(content_bytes % 3));
        let encoded = serde_json::to_vec(&value).unwrap();
        assert_eq!(encoded.len(), encoded_bytes);
        encoded
    }

    fn escaped_string(encoded_bytes: usize) -> Vec<u8> {
        assert_eq!((encoded_bytes - 2) % 2, 0);
        let value = "\n".repeat((encoded_bytes - 2) / 2);
        let encoded = serde_json::to_vec(&value).unwrap();
        assert_eq!(encoded.len(), encoded_bytes);
        encoded
    }

    #[test]
    fn every_payload_limit_accepts_below_and_equal_but_rejects_above() {
        for kind in ALL_KINDS {
            let limit = kind.max_bytes();
            assert_eq!(
                BoundedPayload::try_from_json(kind, &ascii_string(limit - 1))
                    .unwrap()
                    .len(),
                limit - 1
            );
            assert_eq!(
                BoundedPayload::try_from_json(kind, &ascii_string(limit))
                    .unwrap()
                    .len(),
                limit
            );
            assert!(matches!(
                BoundedPayload::try_from_json(kind, &ascii_string(limit + 1)),
                Err(BoundedPayloadError::Canonical(
                    CanonicalJsonError::InputTooLarge
                ))
            ));
            assert_eq!(
                BoundedPayload::try_from_json(kind, &utf8_string(limit))
                    .unwrap()
                    .len(),
                limit
            );
            assert_eq!(
                BoundedPayload::try_from_json(kind, &escaped_string(limit))
                    .unwrap()
                    .len(),
                limit
            );
        }
    }

    fn price_item(meter: UsageMeter) -> PriceItemV1 {
        PriceItemV1 {
            meter,
            amount_picos: i64::MAX,
            pricing_quantity: i64::MAX,
            charge_trigger: (meter == UsageMeter::RequestCount)
                .then_some(ChargeTrigger::UpstreamDispatched),
        }
    }

    fn price_band(threshold: i64) -> PriceBandV1 {
        PriceBandV1 {
            min_total_input_tokens: threshold,
            items: UsageMeter::ALL.into_iter().map(price_item).collect(),
        }
    }

    #[test]
    fn pricing_maximum_collection_shape_fits_calculated_total_bound() {
        let profile = PriceProfileV1 {
            base: price_band(0),
            tiers: (1..=crate::cost::rate_card::MAX_PRICE_TIERS)
                .map(|index| price_band(index as i64))
                .collect(),
        };
        let pricing = PricingPayloadV1 {
            standard: None,
            scheduled: Some(ScheduledPricingV1 {
                default_profile: profile.clone(),
                alternate_profile: profile,
                timezone: "UTC".into(),
                windows: (0..crate::cost::rate_card::MAX_SCHEDULE_WINDOWS)
                    .map(|index| {
                        let slot = index / 7;
                        ScheduleWindowV1 {
                            day_selector: DaySelectorV1::ExplicitDays {
                                weekdays: vec![i16::try_from(index % 7 + 1).unwrap()],
                            },
                            start_minute: i16::try_from(slot * 10).unwrap(),
                            end_minute: i16::try_from(slot * 10 + 10).unwrap(),
                        }
                    })
                    .collect(),
            }),
        };
        ValidatedPricingPayloadV1::try_new(ModelKind::Chat, pricing.clone()).unwrap();
        let payload = BoundedPayload::try_encode(PayloadKind::Pricing, &pricing).unwrap();
        assert!(payload.len() <= MAX_PRICING_PAYLOAD_BYTES);
        assert_eq!(MAX_PRICING_ITEMS_PER_BAND, UsageMeter::ALL.len());
        assert_eq!(MAX_PRICING_PROFILES, 2);
        assert_eq!(MAX_PRICING_PAYLOAD_BYTES, 154_368);
    }

    #[test]
    fn patch_and_historical_reported_cost_bounds_are_explicit_safe_formulas() {
        assert_eq!(MAX_REQUEST_PATCH_PAYLOAD_BYTES, 9_592_320);
        assert_eq!(MAX_REPORTED_COST_PAYLOAD_BYTES, 100_480);
        assert!(MAX_REQUEST_PATCH_PAYLOAD_BYTES > MAX_REQUEST_PATCH_VALUE_BYTES);
        assert!(
            MAX_REPORTED_COST_PAYLOAD_BYTES
                > crate::cost::rating::history::MAX_REPORTED_COST_DETAILS_BYTES
        );
    }

    #[test]
    fn analysis_collection_and_safe_message_boundaries_are_exact() {
        assert!(validate_analysis_measure_bounds(MAX_ANALYSIS_GAPS - 1, Some("ok")).is_ok());
        assert!(
            validate_analysis_measure_bounds(
                MAX_ANALYSIS_GAPS,
                Some(&"界".repeat(MAX_ANALYSIS_SAFE_MESSAGE_CHARS)),
            )
            .is_ok()
        );
        assert_eq!(
            validate_analysis_measure_bounds(MAX_ANALYSIS_GAPS + 1, None),
            Err(AnalysisMeasureBoundError::TooManyGaps)
        );
        assert_eq!(
            validate_analysis_measure_bounds(
                MAX_ANALYSIS_GAPS,
                Some(&"界".repeat(MAX_ANALYSIS_SAFE_MESSAGE_CHARS + 1)),
            ),
            Err(AnalysisMeasureBoundError::SafeMessageTooLong)
        );
    }
}
