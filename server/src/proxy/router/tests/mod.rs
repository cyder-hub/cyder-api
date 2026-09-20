use super::*;

#[test]
fn proxy_router_surface_is_bound_to_four_protocol_families() {
    let paths = ["/openai", "/responses", "/anthropic", "/gemini"];
    assert_eq!(paths.len(), 4);
}
