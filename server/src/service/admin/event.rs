use crate::logging::event_message_with_fields;
use cyder_tools::log::info;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AdminMutationEventSchema {
    required_fields: &'static [&'static str],
    optional_fields: &'static [&'static str],
    require_target_identity: bool,
}

const API_KEY_CREATED_FIELDS: &[&str] = &[
    "action",
    "api_key_id",
    "is_enabled",
    "credit_account_id",
    "credit_account_currency",
    "opening_available_micros",
    "replenishment_plan_present",
];
const API_KEY_FIELDS: &[&str] = &["action", "api_key_id"];
const CREDIT_ADJUSTED_FIELDS: &[&str] = &[
    "credit_account_id",
    "operation_id",
    "operation",
    "amount_micros",
    "created",
];
const CREDIT_CURRENCY_FIELDS: &[&str] = &["credit_account_id", "currency_code", "revision"];
const CREDIT_PLAN_FIELDS: &[&str] = &[
    "credit_account_id",
    "plan_id",
    "revision",
    "mode",
    "interval",
];
const CREDIT_PLAN_DISABLED_FIELDS: &[&str] = &["credit_account_id", "plan_id", "revision"];
const FX_MANUAL_FIELDS: &[&str] = &["base_currency", "quote_currency", "fact_id", "revision"];
const FX_AUTOMATIC_FIELDS: &[&str] = &["fx_rate_provider", "revision"];
const LOGICAL_MODEL_FIELDS: &[&str] = &[
    "action",
    "logical_model_id",
    "model_id",
    "model_kind",
    "is_enabled",
    "revision",
];
const LIFECYCLE_FIELDS: &[&str] = &[
    "operation",
    "root_kind",
    "root_id",
    "provider_count",
    "model_count",
    "logical_model_count",
    "acl_rule_count",
    "enabled_acl_rule_count",
    "api_key_count",
    "dependent_count",
    "stage",
];
const QUICK_PUBLISH_FIELDS: &[&str] = &[
    "operation",
    "root_kind",
    "root_id",
    "resulting_revision",
    "provider_count",
    "model_count",
    "logical_model_count",
    "acl_rule_count",
    "api_key_count",
    "dependent_count",
    "stage",
];
const MODEL_FIELDS: &[&str] = &["action", "model_id", "provider_id", "is_enabled"];
const MODEL_SOURCE_FIELDS: &[&str] = &[
    "action",
    "model_id",
    "provider_id",
    "source_selection_mode",
    "binding_count",
];
const MODEL_RATE_CARD_FIELDS: &[&str] = &[
    "action",
    "model_id",
    "binding_changed",
    "no_effective_version_warning",
];
const PROMOTION_FIELDS: &[&str] = &["action", "promotion_id", "revision", "target_scope"];
const PROVIDER_FIELDS: &[&str] = &["action", "provider_id", "is_enabled", "source_count"];
const PROVIDER_BOOTSTRAP_FIELDS: &[&str] = &[
    "action",
    "provider_id",
    "is_enabled",
    "source_count",
    "provider_api_key_id",
    "model_id",
    "check_performed",
];
const PROVIDER_SOURCE_FIELDS: &[&str] = &[
    "action",
    "provider_id",
    "upstream_source_id",
    "profile_type",
    "reported_cost_profile",
    "is_enabled",
    "is_default",
];
const PROVIDER_API_KEY_FIELDS: &[&str] =
    &["action", "provider_id", "provider_api_key_id", "is_enabled"];
const RATE_CARD_FIELDS: &[&str] = &["action", "rate_card_id", "card_revision", "immediate"];
const SOURCE_REQUEST_PATCH_FIELDS: &[&str] = &["upstream_source_id", "variant_id", "rule_count"];
const MODEL_SOURCE_REQUEST_PATCH_FIELDS: &[&str] =
    &["upstream_source_id", "model_id", "variant_id", "rule_count"];

