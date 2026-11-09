use super::*;

fn row() -> FxRateFactRow {
    FxRateFactRow {
        id: 71,
        quote_currency: "CNY".into(),
        rate_numerator: 14,
        rate_denominator: 2,
        source: "ECB".into(),
        provider_date: Some("2026-10-19".into()),
        manual_reason: None,
        effective_at: 1_792_454_400_123,
    }
}

#[test]
fn eight_column_mapping_normalizes_exact_ratio_and_preserves_source_and_adoption_times() {
    let raw = row();
    let fact = FxRateFact::try_from(raw.clone()).unwrap();
    let mapped = FxRateFactRow::from(&fact);
    assert_eq!(
        mapped,
        FxRateFactRow {
            rate_numerator: 7,
            rate_denominator: 1,
            ..raw
        }
    );
    assert_eq!(FxRateFact::try_from(mapped).unwrap(), fact);
}

#[test]
fn manual_optional_unicode_reason_and_null_provider_date_round_trip() {
    for reason in [None, Some("调整\n说明".to_owned()), Some("汇".repeat(500))] {
        let raw = FxRateFactRow {
            source: "MANUAL".into(),
            provider_date: None,
            manual_reason: reason,
            ..row()
        };
        let fact = FxRateFact::try_from(raw.clone()).unwrap();
        let mut mapped = FxRateFactRow::from(&fact);
        mapped.rate_numerator = raw.rate_numerator;
        mapped.rate_denominator = raw.rate_denominator;
        assert_eq!(mapped, raw);
    }
}

#[test]
fn mapping_rejects_wrong_pair_preset_unknown_source_and_invalid_identity_or_rate() {
    let variants = [
        FxRateFactRow { id: 0, ..row() },
        FxRateFactRow { id: -1, ..row() },
        FxRateFactRow {
            effective_at: -1,
            ..row()
        },
        FxRateFactRow {
            quote_currency: "USD".into(),
            ..row()
        },
        FxRateFactRow {
            quote_currency: "JPY".into(),
            ..row()
        },
        FxRateFactRow {
            source: "PRESET".into(),
            ..row()
        },
        FxRateFactRow {
            source: "AUTOMATIC".into(),
            ..row()
        },
        FxRateFactRow {
            source: "ecb".into(),
            ..row()
        },
        FxRateFactRow {
            rate_numerator: 0,
            ..row()
        },
        FxRateFactRow {
            rate_denominator: -1,
            ..row()
        },
    ];
    for raw in variants {
        assert!(FxRateFact::try_from(raw.clone()).is_err(), "{raw:?}");
    }
}

#[test]
fn mapping_rejects_half_source_metadata_and_invalid_dates_or_reasons() {
    let variants = [
        FxRateFactRow {
            provider_date: None,
            ..row()
        },
        FxRateFactRow {
            provider_date: Some("2026-02-30".into()),
            ..row()
        },
        FxRateFactRow {
            provider_date: Some("2026-1-2".into()),
            ..row()
        },
        FxRateFactRow {
            manual_reason: Some("reason".into()),
            ..row()
        },
        FxRateFactRow {
            source: "MANUAL".into(),
            ..row()
        },
        FxRateFactRow {
            source: "MANUAL".into(),
            provider_date: None,
            manual_reason: Some("".into()),
            ..row()
        },
        FxRateFactRow {
            source: "MANUAL".into(),
            provider_date: None,
            manual_reason: Some(" reason ".into()),
            ..row()
        },
        FxRateFactRow {
            source: "MANUAL".into(),
            provider_date: None,
            manual_reason: Some("汇".repeat(501)),
            ..row()
        },
        FxRateFactRow {
            source: "MANUAL".into(),
            provider_date: None,
            manual_reason: Some("a\0b".into()),
            ..row()
        },
    ];
    for raw in variants {
        assert!(FxRateFact::try_from(raw.clone()).is_err(), "{raw:?}");
    }
}
