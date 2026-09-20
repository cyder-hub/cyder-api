use super::*;

#[test]
fn request_patch_event_names_keep_provider_and_model_scopes_distinct() {
    assert_ne!(
        request_patch_event_name(RequestPatchAdminOwner::provider(1), "create"),
        request_patch_event_name(RequestPatchAdminOwner::model(1, 2), "create")
    );
}