fn mutation_event_schema(event_name: &str) -> Option<AdminMutationEventSchema> {
    let schema = match event_name {
        "manager.api_key_created" => AdminMutationEventSchema {
            required_fields: API_KEY_CREATED_FIELDS,
            optional_fields: &[],
            require_target_identity: false,
        },
        "manager.api_key_updated" | "manager.api_key_rotated" | "manager.api_key_deleted" => {
            AdminMutationEventSchema {
                required_fields: API_KEY_FIELDS,
                optional_fields: &["is_enabled"],
                require_target_identity: false,
            }
        }
        "manager.credit_account_adjusted" => AdminMutationEventSchema {
            required_fields: CREDIT_ADJUSTED_FIELDS,
            optional_fields: &[],
            require_target_identity: false,
        },
        "manager.credit_account_currency_changed" => AdminMutationEventSchema {
            required_fields: CREDIT_CURRENCY_FIELDS,
            optional_fields: &[],
            require_target_identity: false,
        },
        "manager.credit_replenishment_plan_replaced" => AdminMutationEventSchema {
            required_fields: CREDIT_PLAN_FIELDS,
            optional_fields: &[],
            require_target_identity: false,
        },
        "manager.credit_replenishment_plan_disabled" => AdminMutationEventSchema {
            required_fields: CREDIT_PLAN_DISABLED_FIELDS,
            optional_fields: &[],
            require_target_identity: false,
        },
        "manager.fx_rate_manual_recorded" => AdminMutationEventSchema {
            required_fields: FX_MANUAL_FIELDS,
            optional_fields: &[],
            require_target_identity: false,
        },
        "manager.fx_rate_automatic_source_enabled"
        | "manager.fx_rate_automatic_source_disabled"
        | "manager.fx_rate_refresh_completed" => AdminMutationEventSchema {
            required_fields: FX_AUTOMATIC_FIELDS,
            optional_fields: &["fact_id"],
            require_target_identity: false,
        },
        "manager.logical_model_created"
        | "manager.logical_model_updated"
        | "manager.logical_model_renamed" => AdminMutationEventSchema {
            required_fields: LOGICAL_MODEL_FIELDS,
            optional_fields: &[],
            require_target_identity: false,
        },
        "manager.logical_model_quick_published" => AdminMutationEventSchema {
            required_fields: QUICK_PUBLISH_FIELDS,
            optional_fields: &[],
            require_target_identity: false,
        },
        "manager.logical_model_target_switched"
        | "manager.logical_model_lifecycle_deleted"
        | "manager.model_lifecycle_deleted"
        | "manager.provider_lifecycle_deleted" => AdminMutationEventSchema {
            required_fields: LIFECYCLE_FIELDS,
            optional_fields: &["old_revision", "resulting_revision"],
            require_target_identity: false,
        },
        "manager.model_created" | "manager.model_updated" | "manager.model_deleted" => {
            AdminMutationEventSchema {
                required_fields: MODEL_FIELDS,
                optional_fields: &[],
                require_target_identity: false,
            }
        }
        "manager.model_source_config_created" | "manager.model_source_config_replaced" => {
            AdminMutationEventSchema {
                required_fields: MODEL_SOURCE_FIELDS,
                optional_fields: &["default_upstream_source_id"],
                require_target_identity: false,
            }
        }
        "manager.model_rate_card_bound"
        | "manager.model_rate_card_unbound"
        | "manager.model_rate_card_quick_created_and_bound"
        | "manager.model_rate_card_draft_published_and_bound" => AdminMutationEventSchema {
            required_fields: MODEL_RATE_CARD_FIELDS,
            optional_fields: &[
                "previous_rate_card_id",
                "rate_card_id",
                "binding_revision",
                "card_revision",
                "version_id",
                "version_revision",
                "effective_from",
            ],
            require_target_identity: false,
        },
        "manager.promotion_created"
        | "manager.promotion_updated"
        | "manager.promotion_cancelled"
        | "manager.promotion_terminated" => AdminMutationEventSchema {
            required_fields: PROMOTION_FIELDS,
            optional_fields: &["provider_id", "model_id"],
            require_target_identity: true,
        },
        "manager.provider_created" | "manager.provider_updated" | "manager.provider_deleted" => {
            AdminMutationEventSchema {
                required_fields: PROVIDER_FIELDS,
                optional_fields: &[],
                require_target_identity: false,
            }
        }
        "manager.provider_bootstrapped" => AdminMutationEventSchema {
            required_fields: PROVIDER_BOOTSTRAP_FIELDS,
            optional_fields: &["check_success"],
            require_target_identity: false,
        },
        "manager.provider_source_created"
        | "manager.provider_source_updated"
        | "manager.provider_source_deleted" => AdminMutationEventSchema {
            required_fields: PROVIDER_SOURCE_FIELDS,
            optional_fields: &[],
            require_target_identity: false,
        },
        "manager.provider_api_key_created"
        | "manager.provider_api_key_updated"
        | "manager.provider_api_key_deleted"
        | "manager.provider_api_key_replaced"
        | "manager.provider_api_key_revealed" => AdminMutationEventSchema {
            required_fields: PROVIDER_API_KEY_FIELDS,
            optional_fields: &[],
            require_target_identity: false,
        },
        "manager.rate_card_created"
        | "manager.rate_card_metadata_updated"
        | "manager.rate_card_archived"
        | "manager.rate_card_restored"
        | "manager.rate_card_draft_replaced"
        | "manager.rate_card_draft_created"
        | "manager.rate_card_draft_discarded"
        | "manager.rate_card_version_published"
        | "manager.rate_card_version_cancelled"
        | "manager.rate_card_copied"
        | "manager.rate_card_deleted" => AdminMutationEventSchema {
            required_fields: RATE_CARD_FIELDS,
            optional_fields: &[
                "version_id",
                "version_revision",
                "effective_from",
                "before_state",
                "after_state",
            ],
            require_target_identity: false,
        },
        "manager.source_request_patch_variant_created"
        | "manager.source_request_patch_variant_updated"
        | "manager.source_request_patch_variant_deleted" => AdminMutationEventSchema {
            required_fields: SOURCE_REQUEST_PATCH_FIELDS,
            optional_fields: &[],
            require_target_identity: false,
        },
        "manager.model_source_request_patch_variant_created"
        | "manager.model_source_request_patch_variant_updated"
        | "manager.model_source_request_patch_variant_deleted" => AdminMutationEventSchema {
            required_fields: MODEL_SOURCE_REQUEST_PATCH_FIELDS,
            optional_fields: &[],
            require_target_identity: false,
        },
        _ => return None,
    };
    Some(schema)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminMutationEventField {
    key: &'static str,
    value: String,
}

impl AdminMutationEventField {
    pub fn new<T>(key: &'static str, value: T) -> Self
    where
        T: ToString,
    {
        Self {
            key,
            value: value.to_string(),
        }
    }

    pub fn optional<T>(key: &'static str, value: Option<T>) -> Option<Self>
    where
        T: ToString,
    {
        value.map(|value| Self::new(key, value))
    }

    pub fn key(&self) -> &'static str {
        self.key
    }

    pub fn value(&self) -> &str {
        self.value.as_str()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminMutationEvent {
    event_name: &'static str,
    fields: Vec<AdminMutationEventField>,
}

impl AdminMutationEvent {
    pub fn new(event_name: &'static str) -> Self {
        Self {
            event_name,
            fields: Vec::new(),
        }
    }

    pub fn with_fields(
        event_name: &'static str,
        fields: impl IntoIterator<Item = AdminMutationEventField>,
    ) -> Self {
        Self {
            event_name,
            fields: fields.into_iter().collect(),
        }
    }

    pub fn event_name(&self) -> &'static str {
        self.event_name
    }

    pub fn fields(&self) -> &[AdminMutationEventField] {
        &self.fields
    }

    fn validate(&self) -> Result<(), (&'static str, Option<&str>)> {
        let Some(schema) = mutation_event_schema(self.event_name) else {
            return Err(("unregistered_event", None));
        };
        for required in schema.required_fields {
            if !self.fields.iter().any(|field| field.key() == *required) {
                return Err(("missing_required_field", Some(required)));
            }
        }
        for (index, field) in self.fields.iter().enumerate() {
            if self.fields[index + 1..]
                .iter()
                .any(|candidate| candidate.key() == field.key())
            {
                return Err(("duplicate_field", Some(field.key())));
            }
            if !schema.required_fields.contains(&field.key())
                && !schema.optional_fields.contains(&field.key())
            {
                return Err(("undeclared_field", Some(field.key())));
            }
        }
        if schema.require_target_identity {
            let provider_id = self.fields.iter().any(|field| field.key() == "provider_id");
            let model_id = self.fields.iter().any(|field| field.key() == "model_id");
            if provider_id == model_id {
                return Err(("invalid_target_identity", None));
            }
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct AdminMutationEventLogger;

impl AdminMutationEventLogger {
    pub fn emit(&self, event: &AdminMutationEvent) {
        if let Err((reason_code, field)) = event.validate() {
            let fields = [
                ("original_event", Some(event.event_name().to_string())),
                ("reason_code", Some(reason_code.to_string())),
                ("field", field.map(str::to_string)),
            ];
            cyder_tools::log::error!(
                "{}",
                event_message_with_fields("manager.mutation_event_rejected", &fields)
            );
            return;
        }
        let fields = event
            .fields()
            .iter()
            .map(|field| (field.key(), Some(field.value().to_string())))
            .collect::<Vec<_>>();
        info!("{}", event_message_with_fields(event.event_name(), &fields));
    }
}

#[cfg(test)]
mod tests {
    use super::{AdminMutationEvent, AdminMutationEventField};

    #[test]
    fn mutation_event_collects_required_and_optional_fields() {
        let mut fields = vec![
            AdminMutationEventField::new("provider_id", 7),
            AdminMutationEventField::new("upstream_source_id", 11),
        ];
        fields.extend(AdminMutationEventField::optional("revision", Some(3)));
        fields.extend(AdminMutationEventField::optional::<i64>("skipped", None));
        let event = AdminMutationEvent::with_fields("manager.provider_created", fields);

        assert_eq!(event.event_name(), "manager.provider_created");
        assert_eq!(event.fields().len(), 3);
        assert_eq!(event.fields()[0].key(), "provider_id");
        assert_eq!(event.fields()[0].value(), "7");
        assert_eq!(event.fields()[2].key(), "revision");
        assert_eq!(event.fields()[2].value(), "3");
    }

    #[test]
    fn mutation_event_schema_rejects_missing_unknown_duplicate_and_ambiguous_target_fields() {
        let missing = AdminMutationEvent::with_fields(
            "manager.provider_created",
            [AdminMutationEventField::new("provider_id", 7)],
        );
        assert_eq!(
            missing.validate(),
            Err(("missing_required_field", Some("action")))
        );

        let unknown = AdminMutationEvent::with_fields(
            "manager.provider_created",
            [
                AdminMutationEventField::new("action", "create"),
                AdminMutationEventField::new("provider_id", 7),
                AdminMutationEventField::new("is_enabled", true),
                AdminMutationEventField::new("source_count", 1),
                AdminMutationEventField::new(concat!("provider_", "name"), "display"),
            ],
        );
        assert_eq!(
            unknown.validate(),
            Err(("undeclared_field", Some("provider_name")))
        );

        let duplicate = AdminMutationEvent::with_fields(
            "manager.credit_account_currency_changed",
            [
                AdminMutationEventField::new("credit_account_id", 1),
                AdminMutationEventField::new("currency_code", "CNY"),
                AdminMutationEventField::new("revision", 1),
                AdminMutationEventField::new("revision", 2),
            ],
        );
        assert_eq!(
            duplicate.validate(),
            Err(("duplicate_field", Some("revision")))
        );

        let ambiguous = AdminMutationEvent::with_fields(
            "manager.promotion_created",
            [
                AdminMutationEventField::new("action", "create"),
                AdminMutationEventField::new("promotion_id", 1),
                AdminMutationEventField::new("revision", 0),
                AdminMutationEventField::new("target_scope", "PROVIDER"),
                AdminMutationEventField::new("provider_id", 7),
                AdminMutationEventField::new("model_id", 8),
            ],
        );
        assert_eq!(ambiguous.validate(), Err(("invalid_target_identity", None)));

        assert_eq!(
            AdminMutationEvent::new("manager.unregistered").validate(),
            Err(("unregistered_event", None))
        );
    }
}
