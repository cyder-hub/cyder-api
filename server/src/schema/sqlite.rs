// @generated automatically by Diesel CLI.

diesel::table! {
    use crate::schema::enum_def::ActionMapping;
    use diesel::sql_types::{Integer, BigInt, Binary, Bool, Text, Nullable};

    api_key (id) {
        id -> BigInt,
        api_key_hash -> Text,
        key_prefix -> Text,
        key_last4 -> Text,
        name -> Text,
        description -> Nullable<Text>,
        default_action -> ActionMapping,
        is_enabled -> Bool,
        expires_at -> Nullable<BigInt>,
        rate_limit_rpm -> Nullable<Integer>,
        max_concurrent_requests -> Nullable<Integer>,
        quota_daily_requests -> Nullable<BigInt>,
        quota_daily_tokens -> Nullable<BigInt>,
        quota_monthly_tokens -> Nullable<BigInt>,
        budget_daily_nanos -> Nullable<BigInt>,
        budget_daily_currency -> Nullable<Text>,
        budget_monthly_nanos -> Nullable<BigInt>,
        budget_monthly_currency -> Nullable<Text>,
        secret_ciphertext -> Nullable<Binary>,
        secret_nonce -> Nullable<Binary>,
        secret_format_version -> Nullable<Integer>,
        secret_key_fingerprint -> Nullable<Text>,
        deleted_at -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    use crate::schema::enum_def::ActionMapping;
    use crate::schema::enum_def::RuleScopeMapping;
    use diesel::sql_types::{Integer, BigInt, Bool, Text, Nullable};

    api_key_acl_rule (id) {
        id -> BigInt,
        api_key_id -> BigInt,
        effect -> ActionMapping,
        scope -> RuleScopeMapping,
        provider_id -> Nullable<BigInt>,
        model_id -> Nullable<BigInt>,
        priority -> Integer,
        is_enabled -> Bool,
        description -> Nullable<Text>,
        created_at -> BigInt,
        updated_at -> BigInt,
        deleted_at -> Nullable<BigInt>,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Text, Nullable};

    api_key_rollup_daily (api_key_id, day_bucket, currency) {
        api_key_id -> BigInt,
        day_bucket -> BigInt,
        currency -> Text,
        request_count -> BigInt,
        total_input_tokens -> BigInt,
        total_output_tokens -> BigInt,
        total_reasoning_tokens -> BigInt,
        total_tokens -> BigInt,
        billed_amount_nanos -> BigInt,
        last_request_at -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Text, Nullable};

    api_key_rollup_monthly (api_key_id, month_bucket, currency) {
        api_key_id -> BigInt,
        month_bucket -> BigInt,
        currency -> Text,
        request_count -> BigInt,
        total_input_tokens -> BigInt,
        total_output_tokens -> BigInt,
        total_reasoning_tokens -> BigInt,
        total_tokens -> BigInt,
        billed_amount_nanos -> BigInt,
        last_request_at -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    cost_catalogs (id) {
        id -> BigInt,
        name -> Text,
        description -> Nullable<Text>,
        created_at -> BigInt,
        updated_at -> BigInt,
        deleted_at -> Nullable<BigInt>,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Bool, Text, Nullable};

    cost_catalog_versions (id) {
        id -> BigInt,
        catalog_id -> BigInt,
        version -> Text,
        currency -> Text,
        source -> Nullable<Text>,
        effective_from -> BigInt,
        effective_until -> Nullable<BigInt>,
        first_used_at -> Nullable<BigInt>,
        is_archived -> Bool,
        is_enabled -> Bool,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    use diesel::sql_types::{Integer, BigInt, Text, Nullable};

    cost_components (id) {
        id -> BigInt,
        catalog_version_id -> BigInt,
        meter_key -> Text,
        charge_kind -> Text,
        unit_price_nanos -> Nullable<BigInt>,
        flat_fee_nanos -> Nullable<BigInt>,
        tier_config_json -> Nullable<Text>,
        match_attributes_json -> Nullable<Text>,
        priority -> Integer,
        description -> Nullable<Text>,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Text, Nullable};

    manager_auth_instance (id) {
        id -> BigInt,
        manager_id -> BigInt,
        manager_subject -> Text,
        current_refresh_jti -> Text,
        refresh_generation -> BigInt,
        session_version -> BigInt,
        signing_key_id -> Text,
        credential_epoch -> Text,
        created_at -> BigInt,
        last_rotated_at -> BigInt,
        idle_expires_at -> BigInt,
        absolute_expires_at -> BigInt,
        revoked_at -> Nullable<BigInt>,
        revoked_reason -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Binary, Integer, Nullable, Text};

    manager_credential (manager_id) {
        manager_id -> BigInt,
        manager_subject -> Text,
        password_verifier -> Text,
        credential_epoch -> Text,
        totp_secret_ciphertext -> Nullable<Binary>,
        totp_secret_nonce -> Nullable<Binary>,
        totp_secret_format_version -> Nullable<Integer>,
        totp_secret_key_fingerprint -> Nullable<Text>,
        totp_last_accepted_step -> Nullable<BigInt>,
        totp_enabled_at -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    manager_totp_recovery_code (code_id) {
        code_id -> Text,
        manager_id -> BigInt,
        code_verifier -> Text,
        created_at -> BigInt,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Bool, Nullable, Text};

    request_patch_variant (id) {
        id -> BigInt,
        source_id -> BigInt,
        model_id -> Nullable<BigInt>,
        suffix -> Nullable<Text>,
        enabled -> Bool,
        expose_in_models -> Bool,
        deleted_at -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    use crate::schema::enum_def::ModelKindMapping;
    use diesel::sql_types::{BigInt, Bool, Nullable, Text};

    model (id) {
        id -> BigInt,
        provider_id -> BigInt,
        cost_catalog_id -> Nullable<BigInt>,
        model_name -> Text,
        real_model_name -> Nullable<Text>,
        model_kind -> ModelKindMapping,
        source_selection_mode -> Text,
        is_enabled -> Bool,
        deleted_at -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Bool};

    model_source_binding (model_id, source_id) {
        model_id -> BigInt,
        source_id -> BigInt,
        is_default -> Bool,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    use crate::schema::enum_def::ProviderApiKeyModeMapping;
    use diesel::sql_types::{BigInt, Text, Bool, Nullable};

    provider (id) {
        id -> BigInt,
        provider_key -> Text,
        name -> Text,
        is_enabled -> Bool,
        deleted_at -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
        provider_api_key_mode -> ProviderApiKeyModeMapping,
    }
}

diesel::table! {
    use crate::schema::enum_def::UpstreamProfileTypeMapping;
    use diesel::sql_types::{BigInt, Text, Bool, Nullable};

    upstream_source (id) {
        id -> BigInt,
        provider_id -> BigInt,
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
        deleted_at -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Binary, Bool, Integer, Nullable, Text};

    provider_api_key (id) {
        id -> BigInt,
        provider_id -> BigInt,
        description -> Nullable<Text>,
        key_prefix -> Text,
        key_last4 -> Text,
        secret_ciphertext -> Nullable<Binary>,
        secret_nonce -> Nullable<Binary>,
        secret_format_version -> Nullable<Integer>,
        secret_key_fingerprint -> Nullable<Text>,
        secret_hmac -> Nullable<Text>,
        deleted_at -> Nullable<BigInt>,
        is_enabled -> Bool,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    use diesel::sql_types::BigInt;

    metric_ingested_request_record (request_record_id) {
        request_record_id -> BigInt,
        received_at -> BigInt,
        completed_at -> BigInt,
        ingested_at -> BigInt,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Nullable, Text};

    request_artifact (request_record_id, artifact_kind) {
        request_record_id -> BigInt,
        artifact_kind -> Text,
        capture_outcome -> Text,
        partial_reason -> Nullable<Text>,
        failure_code -> Nullable<Text>,
        body_representation -> Text,
        storage_format -> Nullable<Text>,
        content_type -> Text,
        content_encoding -> Text,
        original_size_bytes -> Nullable<BigInt>,
        stored_size_bytes -> Nullable<BigInt>,
        content_sha256 -> Nullable<Text>,
        object_sha256 -> Nullable<Text>,
        storage_backend -> Nullable<Text>,
        object_key -> Nullable<Text>,
        object_state -> Text,
        captured_at -> BigInt,
        object_state_updated_at -> BigInt,
        last_verified_at -> Nullable<BigInt>,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Integer, Text};

    request_evidence_envelope_receipt (request_id) {
        request_id -> Text,
        request_record_id -> BigInt,
        schema_version -> Integer,
        content_sha256 -> Text,
        diagnostic_event_count -> Integer,
        artifact_count -> Integer,
        persisted_at -> BigInt,
    }
}

diesel::table! {
    use crate::schema::enum_def::ExecutionStageMapping;
    use diesel::sql_types::{BigInt, Bool, Integer, Text};

    request_diagnostic_event (event_id) {
        event_id -> BigInt,
        request_id -> Text,
        request_record_id -> BigInt,
        sequence -> Integer,
        scope -> Text,
        stage -> ExecutionStageMapping,
        kind -> Text,
        event_schema_version -> Integer,
        occurred_after_ms -> BigInt,
        summary -> Text,
        summary_truncated -> Bool,
        summary_original_bytes -> BigInt,
    }
}

diesel::table! {
    use crate::schema::enum_def::DownstreamProtocolMapping;
    use diesel::sql_types::{BigInt, Bool, Nullable, Text};

    request_diagnostic_source (event_id) {
        event_id -> BigInt,
        selected -> Bool,
        selection_mode -> Text,
        downstream_protocol -> DownstreamProtocolMapping,
        selection_reason -> Nullable<Text>,
        selection_failure -> Nullable<Text>,
        source_id -> Nullable<BigInt>,
        total_count -> BigInt,
        eligible_count -> BigInt,
        protocol_match_count -> BigInt,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Bool, Nullable, Text};

    request_diagnostic_acl (event_id) {
        event_id -> BigInt,
        allowed -> Bool,
        decision_origin -> Text,
        effect -> Text,
        rule_id -> Nullable<BigInt>,
        rule_scope -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Nullable, Text};

    request_diagnostic_governance (event_id) {
        event_id -> BigInt,
        decision -> Text,
        dimension -> Nullable<Text>,
        limit_value -> Nullable<BigInt>,
        observed_value -> Nullable<BigInt>,
        currency -> Nullable<Text>,
        retry_after_ms -> Nullable<BigInt>,
        failure_kind -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Bool, Nullable, Text};

    request_diagnostic_provider_key (event_id) {
        event_id -> BigInt,
        selected -> Bool,
        strategy -> Text,
        eligible_count -> BigInt,
        provider_key_id -> Nullable<BigInt>,
        failure_kind -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Bool, Nullable, Text};

    request_diagnostic_patch_evaluation (event_id) {
        event_id -> BigInt,
        source_id -> BigInt,
        model_id -> Nullable<BigInt>,
        suffix -> Nullable<Text>,
        suffix_truncated -> Nullable<Bool>,
        suffix_original_bytes -> Nullable<BigInt>,
        executable -> Bool,
        relevant_layer_count -> BigInt,
        applied_count -> BigInt,
        overridden_count -> BigInt,
        conflict_count -> BigInt,
        failure_kind -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Bool, Text};

    request_diagnostic_patch_layer (event_id) {
        event_id -> BigInt,
        variant_id -> BigInt,
        origin -> Text,
        status -> Text,
        rule_count -> BigInt,
        enabled -> Bool,
        tombstone -> Bool,
    }
}

diesel::table! {
    use crate::schema::enum_def::RequestPatchOperationMapping;
    use crate::schema::enum_def::RequestPatchPlacementMapping;
    use diesel::sql_types::{BigInt, Bool, Nullable, Text};

    request_diagnostic_patch_rule (event_id) {
        event_id -> BigInt,
        disposition -> Text,
        variant_id -> BigInt,
        rule_id -> BigInt,
        origin -> Text,
        placement -> RequestPatchPlacementMapping,
        target -> Text,
        target_truncated -> Bool,
        target_original_bytes -> BigInt,
        action -> RequestPatchOperationMapping,
        application_order -> Nullable<BigInt>,
        effective_rule_id -> Nullable<BigInt>,
    }
}

diesel::table! {
    use crate::schema::enum_def::RequestPatchPlacementMapping;
    use diesel::sql_types::{BigInt, Bool, Text};

    request_diagnostic_patch_conflict (event_id) {
        event_id -> BigInt,
        lower_variant_id -> BigInt,
        lower_rule_id -> BigInt,
        lower_origin -> Text,
        higher_variant_id -> BigInt,
        higher_rule_id -> BigInt,
        higher_origin -> Text,
        placement -> RequestPatchPlacementMapping,
        lower_target -> Text,
        lower_target_truncated -> Bool,
        lower_target_original_bytes -> BigInt,
        higher_target -> Text,
        higher_target_truncated -> Bool,
        higher_target_original_bytes -> BigInt,
        target_relation -> Text,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Text};

    request_diagnostic_transform_segment (event_id) {
        event_id -> BigInt,
        segment -> Text,
        total_fact_count -> BigInt,
        internal_retained_count -> BigInt,
        internal_dropped_count -> BigInt,
        issue_group_retained_count -> BigInt,
        omitted_fatal_issue_fact_count -> BigInt,
        omitted_reject_issue_fact_count -> BigInt,
        omitted_major_loss_issue_fact_count -> BigInt,
        omitted_observation_degraded_issue_fact_count -> BigInt,
        omitted_minor_loss_issue_fact_count -> BigInt,
        passthrough_count -> BigInt,
        lossless_count -> BigInt,
        controlled_loss_minor_count -> BigInt,
        controlled_loss_major_count -> BigInt,
        explicit_reject_count -> BigInt,
        fatal_error_count -> BigInt,
        observation_degraded_count -> BigInt,
        highest_outcome -> Text,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Nullable, Text};

    request_diagnostic_transform_issue (event_id) {
        event_id -> BigInt,
        segment -> Text,
        phase -> Text,
        semantic_unit -> Text,
        outcome -> Text,
        action -> Text,
        reason_code -> Text,
        occurrence_count -> BigInt,
        first_internal_sequence -> BigInt,
        failure_origin -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::BigInt;

    request_diagnostic_truncation (event_id) {
        event_id -> BigInt,
        event_limit -> BigInt,
        observed -> BigInt,
        recorded -> BigInt,
        omitted -> BigInt,
        omitted_applied -> BigInt,
        omitted_overridden -> BigInt,
        omitted_conflict -> BigInt,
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
    use diesel::sql_types::{BigInt, Bool, Integer, Nullable, Text};

    request_record (record_id) {
        record_id -> BigInt,
        request_id -> Text,
        client_request_id -> Nullable<Text>,
        api_key_id -> BigInt,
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
        downstream_request_url_original_bytes -> Nullable<BigInt>,
        requested_model_name -> Nullable<Text>,
        base_requested_model_name -> Nullable<Text>,
        resolved_patch_suffix -> Nullable<Text>,
        provider_id -> Nullable<BigInt>,
        provider_key -> Nullable<Text>,
        provider_name -> Nullable<Text>,
        model_id -> Nullable<BigInt>,
        model_name -> Nullable<Text>,
        real_model_name -> Nullable<Text>,
        model_kind -> Nullable<ModelKindMapping>,
        source_id -> Nullable<BigInt>,
        source_profile_type -> Nullable<UpstreamProfileTypeMapping>,
        source_base_url -> Nullable<Text>,
        source_base_url_truncated -> Nullable<Bool>,
        source_base_url_original_bytes -> Nullable<BigInt>,
        upstream_protocol -> Nullable<UpstreamProtocolMapping>,
        source_selection_reason -> Nullable<Text>,
        provider_key_id -> Nullable<BigInt>,
        provider_key_prefix -> Nullable<Text>,
        provider_key_last4 -> Nullable<Text>,
        upstream_method -> Nullable<Text>,
        upstream_request_url -> Nullable<Text>,
        upstream_request_url_truncated -> Nullable<Bool>,
        upstream_request_url_original_bytes -> Nullable<BigInt>,
        upstream_http_status -> Nullable<Integer>,
        actual_response_mode -> ActualResponseModeMapping,
        downstream_http_status -> Nullable<Integer>,
        status -> RequestRecordStatusMapping,
        terminal_stage -> ExecutionStageMapping,
        visibility -> ResponseVisibilityMapping,
        error_code -> Nullable<Text>,
        error_http_status -> Nullable<Integer>,
        timeout_phase -> Nullable<TimeoutPhaseMapping>,
        retry_after_seconds -> Nullable<BigInt>,
        error_summary -> Nullable<Text>,
        error_summary_truncated -> Nullable<Bool>,
        error_summary_original_bytes -> Nullable<BigInt>,
        received_at -> BigInt,
        completed_at -> BigInt,
        persisted_at -> BigInt,
        total_duration_ms -> BigInt,
        upstream_request_sent_after_ms -> Nullable<BigInt>,
        upstream_response_headers_after_ms -> Nullable<BigInt>,
        upstream_first_body_chunk_after_ms -> Nullable<BigInt>,
        first_response_body_after_ms -> Nullable<BigInt>,
        first_token_after_ms -> Nullable<BigInt>,
        max_upstream_response_idle_ms -> Nullable<BigInt>,
        total_input_tokens -> Nullable<BigInt>,
        total_output_tokens -> Nullable<BigInt>,
        input_text_tokens -> Nullable<BigInt>,
        output_text_tokens -> Nullable<BigInt>,
        input_image_tokens -> Nullable<BigInt>,
        output_image_tokens -> Nullable<BigInt>,
        cache_read_tokens -> Nullable<BigInt>,
        cache_write_tokens -> Nullable<BigInt>,
        reasoning_tokens -> Nullable<BigInt>,
        total_tokens -> Nullable<BigInt>,
        estimated_cost_nanos -> Nullable<BigInt>,
        estimated_cost_currency -> Nullable<Text>,
        cost_catalog_id -> Nullable<BigInt>,
        cost_catalog_version_id -> Nullable<BigInt>,
        cost_snapshot_json -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Nullable, Text};

    metric_request_rollup_minute (bucket_start_ms, scope_type, scope_id) {
        bucket_start_ms -> BigInt,
        scope_type -> Text,
        scope_id -> Text,
        scope_label -> Nullable<Text>,
        request_count -> BigInt,
        success_count -> BigInt,
        error_count -> BigInt,
        cancelled_count -> BigInt,
        time_to_first_response_body_sum_ms -> BigInt,
        time_to_first_response_body_count -> BigInt,
        ttft_sum_ms -> BigInt,
        ttft_count -> BigInt,
        total_latency_sum_ms -> BigInt,
        total_latency_count -> BigInt,
        input_tokens -> BigInt,
        output_tokens -> BigInt,
        reasoning_tokens -> BigInt,
        total_tokens -> BigInt,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Integer, Text};

    metric_http_status_rollup_minute (bucket_start_ms, scope_type, scope_id, http_status) {
        bucket_start_ms -> BigInt,
        scope_type -> Text,
        scope_id -> Text,
        http_status -> Integer,
        count -> BigInt,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Text};

    metric_cost_rollup_minute (bucket_start_ms, scope_type, scope_id, currency) {
        bucket_start_ms -> BigInt,
        scope_type -> Text,
        scope_id -> Text,
        currency -> Text,
        amount_nanos -> BigInt,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    use crate::schema::enum_def::RequestPatchOperationMapping;
    use crate::schema::enum_def::RequestPatchPlacementMapping;
    use diesel::sql_types::{BigInt, Bool, Nullable, Text};

    request_patch_rule (id) {
        id -> BigInt,
        variant_id -> BigInt,
        placement -> RequestPatchPlacementMapping,
        target -> Text,
        operation -> RequestPatchOperationMapping,
        value_json -> Nullable<Text>,
        description -> Nullable<Text>,
        deleted_at -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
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
