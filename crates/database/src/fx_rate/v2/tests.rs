use super::*;

fn row() -> FxRateFactRowV2 {
    FxRateFactRowV2 {
        id: 71,
        base_currency: "USD".into(),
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
fn nine_column_mapping_normalizes_exact_ratio_and_preserves_source_and_adoption_times() {
    let raw = row();
    let fact = FxRateFactV2::try_from(raw.clone()).unwrap();
    let mapped = FxRateFactRowV2::from(&fact);
    assert_eq!(
        mapped,
        FxRateFactRowV2 {
            rate_numerator: 7,
            rate_denominator: 1,
            ..raw
        }
    );
    assert_eq!(FxRateFactV2::try_from(mapped).unwrap(), fact);
}

#[test]
fn manual_optional_unicode_reason_and_null_provider_date_round_trip() {
    for reason in [None, Some("调整\n说明".to_owned()), Some("汇".repeat(500))] {
        let raw = FxRateFactRowV2 {
            source: "MANUAL".into(),
            provider_date: None,
            manual_reason: reason,
            ..row()
        };
        let fact = FxRateFactV2::try_from(raw.clone()).unwrap();
        let mut mapped = FxRateFactRowV2::from(&fact);
        mapped.rate_numerator = raw.rate_numerator;
        mapped.rate_denominator = raw.rate_denominator;
        assert_eq!(mapped, raw);
    }
}

#[test]
fn mapping_rejects_wrong_pair_preset_unknown_source_and_invalid_identity_or_rate() {
    let variants = [
        FxRateFactRowV2 { id: 0, ..row() },
        FxRateFactRowV2 { id: -1, ..row() },
        FxRateFactRowV2 {
            effective_at: -1,
            ..row()
        },
        FxRateFactRowV2 {
            base_currency: "CNY".into(),
            quote_currency: "USD".into(),
            ..row()
        },
        FxRateFactRowV2 {
            base_currency: "usd".into(),
            ..row()
        },
        FxRateFactRowV2 {
            quote_currency: "JPY".into(),
            ..row()
        },
        FxRateFactRowV2 {
            source: "PRESET".into(),
            ..row()
        },
        FxRateFactRowV2 {
            source: "AUTOMATIC".into(),
            ..row()
        },
        FxRateFactRowV2 {
            source: "ecb".into(),
            ..row()
        },
        FxRateFactRowV2 {
            rate_numerator: 0,
            ..row()
        },
        FxRateFactRowV2 {
            rate_denominator: -1,
            ..row()
        },
    ];
    for raw in variants {
        assert!(FxRateFactV2::try_from(raw.clone()).is_err(), "{raw:?}");
    }
}

#[test]
fn mapping_rejects_half_source_metadata_and_invalid_dates_or_reasons() {
    let variants = [
        FxRateFactRowV2 {
            provider_date: None,
            ..row()
        },
        FxRateFactRowV2 {
            provider_date: Some("2026-02-30".into()),
            ..row()
        },
        FxRateFactRowV2 {
            provider_date: Some("2026-1-2".into()),
            ..row()
        },
        FxRateFactRowV2 {
            manual_reason: Some("reason".into()),
            ..row()
        },
        FxRateFactRowV2 {
            source: "MANUAL".into(),
            ..row()
        },
        FxRateFactRowV2 {
            source: "MANUAL".into(),
            provider_date: None,
            manual_reason: Some("".into()),
            ..row()
        },
        FxRateFactRowV2 {
            source: "MANUAL".into(),
            provider_date: None,
            manual_reason: Some(" reason ".into()),
            ..row()
        },
        FxRateFactRowV2 {
            source: "MANUAL".into(),
            provider_date: None,
            manual_reason: Some("汇".repeat(501)),
            ..row()
        },
        FxRateFactRowV2 {
            source: "MANUAL".into(),
            provider_date: None,
            manual_reason: Some("a\0b".into()),
            ..row()
        },
    ];
    for raw in variants {
        assert!(FxRateFactV2::try_from(raw.clone()).is_err(), "{raw:?}");
    }
}
