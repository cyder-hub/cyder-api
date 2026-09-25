use super::*;

#[test]
fn capability_model_routes_build() {
    let _ = create_model_controller_router();
}

#[test]
fn model_profile_payload_accepts_only_one_four_state_policy() {
    for mode in cyder_domain::cost::accounting::AccountingMode::ALL {
        let value = serde_json::json!({
            "expected_revision": 2,
            "accounting_mode": mode,
            "rate_card_id": 11,
        });
        let payload: UpdateBillingProfileRequest = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(payload.accounting_mode, mode);
        for (field, extra) in [
            ("mode", serde_json::json!("FREE")),
            ("requires_wallet", serde_json::json!(false)),
            ("includes_cost", serde_json::json!(true)),
        ] {
            let mut duplicated = value.clone();
            duplicated[field] = extra;
            assert!(serde_json::from_value::<UpdateBillingProfileRequest>(duplicated).is_err());
        }
    }
    for mode in ["FREE", "METERED", "UNCLASSIFIED", "UNKNOWN"] {
        assert!(
            serde_json::from_value::<UpdateBillingProfileRequest>(serde_json::json!({
                "expected_revision": 0, "accounting_mode": mode, "rate_card_id": null,
            }))
            .is_err()
        );
    }
    assert!(
        serde_json::from_value::<BillingProfilePayload>(serde_json::json!({
            "scene": "CONVERSATION", "mode": "FREE", "rate_card_id": null,
        }))
        .is_err()
    );
}
