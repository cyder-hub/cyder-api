use super::*;
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AssociationReference {
    Root,
    Related,
    Version {
        version_kind: VersionKind,
        id: EntityId,
    },
    WalletAdjustment {
        adjustment_receipt_id: uuid::Uuid,
        transaction_id: Option<EntityId>,
    },
    PlanGrant {
        cycle_id: EntityId,
        transaction_id: Option<EntityId>,
    },
    ManualFx {
        fact_id: EntityId,
    },
}
#[derive(Clone, Debug, Serialize)]
pub struct OperationAssociation {
    pub target: RecordTarget,
    pub reference: AssociationReference,
    /// Current label for roots; exact saved-version label for Version references.
    pub name: Option<String>,
    pub available: bool,
    pub href: Option<String>,
    #[serde(skip)]
    pub(super) membership_selector: bool,
}
impl OperationAssociation {
    pub(super) fn root(target: RecordTarget) -> Self {
        Self {
            target,
            reference: AssociationReference::Root,
            name: None,
            available: false,
            href: None,
            membership_selector: false,
        }
    }
}
fn related(values: &mut Vec<OperationAssociation>, kind: TargetKind, id: EntityId) {
    let mut value = OperationAssociation::root(RecordTarget { kind, id: Some(id) });
    value.reference = AssociationReference::Related;
    values.push(value);
}
pub(super) fn associations(record: &OperationRecordInput) -> Vec<OperationAssociation> {
    let mut root = OperationAssociation::root(RecordTarget {
        kind: record.target_kind,
        id: record.target_id,
    });
    root.membership_selector = record.operation_kind == OperationKind::UserGroupMembersReplace;
    let mut values = vec![root];
    let mut changes = Vec::new();
    match &record.detail_json.content {
        RecordContent::Applied { changes: c, .. } => changes.push((values[0].target, c)),
        RecordContent::Unknown {
            known_changes: Some(c),
            ..
        } => changes.push((values[0].target, c)),
        RecordContent::Batch { items } => {
            for item in items {
                let mut value = OperationAssociation::root(item.target);
                value.reference = AssociationReference::Related;
                values.push(value);
                match &item.outcome {
                    BatchItemOutcome::Applied { changes: c, .. }
                    | BatchItemOutcome::Unknown {
                        known_changes: Some(c),
                        ..
                    } => changes.push((item.target, c)),
                    _ => {}
                }
            }
        }
        _ => {}
    }
    for (target, c) in changes {
        if let Some(owner) = c.owner {
            let (kind, id) = match owner {
                RelatedOwner::Provider(id) => (TargetKind::Provider, id),
                RelatedOwner::PhysicalModel(id) => (TargetKind::PhysicalModel, id),
                RelatedOwner::User(id) => (TargetKind::User, id),
            };
            related(&mut values, kind, id);
        }
        for field in &c.fields {
            match field {
                FieldChange::DefaultGroup(change) => {
                    for id in [change.before, change.after].into_iter().flatten() {
                        related(&mut values, TargetKind::UserGroup, id);
                    }
                }
                FieldChange::DiagnosticConsumerKey(change) => {
                    for id in [change.before, change.after].into_iter().flatten() {
                        related(&mut values, TargetKind::UserKey, id);
                    }
                }
                _ => {}
            }
        }
        for set in &c.sets {
            match set {
                SetFieldChange::UserGroups(change) => {
                    for id in change.added.iter().chain(&change.removed) {
                        related(&mut values, TargetKind::UserGroup, *id);
                    }
                }
                SetFieldChange::GroupRules(change) => {
                    for rule in change.added.iter().chain(&change.removed) {
                        let mut value = OperationAssociation::root(rule.target);
                        value.reference = AssociationReference::Related;
                        values.push(value);
                    }
                }
                _ => {}
            }
        }
        for version in &c.versions {
            let (kind, ids) = match version {
                VersionReference::Advanced {
                    version_kind,
                    before,
                    after,
                } => (
                    *version_kind,
                    before.iter().copied().chain([*after]).collect::<Vec<_>>(),
                ),
                VersionReference::Retained { version_kind, id } => (*version_kind, vec![*id]),
            };
            for id in ids {
                let mut value = OperationAssociation::root(target);
                value.reference = AssociationReference::Version {
                    version_kind: kind,
                    id,
                };
                values.push(value);
            }
        }
        for financial in &c.financial {
            let mut value = OperationAssociation::root(target);
            value.reference = match financial {
                FinancialReference::WalletAdjustment {
                    adjustment_receipt_id,
                    transaction_id,
                } => AssociationReference::WalletAdjustment {
                    adjustment_receipt_id: *adjustment_receipt_id,
                    transaction_id: *transaction_id,
                },
                FinancialReference::ManualFx { fact_id } => {
                    AssociationReference::ManualFx { fact_id: *fact_id }
                }
                FinancialReference::PlanGrant {
                    cycle_id,
                    transaction_id,
                } => AssociationReference::PlanGrant {
                    cycle_id: *cycle_id,
                    transaction_id: *transaction_id,
                },
            };
            values.push(value);
        }
    }
    // Only the explicit membership target can use the six-field selector grant.
    values
}
#[derive(QueryableByName)]
pub(super) struct LookupRow {
    #[diesel(sql_type=BigInt)]
    key: i64,
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=Nullable<Text>)]
    name: Option<String>,
    #[diesel(sql_type=Nullable<BigInt>)]
    owner_id: Option<i64>,
}
fn select(table: &str, id_column: &str, name: &str, owner: &str, predicate: String) -> String {
    format!(
        "SELECT {id_column} AS id,{name} AS name,{owner} AS owner_id FROM {table} WHERE {predicate}"
    )
}
fn lookup(value: &OperationAssociation) -> Option<String> {
    let id = value.target.id.map(EntityId::get);
    match &value.reference {
        AssociationReference::Root | AssociationReference::Related => {
            let id = id?;
            let (table, key, name, owner, live) = match value.target.kind {
                TargetKind::Provider => {
                    ("provider", "id", "name", "NULL", " AND deleted_at IS NULL")
                }
                TargetKind::ProviderCredential => (
                    "provider_credential",
                    "id",
                    "NULL",
                    "provider_id",
                    " AND deleted_at IS NULL",
                ),
                TargetKind::PhysicalModel => (
                    "model",
                    "id",
                    "current_public_name",
                    "provider_id",
                    " AND deleted_at IS NULL",
                ),
                TargetKind::LogicalModel => (
                    "logical_model",
                    "id",
                    "current_public_name",
                    "NULL",
                    " AND deleted_at IS NULL",
                ),
                TargetKind::RequestPatch => (
                    "request_patch_variant",
                    "id",
                    "current_suffix",
                    "provider_id",
                    " AND deleted_at IS NULL",
                ),
                TargetKind::RateCard => (
                    "rate_card",
                    "id",
                    "name",
                    "NULL",
                    " AND archived_at IS NULL",
                ),
                TargetKind::PricingSchedule => (
                    "pricing_schedule",
                    "id",
                    "name",
                    "NULL",
                    " AND archived_at IS NULL",
                ),
                TargetKind::PricingAdjustment => {
                    ("pricing_adjustment", "id", "name", "model_id", "")
                }
                TargetKind::User => ("users", "id", "username", "NULL", ""),
                TargetKind::UserKey => ("api_key", "id", "name", "user_id", ""),
                TargetKind::UserWallet => ("credit_account", "user_id", "NULL", "user_id", ""),
                TargetKind::UserPlan => (
                    "credit_replenishment_plan",
                    "user_id",
                    "NULL",
                    "user_id",
                    "",
                ),
                TargetKind::UserGroup => (
                    "user_group",
                    "id",
                    "name",
                    "NULL",
                    " AND deleted_at IS NULL",
                ),
                _ => return None,
            };
            Some(select(table, key, name, owner, format!("{key}={id}{live}")))
        }
        AssociationReference::Version {
            version_kind,
            id: version_id,
        } => {
            let root = id?;
            let version = version_id.get();
            let (table, key, name, owner, extra) = match version_kind {
                VersionKind::Provider => (
                    "provider_version",
                    "id",
                    "NULL",
                    "provider_id",
                    String::new(),
                ),
                VersionKind::PhysicalModel => (
                    "model_version",
                    "id",
                    "public_name",
                    "model_id",
                    String::new(),
                ),
                VersionKind::ModelBillingProfile(scene) => (
                    "model_billing_profile_version v JOIN model_billing_profile p ON p.id=v.profile_id",
                    "v.id",
                    "NULL",
                    "v.model_id",
                    format!(
                        " AND p.model_id={root} AND p.billing_scene='{}'",
                        label(scene)
                    ),
                ),
                VersionKind::LogicalModel => (
                    "logical_model_version",
                    "id",
                    "public_name",
                    "logical_model_id",
                    String::new(),
                ),
                VersionKind::RequestPatch => (
                    "request_patch_variant_version",
                    "id",
                    "suffix",
                    "variant_id",
                    String::new(),
                ),
                VersionKind::RateCard => (
                    "rate_card_version",
                    "id",
                    "NULL",
                    "rate_card_id",
                    String::new(),
                ),
                VersionKind::PricingSchedule => (
                    "pricing_schedule_version",
                    "id",
                    "NULL",
                    "schedule_id",
                    String::new(),
                ),
                VersionKind::UserPlan => (
                    "credit_replenishment_plan_version",
                    "id",
                    "NULL",
                    "user_id",
                    String::new(),
                ),
            };
            Some(select(
                table,
                key,
                name,
                owner,
                format!("{key}={version} AND {owner}={root}{extra}"),
            ))
        }
        AssociationReference::WalletAdjustment {
            adjustment_receipt_id,
            transaction_id,
        } => {
            let user = id?;
            let receipt = adjustment_receipt_id.to_string();
            let tx=transaction_id.map(|v|format!(" AND EXISTS(SELECT 1 FROM credit_transaction t WHERE t.id={} AND t.user_id={user} AND t.kind IN ('MANUAL_ADD','MANUAL_DEDUCT','MANUAL_SET') AND t.adjustment_operation_id=r.operation_id)",v.get())).unwrap_or_default();
            Some(select(
                "credit_adjustment_receipt r",
                "r.user_id",
                "NULL",
                "r.user_id",
                format!("r.operation_id='{receipt}' AND r.user_id={user}{tx}"),
            ))
        }
        AssociationReference::PlanGrant {
            cycle_id,
            transaction_id,
        } => {
            let user = id?;
            let cycle = cycle_id.get();
            let tx=transaction_id.map(|v|format!(" AND EXISTS(SELECT 1 FROM credit_transaction t WHERE t.id={} AND t.user_id={user} AND t.kind='PERIODIC_GRANT' AND t.replenishment_cycle_id=c.id)",v.get())).unwrap_or_default();
            Some(select(
                "credit_replenishment_cycle c",
                "c.id",
                "NULL",
                "c.user_id",
                format!("c.id={cycle} AND c.user_id={user}{tx}"),
            ))
        }
        AssociationReference::ManualFx { fact_id } => Some(select(
            "fx_rate_fact",
            "id",
            "NULL",
            "NULL",
            format!("id={} AND source='MANUAL'", fact_id.get()),
        )),
    }
}
fn permitted(value: &OperationAssociation, scope: &OperationReadScope) -> bool {
    value.target.kind.allows_link(scope.reader().role())
        || value.membership_selector && scope.reader().role().allows(UserOperation::GroupManagement)
}
pub(super) fn lookup_queries(
    values: &[OperationAssociation],
    scope: &OperationReadScope,
) -> Vec<String> {
    values.iter().enumerate().filter(|(_,v)|permitted(v,scope)).filter_map(|(i,v)|lookup(v).map(|sql|format!("SELECT CAST({i} AS BIGINT) AS key,id,CAST(name AS TEXT) AS name,CAST(owner_id AS BIGINT) AS owner_id FROM ({sql}) resolved"))).collect()
}
pub(super) fn apply_lookups(
    values: &mut [OperationAssociation],
    rows: Vec<LookupRow>,
    scope: &OperationReadScope,
) {
    for value in values.iter_mut() {
        if value.target.kind.is_global()
            && value.target.id.is_none()
            && matches!(
                value.reference,
                AssociationReference::Root | AssociationReference::Related
            )
            && permitted(value, scope)
        {
            value.available = true;
            value.href = root_href(value.target, None, scope);
        }
    }
    for row in rows {
        let value = &mut values[row.key as usize];
        debug_assert!(row.id > 0);
        value.available = true;
        value.name = row.name;
        if matches!(
            value.reference,
            AssociationReference::Root | AssociationReference::Related
        ) {
            value.href = root_href(value.target, row.owner_id, scope);
        }
    }
}
fn root_href(
    target: RecordTarget,
    owner: Option<i64>,
    scope: &OperationReadScope,
) -> Option<String> {
    if !target.kind.allows_link(scope.reader().role()) {
        return None;
    }
    let id = target.id.map(EntityId::get);
    let path = match target.kind {
        TargetKind::Provider => format!("provider/{}", id?),
        TargetKind::ProviderCredential => format!("provider/{}#credentials", owner?),
        TargetKind::PhysicalModel => format!("model/edit/{}", id?),
        TargetKind::LogicalModel => format!("logical-model?edit={}", id?),
        TargetKind::RequestPatch => format!("provider/{}#request-patch", owner?),
        TargetKind::RateCard => format!("rate-card/edit/{}", id?),
        TargetKind::PricingSchedule => format!("pricing-schedule/{}/edit", id?),
        TargetKind::PricingAdjustment => "pricing-adjustment".into(),
        TargetKind::Fx => "fx-rate".into(),
        TargetKind::User | TargetKind::UserWallet | TargetKind::UserPlan => format!("user/{}", id?),
        TargetKind::UserKey => format!("user/{}", owner?),
        TargetKind::UserGroup | TargetKind::GroupPolicy => "user-groups".into(),
        TargetKind::KeyPolicy => "settings#user-key-policy".into(),
        TargetKind::DiagnosticSettings => "settings#model-diagnostics".into(),
        TargetKind::ModelBatch => "model".into(),
    };
    Some(format!("/app/admin/{path}"))
}
