use super::*;
use crate::service::cache::types::{CacheLogicalModel, CacheModelRateCardBinding};
use cyder_database::user_group::GroupAccessSnapshot;
use cyder_domain::{
    channel::{ChannelConfig, ChannelType, KnownApiRootConfig},
    cost::accounting::AccountingMode,
    enums::{ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement},
    logical_model::LogicalPublicNameEntry,
    request_patch::{CatalogRequestPatchRule, CatalogRequestPatchVariant},
    user_group::{
        GroupAction, GroupModelRule, GroupRuleTarget, UserGroup, UserGroupMember, UserGroupState,
    },
};
fn fixture() -> (CacheModelsCatalog, PublishedGroupAccessSnapshot) {
    let mut catalog = CacheModelsCatalog {
        providers: vec![CacheProvider {
            id: 1,
            version_id: 10,
            provider_key: "provider".into(),
            name: "Visible Provider".into(),
            provider_api_key_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig::default()),
            is_enabled: true,
        }],
        models: vec![CacheModel {
            id: 3,
            version_id: 30,
            provider_id: 1,
            model_name: "physical-chat".into(),
            real_model_name: Some("SECRET_UPSTREAM_NAME".into()),
            capabilities: vec!["CONVERSATION".into()],
            default_image_tool_model_id: None,
            billing_profiles: vec![CacheModelRateCardBinding {
                billing_scene: "CONVERSATION".into(),
                profile_id: 1,
                profile_version_id: 2,
                accounting_mode: AccountingMode::WalletOnly,
                rate_card_id: None,
            }],
            is_enabled: true,
            is_direct_access_enabled: false,
        }],
        logical_models: vec![41, 42]
            .into_iter()
            .map(|id| CacheLogicalModel {
                id,
                version_id: id * 10,
                name: format!("alias-{id}"),
                target_model_id: 3,
                capability_policy: "FOLLOW_TARGET".into(),
                declared_capabilities: vec![],
                is_enabled: true,
                revision: 0,
            })
            .collect(),
        logical_public_names: vec![41, 42]
            .into_iter()
            .map(|id| LogicalPublicNameEntry {
                public_name: format!("alias-{id}"),
                logical_model_id: id,
                base_name: format!("alias-{id}"),
                suffix: None,
                provenance: vec![],
            })
            .collect(),
        request_patch_variants: vec![],
    };
    catalog.logical_public_names.push(LogicalPublicNameEntry {
        public_name: "alias-41-fast".into(),
        logical_model_id: 41,
        base_name: "alias-41".into(),
        suffix: Some("fast".into()),
        provenance: vec![],
    });
    let access = GroupAccessSnapshot {
        groups: vec![UserGroup {
            state: UserGroupState {
                id: 5,
                name: "member".into(),
                description: None,
                default_action: GroupAction::Deny,
                is_enabled: true,
                revision: 0,
                created_at: 0,
                updated_at: 0,
                deleted_at: None,
            },
            rules: [GroupRuleTarget::Model(3), GroupRuleTarget::LogicalModel(41)]
                .into_iter()
                .map(|target| GroupModelRule::try_new(GroupAction::Allow, target).unwrap())
                .collect(),
        }],
        members: vec![UserGroupMember {
            user_id: 7,
            group_id: 5,
        }],
    };
    catalog
        .logical_public_names
        .sort_by(|a, b| a.public_name.cmp(&b.public_name));
    (catalog, PublishedGroupAccessSnapshot::for_test(access, 4))
}

fn patch(id: i64, exposed: bool) -> CatalogRequestPatchVariant {
    CatalogRequestPatchVariant {
        id,
        version_id: id * 10,
        provider_id: 1,
        model_id: Some(3),
        request_contract: ApiRequestContractId::ChatCompletions,
        suffix: Some("fast".into()),
        enabled: true,
        expose_in_models: exposed,
        rules: vec![CatalogRequestPatchRule {
            variant_id: id,
            version_id: id * 10,
            ordinal: 1,
            placement: RequestPatchPlacement::Header,
            target: "x-static-test".into(),
            operation: RequestPatchOperation::Set,
            value_json: Some("\"value\"".into()),
            description: None,
            created_at: 1,
            updated_at: 1,
        }],
    }
}
fn get(
    c: &CacheModelsCatalog,
    a: &PublishedGroupAccessSnapshot,
    name: &str,
) -> Option<SelfModelConnection> {
    build_connection(c, a, 7, name, 1_000)
}

