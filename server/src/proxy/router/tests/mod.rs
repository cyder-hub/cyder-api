use super::*;

#[test]
fn proxy_router_surface_uses_published_bindings() {
    let groups = crate::proxy::endpoint_contract::binding_groups();
    assert_eq!(groups.len(), 54);
    assert!(groups.iter().any(|group| group.pattern == "/responses"));
    assert!(
        groups
            .iter()
            .any(|group| group.pattern == "/openai/responses")
    );
    assert!(
        !groups
            .iter()
            .any(|group| group.pattern.starts_with("/responses/"))
    );
}
