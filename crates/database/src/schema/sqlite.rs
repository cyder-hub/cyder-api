// @generated automatically by Diesel CLI.

diesel::table! {
    use crate::schema::db_enum::ActionMapping;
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
    use crate::schema::db_enum::ActionMapping;
    use crate::schema::db_enum::RuleScopeMapping;
    use diesel::sql_types::{Integer, BigInt, Bool, Text, Nullable};

    api_key_acl_rule (id) {
        id -> BigInt,
        api_key_id -> BigInt,
        effect -> ActionMapping,
        scope -> RuleScopeMapping,
        provider_id -> Nullable<BigInt>,
        model_id -> Nullable<BigInt>,
        logical_model_id -> Nullable<BigInt>,
        priority -> Integer,
        is_enabled -> Bool,
        description -> Nullable<Text>,
        created_at -> BigInt,
        updated_at -> BigInt,
        deleted_at -> Nullable<BigInt>,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Nullable};

    api_key_rollup_daily (api_key_id, day_bucket) {
        api_key_id -> BigInt,
        day_bucket -> BigInt,
        request_count -> BigInt,
        known_token_lower_bound -> BigInt,
        token_usage_gap_count -> BigInt,
        last_request_at -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Nullable};

    api_key_rollup_monthly (api_key_id, month_bucket) {
        api_key_id -> BigInt,
        month_bucket -> BigInt,
        request_count -> BigInt,
        known_token_lower_bound -> BigInt,
        token_usage_gap_count -> BigInt,
        last_request_at -> Nullable<BigInt>,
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
    use crate::schema::db_enum::BillingModeMapping;
    use crate::schema::db_enum::ModelKindMapping;
    use diesel::sql_types::{BigInt, Bool, Nullable, Text};

    model (id) {
        id -> BigInt,
        provider_id -> BigInt,
        model_name -> Text,
        real_model_name -> Nullable<Text>,
        model_kind -> ModelKindMapping,
        source_selection_mode -> Text,
        billing_mode -> BillingModeMapping,
        is_enabled -> Bool,
        is_direct_access_enabled -> Bool,
        deleted_at -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    use crate::schema::db_enum::ModelKindMapping;
    use diesel::sql_types::{BigInt, Bool, Nullable, Text};

    logical_model (id) {
        id -> BigInt,
        name -> Text,
        description -> Nullable<Text>,
        model_kind -> ModelKindMapping,
        target_model_id -> BigInt,
        is_enabled -> Bool,
        revision -> BigInt,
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
    use crate::schema::db_enum::ModelKindMapping;
    use diesel::sql_types::{BigInt, Nullable, Text};

    rate_card (id) {
        id -> BigInt,
        name -> Text,
        name_key -> Text,
        description -> Nullable<Text>,
        model_kind -> ModelKindMapping,
        currency_code -> Text,
        state -> Text,
        revision -> BigInt,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Nullable, Text};

    rate_card_version (id) {
        id -> BigInt,
        rate_card_id -> BigInt,
        version_number -> BigInt,
        state -> Text,
        revision -> BigInt,
        effective_from -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    use diesel::sql_types::BigInt;

    rate_card_price_band (id) {
        id -> BigInt,
        version_id -> BigInt,
        min_total_input_tokens -> BigInt,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Nullable, Text};

    rate_card_price_item (id) {
        id -> BigInt,
        price_band_id -> BigInt,
        meter -> Text,
        amount_picos -> BigInt,
        pricing_quantity -> BigInt,
        charge_trigger -> Nullable<Text>,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, SmallInt};

    rate_card_tou_window (id) {
        id -> BigInt,
        version_id -> BigInt,
        weekday -> SmallInt,
        start_minute -> SmallInt,
        end_minute -> SmallInt,
        multiplier_ppm -> BigInt,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    use diesel::sql_types::BigInt;

    model_rate_card_binding (model_id) {
        model_id -> BigInt,
        rate_card_id -> BigInt,
        revision -> BigInt,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    use crate::schema::db_enum::ProviderApiKeyModeMapping;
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
    use crate::schema::db_enum::{ReportedCostProfileMapping, UpstreamProfileTypeMapping};
    use diesel::sql_types::{BigInt, Text, Bool, Nullable};

    upstream_source (id) {
        id -> BigInt,
        provider_id -> BigInt,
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
        deleted_at -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Nullable, Text};

    promotion (id) {
        id -> BigInt,
        name -> Text,
        description -> Nullable<Text>,
        scope -> Text,
        provider_id -> Nullable<BigInt>,
        model_id -> Nullable<BigInt>,
        multiplier_ppm -> BigInt,
        starts_at -> BigInt,
        ends_at -> Nullable<BigInt>,
        revision -> BigInt,
        cancelled_at -> Nullable<BigInt>,
        terminated_at -> Nullable<BigInt>,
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
    use diesel::sql_types::{BigInt, Bool, Integer, Text};

    request_evidence_envelope_receipt (request_id) {
        request_id -> Text,
        request_record_id -> BigInt,
        schema_version -> Integer,
        content_sha256 -> Text,
        diagnostic_event_count -> Integer,
        artifact_count -> Integer,
        usage_fact_present -> Bool,
        cost_fact_present -> Bool,
        credit_settlement_present -> Bool,
        credit_transaction_count -> Integer,
        persisted_at -> BigInt,
    }
}

diesel::table! {
    use crate::schema::db_enum::ExecutionStageMapping;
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
    use crate::schema::db_enum::DownstreamProtocolMapping;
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
        retry_after_ms -> Nullable<BigInt>,
        failure_kind -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Text};

    request_diagnostic_usage (event_id) {
        event_id -> BigInt,
        reason -> Text,
        affected_fields -> BigInt,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Text};

    request_diagnostic_billing (event_id) {
        event_id -> BigInt,
        reason -> Text,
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
    use crate::schema::db_enum::RequestPatchOperationMapping;
    use crate::schema::db_enum::RequestPatchPlacementMapping;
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
    use crate::schema::db_enum::RequestPatchPlacementMapping;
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
        requested_model_name -> Nullable<Text>,
        base_requested_model_name -> Nullable<Text>,
        resolved_patch_suffix -> Nullable<Text>,
        logical_model_id -> Nullable<BigInt>,
        logical_model_name_snapshot -> Nullable<Text>,
        logical_model_revision -> Nullable<BigInt>,
        provider_id -> Nullable<BigInt>,
        provider_key -> Nullable<Text>,
        provider_name -> Nullable<Text>,
        model_id -> Nullable<BigInt>,
        model_name -> Nullable<Text>,
        real_model_name -> Nullable<Text>,
        model_kind -> Nullable<ModelKindMapping>,
        source_id -> Nullable<BigInt>,
        source_profile_type -> Nullable<UpstreamProfileTypeMapping>,
        upstream_protocol -> Nullable<UpstreamProtocolMapping>,
        source_selection_reason -> Nullable<Text>,
        provider_key_id -> Nullable<BigInt>,
        provider_key_prefix -> Nullable<Text>,
        provider_key_last4 -> Nullable<Text>,
        upstream_method -> Nullable<Text>,
        upstream_http_status -> Nullable<Integer>,
        upstream_outcome -> UpstreamOutcomeMapping,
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
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Bool, Nullable, Text};

    request_record_url_snapshot (request_record_id) {
        request_record_id -> BigInt,
        downstream_request_url -> Nullable<Text>,
        downstream_request_url_truncated -> Nullable<Bool>,
        downstream_request_url_original_bytes -> Nullable<BigInt>,
        source_base_url -> Nullable<Text>,
        source_base_url_truncated -> Nullable<Bool>,
        source_base_url_original_bytes -> Nullable<BigInt>,
        upstream_request_url -> Nullable<Text>,
        upstream_request_url_truncated -> Nullable<Bool>,
        upstream_request_url_original_bytes -> Nullable<BigInt>,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Bool, Nullable, SmallInt, Text};

    cost_analysis_request_projection (request_record_id) {
        request_record_id -> BigInt,
        projection_epoch -> BigInt,
        source_fingerprint -> Text,
        source_changed_at -> BigInt,
        projected_at -> BigInt,
        request_id -> Text,
        api_key_id -> BigInt,
        api_key_name -> Text,
        api_key_prefix -> Text,
        api_key_last4 -> Text,
        provider_id -> Nullable<BigInt>,
        provider_name -> Nullable<Text>,
        model_id -> Nullable<BigInt>,
        model_name -> Nullable<Text>,
        source_id -> Nullable<BigInt>,
        source_label -> Nullable<Text>,
        downstream_protocol -> Text,
        upstream_protocol -> Nullable<Text>,
        model_kind -> Nullable<Text>,
        request_status -> Text,
        upstream_dispatched -> Bool,
        received_at -> BigInt,
        completed_at -> BigInt,
        cost_event_at -> BigInt,
        requested_model_namespace -> Text,
        requested_model_variant -> Text,
        requested_model_name -> Nullable<Text>,
        base_requested_model_name -> Nullable<Text>,
        resolved_patch_suffix -> Nullable<Text>,
        logical_model_id -> Nullable<BigInt>,
        logical_model_name_snapshot -> Nullable<Text>,
        logical_model_revision -> Nullable<BigInt>,
        rating_status -> Nullable<Text>,
        context_state -> Nullable<Text>,
        rate_card_id -> Nullable<BigInt>,
        rate_card_version_id -> Nullable<BigInt>,
        rate_card_version_number -> Nullable<BigInt>,
        promotion_id -> Nullable<BigInt>,
        version_currency_code -> Nullable<Text>,
        calculated_currency_code -> Nullable<Text>,
        calculated_amount_picos -> Nullable<BigInt>,
        known_subtotal_currency_code -> Nullable<Text>,
        known_subtotal_amount_picos -> Nullable<BigInt>,
        local_currency_code -> Nullable<Text>,
        reported_profile -> Text,
        reported_state -> Text,
        reported_currency_code -> Nullable<Text>,
        reported_amount_picos -> Nullable<BigInt>,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Nullable, SmallInt};

    cost_analysis_usage_projection (request_record_id) {
        request_record_id -> BigInt,
        projection_epoch -> BigInt,
        usage_billability -> Nullable<SmallInt>,
        usage_completeness -> Nullable<SmallInt>,
        usage_finality -> Nullable<SmallInt>,
        token_uncached_input_quantity -> Nullable<BigInt>,
        token_uncached_input_source -> Nullable<SmallInt>,
        token_cache_write_quantity -> Nullable<BigInt>,
        token_cache_write_source -> Nullable<SmallInt>,
        token_cache_read_quantity -> Nullable<BigInt>,
        token_cache_read_source -> Nullable<SmallInt>,
        token_output_quantity -> Nullable<BigInt>,
        token_output_source -> Nullable<SmallInt>,
        request_count_quantity -> Nullable<BigInt>,
        request_count_source -> Nullable<SmallInt>,
        image_input_count_quantity -> Nullable<BigInt>,
        image_input_count_source -> Nullable<SmallInt>,
        image_output_count_quantity -> Nullable<BigInt>,
        image_output_count_source -> Nullable<SmallInt>,
        reasoning_output_tokens_quantity -> Nullable<BigInt>,
        reasoning_output_tokens_source -> Nullable<SmallInt>,
        image_input_tokens_quantity -> Nullable<BigInt>,
        image_input_tokens_source -> Nullable<SmallInt>,
        image_output_tokens_quantity -> Nullable<BigInt>,
        image_output_tokens_source -> Nullable<SmallInt>,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Nullable, SmallInt, Text};

    cost_analysis_gap_projection (request_record_id, ordinal) {
        request_record_id -> BigInt,
        ordinal -> SmallInt,
        projection_epoch -> BigInt,
        code -> Text,
        meter -> Nullable<Text>,
        rule_id -> Nullable<BigInt>,
        safe_message -> Nullable<Text>,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Nullable, SmallInt, Text};

    cost_analysis_projection_state (id) {
        id -> SmallInt,
        active_epoch -> BigInt,
        mode -> Text,
        health -> Text,
        rolling_audit_cursor_request_record_id -> Nullable<BigInt>,
        source_watermark_at -> Nullable<BigInt>,
        projected_watermark_at -> Nullable<BigInt>,
        last_success_at -> Nullable<BigInt>,
        last_reconciliation_at -> Nullable<BigInt>,
        last_rebuild_started_at -> Nullable<BigInt>,
        last_rebuild_completed_at -> Nullable<BigInt>,
        last_observed_pending -> BigInt,
        last_observed_scanned -> BigInt,
        last_observed_repaired -> BigInt,
        last_observed_failed -> BigInt,
        consecutive_failures -> BigInt,
        last_safe_error_code -> Nullable<Text>,
        updated_at -> BigInt,
    }
}

diesel::table! {
    use crate::schema::db_enum::{BillingModeMapping, CostNonBillableReasonMapping};
    use crate::schema::db_enum::ModelKindMapping;
    use diesel::sql_types::{BigInt, Nullable, SmallInt, Text};

    cost_fact (id) {
        id -> BigInt,
        request_record_id -> BigInt,
        billing_mode -> BillingModeMapping,
        non_billable_reason -> Nullable<CostNonBillableReasonMapping>,
        status -> Text,
        pricing_at -> Nullable<BigInt>,
        schema_version -> SmallInt,
        engine_version -> SmallInt,
        input_fingerprint -> Text,
        context_state -> Nullable<Text>,
        provider_id -> Nullable<BigInt>,
        model_id -> Nullable<BigInt>,
        source_id -> Nullable<BigInt>,
        binding_revision -> Nullable<BigInt>,
        rate_card_id -> Nullable<BigInt>,
        version_id -> Nullable<BigInt>,
        version_number -> Nullable<BigInt>,
        version_revision -> Nullable<BigInt>,
        version_model_kind -> Nullable<ModelKindMapping>,
        version_currency_code -> Nullable<Text>,
        version_effective_from -> Nullable<BigInt>,
        version_config_json -> Nullable<Text>,
        promotion_id -> Nullable<BigInt>,
        promotion_revision -> Nullable<BigInt>,
        promotion_scope -> Nullable<Text>,
        promotion_target_id -> Nullable<BigInt>,
        promotion_multiplier_ppm -> Nullable<BigInt>,
        promotion_starts_at -> Nullable<BigInt>,
        promotion_ends_at -> Nullable<BigInt>,
        calculated_currency_code -> Nullable<Text>,
        calculated_amount_picos -> Nullable<BigInt>,
        known_subtotal_currency_code -> Nullable<Text>,
        known_subtotal_amount_picos -> Nullable<BigInt>,
        created_at -> BigInt,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Bool, Nullable, SmallInt, Text};

    cost_fact_line (cost_fact_id, ordinal) {
        cost_fact_id -> BigInt,
        ordinal -> SmallInt,
        meter -> Text,
        usage_quantity -> Nullable<BigInt>,
        usage_source -> Nullable<Text>,
        band_min_total_input_tokens -> BigInt,
        band_is_tier -> Bool,
        quoted_amount_picos -> BigInt,
        pricing_quantity -> BigInt,
        charge_trigger -> Nullable<Text>,
        trigger_matched -> Nullable<Bool>,
        tou_weekday -> Nullable<SmallInt>,
        tou_start_minute -> Nullable<SmallInt>,
        tou_end_minute -> Nullable<SmallInt>,
        tou_multiplier_ppm -> BigInt,
        promotion_multiplier_ppm -> BigInt,
        currency_code -> Text,
        amount_picos -> BigInt,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Nullable, SmallInt, Text};

    cost_fact_issue (cost_fact_id, ordinal) {
        cost_fact_id -> BigInt,
        ordinal -> SmallInt,
        code -> Text,
        meter -> Nullable<Text>,
        rule_id -> Nullable<BigInt>,
        safe_message -> Nullable<Text>,
    }
}

diesel::table! {
    use crate::schema::db_enum::{AccountCurrencyMapping, CreditAccountStatusMapping};
    use diesel::sql_types::{BigInt, Nullable};

    credit_account (id) {
        id -> BigInt,
        api_key_id -> BigInt,
        currency -> AccountCurrencyMapping,
        status -> CreditAccountStatusMapping,
        revision -> BigInt,
        created_at -> BigInt,
        updated_at -> BigInt,
        closed_at -> Nullable<BigInt>,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Nullable, Text};

    credit_operation_receipt (operation_id) {
        operation_id -> Text,
        credit_account_id -> BigInt,
        operation -> Text,
        amount_micros -> BigInt,
        reason -> Text,
        payload_fingerprint -> Text,
        credit_transaction_id -> Nullable<BigInt>,
        resulting_available_amount_picos -> BigInt,
        projection_revision -> BigInt,
        created_at -> BigInt,
    }
}

diesel::table! {
    use crate::schema::db_enum::{
        CreditReplenishmentIntervalMapping, CreditReplenishmentModeMapping,
    };
    use diesel::sql_types::{BigInt, Nullable, Text};

    credit_replenishment_plan_version (id) {
        id -> BigInt,
        plan_id -> BigInt,
        version -> BigInt,
        mode -> CreditReplenishmentModeMapping,
        amount_picos -> BigInt,
        cap_amount_picos -> Nullable<BigInt>,
        interval_kind -> CreditReplenishmentIntervalMapping,
        timezone -> Text,
        effective_from -> BigInt,
        created_at -> BigInt,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Bool, Nullable};

    credit_replenishment_plan (id) {
        id -> BigInt,
        credit_account_id -> BigInt,
        revision -> BigInt,
        enabled -> Bool,
        next_scheduled_at -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Text};

    credit_replenishment_cycle (id) {
        id -> BigInt,
        plan_id -> BigInt,
        plan_version_id -> BigInt,
        local_cycle_key -> Text,
        scheduled_at -> BigInt,
        balance_before_picos -> BigInt,
        balance_after_picos -> BigInt,
        granted_amount_picos -> BigInt,
        created_at -> BigInt,
    }
}

diesel::table! {
    use crate::schema::db_enum::CreditTransactionKindMapping;
    use diesel::sql_types::{BigInt, Nullable, Text};

    credit_transaction (id) {
        id -> BigInt,
        credit_account_id -> BigInt,
        kind -> CreditTransactionKindMapping,
        amount_picos -> BigInt,
        operation_id -> Nullable<Text>,
        reason -> Nullable<Text>,
        request_record_id -> Nullable<BigInt>,
        replenishment_cycle_id -> Nullable<BigInt>,
        created_at -> BigInt,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Nullable};

    credit_balance_projection (credit_account_id) {
        credit_account_id -> BigInt,
        revision -> BigInt,
        available_amount_picos -> BigInt,
        consumed_amount_picos -> BigInt,
        unknown_exposure_count -> BigInt,
        last_transaction_id -> Nullable<BigInt>,
        updated_at -> BigInt,
    }
}

diesel::table! {
    use crate::schema::db_enum::{
        AccountCurrencyMapping, CreditSettlementStatusMapping,
    };
    use diesel::sql_types::{BigInt, Nullable, Text};

    credit_settlement (id) {
        id -> BigInt,
        request_record_id -> BigInt,
        cost_fact_id -> BigInt,
        credit_account_id -> BigInt,
        fx_rate_fact_id -> BigInt,
        status -> CreditSettlementStatusMapping,
        source_currency -> Nullable<Text>,
        source_amount_picos -> Nullable<BigInt>,
        account_currency -> AccountCurrencyMapping,
        converted_amount_picos -> Nullable<BigInt>,
        credit_transaction_id -> Nullable<BigInt>,
        unknown_exposure_delta -> BigInt,
        failure_reason -> Nullable<Text>,
        created_at -> BigInt,
    }
}

diesel::table! {
    use crate::schema::db_enum::FxRateProviderMapping;
    use diesel::sql_types::{BigInt, Bool, Nullable, SmallInt, Text};

    fx_rate_source_state (id) {
        id -> SmallInt,
        automatic_enabled -> Bool,
        active_provider -> FxRateProviderMapping,
        pending_provider -> Nullable<FxRateProviderMapping>,
        manual_override -> Bool,
        revision -> BigInt,
        last_attempt_at -> Nullable<BigInt>,
        last_success_at -> Nullable<BigInt>,
        last_error_code -> Nullable<Text>,
        updated_at -> BigInt,
    }
}

diesel::table! {
    use crate::schema::db_enum::{FxObservationKindMapping, FxRateProviderMapping};
    use diesel::sql_types::{BigInt, Nullable, Text};

    fx_rate_observation (id) {
        id -> BigInt,
        kind -> FxObservationKindMapping,
        provider -> FxRateProviderMapping,
        provider_date -> Text,
        published_at -> BigInt,
        fetched_at -> BigInt,
        effective_at -> BigInt,
        server_local_date -> Text,
        fingerprint -> Text,
        raw_sha256 -> Nullable<Text>,
        manual_reason -> Nullable<Text>,
        created_at -> BigInt,
    }
}

diesel::table! {
    use crate::schema::db_enum::FxRateDerivationMapping;
    use diesel::sql_types::{BigInt, Nullable, Text};

    fx_rate_fact (id) {
        id -> BigInt,
        observation_id -> BigInt,
        base_currency -> Text,
        quote_currency -> Text,
        rate_numerator -> BigInt,
        rate_denominator -> BigInt,
        derivation -> FxRateDerivationMapping,
        parent_fact_id_a -> Nullable<BigInt>,
        parent_fact_id_b -> Nullable<BigInt>,
        provider_date -> Text,
        published_at -> BigInt,
        effective_at -> BigInt,
        fingerprint -> Text,
        created_at -> BigInt,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, Bool, Nullable, Text};

    reported_cost_evidence (request_record_id) {
        request_record_id -> BigInt,
        profile -> Text,
        state -> Text,
        amount_picos -> Nullable<BigInt>,
        raw_scalar -> Nullable<Text>,
        json_path -> Nullable<Text>,
        details_json -> Nullable<Text>,
        details_original_size_bytes -> Nullable<BigInt>,
        details_sha256 -> Nullable<Text>,
        details_truncated -> Bool,
        error_code -> Nullable<Text>,
        observed_at -> BigInt,
    }
}

diesel::table! {
    use diesel::sql_types::{BigInt, SmallInt, Nullable};

    usage_fact (request_record_id) {
        request_record_id -> BigInt,
        schema_version -> SmallInt,
        billability -> SmallInt,
        completeness -> SmallInt,
        finality -> SmallInt,
        token_uncached_input_quantity -> Nullable<BigInt>,
        token_uncached_input_source -> Nullable<SmallInt>,
        token_cache_write_quantity -> Nullable<BigInt>,
        token_cache_write_source -> Nullable<SmallInt>,
        token_cache_read_quantity -> Nullable<BigInt>,
        token_cache_read_source -> Nullable<SmallInt>,
        token_output_quantity -> Nullable<BigInt>,
        token_output_source -> Nullable<SmallInt>,
        request_count_quantity -> BigInt,
        request_count_source -> SmallInt,
        image_input_count_quantity -> Nullable<BigInt>,
        image_input_count_source -> Nullable<SmallInt>,
        image_output_count_quantity -> Nullable<BigInt>,
        image_output_count_source -> Nullable<SmallInt>,
        reasoning_output_tokens_quantity -> Nullable<BigInt>,
        reasoning_output_tokens_source -> Nullable<SmallInt>,
        image_input_tokens_quantity -> Nullable<BigInt>,
        image_input_tokens_source -> Nullable<SmallInt>,
        image_output_tokens_quantity -> Nullable<BigInt>,
        image_output_tokens_source -> Nullable<SmallInt>,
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
        token_uncached_input_sum -> BigInt,
        token_uncached_input_known_count -> BigInt,
        token_cache_write_sum -> BigInt,
        token_cache_write_known_count -> BigInt,
        token_cache_read_sum -> BigInt,
        token_cache_read_known_count -> BigInt,
        token_output_sum -> BigInt,
        token_output_known_count -> BigInt,
        request_meter_sum -> BigInt,
        request_meter_known_count -> BigInt,
        image_input_count_sum -> BigInt,
        image_input_count_known_count -> BigInt,
        image_output_count_sum -> BigInt,
        image_output_count_known_count -> BigInt,
        reasoning_output_tokens_sum -> BigInt,
        reasoning_output_tokens_known_count -> BigInt,
        image_input_tokens_sum -> BigInt,
        image_input_tokens_known_count -> BigInt,
        image_output_tokens_sum -> BigInt,
        image_output_tokens_known_count -> BigInt,
        usage_fact_count -> BigInt,
        usage_complete_count -> BigInt,
        usage_partial_count -> BigInt,
        usage_non_final_count -> BigInt,
        token_usage_gap_count -> BigInt,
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
    use crate::schema::db_enum::RequestPatchOperationMapping;
    use crate::schema::db_enum::RequestPatchPlacementMapping;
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

diesel::table! {
    use diesel::sql_types::{BigInt, Integer, Text};

    portable_config_import_receipt (manifest_id) {
        manifest_id -> Text,
        package_digest -> Text,
        container_version -> Integer,
        resource_schema_version -> Integer,
        exported_at -> BigInt,
        applied_at -> BigInt,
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
