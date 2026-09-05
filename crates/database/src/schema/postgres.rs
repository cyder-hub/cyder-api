// @generated automatically by Diesel CLI.

diesel::table! {
    use crate::schema::db_enum::ActionMapping;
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
    use crate::schema::db_enum::ActionMapping;
    use crate::schema::db_enum::RuleScopeMapping;
    use diesel::sql_types::{Int4, Int8, Bool, Text, Nullable};

    api_key_acl_rule (id) {
        id -> Int8,
        api_key_id -> Int8,
        effect -> ActionMapping,
        scope -> RuleScopeMapping,
        provider_id -> Nullable<Int8>,
        model_id -> Nullable<Int8>,
        logical_model_id -> Nullable<Int8>,
        priority -> Int4,
        is_enabled -> Bool,
        description -> Nullable<Text>,
        created_at -> Int8,
        updated_at -> Int8,
        deleted_at -> Nullable<Int8>,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Nullable};

    api_key_rollup_daily (api_key_id, day_bucket) {
        api_key_id -> Int8,
        day_bucket -> Int8,
        request_count -> Int8,
        known_token_lower_bound -> Int8,
        token_usage_gap_count -> Int8,
        last_request_at -> Nullable<Int8>,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Nullable};

    api_key_rollup_monthly (api_key_id, month_bucket) {
        api_key_id -> Int8,
        month_bucket -> Int8,
        request_count -> Int8,
        known_token_lower_bound -> Int8,
        token_usage_gap_count -> Int8,
        last_request_at -> Nullable<Int8>,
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
    use diesel::sql_types::{Int8, Binary, Int4, Nullable, Text};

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
    use diesel::sql_types::{Int8, Bool, Nullable, Text};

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
    use crate::schema::db_enum::BillingModeMapping;
    use crate::schema::db_enum::ModelKindMapping;
    use diesel::sql_types::{Int8, Bool, Nullable, Text};

    model (id) {
        id -> Int8,
        provider_id -> Int8,
        model_name -> Text,
        real_model_name -> Nullable<Text>,
        model_kind -> ModelKindMapping,
        source_selection_mode -> Text,
        billing_mode -> BillingModeMapping,
        is_enabled -> Bool,
        is_direct_access_enabled -> Bool,
        deleted_at -> Nullable<Int8>,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    use crate::schema::db_enum::ModelKindMapping;
    use diesel::sql_types::{Int8, Bool, Nullable, Text};

    logical_model (id) {
        id -> Int8,
        name -> Text,
        description -> Nullable<Text>,
        model_kind -> ModelKindMapping,
        target_model_id -> Int8,
        is_enabled -> Bool,
        revision -> Int8,
        deleted_at -> Nullable<Int8>,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Bool};

    model_source_binding (model_id, source_id) {
        model_id -> Int8,
        source_id -> Int8,
        is_default -> Bool,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    use crate::schema::db_enum::ModelKindMapping;
    use diesel::sql_types::{Int8, Nullable, Text};

    rate_card (id) {
        id -> Int8,
        name -> Text,
        name_key -> Text,
        description -> Nullable<Text>,
        model_kind -> ModelKindMapping,
        currency_code -> Text,
        state -> Text,
        revision -> Int8,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Nullable, Text};

    rate_card_version (id) {
        id -> Int8,
        rate_card_id -> Int8,
        version_number -> Int8,
        state -> Text,
        revision -> Int8,
        effective_from -> Nullable<Int8>,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::Int8;

    rate_card_price_band (id) {
        id -> Int8,
        version_id -> Int8,
        min_total_input_tokens -> Int8,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Nullable, Text};

    rate_card_price_item (id) {
        id -> Int8,
        price_band_id -> Int8,
        meter -> Text,
        amount_picos -> Int8,
        pricing_quantity -> Int8,
        charge_trigger -> Nullable<Text>,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Int2};

    rate_card_tou_window (id) {
        id -> Int8,
        version_id -> Int8,
        weekday -> Int2,
        start_minute -> Int2,
        end_minute -> Int2,
        multiplier_ppm -> Int8,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::Int8;

    model_rate_card_binding (model_id) {
        model_id -> Int8,
        rate_card_id -> Int8,
        revision -> Int8,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    use crate::schema::db_enum::ProviderApiKeyModeMapping;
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
    use crate::schema::db_enum::{ReportedCostProfileMapping, UpstreamProfileTypeMapping};
    use diesel::sql_types::{Int8, Text, Bool, Nullable};

    upstream_source (id) {
        id -> Int8,
        provider_id -> Int8,
        profile_type -> UpstreamProfileTypeMapping,
        reported_cost_profile -> ReportedCostProfileMapping,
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
    use diesel::sql_types::{Int8, Nullable, Text};

    promotion (id) {
        id -> Int8,
        name -> Text,
        description -> Nullable<Text>,
        scope -> Text,
        provider_id -> Nullable<Int8>,
        model_id -> Nullable<Int8>,
        multiplier_ppm -> Int8,
        starts_at -> Int8,
        ends_at -> Nullable<Int8>,
        revision -> Int8,
        cancelled_at -> Nullable<Int8>,
        terminated_at -> Nullable<Int8>,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Binary, Bool, Int4, Nullable, Text};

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
    use diesel::sql_types::{Int8, Bool, Int4, Text};

    request_evidence_envelope_receipt (request_id) {
        request_id -> Text,
        request_record_id -> Int8,
        schema_version -> Int4,
        content_sha256 -> Text,
        diagnostic_event_count -> Int4,
        artifact_count -> Int4,
        usage_fact_present -> Bool,
        cost_fact_present -> Bool,
        credit_settlement_present -> Bool,
        credit_transaction_count -> Int4,
        persisted_at -> Int8,
    }
}

diesel::table! {
    use crate::schema::db_enum::ExecutionStageMapping;
    use diesel::sql_types::{Int8, Bool, Int4, Text};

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
    use crate::schema::db_enum::DownstreamProtocolMapping;
    use diesel::sql_types::{Int8, Bool, Nullable, Text};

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
    use diesel::sql_types::{Int8, Bool, Nullable, Text};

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
        retry_after_ms -> Nullable<Int8>,
        failure_kind -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Text};

    request_diagnostic_usage (event_id) {
        event_id -> Int8,
        reason -> Text,
        affected_fields -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Text};

    request_diagnostic_billing (event_id) {
        event_id -> Int8,
        reason -> Text,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Bool, Nullable, Text};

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
    use diesel::sql_types::{Int8, Bool, Nullable, Text};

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
    use diesel::sql_types::{Int8, Bool, Text};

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
    use crate::schema::db_enum::RequestPatchOperationMapping;
    use crate::schema::db_enum::RequestPatchPlacementMapping;
    use diesel::sql_types::{Int8, Bool, Nullable, Text};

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
    use crate::schema::db_enum::RequestPatchPlacementMapping;
    use diesel::sql_types::{Int8, Bool, Text};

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
    use crate::schema::db_enum::ActualResponseModeMapping;
    use crate::schema::db_enum::DownstreamProtocolMapping;
    use crate::schema::db_enum::ExecutionStageMapping;
    use crate::schema::db_enum::ModelKindMapping;
    use crate::schema::db_enum::RequestOperationMapping;
    use crate::schema::db_enum::RequestRecordStatusMapping;
    use crate::schema::db_enum::RequestStreamModeMapping;
    use crate::schema::db_enum::ResponseVisibilityMapping;
    use crate::schema::db_enum::TimeoutPhaseMapping;
    use crate::schema::db_enum::UpstreamProfileTypeMapping;
    use crate::schema::db_enum::UpstreamProtocolMapping;
    use crate::schema::db_enum::UpstreamOutcomeMapping;
    use diesel::sql_types::{Int8, Bool, Int4, Nullable, Text};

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
        requested_model_name -> Nullable<Text>,
        base_requested_model_name -> Nullable<Text>,
        resolved_patch_suffix -> Nullable<Text>,
        logical_model_id -> Nullable<Int8>,
        logical_model_name_snapshot -> Nullable<Text>,
        logical_model_revision -> Nullable<Int8>,
        provider_id -> Nullable<Int8>,
        provider_key -> Nullable<Text>,
        provider_name -> Nullable<Text>,
        model_id -> Nullable<Int8>,
        model_name -> Nullable<Text>,
        real_model_name -> Nullable<Text>,
        model_kind -> Nullable<ModelKindMapping>,
        source_id -> Nullable<Int8>,
        source_profile_type -> Nullable<UpstreamProfileTypeMapping>,
        upstream_protocol -> Nullable<UpstreamProtocolMapping>,
        source_selection_reason -> Nullable<Text>,
        provider_key_id -> Nullable<Int8>,
        provider_key_prefix -> Nullable<Text>,
        provider_key_last4 -> Nullable<Text>,
        upstream_method -> Nullable<Text>,
        upstream_http_status -> Nullable<Int4>,
        upstream_outcome -> UpstreamOutcomeMapping,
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
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Bool, Nullable, Text};

    request_record_url_snapshot (request_record_id) {
        request_record_id -> Int8,
        downstream_request_url -> Nullable<Text>,
        downstream_request_url_truncated -> Nullable<Bool>,
        downstream_request_url_original_bytes -> Nullable<Int8>,
        source_base_url -> Nullable<Text>,
        source_base_url_truncated -> Nullable<Bool>,
        source_base_url_original_bytes -> Nullable<Int8>,
        upstream_request_url -> Nullable<Text>,
        upstream_request_url_truncated -> Nullable<Bool>,
        upstream_request_url_original_bytes -> Nullable<Int8>,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Bool, Nullable, Int2, Text};

    cost_analysis_request_projection (request_record_id) {
        request_record_id -> Int8,
        projection_epoch -> Int8,
        source_fingerprint -> Text,
        source_changed_at -> Int8,
        projected_at -> Int8,
        request_id -> Text,
        api_key_id -> Int8,
        api_key_name -> Text,
        api_key_prefix -> Text,
        api_key_last4 -> Text,
        provider_id -> Nullable<Int8>,
        provider_name -> Nullable<Text>,
        model_id -> Nullable<Int8>,
        model_name -> Nullable<Text>,
        source_id -> Nullable<Int8>,
        source_label -> Nullable<Text>,
        downstream_protocol -> Text,
        upstream_protocol -> Nullable<Text>,
        model_kind -> Nullable<Text>,
        request_status -> Text,
        upstream_dispatched -> Bool,
        received_at -> Int8,
        completed_at -> Int8,
        cost_event_at -> Int8,
        requested_model_namespace -> Text,
        requested_model_variant -> Text,
        requested_model_name -> Nullable<Text>,
        base_requested_model_name -> Nullable<Text>,
        resolved_patch_suffix -> Nullable<Text>,
        logical_model_id -> Nullable<Int8>,
        logical_model_name_snapshot -> Nullable<Text>,
        logical_model_revision -> Nullable<Int8>,
        rating_status -> Nullable<Text>,
        context_state -> Nullable<Text>,
        rate_card_id -> Nullable<Int8>,
        rate_card_version_id -> Nullable<Int8>,
        rate_card_version_number -> Nullable<Int8>,
        promotion_id -> Nullable<Int8>,
        version_currency_code -> Nullable<Text>,
        calculated_currency_code -> Nullable<Text>,
        calculated_amount_picos -> Nullable<Int8>,
        known_subtotal_currency_code -> Nullable<Text>,
        known_subtotal_amount_picos -> Nullable<Int8>,
        local_currency_code -> Nullable<Text>,
        reported_profile -> Text,
        reported_state -> Text,
        reported_currency_code -> Nullable<Text>,
        reported_amount_picos -> Nullable<Int8>,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Nullable, Int2};

    cost_analysis_usage_projection (request_record_id) {
        request_record_id -> Int8,
        projection_epoch -> Int8,
        usage_billability -> Nullable<Int2>,
        usage_completeness -> Nullable<Int2>,
        usage_finality -> Nullable<Int2>,
        token_uncached_input_quantity -> Nullable<Int8>,
        token_uncached_input_source -> Nullable<Int2>,
        token_cache_write_quantity -> Nullable<Int8>,
        token_cache_write_source -> Nullable<Int2>,
        token_cache_read_quantity -> Nullable<Int8>,
        token_cache_read_source -> Nullable<Int2>,
        token_output_quantity -> Nullable<Int8>,
        token_output_source -> Nullable<Int2>,
        request_count_quantity -> Nullable<Int8>,
        request_count_source -> Nullable<Int2>,
        image_input_count_quantity -> Nullable<Int8>,
        image_input_count_source -> Nullable<Int2>,
        image_output_count_quantity -> Nullable<Int8>,
        image_output_count_source -> Nullable<Int2>,
        reasoning_output_tokens_quantity -> Nullable<Int8>,
        reasoning_output_tokens_source -> Nullable<Int2>,
        image_input_tokens_quantity -> Nullable<Int8>,
        image_input_tokens_source -> Nullable<Int2>,
        image_output_tokens_quantity -> Nullable<Int8>,
        image_output_tokens_source -> Nullable<Int2>,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Nullable, Int2, Text};

    cost_analysis_gap_projection (request_record_id, ordinal) {
        request_record_id -> Int8,
        ordinal -> Int2,
        projection_epoch -> Int8,
        code -> Text,
        meter -> Nullable<Text>,
        rule_id -> Nullable<Int8>,
        safe_message -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Nullable, Int2, Text};

    cost_analysis_projection_state (id) {
        id -> Int2,
        active_epoch -> Int8,
        mode -> Text,
        health -> Text,
        rolling_audit_cursor_request_record_id -> Nullable<Int8>,
        source_watermark_at -> Nullable<Int8>,
        projected_watermark_at -> Nullable<Int8>,
        last_success_at -> Nullable<Int8>,
        last_reconciliation_at -> Nullable<Int8>,
        last_rebuild_started_at -> Nullable<Int8>,
        last_rebuild_completed_at -> Nullable<Int8>,
        last_observed_pending -> Int8,
        last_observed_scanned -> Int8,
        last_observed_repaired -> Int8,
        last_observed_failed -> Int8,
        consecutive_failures -> Int8,
        last_safe_error_code -> Nullable<Text>,
        updated_at -> Int8,
    }
}

diesel::table! {
    use crate::schema::db_enum::{BillingModeMapping, CostNonBillableReasonMapping};
    use crate::schema::db_enum::ModelKindMapping;
    use diesel::sql_types::{Int8, Nullable, Int2, Text};

    cost_fact (id) {
        id -> Int8,
        request_record_id -> Int8,
        billing_mode -> BillingModeMapping,
        non_billable_reason -> Nullable<CostNonBillableReasonMapping>,
        status -> Text,
        pricing_at -> Nullable<Int8>,
        schema_version -> Int2,
        engine_version -> Int2,
        input_fingerprint -> Text,
        context_state -> Nullable<Text>,
        provider_id -> Nullable<Int8>,
        model_id -> Nullable<Int8>,
        source_id -> Nullable<Int8>,
        binding_revision -> Nullable<Int8>,
        rate_card_id -> Nullable<Int8>,
        version_id -> Nullable<Int8>,
        version_number -> Nullable<Int8>,
        version_revision -> Nullable<Int8>,
        version_model_kind -> Nullable<ModelKindMapping>,
        version_currency_code -> Nullable<Text>,
        version_effective_from -> Nullable<Int8>,
        version_config_json -> Nullable<Text>,
        promotion_id -> Nullable<Int8>,
        promotion_revision -> Nullable<Int8>,
        promotion_scope -> Nullable<Text>,
        promotion_target_id -> Nullable<Int8>,
        promotion_multiplier_ppm -> Nullable<Int8>,
        promotion_starts_at -> Nullable<Int8>,
        promotion_ends_at -> Nullable<Int8>,
        calculated_currency_code -> Nullable<Text>,
        calculated_amount_picos -> Nullable<Int8>,
        known_subtotal_currency_code -> Nullable<Text>,
        known_subtotal_amount_picos -> Nullable<Int8>,
        created_at -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Bool, Nullable, Int2, Text};

    cost_fact_line (cost_fact_id, ordinal) {
        cost_fact_id -> Int8,
        ordinal -> Int2,
        meter -> Text,
        usage_quantity -> Nullable<Int8>,
        usage_source -> Nullable<Text>,
        band_min_total_input_tokens -> Int8,
        band_is_tier -> Bool,
        quoted_amount_picos -> Int8,
        pricing_quantity -> Int8,
        charge_trigger -> Nullable<Text>,
        trigger_matched -> Nullable<Bool>,
        tou_weekday -> Nullable<Int2>,
        tou_start_minute -> Nullable<Int2>,
        tou_end_minute -> Nullable<Int2>,
        tou_multiplier_ppm -> Int8,
        promotion_multiplier_ppm -> Int8,
        currency_code -> Text,
        amount_picos -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Nullable, Int2, Text};

    cost_fact_issue (cost_fact_id, ordinal) {
        cost_fact_id -> Int8,
        ordinal -> Int2,
        code -> Text,
        meter -> Nullable<Text>,
        rule_id -> Nullable<Int8>,
        safe_message -> Nullable<Text>,
    }
}

diesel::table! {
    use crate::schema::db_enum::{AccountCurrencyMapping, CreditAccountStatusMapping};
    use diesel::sql_types::{Int8, Nullable};

    credit_account (id) {
        id -> Int8,
        api_key_id -> Int8,
        currency -> AccountCurrencyMapping,
        status -> CreditAccountStatusMapping,
        revision -> Int8,
        created_at -> Int8,
        updated_at -> Int8,
        closed_at -> Nullable<Int8>,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Nullable, Text};

    credit_operation_receipt (operation_id) {
        operation_id -> Text,
        credit_account_id -> Int8,
        operation -> Text,
        amount_micros -> Int8,
        reason -> Text,
        payload_fingerprint -> Text,
        credit_transaction_id -> Nullable<Int8>,
        resulting_available_amount_picos -> Int8,
        projection_revision -> Int8,
        created_at -> Int8,
    }
}

diesel::table! {
    use crate::schema::db_enum::{
        CreditReplenishmentIntervalMapping, CreditReplenishmentModeMapping,
    };
    use diesel::sql_types::{Int8, Nullable, Text};

    credit_replenishment_plan_version (id) {
        id -> Int8,
        plan_id -> Int8,
        version -> Int8,
        mode -> CreditReplenishmentModeMapping,
        amount_picos -> Int8,
        cap_amount_picos -> Nullable<Int8>,
        interval_kind -> CreditReplenishmentIntervalMapping,
        timezone -> Text,
        effective_from -> Int8,
        created_at -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Bool, Nullable};

    credit_replenishment_plan (id) {
        id -> Int8,
        credit_account_id -> Int8,
        revision -> Int8,
        enabled -> Bool,
        next_scheduled_at -> Nullable<Int8>,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Text};

    credit_replenishment_cycle (id) {
        id -> Int8,
        plan_id -> Int8,
        plan_version_id -> Int8,
        local_cycle_key -> Text,
        scheduled_at -> Int8,
        balance_before_picos -> Int8,
        balance_after_picos -> Int8,
        granted_amount_picos -> Int8,
        created_at -> Int8,
    }
}

diesel::table! {
    use crate::schema::db_enum::CreditTransactionKindMapping;
    use diesel::sql_types::{Int8, Nullable, Text};

    credit_transaction (id) {
        id -> Int8,
        credit_account_id -> Int8,
        kind -> CreditTransactionKindMapping,
        amount_picos -> Int8,
        operation_id -> Nullable<Text>,
        reason -> Nullable<Text>,
        request_record_id -> Nullable<Int8>,
        replenishment_cycle_id -> Nullable<Int8>,
        created_at -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Nullable};

    credit_balance_projection (credit_account_id) {
        credit_account_id -> Int8,
        revision -> Int8,
        available_amount_picos -> Int8,
        consumed_amount_picos -> Int8,
        unknown_exposure_count -> Int8,
        last_transaction_id -> Nullable<Int8>,
        updated_at -> Int8,
    }
}

diesel::table! {
    use crate::schema::db_enum::{
        AccountCurrencyMapping, CreditSettlementStatusMapping,
    };
    use diesel::sql_types::{Int8, Nullable, Text};

    credit_settlement (id) {
        id -> Int8,
        request_record_id -> Int8,
        cost_fact_id -> Int8,
        credit_account_id -> Int8,
        fx_rate_fact_id -> Int8,
        status -> CreditSettlementStatusMapping,
        source_currency -> Nullable<Text>,
        source_amount_picos -> Nullable<Int8>,
        account_currency -> AccountCurrencyMapping,
        converted_amount_picos -> Nullable<Int8>,
        credit_transaction_id -> Nullable<Int8>,
        unknown_exposure_delta -> Int8,
        failure_reason -> Nullable<Text>,
        created_at -> Int8,
    }
}

diesel::table! {
    use crate::schema::db_enum::FxRateProviderMapping;
    use diesel::sql_types::{Int8, Bool, Nullable, Int2, Text};

    fx_rate_source_state (id) {
        id -> Int2,
        automatic_enabled -> Bool,
        active_provider -> FxRateProviderMapping,
        pending_provider -> Nullable<FxRateProviderMapping>,
        manual_override -> Bool,
        revision -> Int8,
        last_attempt_at -> Nullable<Int8>,
        last_success_at -> Nullable<Int8>,
        last_error_code -> Nullable<Text>,
        updated_at -> Int8,
    }
}

diesel::table! {
    use crate::schema::db_enum::{FxObservationKindMapping, FxRateProviderMapping};
    use diesel::sql_types::{Int8, Nullable, Text};

    fx_rate_observation (id) {
        id -> Int8,
        kind -> FxObservationKindMapping,
        provider -> FxRateProviderMapping,
        provider_date -> Text,
        published_at -> Int8,
        fetched_at -> Int8,
        effective_at -> Int8,
        server_local_date -> Text,
        fingerprint -> Text,
        raw_sha256 -> Nullable<Text>,
        manual_reason -> Nullable<Text>,
        created_at -> Int8,
    }
}

diesel::table! {
    use crate::schema::db_enum::FxRateDerivationMapping;
    use diesel::sql_types::{Int8, Nullable, Text};

    fx_rate_fact (id) {
        id -> Int8,
        observation_id -> Int8,
        base_currency -> Text,
        quote_currency -> Text,
        rate_numerator -> Int8,
        rate_denominator -> Int8,
        derivation -> FxRateDerivationMapping,
        parent_fact_id_a -> Nullable<Int8>,
        parent_fact_id_b -> Nullable<Int8>,
        provider_date -> Text,
        published_at -> Int8,
        effective_at -> Int8,
        fingerprint -> Text,
        created_at -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Bool, Nullable, Text};

    reported_cost_evidence (request_record_id) {
        request_record_id -> Int8,
        profile -> Text,
        state -> Text,
        amount_picos -> Nullable<Int8>,
        raw_scalar -> Nullable<Text>,
        json_path -> Nullable<Text>,
        details_json -> Nullable<Text>,
        details_original_size_bytes -> Nullable<Int8>,
        details_sha256 -> Nullable<Text>,
        details_truncated -> Bool,
        error_code -> Nullable<Text>,
        observed_at -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Int2, Nullable};

    usage_fact (request_record_id) {
        request_record_id -> Int8,
        schema_version -> Int2,
        billability -> Int2,
        completeness -> Int2,
        finality -> Int2,
        token_uncached_input_quantity -> Nullable<Int8>,
        token_uncached_input_source -> Nullable<Int2>,
        token_cache_write_quantity -> Nullable<Int8>,
        token_cache_write_source -> Nullable<Int2>,
        token_cache_read_quantity -> Nullable<Int8>,
        token_cache_read_source -> Nullable<Int2>,
        token_output_quantity -> Nullable<Int8>,
        token_output_source -> Nullable<Int2>,
        request_count_quantity -> Int8,
        request_count_source -> Int2,
        image_input_count_quantity -> Nullable<Int8>,
        image_input_count_source -> Nullable<Int2>,
        image_output_count_quantity -> Nullable<Int8>,
        image_output_count_source -> Nullable<Int2>,
        reasoning_output_tokens_quantity -> Nullable<Int8>,
        reasoning_output_tokens_source -> Nullable<Int2>,
        image_input_tokens_quantity -> Nullable<Int8>,
        image_input_tokens_source -> Nullable<Int2>,
        image_output_tokens_quantity -> Nullable<Int8>,
        image_output_tokens_source -> Nullable<Int2>,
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
        token_uncached_input_sum -> Int8,
        token_uncached_input_known_count -> Int8,
        token_cache_write_sum -> Int8,
        token_cache_write_known_count -> Int8,
        token_cache_read_sum -> Int8,
        token_cache_read_known_count -> Int8,
        token_output_sum -> Int8,
        token_output_known_count -> Int8,
        request_meter_sum -> Int8,
        request_meter_known_count -> Int8,
        image_input_count_sum -> Int8,
        image_input_count_known_count -> Int8,
        image_output_count_sum -> Int8,
        image_output_count_known_count -> Int8,
        reasoning_output_tokens_sum -> Int8,
        reasoning_output_tokens_known_count -> Int8,
        image_input_tokens_sum -> Int8,
        image_input_tokens_known_count -> Int8,
        image_output_tokens_sum -> Int8,
        image_output_tokens_known_count -> Int8,
        usage_fact_count -> Int8,
        usage_complete_count -> Int8,
        usage_partial_count -> Int8,
        usage_non_final_count -> Int8,
        token_usage_gap_count -> Int8,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    use diesel::sql_types::{Int8, Int4, Text};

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
    use crate::schema::db_enum::RequestPatchOperationMapping;
    use crate::schema::db_enum::RequestPatchPlacementMapping;
    use diesel::sql_types::{Int8, Bool, Nullable, Text};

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

diesel::table! {
    use diesel::sql_types::{Int4, Int8, Text};

    portable_config_import_receipt (manifest_id) {
        manifest_id -> Text,
        package_digest -> Text,
        container_version -> Int4,
        resource_schema_version -> Int4,
        exported_at -> Int8,
        applied_at -> Int8,
        module_counts_json -> Text,
        apply_summary_json -> Text,
    }
}

diesel::joinable!(api_key_acl_rule -> api_key (api_key_id));
diesel::joinable!(api_key_acl_rule -> logical_model (logical_model_id));
diesel::joinable!(api_key_acl_rule -> model (model_id));
diesel::joinable!(api_key_acl_rule -> provider (provider_id));
diesel::joinable!(api_key_rollup_daily -> api_key (api_key_id));
diesel::joinable!(api_key_rollup_monthly -> api_key (api_key_id));
diesel::joinable!(cost_analysis_gap_projection -> cost_analysis_request_projection (request_record_id));
diesel::joinable!(cost_analysis_request_projection -> request_record (request_record_id));
diesel::joinable!(cost_analysis_usage_projection -> cost_analysis_request_projection (request_record_id));
diesel::joinable!(credit_account -> api_key (api_key_id));
diesel::joinable!(credit_balance_projection -> credit_account (credit_account_id));
diesel::joinable!(credit_operation_receipt -> credit_account (credit_account_id));
diesel::joinable!(credit_replenishment_cycle -> credit_replenishment_plan (plan_id));
diesel::joinable!(credit_replenishment_cycle -> credit_replenishment_plan_version (plan_version_id));
diesel::joinable!(credit_replenishment_plan -> credit_account (credit_account_id));
diesel::joinable!(credit_replenishment_plan_version -> credit_replenishment_plan (plan_id));
diesel::joinable!(credit_settlement -> cost_fact (cost_fact_id));
diesel::joinable!(credit_settlement -> credit_account (credit_account_id));
diesel::joinable!(credit_settlement -> credit_transaction (credit_transaction_id));
diesel::joinable!(credit_settlement -> fx_rate_fact (fx_rate_fact_id));
diesel::joinable!(credit_settlement -> request_record (request_record_id));
diesel::joinable!(credit_transaction -> credit_account (credit_account_id));
diesel::joinable!(credit_transaction -> credit_replenishment_cycle (replenishment_cycle_id));
diesel::joinable!(credit_transaction -> request_record (request_record_id));
diesel::joinable!(cost_fact -> request_record (request_record_id));
diesel::joinable!(cost_fact_issue -> cost_fact (cost_fact_id));
diesel::joinable!(cost_fact_line -> cost_fact (cost_fact_id));
diesel::joinable!(fx_rate_fact -> fx_rate_observation (observation_id));
diesel::joinable!(logical_model -> model (target_model_id));
diesel::joinable!(model -> provider (provider_id));
diesel::joinable!(model_rate_card_binding -> model (model_id));
diesel::joinable!(model_rate_card_binding -> rate_card (rate_card_id));
diesel::joinable!(model_source_binding -> model (model_id));
diesel::joinable!(model_source_binding -> upstream_source (source_id));
diesel::joinable!(manager_totp_recovery_code -> manager_credential (manager_id));
diesel::joinable!(metric_ingested_request_record -> request_record (request_record_id));
diesel::joinable!(provider_api_key -> provider (provider_id));
diesel::joinable!(request_artifact -> request_record (request_record_id));
diesel::joinable!(request_record_url_snapshot -> request_record (request_record_id));
diesel::joinable!(request_diagnostic_acl -> request_diagnostic_event (event_id));
diesel::joinable!(request_diagnostic_event -> request_record (request_record_id));
diesel::joinable!(request_diagnostic_billing -> request_diagnostic_event (event_id));
diesel::joinable!(request_diagnostic_governance -> request_diagnostic_event (event_id));
diesel::joinable!(request_diagnostic_usage -> request_diagnostic_event (event_id));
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
diesel::joinable!(reported_cost_evidence -> request_record (request_record_id));
diesel::joinable!(rate_card_price_band -> rate_card_version (version_id));
diesel::joinable!(rate_card_price_item -> rate_card_price_band (price_band_id));
diesel::joinable!(rate_card_tou_window -> rate_card_version (version_id));
diesel::joinable!(rate_card_version -> rate_card (rate_card_id));
diesel::joinable!(upstream_source -> provider (provider_id));
diesel::joinable!(usage_fact -> request_record (request_record_id));

diesel::allow_tables_to_appear_in_same_query!(
    api_key,
    api_key_acl_rule,
    api_key_rollup_daily,
    api_key_rollup_monthly,
    cost_analysis_gap_projection,
    cost_analysis_projection_state,
    cost_analysis_request_projection,
    cost_analysis_usage_projection,
    cost_fact,
    cost_fact_issue,
    cost_fact_line,
    credit_account,
    credit_balance_projection,
    credit_operation_receipt,
    credit_replenishment_cycle,
    credit_replenishment_plan,
    credit_replenishment_plan_version,
    credit_settlement,
    credit_transaction,
    fx_rate_fact,
    fx_rate_observation,
    fx_rate_source_state,
    logical_model,
    manager_auth_instance,
    manager_credential,
    manager_totp_recovery_code,
    metric_http_status_rollup_minute,
    metric_ingested_request_record,
    metric_request_rollup_minute,
    model,
    model_rate_card_binding,
    model_source_binding,
    provider,
    provider_api_key,
    portable_config_import_receipt,
    promotion,
    rate_card,
    rate_card_price_band,
    rate_card_price_item,
    rate_card_tou_window,
    rate_card_version,
    request_artifact,
    request_diagnostic_acl,
    request_diagnostic_billing,
    request_diagnostic_event,
    request_diagnostic_governance,
    request_diagnostic_usage,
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
    request_record_url_snapshot,
    request_patch_rule,
    reported_cost_evidence,
    upstream_source,
    usage_fact,
);