#[test]
fn native_connection_has_exact_seven_fields_and_retains_business_and_sdk_versions() {
    let (catalog, access) = fixture();
    let value = serde_json::to_value(get(&catalog, &access, "alias-41").unwrap()).unwrap();
    let keys = |value: &serde_json::Value| {
        value
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert_eq!(
        keys(&value),
        [
            "name",
            "base_name",
            "suffix",
            "identity",
            "versions",
            "as_of_ms",
            "cells"
        ]
        .map(String::from)
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>()
    );
    assert_eq!(
        keys(&value["versions"]),
        [
            "provider",
            "physical_model",
            "logical_model",
            "group_access"
        ]
        .map(String::from)
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>()
    );
    assert!(!value["cells"].as_array().unwrap().is_empty());
    for cell in value["cells"].as_array().unwrap() {
        assert!(matches!(
            cell["sdk_api_version"].as_str(),
            Some("v1" | "v1beta")
        ));
        assert_eq!(cell["body_planning_required"], true);
    }
}

#[test]
fn names_authorize_independently_and_logical_allow_passes_only_silent_denial() {
    let (mut c, mut a) = fixture();
    c.models[0].is_direct_access_enabled = true;
    a.groups[0].rules.remove(0);
    let result = get(&c, &a, "alias-41").unwrap();
    assert_eq!(result.identity, "LOGICAL");
    assert_eq!(result.versions.group_access, a.access_state_id.to_string());
    assert_eq!(result.cells.len(), 4);
    assert!(get(&c, &a, "provider/physical-chat").is_none());
    assert!(get(&c, &a, "alias-42").is_none());
    for target in [GroupRuleTarget::Provider(1), GroupRuleTarget::Model(3)] {
        let mut denied = a.clone();
        denied.groups[0]
            .rules
            .push(GroupModelRule::try_new(GroupAction::Deny, target).unwrap());
        assert!(get(&c, &denied, "alias-41").is_none());
    }
    a.groups[0].rules =
        vec![GroupModelRule::try_new(GroupAction::Allow, GroupRuleTarget::Model(3)).unwrap()];
    assert!(get(&c, &a, "provider/physical-chat").is_some());
    assert!(get(&c, &a, "alias-41").is_none());
    assert!(build_connection(&c, &a, 8, "provider/physical-chat", 0).is_none());
    let text = serde_json::to_string(&result).unwrap();
    for secret in [
        "SECRET_UPSTREAM_NAME",
        "api_key",
        "channel_config",
        "base_url",
        "credential",
        "wallet",
    ] {
        assert!(!text.contains(secret), "{text}");
    }
}
#[test]
fn explicit_logical_capabilities_do_not_borrow_the_physical_rows_cells() {
    let (mut c, a) = fixture();
    c.models[0].is_direct_access_enabled = true;
    c.models[0].capabilities.extend([
        "IMAGE_GENERATION".into(),
        "IMAGE_EDIT".into(),
        "EMBEDDING".into(),
    ]);
    c.logical_models[0].capability_policy = "ALLOW_ONLY".into();
    c.logical_models[0].declared_capabilities = vec!["EMBEDDING".into()];
    let physical = get(&c, &a, "provider/physical-chat").unwrap();
    assert_eq!(physical.cells.len(), 7);
    let logical = get(&c, &a, "alias-41").unwrap();
    assert_eq!(logical.cells.len(), 1);
    assert_eq!(logical.cells[0].operation, RequestOperation::Embedding);
    assert!(!logical.cells[0].stream);
    assert_eq!(logical.cells[0].root_path, "/ai/openai");
}
#[test]
fn suffixes_require_exposure_and_only_expose_conversation_and_conflicts_hide_them() {
    let (mut c, a) = fixture();
    c.models[0].is_direct_access_enabled = true;
    c.models[0].capabilities.push("IMAGE_GENERATION".into());
    assert!(get(&c, &a, "alias-41-fast").is_none());
    c.request_patch_variants = vec![patch(1, false)];
    assert!(get(&c, &a, "provider/physical-chat-fast").is_none());
    c.request_patch_variants[0].expose_in_models = true;
    for name in ["alias-41-fast", "provider/physical-chat-fast"] {
        let result = get(&c, &a, name).unwrap();
        assert_eq!(result.suffix.as_deref(), Some("fast"));
        assert_eq!(result.cells.len(), 4);
        assert!(
            result
                .cells
                .iter()
                .all(|c| c.operation == RequestOperation::Conversation && c.stream)
        );
    }
    let mut conflicting = patch(2, true);
    conflicting.model_id = None;
    conflicting.rules[0].placement = RequestPatchPlacement::Body;
    conflicting.rules[0].target = "/metadata".into();
    conflicting.rules[0].value_json = Some("{}".into());
    c.request_patch_variants[0].rules[0].placement = RequestPatchPlacement::Body;
    c.request_patch_variants[0].rules[0].target = "/metadata/fast".into();
    c.request_patch_variants.push(conflicting);
    assert!(get(&c, &a, "alias-41-fast").is_none());
    assert!(get(&c, &a, "provider/physical-chat-fast").is_none());
}
#[test]
fn exact_direct_name_precedes_suffix_and_nested_unicode_models_resolve() {
    let (mut c, a) = fixture();
    c.models[0].is_direct_access_enabled = true;
    c.request_patch_variants = vec![patch(1, true)];
    let mut exact = c.models[0].clone();
    exact.id = 4;
    exact.version_id = 40;
    exact.model_name = "physical-chat-fast".into();
    exact.capabilities = vec!["EMBEDDING".into()];
    c.models.push(exact);
    let mut access = a.clone();
    access.groups[0].state.default_action = GroupAction::Allow;
    let result = get(&c, &access, "provider/physical-chat-fast").unwrap();
    assert!(result.suffix.is_none());
    assert_eq!(result.cells[0].operation, RequestOperation::Embedding);
    c.models[0].model_name = "org/中文-v1".into();
    assert_eq!(
        get(&c, &a, "provider/org/中文-v1").unwrap().name,
        "provider/org/中文-v1"
    );
}
#[test]
fn count_tokens_uses_executable_cells_and_native_gemini_images_do_not_enable_streaming_bridge() {
    let (mut c, a) = fixture();
    c.models[0].is_direct_access_enabled = true;
    c.providers[0].channel_type = ChannelType::Gemini;
    c.providers[0].channel_config =
        ChannelConfig::Gemini(KnownApiRootConfig::for_channel(ChannelType::Gemini));
    c.models[0].capabilities.extend([
        "COUNT_TOKENS".into(),
        "IMAGE_GENERATION".into(),
        "IMAGE_EDIT".into(),
        "CONVERSATION_IMAGE_OUTPUT".into(),
    ]);
    let result = get(&c, &a, "alias-41").unwrap();
    assert_eq!(result.cells.len(), 7);
    let count = result
        .cells
        .iter()
        .find(|c| c.operation == RequestOperation::CountTokens)
        .unwrap();
    assert_eq!(count.protocol, DownstreamProtocol::Gemini);
    assert!(count.non_stream);
    assert!(!count.stream);
    for cell in result.cells.iter().filter(|c| {
        matches!(
            c.operation,
            RequestOperation::ImageGeneration | RequestOperation::ImageEdit
        )
    }) {
        assert_eq!(cell.protocol, DownstreamProtocol::Openai);
        assert!(cell.non_stream);
        assert!(!cell.stream);
    }
    let gemini = result
        .cells
        .iter()
        .find(|c| {
            c.protocol == DownstreamProtocol::Gemini
                && c.operation == RequestOperation::Conversation
        })
        .unwrap();
    assert_eq!(gemini.shapes.len(), 2);
    assert_eq!(gemini.shapes[1].kind, ConnectionShapeKind::GeminiImage);
    assert!(
        result
            .cells
            .iter()
            .filter(|c| c.protocol != DownstreamProtocol::Gemini)
            .all(|c| c
                .shapes
                .iter()
                .all(|s| s.kind != ConnectionShapeKind::GeminiImage))
    );
    c.models[0].capabilities = vec!["COUNT_TOKENS".into()];
    let only = get(&c, &a, "alias-41").unwrap();
    assert_eq!(only.cells.len(), 1);
    assert!(
        super::super::catalog::build_visible_model_rows(&c, &a, 7)
            .iter()
            .all(|r| r.logical_names.is_empty())
    );
}
#[test]
fn disablement_and_catalog_or_group_changes_are_observed_without_cached_capabilities() {
    for disabled in ["provider", "model", "logical"] {
        let (mut c, a) = fixture();
        assert!(get(&c, &a, "alias-41").is_some());
        match disabled {
            "provider" => c.providers[0].is_enabled = false,
            "model" => c.models[0].is_enabled = false,
            _ => c.logical_models[0].is_enabled = false,
        }
        assert!(get(&c, &a, "alias-41").is_none());
    }
    let (c, mut a) = fixture();
    a.groups[0].rules.clear();
    a.access_state_id = PublishedGroupAccessSnapshot::for_test((*a).clone(), 5).access_state_id;
    assert!(get(&c, &a, "alias-41").is_none());
}
#[test]
fn fixed_connection_routes_are_actual_published_unversioned_and_sdk_alias_routes() {
    use crate::proxy::endpoint_contract::{
        EntryKind, HttpMethod, ProtocolPolicy, RouteVersion, published_routes,
    };
    let routes = published_routes();
    for spec in CONNECTION_ROUTES {
        for suffix in [Some(spec.path), spec.stream_path].into_iter().flatten() {
            for version in ["", spec.sdk_version] {
                let path = format!(
                    "{}{}{}",
                    spec.root.trim_start_matches("/ai"),
                    if version.is_empty() {
                        String::new()
                    } else {
                        format!("/{version}")
                    },
                    suffix.replace("{model}", "{id}")
                );
                assert!(
                    routes.iter().any(|r| r.path == path
                        && r.protocol_policy == ProtocolPolicy::Fixed(spec.protocol)
                        && r.method == HttpMethod::Post
                        && r.operation.business_operation() == Some(spec.operation)),
                    "{path}"
                );
            }
        }
    }
    for route in &routes {
        if route.version != RouteVersion::Unversioned || route.entry == EntryKind::Aggregate {
            continue;
        }
        let (ProtocolPolicy::Fixed(protocol), Some(operation)) =
            (route.protocol_policy, route.operation.business_operation())
        else {
            continue;
        };
        assert!(
            CONNECTION_ROUTES
                .iter()
                .any(|c| c.protocol == protocol && c.operation == operation),
            "missing public route: {}",
            route.path
        );
    }
    assert_eq!(CONNECTION_ROUTES.len(), 9);
}

#[test]
fn native_image_shape_requires_both_explicit_capability_and_generate_content_contract() {
    let (mut c, a) = fixture();
    c.models[0]
        .capabilities
        .push("CONVERSATION_IMAGE_OUTPUT".into());
    assert!(
        get(&c, &a, "alias-41")
            .unwrap()
            .cells
            .iter()
            .all(|c| c.shapes.len() == 1)
    );
    c.providers[0].channel_type = ChannelType::Gemini;
    c.providers[0].channel_config =
        ChannelConfig::Gemini(KnownApiRootConfig::for_channel(ChannelType::Gemini));
    c.models[0]
        .capabilities
        .retain(|v| v != "CONVERSATION_IMAGE_OUTPUT");
    assert!(
        get(&c, &a, "alias-41")
            .unwrap()
            .cells
            .iter()
            .all(|c| c.shapes.len() == 1)
    );
}
#[test]
fn image_streaming_uses_the_selected_static_contract_instead_of_conversation_stream_support() {
    let (mut c, a) = fixture();
    c.models[0]
        .capabilities
        .extend(["IMAGE_GENERATION".into(), "IMAGE_EDIT".into()]);
    let openai = get(&c, &a, "alias-41").unwrap();
    assert!(
        openai
            .cells
            .iter()
            .filter(|c| c.operation == RequestOperation::ImageGeneration
                || c.operation == RequestOperation::ImageEdit)
            .all(|c| c.stream)
    );
    c.providers[0].channel_type = ChannelType::Xai;
    c.providers[0].channel_config =
        ChannelConfig::Xai(KnownApiRootConfig::for_channel(ChannelType::Xai));
    let xai = get(&c, &a, "alias-41").unwrap();
    assert!(
        xai.cells
            .iter()
            .filter(|c| c.operation == RequestOperation::Conversation)
            .all(|c| c.stream)
    );
    assert!(
        xai.cells
            .iter()
            .filter(|c| c.operation == RequestOperation::ImageGeneration
                || c.operation == RequestOperation::ImageEdit)
            .all(|c| c.non_stream && !c.stream)
    );
}

#[test]
fn newapi_declared_count_tokens_does_not_invent_an_api_and_utilities_remain_nonstream() {
    let (mut c, a) = fixture();
    c.providers[0].channel_type = ChannelType::NewApi;
    c.providers[0].channel_config =
        ChannelConfig::NewApi(cyder_domain::channel::DeploymentRootConfig {
            base_url: "http://127.0.0.1:9/saved".into(),
            use_proxy: false,
            generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                ChannelType::NewApi,
            ),
        });
    c.models[0].capabilities = [
        "CONVERSATION",
        "IMAGE_GENERATION",
        "IMAGE_EDIT",
        "EMBEDDING",
        "RERANK",
        "COUNT_TOKENS",
        "CONVERSATION_IMAGE_OUTPUT",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    let result = get(&c, &a, "alias-41").unwrap();
    assert_eq!(result.cells.len(), 8);
    assert!(
        result
            .cells
            .iter()
            .all(|c| c.operation != RequestOperation::CountTokens)
    );
    for route in CONNECTION_ROUTES
        .iter()
        .filter(|r| r.operation != RequestOperation::CountTokens)
    {
        let cell = result
            .cells
            .iter()
            .find(|c| c.protocol == route.protocol && c.operation == route.operation)
            .unwrap();
        assert!(cell.non_stream);
        if matches!(
            cell.operation,
            RequestOperation::Embedding | RequestOperation::Rerank | RequestOperation::CountTokens
        ) {
            assert!(!cell.stream);
            assert!(cell.stream_path.is_none());
        }
    }
    let rerank = result
        .cells
        .iter()
        .find(|c| c.operation == RequestOperation::Rerank)
        .unwrap();
    assert_eq!(rerank.path, "/rerank");
    assert_eq!(rerank.shapes[0].kind, ConnectionShapeKind::TextDocuments);
}
