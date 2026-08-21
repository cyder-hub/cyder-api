// @generated automatically by Diesel CLI.

diesel::table! {
    use crate::schema::enum_def::ActionMapping;
    use diesel::sql_types::{Int4, Int8, Binary, Bool, Text, Nullable};

    api_key (id) {
        id -> Int8,
        api_key_hash -> Text,
        key_prefix -> Text,
        key_last4 -> Text,
        name -> Text,
        description -> Nullable<Text>,
        default_action -> ActionMapping,
        is_enabled -> Bool,
        expires_at -> Nullable<Int8>,
        rate_limit_rpm -> Nullable<Int4>,
        max_concurrent_requests -> Nullable<Int4>,
        quota_daily_requests -> Nullable<Int8>,
        quota_daily_tokens -> Nullable<Int8>,
        quota_monthly_tokens -> Nullable<Int8>,
        budget_daily_nanos -> Nullable<Int8>,
        budget_daily_currency -> Nullable<Text>,
        budget_monthly_nanos -> Nullable<Int8>,
        budget_monthly_currency -> Nullable<Text>,
        secret_ciphertext -> Nullable<Binary>,
        secret_nonce -> Nullable<Binary>,
        secret_format_version -> Nullable<Int4>,
        secret_key_fingerprint -> Nullable<Text>,
        deleted_at -> Nullable<Int8>,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    use crate::schema::enum_def::ActionMapping;
    use crate::schema::enum_def::RuleScopeMapping;
    use diesel::sql_types::{Int4, Int8, Bool, Text, Nullable};

    api_key_acl_rule (id) {
        id -> Int8,
        api_key_id -> Int8,
        effect -> ActionMapping,
        scope -> RuleScopeMapping,
        provider_id -> Nullable<Int8>,
        model_id -> Nullable<Int8>,
        priority -> Int4,
        is_enabled -> Bool,
        description -> Nullable<Text>,
        created_at -> Int8,
        updated_at -> Int8,
        deleted_at -> Nullable<Int8>,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Text, Nullable};

    api_key_rollup_daily (api_key_id, day_bucket, currency) {
        api_key_id -> Int8,
        day_bucket -> Int8,
        currency -> Text,
        request_count -> Int8,
        total_input_tokens -> Int8,
        total_output_tokens -> Int8,
        total_reasoning_tokens -> Int8,
        total_tokens -> Int8,
        billed_amount_nanos -> Int8,
        last_request_at -> Nullable<Int8>,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Text, Nullable};

    api_key_rollup_monthly (api_key_id, month_bucket, currency) {
        api_key_id -> Int8,
        month_bucket -> Int8,
        currency -> Text,
        request_count -> Int8,
        total_input_tokens -> Int8,
        total_output_tokens -> Int8,
        total_reasoning_tokens -> Int8,
        total_tokens -> Int8,
        billed_amount_nanos -> Int8,
        last_request_at -> Nullable<Int8>,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    cost_catalogs (id) {
        id -> Int8,
        name -> Text,
        description -> Nullable<Text>,
        created_at -> Int8,
        updated_at -> Int8,
        deleted_at -> Nullable<Int8>,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Bool, Text, Nullable};

    cost_catalog_versions (id) {
        id -> Int8,
        catalog_id -> Int8,
        version -> Text,
        currency -> Text,
        source -> Nullable<Text>,
        effective_from -> Int8,
        effective_until -> Nullable<Int8>,
        first_used_at -> Nullable<Int8>,
        is_archived -> Bool,
        is_enabled -> Bool,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::{Int4, Int8, Text, Nullable};

    cost_components (id) {
        id -> Int8,
        catalog_version_id -> Int8,
        meter_key -> Text,
        charge_kind -> Text,
        unit_price_nanos -> Nullable<Int8>,
        flat_fee_nanos -> Nullable<Int8>,
        tier_config_json -> Nullable<Text>,
        match_attributes_json -> Nullable<Text>,
        priority -> Int4,
        description -> Nullable<Text>,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Text, Nullable};

    manager_auth_instance (id) {
        id -> Int8,
        manager_id -> Int8,
        manager_subject -> Text,
        current_refresh_jti -> Text,
        refresh_generation -> Int8,
        session_version -> Int8,
        signing_key_id -> Text,
        credential_epoch -> Text,
        created_at -> Int8,
        last_rotated_at -> Int8,
        idle_expires_at -> Int8,
        absolute_expires_at -> Int8,
        revoked_at -> Nullable<Int8>,
        revoked_reason -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::{Binary, Int4, Int8, Nullable, Text};

    manager_credential (manager_id) {
        manager_id -> Int8,
        manager_subject -> Text,
        password_verifier -> Text,
        credential_epoch -> Text,
        totp_secret_ciphertext -> Nullable<Binary>,
        totp_secret_nonce -> Nullable<Binary>,
        totp_secret_format_version -> Nullable<Int4>,
        totp_secret_key_fingerprint -> Nullable<Text>,
        totp_last_accepted_step -> Nullable<Int8>,
        totp_enabled_at -> Nullable<Int8>,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    manager_totp_recovery_code (code_id) {
        code_id -> Text,
        manager_id -> Int8,
        code_verifier -> Text,
        created_at -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::{Bool, Int8, Nullable, Text};

    request_patch_variant (id) {
        id -> Int8,
        source_id -> Int8,
        model_id -> Nullable<Int8>,
        suffix -> Nullable<Text>,
        enabled -> Bool,
        expose_in_models -> Bool,
        deleted_at -> Nullable<Int8>,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    use crate::schema::enum_def::ModelKindMapping;
    use diesel::sql_types::{Bool, Int8, Nullable, Text};

    model (id) {
        id -> Int8,
        provider_id -> Int8,
        cost_catalog_id -> Nullable<Int8>,
        model_name -> Text,
        real_model_name -> Nullable<Text>,
        model_kind -> ModelKindMapping,
        source_selection_mode -> Text,
        is_enabled -> Bool,
        deleted_at -> Nullable<Int8>,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::{Bool, Int8};

    model_source_binding (model_id, source_id) {
        model_id -> Int8,
        source_id -> Int8,
        is_default -> Bool,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    use crate::schema::enum_def::ProviderApiKeyModeMapping;
    use diesel::sql_types::{Int8, Text, Bool, Nullable};

    provider (id) {
        id -> Int8,
        provider_key -> Text,
        name -> Text,
        is_enabled -> Bool,
        deleted_at -> Nullable<Int8>,
        created_at -> Int8,
        updated_at -> Int8,
        provider_api_key_mode -> ProviderApiKeyModeMapping,
    }
}

diesel::table! {
    use crate::schema::enum_def::UpstreamProfileTypeMapping;
    use diesel::sql_types::{Int8, Text, Bool, Nullable};

    upstream_source (id) {
        id -> Int8,
        provider_id -> Int8,
        profile_type -> UpstreamProfileTypeMapping,
        base_url -> Text,
        use_proxy -> Bool,
        chat_completions_enabled -> Nullable<Bool>,
        chat_completions_path_override -> Nullable<Text>,
        embeddings_enabled -> Nullable<Bool>,
        embeddings_path_override -> Nullable<Text>,
        rerank_enabled -> Nullable<Bool>,
        rerank_path_override -> Nullable<Text>,
        is_enabled -> Bool,
        is_default -> Bool,
        deleted_at -> Nullable<Int8>,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::{Binary, Bool, Int4, Int8, Nullable, Text};

    provider_api_key (id) {
        id -> Int8,
        provider_id -> Int8,
        description -> Nullable<Text>,
        key_prefix -> Text,
        key_last4 -> Text,
        secret_ciphertext -> Nullable<Binary>,
        secret_nonce -> Nullable<Binary>,
        secret_format_version -> Nullable<Int4>,
        secret_key_fingerprint -> Nullable<Text>,
        secret_hmac -> Nullable<Text>,
        deleted_at -> Nullable<Int8>,
        is_enabled -> Bool,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::Int8;

    metric_ingested_request_record (request_record_id) {
        request_record_id -> Int8,
        received_at -> Int8,
        completed_at -> Int8,
        ingested_at -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Nullable, Text};

    request_artifact (request_record_id, artifact_kind) {
        request_record_id -> Int8,
        artifact_kind -> Text,
        capture_outcome -> Text,
        partial_reason -> Nullable<Text>,
        failure_code -> Nullable<Text>,
        body_representation -> Text,
        storage_format -> Nullable<Text>,
        content_type -> Text,
        content_encoding -> Text,
        original_size_bytes -> Nullable<Int8>,
        stored_size_bytes -> Nullable<Int8>,
        content_sha256 -> Nullable<Text>,
        object_sha256 -> Nullable<Text>,
        storage_backend -> Nullable<Text>,
        object_key -> Nullable<Text>,
        object_state -> Text,
        captured_at -> Int8,
        object_state_updated_at -> Int8,
        last_verified_at -> Nullable<Int8>,
    }
}

diesel::table! {
    use diesel::sql_types::{Int4, Int8, Text};

    request_evidence_envelope_receipt (request_id) {
        request_id -> Text,
        request_record_id -> Int8,
        schema_version -> Int4,
        content_sha256 -> Text,
        diagnostic_event_count -> Int4,
        artifact_count -> Int4,
        persisted_at -> Int8,
    }
}

diesel::table! {
    use crate::schema::enum_def::ExecutionStageMapping;
    use diesel::sql_types::{Bool, Int4, Int8, Text};

    request_diagnostic_event (event_id) {
        event_id -> Int8,
        request_id -> Text,
        request_record_id -> Int8,
        sequence -> Int4,
        scope -> Text,
        stage -> ExecutionStageMapping,
        kind -> Text,
        event_schema_version -> Int4,
        occurred_after_ms -> Int8,
        summary -> Text,
        summary_truncated -> Bool,
        summary_original_bytes -> Int8,
    }
}

diesel::table! {
    use crate::schema::enum_def::DownstreamProtocolMapping;
    use diesel::sql_types::{Bool, Int8, Nullable, Text};

    request_diagnostic_source (event_id) {
        event_id -> Int8,
        selected -> Bool,
        selection_mode -> Text,
        downstream_protocol -> DownstreamProtocolMapping,
        selection_reason -> Nullable<Text>,
        selection_failure -> Nullable<Text>,
        source_id -> Nullable<Int8>,
        total_count -> Int8,
        eligible_count -> Int8,
        protocol_match_count -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::{Bool, Int8, Nullable, Text};

    request_diagnostic_acl (event_id) {
        event_id -> Int8,
        allowed -> Bool,
        decision_origin -> Text,
        effect -> Text,
        rule_id -> Nullable<Int8>,
        rule_scope -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Nullable, Text};

    request_diagnostic_governance (event_id) {
        event_id -> Int8,
        decision -> Text,
        dimension -> Nullable<Text>,
        limit_value -> Nullable<Int8>,
        observed_value -> Nullable<Int8>,
        currency -> Nullable<Text>,
        retry_after_ms -> Nullable<Int8>,
        failure_kind -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::{Bool, Int8, Nullable, Text};

    request_diagnostic_provider_key (event_id) {
        event_id -> Int8,
        selected -> Bool,
        strategy -> Text,
        eligible_count -> Int8,
        provider_key_id -> Nullable<Int8>,
        failure_kind -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::{Bool, Int8, Nullable, Text};

    request_diagnostic_patch_evaluation (event_id) {
        event_id -> Int8,
        source_id -> Int8,
        model_id -> Nullable<Int8>,
        suffix -> Nullable<Text>,
        suffix_truncated -> Nullable<Bool>,
        suffix_original_bytes -> Nullable<Int8>,
        executable -> Bool,
        relevant_layer_count -> Int8,
        applied_count -> Int8,
        overridden_count -> Int8,
        conflict_count -> Int8,
        failure_kind -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::{Bool, Int8, Text};

    request_diagnostic_patch_layer (event_id) {
        event_id -> Int8,
        variant_id -> Int8,
        origin -> Text,
        status -> Text,
        rule_count -> Int8,
        enabled -> Bool,
        tombstone -> Bool,
    }
}

diesel::table! {
    use crate::schema::enum_def::RequestPatchOperationMapping;
    use crate::schema::enum_def::RequestPatchPlacementMapping;
    use diesel::sql_types::{Bool, Int8, Nullable, Text};

    request_diagnostic_patch_rule (event_id) {
        event_id -> Int8,
        disposition -> Text,
        variant_id -> Int8,
        rule_id -> Int8,
        origin -> Text,
        placement -> RequestPatchPlacementMapping,
        target -> Text,
        target_truncated -> Bool,
        target_original_bytes -> Int8,
        action -> RequestPatchOperationMapping,
        application_order -> Nullable<Int8>,
        effective_rule_id -> Nullable<Int8>,
    }
}

diesel::table! {
    use crate::schema::enum_def::RequestPatchPlacementMapping;
    use diesel::sql_types::{Bool, Int8, Text};

    request_diagnostic_patch_conflict (event_id) {
        event_id -> Int8,
        lower_variant_id -> Int8,
        lower_rule_id -> Int8,
        lower_origin -> Text,
        higher_variant_id -> Int8,
        higher_rule_id -> Int8,
        higher_origin -> Text,
        placement -> RequestPatchPlacementMapping,
        lower_target -> Text,
        lower_target_truncated -> Bool,
        lower_target_original_bytes -> Int8,
        higher_target -> Text,
        higher_target_truncated -> Bool,
        higher_target_original_bytes -> Int8,
        target_relation -> Text,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Text};

    request_diagnostic_transform_segment (event_id) {
        event_id -> Int8,
        segment -> Text,
        total_fact_count -> Int8,
        internal_retained_count -> Int8,
        internal_dropped_count -> Int8,
        issue_group_retained_count -> Int8,
        omitted_fatal_issue_fact_count -> Int8,
        omitted_reject_issue_fact_count -> Int8,
        omitted_major_loss_issue_fact_count -> Int8,
        omitted_observation_degraded_issue_fact_count -> Int8,
        omitted_minor_loss_issue_fact_count -> Int8,
        passthrough_count -> Int8,
        lossless_count -> Int8,
        controlled_loss_minor_count -> Int8,
        controlled_loss_major_count -> Int8,
        explicit_reject_count -> Int8,
        fatal_error_count -> Int8,
        observation_degraded_count -> Int8,
        highest_outcome -> Text,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Nullable, Text};

    request_diagnostic_transform_issue (event_id) {
        event_id -> Int8,
        segment -> Text,
        phase -> Text,
        semantic_unit -> Text,
        outcome -> Text,
        action -> Text,
        reason_code -> Text,
        occurrence_count -> Int8,
        first_internal_sequence -> Int8,
        failure_origin -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::Int8;

    request_diagnostic_truncation (event_id) {
        event_id -> Int8,
        event_limit -> Int8,
        observed -> Int8,
        recorded -> Int8,
        omitted -> Int8,
        omitted_applied -> Int8,
        omitted_overridden -> Int8,
        omitted_conflict -> Int8,
    }
}

diesel::table! {
    use crate::schema::enum_def::ActualResponseModeMapping;
    use crate::schema::enum_def::DownstreamProtocolMapping;
    use crate::schema::enum_def::ExecutionStageMapping;
    use crate::schema::enum_def::ModelKindMapping;
    use crate::schema::enum_def::RequestOperationMapping;
    use crate::schema::enum_def::RequestRecordStatusMapping;
    use crate::schema::enum_def::RequestStreamModeMapping;
    use crate::schema::enum_def::ResponseVisibilityMapping;
    use crate::schema::enum_def::TimeoutPhaseMapping;
    use crate::schema::enum_def::UpstreamProfileTypeMapping;
    use crate::schema::enum_def::UpstreamProtocolMapping;
    use diesel::sql_types::{Bool, Int4, Int8, Nullable, Text};

    request_record (record_id) {
        record_id -> Int8,
        request_id -> Text,
        client_request_id -> Nullable<Text>,
        api_key_id -> Int8,
        api_key_name -> Text,
        api_key_prefix -> Text,
        api_key_last4 -> Text,
        client_ip -> Nullable<Text>,
        operation -> RequestOperationMapping,
        downstream_protocol -> DownstreamProtocolMapping,
        stream_mode -> RequestStreamModeMapping,
        downstream_method -> Text,
        downstream_request_url -> Nullable<Text>,
        downstream_request_url_truncated -> Nullable<Bool>,
        downstream_request_url_original_bytes -> Nullable<Int8>,
        requested_model_name -> Nullable<Text>,
        base_requested_model_name -> Nullable<Text>,
        resolved_patch_suffix -> Nullable<Text>,
        provider_id -> Nullable<Int8>,
        provider_key -> Nullable<Text>,
        provider_name -> Nullable<Text>,
        model_id -> Nullable<Int8>,
        model_name -> Nullable<Text>,
        real_model_name -> Nullable<Text>,
        model_kind -> Nullable<ModelKindMapping>,
        source_id -> Nullable<Int8>,
        source_profile_type -> Nullable<UpstreamProfileTypeMapping>,
        source_base_url -> Nullable<Text>,
        source_base_url_truncated -> Nullable<Bool>,
        source_base_url_original_bytes -> Nullable<Int8>,
        upstream_protocol -> Nullable<UpstreamProtocolMapping>,
        source_selection_reason -> Nullable<Text>,
        provider_key_id -> Nullable<Int8>,
        provider_key_prefix -> Nullable<Text>,
        provider_key_last4 -> Nullable<Text>,
        upstream_method -> Nullable<Text>,
        upstream_request_url -> Nullable<Text>,
        upstream_request_url_truncated -> Nullable<Bool>,
        upstream_request_url_original_bytes -> Nullable<Int8>,
        upstream_http_status -> Nullable<Int4>,
        actual_response_mode -> ActualResponseModeMapping,
        downstream_http_status -> Nullable<Int4>,
        status -> RequestRecordStatusMapping,
        terminal_stage -> ExecutionStageMapping,
        visibility -> ResponseVisibilityMapping,
        error_code -> Nullable<Text>,
        error_http_status -> Nullable<Int4>,
        timeout_phase -> Nullable<TimeoutPhaseMapping>,
        retry_after_seconds -> Nullable<Int8>,
        error_summary -> Nullable<Text>,
        error_summary_truncated -> Nullable<Bool>,
        error_summary_original_bytes -> Nullable<Int8>,
        received_at -> Int8,
        completed_at -> Int8,
        persisted_at -> Int8,
        total_duration_ms -> Int8,
        upstream_request_sent_after_ms -> Nullable<Int8>,
        upstream_response_headers_after_ms -> Nullable<Int8>,
        upstream_first_body_chunk_after_ms -> Nullable<Int8>,
        first_response_body_after_ms -> Nullable<Int8>,
        first_token_after_ms -> Nullable<Int8>,
        max_upstream_response_idle_ms -> Nullable<Int8>,
        total_input_tokens -> Nullable<Int8>,
        total_output_tokens -> Nullable<Int8>,
        input_text_tokens -> Nullable<Int8>,
        output_text_tokens -> Nullable<Int8>,
        input_image_tokens -> Nullable<Int8>,
        output_image_tokens -> Nullable<Int8>,
        cache_read_tokens -> Nullable<Int8>,
        cache_write_tokens -> Nullable<Int8>,
        reasoning_tokens -> Nullable<Int8>,
        total_tokens -> Nullable<Int8>,
        estimated_cost_nanos -> Nullable<Int8>,
        estimated_cost_currency -> Nullable<Text>,
        cost_catalog_id -> Nullable<Int8>,
        cost_catalog_version_id -> Nullable<Int8>,
        cost_snapshot_json -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Nullable, Text};

    metric_request_rollup_minute (bucket_start_ms, scope_type, scope_id) {
        bucket_start_ms -> Int8,
        scope_type -> Text,
        scope_id -> Text,
        scope_label -> Nullable<Text>,
        request_count -> Int8,
        success_count -> Int8,
        error_count -> Int8,
        cancelled_count -> Int8,
        time_to_first_response_body_sum_ms -> Int8,
        time_to_first_response_body_count -> Int8,
        ttft_sum_ms -> Int8,
        ttft_count -> Int8,
        total_latency_sum_ms -> Int8,
        total_latency_count -> Int8,
        input_tokens -> Int8,
        output_tokens -> Int8,
        reasoning_tokens -> Int8,
        total_tokens -> Int8,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::{Int4, Int8, Text};

    metric_http_status_rollup_minute (bucket_start_ms, scope_type, scope_id, http_status) {
        bucket_start_ms -> Int8,
        scope_type -> Text,
        scope_id -> Text,
        http_status -> Int4,
        count -> Int8,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Text};

    metric_cost_rollup_minute (bucket_start_ms, scope_type, scope_id, currency) {
        bucket_start_ms -> Int8,
        scope_type -> Text,
        scope_id -> Text,
        currency -> Text,
        amount_nanos -> Int8,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    use crate::schema::enum_def::RequestPatchOperationMapping;
    use crate::schema::enum_def::RequestPatchPlacementMapping;
    use diesel::sql_types::{Bool, Int8, Nullable, Text};

    request_patch_rule (id) {
        id -> Int8,
        variant_id -> Int8,
        placement -> RequestPatchPlacementMapping,
        target -> Text,
        operation -> RequestPatchOperationMapping,
        value_json -> Nullable<Text>,
        description -> Nullable<Text>,
        deleted_at -> Nullable<Int8>,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::joinable!(api_key_acl_rule -> api_key (api_key_id));
diesel::joinable!(api_key_acl_rule -> model (model_id));
diesel::joinable!(api_key_acl_rule -> provider (provider_id));
diesel::joinable!(api_key_rollup_daily -> api_key (api_key_id));
diesel::joinable!(api_key_rollup_monthly -> api_key (api_key_id));
diesel::joinable!(cost_catalog_versions -> cost_catalogs (catalog_id));
diesel::joinable!(cost_components -> cost_catalog_versions (catalog_version_id));
diesel::joinable!(model -> cost_catalogs (cost_catalog_id));
diesel::joinable!(model -> provider (provider_id));
diesel::joinable!(model_source_binding -> model (model_id));
diesel::joinable!(model_source_binding -> upstream_source (source_id));
diesel::joinable!(manager_totp_recovery_code -> manager_credential (manager_id));
diesel::joinable!(metric_ingested_request_record -> request_record (request_record_id));
diesel::joinable!(provider_api_key -> provider (provider_id));
diesel::joinable!(request_artifact -> request_record (request_record_id));
diesel::joinable!(request_diagnostic_acl -> request_diagnostic_event (event_id));
diesel::joinable!(request_diagnostic_event -> request_record (request_record_id));
diesel::joinable!(request_diagnostic_governance -> request_diagnostic_event (event_id));
diesel::joinable!(request_diagnostic_patch_conflict -> request_diagnostic_event (event_id));
diesel::joinable!(request_diagnostic_patch_evaluation -> request_diagnostic_event (event_id));
diesel::joinable!(request_diagnostic_patch_layer -> request_diagnostic_event (event_id));
diesel::joinable!(request_diagnostic_patch_rule -> request_diagnostic_event (event_id));
diesel::joinable!(request_diagnostic_provider_key -> request_diagnostic_event (event_id));
diesel::joinable!(request_diagnostic_source -> request_diagnostic_event (event_id));
diesel::joinable!(request_diagnostic_transform_issue -> request_diagnostic_event (event_id));
diesel::joinable!(request_diagnostic_transform_segment -> request_diagnostic_event (event_id));
diesel::joinable!(request_diagnostic_truncation -> request_diagnostic_event (event_id));
diesel::joinable!(request_patch_rule -> request_patch_variant (variant_id));
diesel::joinable!(request_patch_variant -> model (model_id));
diesel::joinable!(request_patch_variant -> upstream_source (source_id));
diesel::joinable!(upstream_source -> provider (provider_id));

diesel::allow_tables_to_appear_in_same_query!(
    api_key,
    api_key_acl_rule,
    api_key_rollup_daily,
    api_key_rollup_monthly,
    cost_catalogs,
    cost_catalog_versions,
    cost_components,
    manager_auth_instance,
    manager_credential,
    manager_totp_recovery_code,
    metric_cost_rollup_minute,
    metric_http_status_rollup_minute,
    metric_ingested_request_record,
    metric_request_rollup_minute,
    model,
    model_source_binding,
    provider,
    provider_api_key,
    request_artifact,
    request_diagnostic_acl,
    request_diagnostic_event,
    request_diagnostic_governance,
    request_diagnostic_patch_conflict,
    request_diagnostic_patch_evaluation,
    request_diagnostic_patch_layer,
    request_diagnostic_patch_rule,
    request_diagnostic_provider_key,
    request_diagnostic_source,
    request_diagnostic_transform_issue,
    request_diagnostic_transform_segment,
    request_diagnostic_truncation,
    request_patch_variant,
    request_evidence_envelope_receipt,
    request_record,
    request_patch_rule,
    upstream_source,
);
