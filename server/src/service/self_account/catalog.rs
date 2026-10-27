//! Session-scoped public model directory. A row is built from one immutable
//! Catalog snapshot and one trusted group-access lease.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::Utc;
use cyder_database::user_group::GroupAccessSnapshot;
use cyder_domain::{
    enums::{DownstreamProtocol, RequestOperation},
    logical_model::AvailabilityCellKey,
    model::BillingScene,
    user_group::{ModelAccessTarget, PhysicalModelIdentity, evaluate_user_model_access},
};
use serde::Serialize;

use crate::service::{
    cache::types::{CacheModel, CacheModelsCatalog},
    channel_planner::{StaticChannelApiInput, evaluate_static_channel_apis},
    model_availability::{
        DirectModelDirectoryInput, ModelAvailabilityInput, evaluate_model_availability,
        is_direct_model_directory_visible,
    },
};

use super::records::SelfRecordOption;
use super::{SelfAccountError, SelfAccountService, SelfSubject};

#[derive(Clone, Debug)]
pub(crate) struct SelfModelQuery {
    pub search: Option<String>,
    pub provider_ids: Vec<i64>,
    pub billing: Option<ModelBillingClass>,
    pub only_logical: bool,
    pub limit: i64,
    pub offset: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ModelBillingClass {
    Free,
    Paid,
    Unknown,
}

impl ModelBillingClass {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "FREE" => Some(Self::Free),
            "PAID" => Some(Self::Paid),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfModelScene {
    pub scene: BillingScene,
    pub status: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfModelRow {
    pub provider_id: i64,
    pub provider_key: String,
    pub provider_name: String,
    pub model_id: i64,
    pub model_name: String,
    pub direct_name: Option<String>,
    pub direct_names: Vec<String>,
    pub logical_names: Vec<String>,
    pub billing: ModelBillingClass,
    pub scenes: Vec<SelfModelScene>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfProviderOption {
    pub id: i64,
    pub key: String,
    pub name: String,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfModelPage {
    pub items: Vec<SelfModelRow>,
    pub total: usize,
    pub limit: i64,
    pub offset: i64,
    pub providers: Vec<SelfProviderOption>,
    pub access_state_id: String,
}

impl SelfAccountService {
    pub(super) async fn current_record_model_options(
        &self,
        subject: &SelfSubject,
        search: &str,
    ) -> Result<Vec<SelfRecordOption>, SelfAccountError> {
        let lease = self
            .model_access
            .trusted_lease()
            .await
            .map_err(|_| SelfAccountError::Unavailable)?;
        let catalog = self
            .catalog
            .get_models_catalog()
            .await
            .map_err(|_| SelfAccountError::Unavailable)?;
        Ok(build_record_model_options(
            &catalog,
            lease.snapshot(),
            subject.user_id(),
            search,
        ))
    }

    pub(crate) async fn list_models(
        &self,
        subject: &SelfSubject,
        query: SelfModelQuery,
    ) -> Result<SelfModelPage, SelfAccountError> {
        if !(1..=100).contains(&query.limit)
            || query.offset < 0
            || query.provider_ids.len() > 100
            || query.provider_ids.iter().any(|id| *id <= 0)
            || query.search.as_ref().is_some_and(|value| value.len() > 100)
        {
            return Err(SelfAccountError::Invalid);
        }
        let (rows, revision) = self.visible_model_rows(subject).await?;
        let mut providers = BTreeMap::<i64, SelfProviderOption>::new();
        for row in &rows {
            providers
                .entry(row.provider_id)
                .or_insert_with(|| SelfProviderOption {
                    id: row.provider_id,
                    key: row.provider_key.clone(),
                    name: row.provider_name.clone(),
                });
        }
        let search = query
            .search
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .to_lowercase();
        let filtered = rows
            .into_iter()
            .filter(|row| {
                (query.provider_ids.is_empty() || query.provider_ids.contains(&row.provider_id))
                    && query.billing.is_none_or(|billing| row.billing == billing)
                    && (!query.only_logical || !row.logical_names.is_empty())
                    && (search.is_empty()
                        || row.provider_name.to_lowercase().contains(&search)
                        || row.provider_key.to_lowercase().contains(&search)
                        || row.model_name.to_lowercase().contains(&search)
                        || row
                            .logical_names
                            .iter()
                            .any(|name| name.to_lowercase().contains(&search)))
            })
            .collect::<Vec<_>>();
        let total = filtered.len();
        let items = filtered
            .into_iter()
            .skip(query.offset as usize)
            .take(query.limit as usize)
            .collect();
        Ok(SelfModelPage {
            items,
            total,
            limit: query.limit,
            offset: query.offset,
            providers: providers.into_values().collect(),
            access_state_id: revision.to_string(),
        })
    }

    pub(super) async fn visible_model_rows(
        &self,
        subject: &SelfSubject,
    ) -> Result<
        (
            Vec<SelfModelRow>,
            crate::service::user_model_access::AccessStateId,
        ),
        SelfAccountError,
    > {
        let lease = self
            .model_access
            .trusted_lease()
            .await
            .map_err(|_| SelfAccountError::Unavailable)?;
        let catalog = self
            .catalog
            .get_models_catalog()
            .await
            .map_err(|_| SelfAccountError::Unavailable)?;
        let rows = build_visible_model_rows(&catalog, lease.snapshot(), subject.user_id());
        Ok((rows, lease.access_state_id()))
    }
}

fn build_record_model_options(
    catalog: &CacheModelsCatalog,
    access: &GroupAccessSnapshot,
    user_id: i64,
    search: &str,
) -> Vec<SelfRecordOption> {
    let rows = build_visible_model_rows(catalog, access, user_id);
    let search = search.trim().to_lowercase();
    let matches = |name: &str| name.to_lowercase().contains(&search);
    let visible_names = rows
        .iter()
        .flat_map(|row| &row.logical_names)
        .collect::<BTreeSet<_>>();
    let mut options = rows
        .iter()
        .filter(|row| {
            row.direct_name.is_some()
                && (matches(&row.model_name)
                    || matches(&row.provider_name)
                    || matches(&row.provider_key))
        })
        .map(|row| SelfRecordOption {
            kind: "PHYSICAL".into(),
            id: row.model_id.to_string(),
            name: row.model_name.clone(),
            provider_id: Some(row.provider_id.to_string()),
            provider_name: Some(row.provider_name.clone()),
        })
        .collect::<Vec<_>>();
    let logical_by_id = catalog
        .logical_models
        .iter()
        .map(|model| (model.id, model))
        .collect::<HashMap<_, _>>();
    let mut logical_options = BTreeMap::new();
    for name in &catalog.logical_public_names {
        if !visible_names.contains(&name.public_name) || !matches(&name.public_name) {
            continue;
        }
        if let Some(logical) = logical_by_id.get(&name.logical_model_id) {
            logical_options
                .entry(logical.id)
                .or_insert_with(|| SelfRecordOption {
                    kind: "LOGICAL".into(),
                    id: logical.id.to_string(),
                    name: logical.name.clone(),
                    provider_id: None,
                    provider_name: None,
                });
        }
    }
    options.extend(logical_options.into_values());
    options.sort_by_cached_key(|option| {
        (
            option.name.to_lowercase(),
            option.kind.clone(),
            option.id.clone(),
        )
    });
    options
}

pub(super) fn build_visible_model_rows(
    catalog: &CacheModelsCatalog,
    access: &GroupAccessSnapshot,
    user_id: i64,
) -> Vec<SelfModelRow> {
    let providers_by_id = catalog
        .providers
        .iter()
        .map(|value| (value.id, value))
        .collect::<HashMap<_, _>>();
    let models_by_id = catalog
        .models
        .iter()
        .map(|value| (value.id, value))
        .collect::<HashMap<_, _>>();
    let logical_by_id = catalog
        .logical_models
        .iter()
        .map(|value| (value.id, value))
        .collect::<HashMap<_, _>>();
    let mut rows = BTreeMap::<i64, (SelfModelRow, BTreeSet<BillingScene>)>::new();
    for model in catalog.models.iter().filter(|model| model.is_enabled) {
        let Some(provider) = providers_by_id
            .get(&model.provider_id)
            .copied()
            .filter(|provider| provider.is_enabled)
        else {
            continue;
        };
        let Ok(physical) = PhysicalModelIdentity::try_new(provider.id, model.id) else {
            continue;
        };
        let direct_allowed = evaluate_user_model_access(
            user_id,
            &access.members,
            &access.groups,
            ModelAccessTarget::Direct(physical),
        )
        .is_allowed();
        let mut direct_scenes = BTreeSet::new();
        if direct_allowed && model.is_direct_access_enabled {
            for operation in RequestOperation::ALL {
                if !model.supports_operation(operation) {
                    continue;
                }
                if !DownstreamProtocol::ALL
                    .iter()
                    .any(|protocol| AvailabilityCellKey::try_new(*protocol, operation).is_ok())
                {
                    continue;
                }
                if evaluate_static_channel_apis(StaticChannelApiInput {
                    provider,
                    model,
                    request_patch_variants: &catalog.request_patch_variants,
                    requested_patch_suffix: None,
                    operation,
                    is_stream: false,
                })
                .is_ok()
                {
                    if let Some(scene) = BillingScene::for_operation(operation) {
                        direct_scenes.insert(scene);
                    }
                }
            }
        }
        if direct_scenes.is_empty() {
            continue;
        }
        let row = SelfModelRow {
            provider_id: provider.id,
            provider_key: provider.provider_key.clone(),
            provider_name: provider.name.clone(),
            model_id: model.id,
            model_name: model.model_name.clone(),
            direct_name: Some(format!("{}/{}", provider.provider_key, model.model_name)),
            direct_names: direct_public_names(catalog, provider, model),
            logical_names: Vec::new(),
            billing: ModelBillingClass::Free,
            scenes: Vec::new(),
        };
        rows.insert(model.id, (row, direct_scenes));
    }
    let now = Utc::now().timestamp_millis();
    for public_name in &catalog.logical_public_names {
        let Some(logical) = logical_by_id.get(&public_name.logical_model_id).copied() else {
            continue;
        };
        let Some(model) = models_by_id
            .get(&logical.target_model_id)
            .copied()
            .filter(|model| model.is_enabled)
        else {
            continue;
        };
        let Some(provider) = providers_by_id
            .get(&model.provider_id)
            .copied()
            .filter(|provider| provider.is_enabled)
        else {
            continue;
        };
        let Ok(physical) = PhysicalModelIdentity::try_new(provider.id, model.id) else {
            continue;
        };
        let Ok(target) = ModelAccessTarget::logical(logical.id, physical) else {
            continue;
        };
        if !evaluate_user_model_access(user_id, &access.members, &access.groups, target)
            .is_allowed()
        {
            continue;
        }
        let scenes = logical_visible_scenes(&catalog, public_name, model, now);
        if scenes.is_empty() {
            continue;
        }
        let (row, visible_scenes) = rows.entry(model.id).or_insert_with(|| {
            (
                SelfModelRow {
                    provider_id: provider.id,
                    provider_key: provider.provider_key.clone(),
                    provider_name: provider.name.clone(),
                    model_id: model.id,
                    model_name: model.model_name.clone(),
                    direct_name: None,
                    direct_names: Vec::new(),
                    logical_names: Vec::new(),
                    billing: ModelBillingClass::Free,
                    scenes: Vec::new(),
                },
                BTreeSet::new(),
            )
        });
        row.logical_names.push(public_name.public_name.clone());
        visible_scenes.extend(scenes);
    }
    let mut result = rows
        .into_values()
        .map(|(mut row, scenes)| {
            let model = models_by_id
                .get(&row.model_id)
                .copied()
                .expect("row originated in Catalog");
            row.logical_names.sort();
            row.logical_names.dedup();
            row.scenes = scenes
                .into_iter()
                .map(|scene| {
                    let profile = model.billing_profile(scene);
                    let status = match profile {
                        None => "FREE",
                        Some(profile) if !profile.accounting_mode.requires_wallet() => "FREE",
                        Some(profile) if profile.rate_card_id.is_none() => "PRICE_UNAVAILABLE",
                        Some(_) => "METERED",
                    };
                    SelfModelScene { scene, status }
                })
                .collect();
            if row.scenes.iter().any(|scene| {
                scene.status == "METERED"
                    || (scene.status == "PRICE_UNAVAILABLE"
                        && model
                            .billing_profile(scene.scene)
                            .is_some_and(|profile| profile.accounting_mode.requires_wallet()))
            }) {
                row.billing = ModelBillingClass::Paid;
            } else if row
                .scenes
                .iter()
                .any(|scene| scene.status == "PRICE_UNAVAILABLE")
            {
                row.billing = ModelBillingClass::Unknown;
            }
            row
        })
        .collect::<Vec<_>>();
    result.sort_by(|left, right| {
        left.provider_name
            .cmp(&right.provider_name)
            .then_with(|| left.model_name.cmp(&right.model_name))
            .then_with(|| left.model_id.cmp(&right.model_id))
    });
    result
}

fn direct_public_names(
    catalog: &CacheModelsCatalog,
    provider: &crate::service::cache::types::CacheProvider,
    model: &CacheModel,
) -> Vec<String> {
    let mut names = BTreeSet::new();
    names.insert(format!("{}/{}", provider.provider_key, model.model_name));
    for suffix in catalog
        .request_patch_variants
        .iter()
        .filter(|variant| {
            variant.provider_id == provider.id
                && (variant.model_id.is_none() || variant.model_id == Some(model.id))
        })
        .filter_map(|variant| variant.suffix.as_deref())
    {
        if DownstreamProtocol::ALL.iter().any(|protocol| {
            is_direct_model_directory_visible(DirectModelDirectoryInput {
                catalog,
                provider,
                model,
                downstream_protocol: *protocol,
                requested_patch_suffix: Some(suffix),
            })
        }) {
            names.insert(format!(
                "{}/{}-{}",
                provider.provider_key, model.model_name, suffix
            ));
        }
    }
    names.into_iter().collect()
}

fn logical_visible_scenes(
    catalog: &CacheModelsCatalog,
    public_name: &cyder_domain::logical_model::LogicalPublicNameEntry,
    model: &CacheModel,
    now_ms: i64,
) -> BTreeSet<BillingScene> {
    let mut scenes = BTreeSet::new();
    for protocol in DownstreamProtocol::ALL {
        for operation in RequestOperation::ALL {
            if !model.supports_operation(operation) {
                continue;
            }
            let Ok(cell) = AvailabilityCellKey::try_new(protocol, operation) else {
                continue;
            };
            let Ok(evaluation) = evaluate_model_availability(ModelAvailabilityInput {
                catalog,
                public_name,
                cell,
                api_key: None,
                group_access: None,
                now_ms,
            }) else {
                continue;
            };
            if evaluation.cell.directory_visible {
                if let Some(scene) = BillingScene::for_operation(operation) {
                    scenes.insert(scene);
                }
            }
        }
    }
    scenes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::cache::types::{
        CacheLogicalModel, CacheModelRateCardBinding, CacheProvider,
    };
    use cyder_domain::{
        channel::{
            CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelConfig, ChannelType, KnownApiRootConfig,
        },
        cost::accounting::AccountingMode,
        enums::ProviderApiKeyMode,
        logical_model::LogicalPublicNameEntry,
        user_group::{
            GroupAction, GroupModelRule, GroupRuleTarget, UserGroup, UserGroupMember,
            UserGroupState,
        },
    };

    fn fixture() -> (CacheModelsCatalog, GroupAccessSnapshot) {
        let mut catalog = CacheModelsCatalog {
            providers: vec![CacheProvider {
                id: 1,
                version_id: 10,
                provider_key: "provider".into(),
                name: "Visible Provider".into(),
                provider_api_key_mode: ProviderApiKeyMode::Queue,
                channel_type: ChannelType::Openai,
                config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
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
        (catalog, access)
    }

    #[test]
    fn logical_only_row_hides_unauthorized_alias_and_upstream_name() {
        let (mut catalog, mut access) = fixture();
        catalog.models[0].is_direct_access_enabled = true;
        access.groups[0].rules.remove(0);
        let rows = build_visible_model_rows(&catalog, &access, 7);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].direct_name, None);
        assert!(rows[0].direct_names.is_empty());
        assert_eq!(rows[0].logical_names, vec!["alias-41"]);
        assert_eq!(rows[0].billing, ModelBillingClass::Paid);
        assert_eq!(rows[0].scenes[0].status, "PRICE_UNAVAILABLE");
        let serialized = serde_json::to_string(&rows).unwrap();
        assert!(!serialized.contains("SECRET_UPSTREAM_NAME"));
        assert!(!serialized.contains("alias-42"));
        assert!(build_visible_model_rows(&catalog, &access, 8).is_empty());
    }

    #[test]
    fn record_options_include_unused_current_models_and_only_authorized_logical_identities() {
        let (mut catalog, access) = fixture();
        catalog.models[0].is_direct_access_enabled = true;
        let options = build_record_model_options(&catalog, &access, 7, "");
        assert_eq!(options.len(), 2);
        let physical = options
            .iter()
            .find(|option| option.kind == "PHYSICAL")
            .unwrap();
        assert_eq!(physical.id, "3");
        assert_eq!(physical.name, "physical-chat");
        assert_eq!(physical.provider_id.as_deref(), Some("1"));
        let logical = options
            .iter()
            .find(|option| option.kind == "LOGICAL")
            .unwrap();
        assert_eq!(logical.id, "41");
        assert_eq!(logical.name, "alias-41");
        assert!(logical.provider_id.is_none());
        assert_eq!(
            build_record_model_options(&catalog, &access, 7, "VISIBLE PROVIDER").len(),
            1
        );
        assert_eq!(
            build_record_model_options(&catalog, &access, 7, "alias-41").len(),
            1
        );
        assert!(build_record_model_options(&catalog, &access, 7, "alias-42").is_empty());
        assert!(build_record_model_options(&catalog, &access, 8, "").is_empty());
        assert!(
            !serde_json::to_string(&options)
                .unwrap()
                .contains("SECRET_UPSTREAM_NAME")
        );
    }

    #[test]
    fn record_directory_is_complete_beyond_the_history_page_limit() {
        let (mut catalog, mut access) = fixture();
        catalog.logical_public_names.clear();
        access.groups[0].rules.clear();
        access.groups[0].state.default_action = GroupAction::Allow;
        let mut model = catalog.models[0].clone();
        model.is_direct_access_enabled = true;
        catalog.models = (1..=125)
            .map(|id| {
                let mut model = model.clone();
                model.id = id;
                model.model_name = format!("unused-{id}");
                model
            })
            .collect();
        assert_eq!(
            build_record_model_options(&catalog, &access, 7, "").len(),
            125
        );
    }

    #[test]
    fn record_directory_respects_logical_only_grants_denies_and_disabled_targets() {
        let (mut catalog, mut access) = fixture();
        catalog.models[0].is_direct_access_enabled = true;
        access.groups[0].rules.remove(0);
        let options = build_record_model_options(&catalog, &access, 7, "");
        assert_eq!(options.len(), 1);
        assert_eq!(options[0].kind, "LOGICAL");
        assert_eq!(options[0].id, "41");
        access.groups[0]
            .rules
            .push(GroupModelRule::try_new(GroupAction::Deny, GroupRuleTarget::Model(3)).unwrap());
        assert!(build_record_model_options(&catalog, &access, 7, "").is_empty());
        for disabled in ["provider", "model", "logical"] {
            let (mut catalog, access) = fixture();
            match disabled {
                "provider" => catalog.providers[0].is_enabled = false,
                "model" => catalog.models[0].is_enabled = false,
                "logical" => catalog.logical_models[0].is_enabled = false,
                _ => unreachable!(),
            }
            assert!(
                build_record_model_options(&catalog, &access, 7, "").is_empty(),
                "{disabled}"
            );
        }
    }

    #[test]
    fn physical_deny_removes_logical_row_despite_logical_allow() {
        let (catalog, mut access) = fixture();
        access.groups[0].rules[0].effect = GroupAction::Deny;
        assert!(build_visible_model_rows(&catalog, &access, 7).is_empty());
    }

    #[test]
    fn non_wallet_modes_without_a_card_are_free_in_personal_models() {
        for mode in [AccountingMode::ValuationOnly, AccountingMode::CostOnly] {
            let (mut catalog, access) = fixture();
            catalog.models[0].billing_profiles[0].accounting_mode = mode;
            catalog.models[0].billing_profiles[0].rate_card_id = None;
            let rows = build_visible_model_rows(&catalog, &access, 7);
            assert_eq!(rows[0].billing, ModelBillingClass::Free);
            assert_eq!(rows[0].scenes[0].status, "FREE");
        }
    }

    #[test]
    fn missing_main_profile_is_free_and_a_priced_tool_does_not_change_main_wallet_class() {
        let (mut catalog, access) = fixture();
        catalog.models[0].billing_profiles.clear();
        let rows = build_visible_model_rows(&catalog, &access, 7);
        assert_eq!(rows[0].billing, ModelBillingClass::Free);
        assert_eq!(rows[0].scenes[0].status, "FREE");
        let (mut catalog, access) = fixture();
        catalog.models[0].billing_profiles[0].accounting_mode = AccountingMode::CostOnly;
        catalog.models[0].default_image_tool_model_id = Some(4);
        let mut tool = catalog.models[0].clone();
        tool.id = 4;
        tool.version_id = 40;
        tool.capabilities = vec!["HOSTED_IMAGE_TOOL".into()];
        tool.billing_profiles[0].billing_scene = "HOSTED_IMAGE_TOOL".into();
        tool.billing_profiles[0].accounting_mode = AccountingMode::WalletOnly;
        tool.billing_profiles[0].rate_card_id = Some(99);
        tool.default_image_tool_model_id = None;
        catalog.models.push(tool);
        let rows = build_visible_model_rows(&catalog, &access, 7);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].billing, ModelBillingClass::Free);
        assert_eq!(rows[0].scenes[0].status, "FREE");
        assert_eq!(rows[0].scenes.len(), 1);
        assert_eq!(rows[0].scenes[0].scene, BillingScene::Conversation);
    }

    #[test]
    fn logical_passthrough_keeps_provider_model_and_logical_enablement_gates() {
        for disabled in ["provider", "model", "logical"] {
            let (mut catalog, mut access) = fixture();
            access.groups[0].rules.remove(0);
            match disabled {
                "provider" => catalog.providers[0].is_enabled = false,
                "model" => catalog.models[0].is_enabled = false,
                "logical" => catalog.logical_models[0].is_enabled = false,
                _ => unreachable!(),
            }
            assert!(
                build_visible_model_rows(&catalog, &access, 7).is_empty(),
                "{disabled}"
            );
        }
    }
}
