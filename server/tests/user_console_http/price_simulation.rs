use super::*;

pub(super) async fn verify(router: &Router, admin: &str, user: &str) {
    let profile = json!({"tier_mode":"NONE","base":{"min_basis_quantity":0,"items":[{"selector":{"kind":"REQUEST_COUNT"},"unit_price":{"mode":"FLAT","amount_picos":7,"pricing_quantity":1},"charge_trigger":"UPSTREAM_DISPATCHED"}]},"tiers":[]});
    let draft = json!({"scene":"CONVERSATION","currency":"USD","pricing_at":1,"schedule_id":null,"pricing_payload":{"standard":profile,"scheduled":null},"usage":{}});
    let model = json!({"expected_model_revision":0,"expected_profile_revision":0,"scene":"CONVERSATION","pricing_at":1,"usage":{}});
    for (path, body, admin_status) in [
        (
            "/api/admin/rate-card/price-simulation",
            draft,
            StatusCode::OK,
        ),
        (
            "/api/admin/model/10/price-simulation",
            model,
            StatusCode::OK,
        ),
    ] {
        for (access, expected) in [
            (None, StatusCode::UNAUTHORIZED),
            (Some(user), StatusCode::FORBIDDEN),
            (Some(admin), admin_status),
        ] {
            let (status, response, no_store) = send(
                router,
                request(Method::POST, path, access, Some(body.clone())),
            )
            .await;
            assert_eq!(status, expected, "{path}: {response}");
            assert!(no_store);
            if status == StatusCode::OK {
                if path.ends_with("rate-card/price-simulation") {
                    assert_eq!(response["data"]["subtotal_after_adjustment_picos"], "7");
                    assert_eq!(response["data"]["context"]["kind"], "DRAFT");
                } else {
                    assert_eq!(response["data"]["context"]["kind"], "MODEL_BINDING");
                    assert_eq!(response["data"]["unavailable_reason"], "MISSING_BINDING");
                    assert_eq!(response["data"]["coverage"], "UNKNOWN");
                    assert!(response["data"]["subtotal_after_adjustment_picos"].is_null());
                }
                for excluded in [
                    "wallet",
                    "settlement",
                    "cost_fact",
                    "fx",
                    "cost_accounting",
                    "request_id",
                ] {
                    assert!(response["data"].get(excluded).is_none());
                }
            }
        }
    }
}
