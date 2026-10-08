use axum::http::{Method, Uri};
use cyder_domain::operation_audit::OperationKind;

/// Only connected mutations and sensitive accesses. Ordinary metadata reads,
/// discovery, preview, simulation and unconnected execution stay outside.
pub(crate) fn descriptor(
    method: &Method,
    matched: &str,
    uri: &Uri,
) -> Option<(OperationKind, Option<i64>)> {
    let shape = matched
        .trim_end_matches('/')
        .split('/')
        .map(|part| {
            if part.starts_with('{') && part.ends_with('}') {
                "{}"
            } else {
                part
            }
        })
        .collect::<Vec<_>>()
        .join("/");
    let ids = matched
        .split('/')
        .zip(uri.path().split('/'))
        .filter_map(|(pattern, value)| {
            (pattern.starts_with('{') && pattern.ends_with('}'))
                .then(|| value.parse::<i64>().ok())
                .flatten()
                .filter(|id| *id > 0)
        })
        .collect::<Vec<_>>();
    let first = ids.first().copied();
    let last = ids.last().copied();
    use OperationKind::*;
    Some(match (method.as_str(), shape.as_str()) {
        ("PUT", "/api/admin/operations/settings") => (NotificationSettingsUpdate, None),
        ("POST", "/api/admin/operations/settings/test") => (NotificationTest, None),
        ("POST", "/api/admin/operations/events/{}/silence") => (OperationsEventSilence, first),
        ("POST", "/api/admin/operations/events/{}/unsilence") => (OperationsEventUnsilence, first),
        ("POST", "/api/admin/operations/events/{}/resend") => (OperationsEventResend, first),
        ("POST", "/api/admin/provider") => (ProviderCreate, None),
        ("POST", "/api/admin/provider/bootstrap") => (ProviderBootstrap, None),
        ("PUT", "/api/admin/provider/{}") => (ProviderUpdate, first),
        ("DELETE", "/api/admin/provider/{}") => (ProviderDelete, first),
        ("POST", "/api/admin/provider/{}/credentials") => (ProviderCredentialCreate, None),
        ("PUT", "/api/admin/provider/{}/credentials/{}") => (ProviderCredentialUpdate, last),
        ("DELETE", "/api/admin/provider/{}/credentials/{}") => (ProviderCredentialDelete, last),
        ("POST", "/api/admin/provider/{}/credentials/{}/reveal") => {
            (ProviderCredentialReveal, last)
        }
        ("POST", "/api/admin/provider/{}/models/import") => (ModelImportCommand, first),
        ("POST", "/api/admin/model") => (ModelCreate, None),
        ("PUT", "/api/admin/model/{}") => (ModelUpdate, first),
        ("DELETE", "/api/admin/model/{}") => (ModelDelete, first),
        ("PUT", "/api/admin/model/{}/billing-profile/{}") => (ModelBillingUpdate, first),
        ("POST", "/api/admin/model/batch-update") => (ModelBatchCommand, None),
        ("POST", "/api/admin/logical_model") => (LogicalModelCreate, None),
        ("PUT", "/api/admin/logical_model/{}") => (LogicalModelUpdate, first),
        ("DELETE", "/api/admin/logical_model/{}") => (LogicalModelDelete, first),
        ("POST", "/api/admin/provider/{}/request-patches")
        | ("POST", "/api/admin/provider/{}/models/{}/request-patches") => {
            (RequestPatchCreate, None)
        }
        ("PUT", "/api/admin/provider/{}/request-patches/{}")
        | ("PUT", "/api/admin/provider/{}/models/{}/request-patches/{}") => {
            (RequestPatchReplace, last)
        }
        // An unparsed apply body has no trusted create/replace/delete intent.
        ("POST", "/api/admin/provider/{}/request-patches/apply")
        | ("POST", "/api/admin/provider/{}/models/{}/request-patches/apply") => {
            (RequestPatchApplyCommand, None)
        }
        ("POST", "/api/admin/rate-card") => (RateCardCreate, None),
        ("POST", "/api/admin/rate-card/{}/version") => (RateCardVersionCreate, first),
        ("POST", "/api/admin/rate-card/{}/version/{}/cancel") => (RateCardVersionCancel, first),
        ("POST", "/api/admin/pricing-schedule") => (PricingScheduleCreate, None),
        ("PUT", "/api/admin/pricing-schedule/{}") => (PricingScheduleUpdate, first),
        ("POST", "/api/admin/pricing-schedule/{}/version") => (PricingScheduleVersionCreate, first),
        ("POST", "/api/admin/pricing-schedule/{}/version/{}/cancel") => {
            (PricingScheduleVersionCancel, first)
        }
        ("POST", "/api/admin/pricing-adjustment") => (PricingAdjustmentCreate, None),
        ("POST", "/api/admin/pricing-adjustment/{}/stop") => (PricingAdjustmentStop, first),
        ("DELETE", "/api/admin/pricing-adjustment/{}") => (PricingAdjustmentDelete, first),
        ("POST", "/api/admin/fx-rates/manual") => (FxManualRecord, None),
        ("PUT", "/api/admin/fx-rates/automatic-source") => (FxSourceConfigure, None),
        ("POST", "/api/admin/fx-rates/refresh") => (FxRefresh, None),
        ("PUT", "/api/admin/model-diagnostics/settings") => (DiagnosticSettingsUpdate, None),
        ("POST", "/api/admin/provider/{}/diagnostics/execute") => (DiagnosticExecute, first),
        ("POST", "/api/admin/provider/{}/check") => (ProviderCheck, first),
        ("POST", "/api/admin/metrics/reconciliation/run") => (StatisticsReconcile, None),
        ("POST", "/api/admin/metrics/reconciliation/repair") => (StatisticsRepair, None),
        ("POST", "/api/admin/cost-analysis/reconciliation/run") => (CostReconcile, None),
        ("POST", "/api/admin/cost-analysis/usd-backfill") => (CostUsdBackfill, None),
        ("POST", "/api/admin/user-groups") => (UserGroupCreate, None),
        ("PUT", "/api/admin/user-groups/{}") => (UserGroupUpdate, first),
        ("DELETE", "/api/admin/user-groups/{}") => (UserGroupDelete, first),
        ("PUT", "/api/admin/user-groups/default") => (DefaultGroupSet, None),
        ("PUT", "/api/admin/user/{}/groups") => (UserGroupMembersReplace, first),
        ("POST", "/api/admin/user") => (UserCreate, None),
        ("PUT", "/api/admin/user/{}") => (UserUpdate, first),
        ("POST", "/api/admin/user/{}/password/reset") => (UserPasswordReset, first),
        ("POST", "/api/admin/user/{}/role") => (UserRoleChange, first),
        ("POST", "/api/admin/user/{}/totp/clear") => (UserTotpClear, first),
        ("POST", "/api/admin/user/{}/keys") => (UserKeyCreate, None),
        ("PUT", "/api/admin/user/{}/keys/{}") => (UserKeyUpdate, last),
        ("POST", "/api/admin/user/{}/keys/{}/rotate") => (UserKeyRotate, last),
        ("POST", "/api/admin/user/{}/keys/{}/secret") => (UserKeySecretReplace, last),
        ("POST", "/api/admin/user/{}/keys/{}/revoke") => (UserKeyRevoke, last),
        ("POST", "/api/admin/user/{}/keys/{}/reveal") => (UserKeyReveal, last),
        ("GET" | "HEAD", "/api/admin/request-records/{}/artifacts/{}/content") => {
            (ArtifactRead, None)
        }
        ("PUT", "/api/admin/user-key-policy") => (KeyPolicyUpdate, None),
        ("POST", "/api/admin/user/{}/wallet/adjustments") => (UserWalletAdjust, first),
        ("PUT", "/api/admin/user/{}/plan") => (UserPlanReplace, first),
        ("POST", "/api/admin/user/{}/plan/disable") => (UserPlanDisable, first),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failure_descriptors_use_closed_routes_and_never_a_query_or_preview_as_identity() {
        let uri: Uri = "/api/admin/provider/7/models/8/request-patches/9?actor=10&role=admin"
            .parse()
            .unwrap();
        assert_eq!(
            descriptor(
                &Method::PUT,
                "/api/admin/provider/{provider_id}/models/{model_id}/request-patches/{variant_id}",
                &uri
            ),
            Some((OperationKind::RequestPatchReplace, Some(9)))
        );
        assert_eq!(
            descriptor(&Method::POST, "/api/admin/model/batch-update/preview", &uri),
            None
        );
        assert_eq!(
            descriptor(&Method::GET, "/api/admin/provider/{id}", &uri),
            None
        );
        assert_eq!(
            descriptor(&Method::POST, "/api/admin/provider/{id}/check", &uri),
            Some((OperationKind::ProviderCheck, Some(7)))
        );
        assert_eq!(
            descriptor(
                &Method::POST,
                "/api/admin/provider/{id}/models/discover",
                &uri
            ),
            None
        );
        assert_eq!(
            descriptor(
                &Method::POST,
                "/api/admin/provider/{id}/request-patches/apply",
                &uri
            ),
            Some((OperationKind::RequestPatchApplyCommand, None))
        );
    }
}
