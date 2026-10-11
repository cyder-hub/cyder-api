// @generated automatically by Diesel CLI.

diesel::table! {
    api_key (id) {
        id -> BigInt,
        user_id -> BigInt,
        current_version_id -> BigInt,
        current_name -> Text,
        description -> Nullable<Text>,
        revision -> BigInt,
        deleted_at -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    api_key_credential (id) {
        id -> BigInt,
        api_key_id -> BigInt,
        api_key_hash -> Nullable<Text>,
        key_prefix -> Text,
        key_last4 -> Text,
        secret_ciphertext -> Nullable<Binary>,
        secret_nonce -> Nullable<Binary>,
        secret_format_version -> Nullable<Integer>,
        secret_key_fingerprint -> Nullable<Text>,
        created_at -> BigInt,
        revoked_at -> Nullable<BigInt>,
    }
}

diesel::table! {
    api_key_version (id) {
        id -> BigInt,
        api_key_id -> BigInt,
        version_no -> BigInt,
        name -> Text,
        is_enabled -> Bool,
        expires_at -> Nullable<BigInt>,
        default_action -> Text,
        rate_limit_rpm -> Nullable<Integer>,
        max_concurrent_requests -> Nullable<Integer>,
        quota_daily_requests -> Nullable<BigInt>,
        quota_daily_tokens -> Nullable<BigInt>,
        quota_monthly_tokens -> Nullable<BigInt>,
        created_at -> BigInt,
    }
}

diesel::table! {
    api_key_version_acl_rule (api_key_version_id, rule_order) {
        api_key_version_id -> BigInt,
        rule_order -> Integer,
        is_enabled -> Bool,
        effect -> Text,
        target_kind -> Text,
        provider_id -> Nullable<BigInt>,
        model_id -> Nullable<BigInt>,
        logical_model_id -> Nullable<BigInt>,
        note -> Nullable<Text>,
    }
}

diesel::table! {
    cost_analysis_component_projection (request_record_id, component_ordinal) {
        request_record_id -> BigInt,
        component_ordinal -> BigInt,
        component_role -> Text,
        provider_id -> BigInt,
        model_id -> BigInt,
        billing_scene -> Text,
        rating_status -> Text,
        source_currency_code -> Nullable<Text>,
        source_amount_picos -> Nullable<BigInt>,
        account_amount_picos -> Nullable<BigInt>,
    }
}

diesel::table! {
    cost_analysis_projection_state (id) {
        id -> BigInt,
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
    cost_analysis_request_projection (request_record_id) {
        request_record_id -> BigInt,
        projection_epoch -> BigInt,
        source_presence_mask -> BigInt,
        source_fingerprint -> Binary,
        source_changed_at -> BigInt,
        projected_at -> BigInt,
        cost_event_at -> BigInt,
        api_key_id -> BigInt,
        logical_model_id -> Nullable<BigInt>,
        requested_model_namespace -> Text,
        requested_model_variant -> Text,
        downstream_protocol -> Text,
        request_operation -> Text,
        request_status -> Text,
        upstream_dispatched -> Bool,
        usage_applicability -> Nullable<Text>,
        usage_completeness -> Nullable<Text>,
        usage_finality -> Nullable<Text>,
        rating_status -> Nullable<Text>,
        settlement_status -> Nullable<Text>,
        known_account_amount_picos -> Nullable<BigInt>,
        account_currency_code -> Nullable<Text>,
        component_count -> BigInt,
        unknown_component_count -> BigInt,
    }
}

diesel::table! {
    cost_component (request_record_id, component_ordinal) {
        request_record_id -> BigInt,
        component_ordinal -> BigInt,
        status -> Text,
        billing_mode -> Text,
        billing_scene -> Text,
        currency_code -> Nullable<Text>,
        known_subtotal_picos -> Nullable<BigInt>,
        adjusted_subtotal_picos -> Nullable<BigInt>,
        rate_card_id -> Nullable<BigInt>,
        rate_card_version_id -> Nullable<BigInt>,
        price_profile -> Nullable<Text>,
        pricing_adjustment_id -> Nullable<BigInt>,
        adjustment_factor_ppm -> Nullable<BigInt>,
    }
}

diesel::table! {
    cost_fact (request_record_id) {
        request_record_id -> BigInt,
        schema_version -> BigInt,
        status -> Text,
        pricing_at -> Nullable<BigInt>,
        input_fingerprint -> Binary,
        canonical_sha256 -> Binary,
        created_at -> BigInt,
    }
}

diesel::table! {
    cost_issue (request_record_id, component_ordinal, issue_ordinal) {
        request_record_id -> BigInt,
        component_ordinal -> BigInt,
        issue_ordinal -> BigInt,
        code -> Text,
        detail -> Nullable<Text>,
    }
}

diesel::table! {
    cost_line (request_record_id, component_ordinal, line_ordinal) {
        request_record_id -> BigInt,
        component_ordinal -> BigInt,
        line_ordinal -> BigInt,
        selector_kind -> Text,
        measure -> Nullable<Text>,
        direction -> Nullable<Text>,
        modality -> Nullable<Text>,
        cache_kind -> Nullable<Text>,
        purpose -> Nullable<Text>,
        observation_scope -> Nullable<Text>,
        quantity -> BigInt,
        pricing_quantity -> BigInt,
        unit_amount_picos -> BigInt,
        amount_picos -> BigInt,
        unit_price_source -> Text,
        image_result_id -> Nullable<Text>,
    }
}

diesel::table! {
    cost_usd_backfill_run (run_id) {
        run_id -> Text,
        status -> Text,
        scan_upper_created_at -> Nullable<BigInt>,
        scan_upper_request_record_id -> Nullable<BigInt>,
        cursor_created_at -> Nullable<BigInt>,
        cursor_request_record_id -> Nullable<BigInt>,
        scanned_count -> BigInt,
        succeeded_count -> BigInt,
        skipped_count -> BigInt,
        failed_count -> BigInt,
        started_at -> BigInt,
        finished_at -> Nullable<BigInt>,
        error_code -> Nullable<Text>,
        updated_at -> BigInt,
    }
}

diesel::table! {
    cost_usd_component (request_record_id, amount_kind, component_ordinal) {
        request_record_id -> BigInt,
        component_ordinal -> BigInt,
        source_currency_code -> Nullable<Text>,
        source_amount_picos -> Nullable<BigInt>,
        fx_rate_fact_id -> Nullable<BigInt>,
        fx_numerator -> Nullable<BigInt>,
        fx_denominator -> Nullable<BigInt>,
        usd_amount_picos -> Nullable<BigInt>,
        missing_reason -> Nullable<Text>,
        amount_kind -> Text,
    }
}

diesel::table! {
    cost_usd_fact (request_record_id, amount_kind) {
        request_record_id -> BigInt,
        schema_version -> BigInt,
        source_coverage -> Text,
        usd_amount_picos -> Nullable<BigInt>,
        input_fingerprint -> Binary,
        canonical_sha256 -> Binary,
        capture_source -> Text,
        created_at -> BigInt,
        amount_kind -> Text,
    }
}

diesel::table! {
    credit_account (id) {
        id -> BigInt,
        user_id -> BigInt,
        currency_code -> Text,
        status -> Text,
        revision -> BigInt,
        created_at -> BigInt,
        updated_at -> BigInt,
        closed_at -> Nullable<BigInt>,
    }
}

diesel::table! {
    credit_adjustment_receipt (operation_id) {
        operation_id -> Text,
        credit_account_id -> BigInt,
        operation -> Text,
        requested_amount_picos -> BigInt,
        applied_delta_picos -> BigInt,
        resulting_available_amount_picos -> BigInt,
        balance_revision -> BigInt,
        reason -> Text,
        created_at -> BigInt,
    }
}

diesel::table! {
    credit_balance_projection (credit_account_id) {
        credit_account_id -> BigInt,
        revision -> BigInt,
        available_amount_picos -> BigInt,
        consumed_amount_picos -> BigInt,
        unknown_exposure_count -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    credit_replenishment_cycle (id) {
        id -> BigInt,
        credit_account_id -> BigInt,
        plan_id -> BigInt,
        plan_version_id -> BigInt,
        local_cycle_key -> Text,
        scheduled_at -> BigInt,
        balance_before_picos -> BigInt,
        granted_amount_picos -> BigInt,
        created_at -> BigInt,
        execution_reason -> Text,
        executed_at -> BigInt,
    }
}

diesel::table! {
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
    credit_replenishment_plan_version (id) {
        id -> BigInt,
        plan_id -> BigInt,
        version_no -> BigInt,
        schema_version -> SmallInt,
        mode -> Text,
        amount_picos -> BigInt,
        cap_amount_picos -> Nullable<BigInt>,
        interval_kind -> Text,
        timezone -> Text,
        effective_from -> BigInt,
        created_at -> BigInt,
    }
}

diesel::table! {
    credit_settlement (request_record_id) {
        request_record_id -> BigInt,
        schema_version -> BigInt,
        api_key_id -> BigInt,
        credit_account_id -> Nullable<BigInt>,
        status -> Text,
        account_currency_code -> Nullable<Text>,
        converted_amount_picos -> Nullable<BigInt>,
        unknown_exposure_added -> Bool,
        failure_reason -> Nullable<Text>,
        created_at -> BigInt,
    }
}

diesel::table! {
    credit_settlement_component (request_record_id, component_ordinal) {
        request_record_id -> BigInt,
        component_ordinal -> BigInt,
        source_currency_code -> Nullable<Text>,
        source_amount_picos -> Nullable<BigInt>,
        fx_kind -> Nullable<Text>,
        fx_rate_fact_id -> Nullable<BigInt>,
        fx_numerator -> Nullable<BigInt>,
        fx_denominator -> Nullable<BigInt>,
        account_currency_code -> Nullable<Text>,
        converted_amount_picos -> Nullable<BigInt>,
        issue_code -> Nullable<Text>,
    }
}

diesel::table! {
    credit_transaction (id) {
        id -> BigInt,
        credit_account_id -> BigInt,
        kind -> Text,
        amount_picos -> BigInt,
        manager_operation_id -> Nullable<Text>,
        request_record_id -> Nullable<BigInt>,
        replenishment_cycle_id -> Nullable<BigInt>,
        created_at -> BigInt,
    }
}

diesel::table! {
    diagnostic_settings (id) {
        id -> SmallInt,
        default_api_key_id -> Nullable<BigInt>,
        revision -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    fx_rate_fact (id) {
        id -> BigInt,
        observation_id -> BigInt,
        ordinal -> SmallInt,
        base_currency -> Text,
        quote_currency -> Text,
        rate_numerator -> BigInt,
        rate_denominator -> BigInt,
        derivation -> Text,
        parent_fact_id_a -> Nullable<BigInt>,
        parent_fact_id_b -> Nullable<BigInt>,
        effective_at -> BigInt,
    }
}

diesel::table! {
    fx_rate_observation (id) {
        id -> BigInt,
        kind -> Text,
        provider -> Nullable<Text>,
        provider_date -> Nullable<Text>,
        published_at -> Nullable<BigInt>,
        observed_at -> BigInt,
        server_local_date -> Text,
        idempotency_sha256 -> Binary,
        raw_sha256 -> Nullable<Binary>,
        manual_reason -> Nullable<Text>,
    }
}

diesel::table! {
    fx_rate_source_state (id) {
        id -> SmallInt,
        automatic_enabled -> Bool,
        revision -> BigInt,
        last_attempt_at -> Nullable<BigInt>,
        last_success_at -> Nullable<BigInt>,
        last_error_code -> Nullable<Text>,
        updated_at -> BigInt,
    }
}

diesel::table! {
    logical_model (id) {
        id -> BigInt,
        current_version_id -> BigInt,
        current_public_name -> Text,
        description -> Nullable<Text>,
        revision -> BigInt,
        deleted_at -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    logical_model_version (id) {
        id -> BigInt,
        logical_model_id -> BigInt,
        version_no -> BigInt,
        public_name -> Text,
        target_model_id -> BigInt,
        is_enabled -> Bool,
        capability_policy -> Text,
        created_at -> BigInt,
    }
}

diesel::table! {
    logical_model_version_capability (logical_model_version_id, capability) {
        logical_model_version_id -> BigInt,
        capability -> Text,
    }
}

diesel::table! {
    user_auth_session (id) {
        id -> BigInt,
        user_id -> BigInt,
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
    user_totp (user_id) {
        user_id -> BigInt,
        secret_ciphertext -> Binary,
        secret_nonce -> Binary,
        secret_format_version -> Integer,
        secret_key_fingerprint -> Text,
        last_accepted_step -> BigInt,
        enabled_at -> BigInt,
        binding_version -> Text,
    }
}

diesel::table! {
    user_totp_recovery_code (user_id, code_id) {
        user_id -> BigInt,
        code_id -> Text,
        code_verifier -> Text,
        created_at -> BigInt,
    }
}

diesel::table! {
    metric_http_status_rollup_minute (bucket_start_ms, scope_type, scope_id, http_status) {
        bucket_start_ms -> BigInt,
        scope_type -> Text,
        scope_id -> Text,
        http_status -> BigInt,
        count -> BigInt,
    }
}

diesel::table! {
    metric_ingested_request_record (request_record_id) {
        request_record_id -> BigInt,
        ingested_at -> BigInt,
    }
}

diesel::table! {
    metric_request_rollup_minute (bucket_start_ms, scope_type, scope_id) {
        bucket_start_ms -> BigInt,
        scope_type -> Text,
        scope_id -> Text,
        scope_label -> Text,
        label_received_at -> BigInt,
        label_request_record_id -> BigInt,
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
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    metric_usage_rollup_minute (bucket_start_ms, scope_type, scope_id, measure, direction, modality, cache_kind, purpose, accounting_scope) {
        bucket_start_ms -> BigInt,
        scope_type -> Text,
        scope_id -> Text,
        measure -> Text,
        direction -> Text,
        modality -> Text,
        cache_kind -> Text,
        purpose -> Text,
        accounting_scope -> Text,
        known_quantity_sum -> BigInt,
        known_count -> BigInt,
        unknown_count -> BigInt,
        partial_fact_count -> BigInt,
        non_final_fact_count -> BigInt,
    }
}

diesel::table! {
    model (id) {
        id -> BigInt,
        provider_id -> BigInt,
        current_version_id -> BigInt,
        current_public_name -> Text,
        revision -> BigInt,
        deleted_at -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    model_billing_profile (id) {
        id -> BigInt,
        model_id -> BigInt,
        billing_scene -> Text,
        current_version_id -> BigInt,
        revision -> BigInt,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    model_billing_profile_version (id) {
        id -> BigInt,
        profile_id -> BigInt,
        model_id -> BigInt,
        version_no -> BigInt,
        billing_mode -> Text,
        rate_card_id -> Nullable<BigInt>,
        created_at -> BigInt,
    }
}

diesel::table! {
    model_version (id) {
        id -> BigInt,
        model_id -> BigInt,
        provider_id -> BigInt,
        version_no -> BigInt,
        public_name -> Text,
        upstream_model_name -> Text,
        is_enabled -> Bool,
        direct_access_enabled -> Bool,
        default_image_tool_model_id -> Nullable<BigInt>,
        created_at -> BigInt,
    }
}

diesel::table! {
    model_version_capability (model_version_id, capability) {
        model_version_id -> BigInt,
        capability -> Text,
    }
}

diesel::table! {
    pricing_adjustment (id) {
        id -> BigInt,
        model_id -> BigInt,
        name -> Text,
        description -> Nullable<Text>,
        factor_ppm -> BigInt,
        starts_at -> BigInt,
        ends_at -> Nullable<BigInt>,
        stopped_at -> Nullable<BigInt>,
        created_at -> BigInt,
    }
}

diesel::table! {
    provider (id) {
        id -> BigInt,
        current_version_id -> BigInt,
        provider_key -> Text,
        current_name -> Text,
        revision -> BigInt,
        deleted_at -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
        balance_query_config_json -> Nullable<Text>,
    }
}

diesel::table! {
    provider_credential (id) {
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
        is_enabled -> Bool,
        deleted_at -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
        credential_form -> Text,
    }
}

diesel::table! {
    provider_version (id) {
        id -> BigInt,
        provider_id -> BigInt,
        version_no -> BigInt,
        name -> Text,
        is_enabled -> Bool,
        credential_selection_mode -> Text,
        created_at -> BigInt,
        channel_type -> Text,
        config_structure_version -> Integer,
        config_json -> Text,
    }
}

diesel::table! {
    rate_card (id) {
        id -> BigInt,
        name_key -> Text,
        name -> Text,
        description -> Nullable<Text>,
        billing_scene -> Text,
        currency_code -> Text,
        current_version_id -> BigInt,
        revision -> BigInt,
        archived_at -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    rate_card_version (id) {
        id -> BigInt,
        rate_card_id -> BigInt,
        version_no -> BigInt,
        effective_from -> BigInt,
        pricing_schema_version -> BigInt,
        canonical_sha256 -> Binary,
        cancelled_at -> Nullable<BigInt>,
        cancellation_reason -> Nullable<Text>,
        created_at -> BigInt,
    }
}

diesel::table! {
    rate_image_spec_price (price_item_id, ordinal) {
        price_item_id -> BigInt,
        ordinal -> BigInt,
        spec_key -> Text,
        width -> Nullable<BigInt>,
        height -> Nullable<BigInt>,
        resolution_namespace -> Nullable<Text>,
        resolution_value -> Nullable<Text>,
        quality_namespace -> Nullable<Text>,
        quality_value -> Nullable<Text>,
        amount_picos -> BigInt,
    }
}

diesel::table! {
    rate_price_band (id) {
        id -> BigInt,
        price_profile_id -> BigInt,
        ordinal -> BigInt,
        min_basis_quantity -> BigInt,
    }
}

diesel::table! {
    rate_price_item (id) {
        id -> BigInt,
        price_band_id -> BigInt,
        ordinal -> BigInt,
        selector_kind -> Text,
        measure -> Nullable<Text>,
        direction -> Nullable<Text>,
        modality -> Nullable<Text>,
        cache_kind -> Nullable<Text>,
        purpose -> Nullable<Text>,
        accounting_scope -> Nullable<Text>,
        unit_price_kind -> Text,
        amount_picos -> Nullable<BigInt>,
        pricing_quantity -> BigInt,
        charge_trigger -> Nullable<Text>,
        dimension_mask -> BigInt,
        unmatched_spec_default_picos -> Nullable<BigInt>,
    }
}

diesel::table! {
    rate_price_profile (id) {
        id -> BigInt,
        rate_card_version_id -> BigInt,
        profile_kind -> Text,
        timezone -> Nullable<Text>,
        tier_measure -> Nullable<Text>,
        tier_direction -> Nullable<Text>,
        tier_modality -> Nullable<Text>,
        tier_cache -> Nullable<Text>,
        tier_purpose -> Nullable<Text>,
    }
}

diesel::table! {
    rate_schedule_window (price_profile_id, ordinal) {
        price_profile_id -> BigInt,
        ordinal -> BigInt,
        day_selector -> Text,
        weekdays_mask -> Nullable<BigInt>,
        start_minute -> BigInt,
        end_minute -> BigInt,
    }
}

diesel::table! {
    request_artifact (request_record_id, artifact_kind) {
        request_record_id -> BigInt,
        artifact_kind -> Text,
        capture_outcome -> Text,
        storage_backend -> Nullable<Text>,
        object_state -> Text,
        object_state_updated_at -> BigInt,
        last_verified_at -> Nullable<BigInt>,
        manifest_schema_version -> BigInt,
        manifest_payload -> Text,
        manifest_sha256 -> Binary,
    }
}

diesel::table! {
    request_channel_api_snapshot (request_record_id) {
        request_record_id -> BigInt,
        provider_id -> BigInt,
        provider_version_id -> BigInt,
        channel_type -> Text,
        api_id -> Text,
        request_contract -> Text,
        rules_version -> BigInt,
        selection_reason -> Text,
        provider_credential_id -> BigInt,
        credential_form -> Text,
        credential_key_prefix -> Text,
        credential_key_last4 -> Text,
        patch_snapshot_schema_version -> Nullable<BigInt>,
        patch_snapshot_payload -> Nullable<Text>,
        patch_snapshot_sha256 -> Nullable<Binary>,
        actual_upstream_method -> Text,
        actual_upstream_url -> Text,
        actual_upstream_url_truncated -> Bool,
        actual_upstream_url_original_bytes -> BigInt,
    }
}

diesel::table! {
    request_diagnostic_context (request_record_id) {
        request_record_id -> BigInt,
        schema_version -> BigInt,
        source -> Text,
        entry_kind -> Text,
        case_id -> Text,
        template_version -> BigInt,
        step_ordinal -> BigInt,
        provider_id -> BigInt,
        provider_version_id -> BigInt,
        model_id -> BigInt,
        model_version_id -> BigInt,
        channel_type -> Text,
        api_id -> Text,
        request_contract -> Text,
        operation -> Text,
        is_stream -> Bool,
        provider_credential_id -> BigInt,
        credential_form -> Text,
        context_payload -> Text,
        context_sha256 -> Binary,
        created_at -> BigInt,
    }
}

diesel::table! {
    request_diagnostic (request_record_id, ordinal) {
        request_record_id -> BigInt,
        ordinal -> BigInt,
        code -> Text,
        component_ordinal -> Nullable<BigInt>,
        detail -> Nullable<Text>,
    }
}

diesel::table! {
    request_execution_component (request_record_id, component_ordinal) {
        request_record_id -> BigInt,
        component_ordinal -> BigInt,
        component_role -> Text,
        billing_scene -> Text,
        provider_id -> BigInt,
        provider_version_id -> BigInt,
        model_id -> BigInt,
        model_version_id -> BigInt,
        public_name -> Text,
        upstream_model_name -> Text,
        billing_profile_id -> BigInt,
        billing_profile_version_id -> BigInt,
        producer_profile -> Text,
        usage_finality -> Text,
    }
}

diesel::table! {
    request_image_result (request_record_id, component_ordinal, result_ordinal) {
        request_record_id -> BigInt,
        component_ordinal -> BigInt,
        result_ordinal -> BigInt,
        result_id -> Text,
        result_class -> Text,
        source -> Text,
        phase -> Text,
        occurrence_ordinal -> BigInt,
        projected -> Bool,
        content_sha256 -> Nullable<Binary>,
    }
}

diesel::table! {
    request_image_spec (request_record_id, component_ordinal, result_ordinal) {
        request_record_id -> BigInt,
        component_ordinal -> BigInt,
        result_ordinal -> BigInt,
        width -> Nullable<BigInt>,
        width_source -> Nullable<Text>,
        height -> Nullable<BigInt>,
        height_source -> Nullable<Text>,
        resolution_namespace -> Nullable<Text>,
        resolution_value -> Nullable<Text>,
        resolution_source -> Nullable<Text>,
        quality_namespace -> Nullable<Text>,
        quality_value -> Nullable<Text>,
        quality_source -> Nullable<Text>,
    }
}

diesel::table! {
    request_patch_variant (id) {
        id -> BigInt,
        model_id -> Nullable<BigInt>,
        current_version_id -> BigInt,
        current_suffix -> Nullable<Text>,
        revision -> BigInt,
        deleted_at -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
        provider_id -> BigInt,
        request_contract -> Text,
    }
}

diesel::table! {
    request_patch_variant_version (id) {
        id -> BigInt,
        variant_id -> BigInt,
        version_no -> BigInt,
        suffix -> Nullable<Text>,
        is_enabled -> Bool,
        expose_in_models -> Bool,
        rules_schema_version -> SmallInt,
        rules_payload -> Text,
        payload_hash -> Binary,
        created_at -> BigInt,
    }
}

diesel::table! {
    request_record (record_id) {
        record_id -> BigInt,
        request_id -> Text,
        client_request_id -> Nullable<Text>,
        user_id -> BigInt,
        username_snapshot -> Nullable<Text>,
        api_key_id -> BigInt,
        api_key_version_id -> BigInt,
        api_key_credential_id -> BigInt,
        logical_model_id -> Nullable<BigInt>,
        logical_model_version_id -> Nullable<BigInt>,
        operation -> Text,
        downstream_protocol -> Text,
        requested_model_name -> Text,
        requested_model_namespace -> Text,
        requested_model_variant -> Text,
        status -> Text,
        terminal_stage -> Text,
        visibility -> Text,
        error_code -> Nullable<Text>,
        received_at -> BigInt,
        persisted_at -> BigInt,
        total_duration_ms -> BigInt,
        upstream_request_sent_after_ms -> Nullable<BigInt>,
        first_response_body_after_ms -> Nullable<BigInt>,
        first_token_after_ms -> Nullable<BigInt>,
        evidence_schema_version -> BigInt,
        evidence_content_sha256 -> Binary,
        canonical_request_sha256 -> Binary,
    }
}

diesel::table! {
    request_record_detail (request_record_id) {
        request_record_id -> BigInt,
        client_ip -> Nullable<Text>,
        downstream_route_id -> Text,
        base_requested_model_name -> Nullable<Text>,
        resolved_patch_suffix -> Nullable<Text>,
        upstream_outcome -> Text,
        actual_response_mode -> Text,
        upstream_http_status -> Nullable<BigInt>,
        downstream_http_status -> Nullable<BigInt>,
        error_http_status -> Nullable<BigInt>,
        timeout_phase -> Nullable<Text>,
        retry_after_seconds -> Nullable<BigInt>,
        error_summary -> Nullable<Text>,
        error_summary_truncated -> Nullable<Bool>,
        error_summary_original_bytes -> Nullable<BigInt>,
        upstream_request_sent_at -> Nullable<BigInt>,
        upstream_response_headers_after_ms -> Nullable<BigInt>,
        upstream_first_body_chunk_after_ms -> Nullable<BigInt>,
        max_upstream_response_idle_ms -> Nullable<BigInt>,
    }
}

diesel::table! {
    request_transform_issue_projection (request_record_id, segment, issue_ordinal) {
        request_record_id -> BigInt,
        segment -> Text,
        issue_ordinal -> BigInt,
        outcome -> Text,
        action -> Text,
        reason_code -> Text,
        failure_origin -> Nullable<Text>,
        occurrence_count -> BigInt,
    }
}

diesel::table! {
    request_transform_segment_projection (request_record_id, segment) {
        request_record_id -> BigInt,
        segment -> Text,
        highest_outcome -> Text,
    }
}

diesel::table! {
    request_usage_fact (request_record_id) {
        request_record_id -> BigInt,
        schema_version -> BigInt,
        applicability -> Text,
        completeness -> Text,
        finality -> Text,
        request_count -> Nullable<BigInt>,
        known_token_lower_bound -> BigInt,
        producer_profile -> Nullable<Text>,
        created_at -> BigInt,
    }
}

diesel::table! {
    request_usage_quantity (request_record_id, component_ordinal, quantity_ordinal) {
        request_record_id -> BigInt,
        component_ordinal -> BigInt,
        quantity_ordinal -> BigInt,
        measure -> Text,
        direction -> Text,
        modality -> Text,
        cache_kind -> Text,
        purpose -> Text,
        observation_scope -> Text,
        accounting_role -> Text,
        availability -> Text,
        quantity -> Nullable<BigInt>,
        source -> Nullable<Text>,
        unknown_reason -> Nullable<Text>,
    }
}

diesel::table! {
    pricing_schedule (id) {
        id -> BigInt,
        name_key -> Text,
        name -> Text,
        description -> Nullable<Text>,
        current_version_id -> Nullable<BigInt>,
        revision -> BigInt,
        created_at -> BigInt,
        updated_at -> BigInt,
        archived_at -> Nullable<BigInt>,
    }
}

diesel::table! {
    pricing_schedule_version (id) {
        id -> BigInt,
        schedule_id -> BigInt,
        version_no -> BigInt,
        effective_from -> BigInt,
        timezone -> Text,
        canonical_sha256 -> Binary,
        cancelled_at -> Nullable<BigInt>,
        cancellation_reason -> Nullable<Text>,
        created_at -> BigInt,
    }
}

diesel::table! {
    pricing_schedule_rule (schedule_version_id, rule_key) {
        schedule_version_id -> BigInt,
        rule_key -> Text,
        name -> Text,
        day_kind -> Text,
    }
}

diesel::table! {
    pricing_schedule_interval (schedule_version_id, rule_key, start_minute, end_minute) {
        schedule_version_id -> BigInt,
        rule_key -> Text,
        start_minute -> BigInt,
        end_minute -> BigInt,
    }
}

diesel::table! {
    pricing_schedule_include_date (schedule_version_id, date) {
        schedule_version_id -> BigInt,
        date -> Text,
        rule_key -> Text,
    }
}

diesel::table! {
    pricing_schedule_exclude_date (schedule_version_id, date) {
        schedule_version_id -> BigInt,
        date -> Text,
    }
}

diesel::table! {
    rate_card_schedule_ref (rate_card_version_id) {
        rate_card_version_id -> BigInt,
        rate_card_id -> BigInt,
        schedule_id -> BigInt,
    }
}

diesel::table! {
    cost_component_schedule_ref (request_record_id, component_ordinal) {
        request_record_id -> BigInt,
        component_ordinal -> BigInt,
        rate_card_id -> BigInt,
        rate_card_version_id -> BigInt,
        schedule_id -> BigInt,
        schedule_version_id -> BigInt,
        schedule_sha256 -> Binary,
        matched -> Bool,
    }
}

diesel::table! {
    statistics_request_minute (bucket_start_ms, scope_type, scope_id, api_key_id, protocol, operation, policy_signature) {
        bucket_start_ms -> BigInt,
        scope_type -> Text,
        scope_id -> BigInt,
        api_key_id -> BigInt,
        protocol -> Text,
        operation -> Text,
        policy_signature -> BigInt,
        request_count -> BigInt,
        success_count -> BigInt,
        error_count -> BigInt,
        cancelled_count -> BigInt,
        duration_sum_ms -> BigInt,
        duration_count -> BigInt,
        ttft_sum_ms -> BigInt,
        ttft_count -> BigInt,
        scope_label -> Text,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    statistics_usage_minute (bucket_start_ms, scope_type, scope_id, api_key_id, protocol, operation, policy) {
        bucket_start_ms -> BigInt,
        scope_type -> Text,
        scope_id -> BigInt,
        api_key_id -> BigInt,
        protocol -> Text,
        operation -> Text,
        policy -> Text,
        uncached_sum -> BigInt,
        uncached_known_count -> BigInt,
        uncached_unknown_count -> BigInt,
        cache_write_sum -> BigInt,
        cache_write_known_count -> BigInt,
        cache_write_unknown_count -> BigInt,
        cache_read_sum -> BigInt,
        cache_read_known_count -> BigInt,
        cache_read_unknown_count -> BigInt,
        output_sum -> BigInt,
        output_known_count -> BigInt,
        output_unknown_count -> BigInt,
        cache_ratio_read_sum -> BigInt,
        cache_ratio_input_sum -> BigInt,
        cache_ratio_valid_count -> BigInt,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    statistics_money_minute (bucket_start_ms, scope_type, scope_id, api_key_id, protocol, operation, policy, amount_kind, source_currency_code) {
        bucket_start_ms -> BigInt,
        scope_type -> Text,
        scope_id -> BigInt,
        api_key_id -> BigInt,
        protocol -> Text,
        operation -> Text,
        policy -> Text,
        amount_kind -> Text,
        source_currency_code -> Text,
        source_known_picos -> BigInt,
        usd_known_picos -> BigInt,
        source_known_count -> BigInt,
        usd_known_count -> BigInt,
        unknown_amount_count -> BigInt,
        missing_fx_count -> BigInt,
        unclassified_count -> BigInt,
        pending_projection_count -> BigInt,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    statistics_request_day (bucket_start_ms, scope_type, scope_id, api_key_id, protocol, operation, policy_signature) {
        bucket_start_ms -> BigInt,
        scope_type -> Text,
        scope_id -> BigInt,
        api_key_id -> BigInt,
        protocol -> Text,
        operation -> Text,
        policy_signature -> BigInt,
        request_count -> BigInt,
        success_count -> BigInt,
        error_count -> BigInt,
        cancelled_count -> BigInt,
        duration_sum_ms -> BigInt,
        duration_count -> BigInt,
        ttft_sum_ms -> BigInt,
        ttft_count -> BigInt,
        scope_label -> Text,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    statistics_usage_day (bucket_start_ms, scope_type, scope_id, api_key_id, protocol, operation, policy) {
        bucket_start_ms -> BigInt,
        scope_type -> Text,
        scope_id -> BigInt,
        api_key_id -> BigInt,
        protocol -> Text,
        operation -> Text,
        policy -> Text,
        uncached_sum -> BigInt,
        uncached_known_count -> BigInt,
        uncached_unknown_count -> BigInt,
        cache_write_sum -> BigInt,
        cache_write_known_count -> BigInt,
        cache_write_unknown_count -> BigInt,
        cache_read_sum -> BigInt,
        cache_read_known_count -> BigInt,
        cache_read_unknown_count -> BigInt,
        output_sum -> BigInt,
        output_known_count -> BigInt,
        output_unknown_count -> BigInt,
        cache_ratio_read_sum -> BigInt,
        cache_ratio_input_sum -> BigInt,
        cache_ratio_valid_count -> BigInt,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    statistics_money_day (bucket_start_ms, scope_type, scope_id, api_key_id, protocol, operation, policy, amount_kind, source_currency_code) {
        bucket_start_ms -> BigInt,
        scope_type -> Text,
        scope_id -> BigInt,
        api_key_id -> BigInt,
        protocol -> Text,
        operation -> Text,
        policy -> Text,
        amount_kind -> Text,
        source_currency_code -> Text,
        source_known_picos -> BigInt,
        usd_known_picos -> BigInt,
        source_known_count -> BigInt,
        usd_known_count -> BigInt,
        unknown_amount_count -> BigInt,
        missing_fx_count -> BigInt,
        unclassified_count -> BigInt,
        pending_projection_count -> BigInt,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    statistics_self_minute (bucket_start_ms, user_id, api_key_id, primary_model_id, logical_model_id, call_kind, operation) {
        bucket_start_ms -> BigInt,
        user_id -> BigInt,
        api_key_id -> BigInt,
        primary_model_id -> BigInt,
        logical_model_id -> BigInt,
        call_kind -> Text,
        operation -> Text,
        request_count -> BigInt,
        success_count -> BigInt,
        error_count -> BigInt,
        cancelled_count -> BigInt,
        uncached_sum -> BigInt,
        uncached_known_count -> BigInt,
        uncached_unknown_count -> BigInt,
        cache_write_sum -> BigInt,
        cache_write_known_count -> BigInt,
        cache_write_unknown_count -> BigInt,
        cache_read_sum -> BigInt,
        cache_read_known_count -> BigInt,
        cache_read_unknown_count -> BigInt,
        output_sum -> BigInt,
        output_known_count -> BigInt,
        output_unknown_count -> BigInt,
        cache_ratio_read_sum -> BigInt,
        cache_ratio_input_sum -> BigInt,
        cache_ratio_valid_count -> BigInt,
        wallet_debit_picos -> BigInt,
        wallet_known_count -> BigInt,
        wallet_unknown_count -> BigInt,
        wallet_partial_count -> BigInt,
        wallet_currency -> Text,
        primary_label -> Text,
        logical_label -> Text,
        key_label -> Text,
        label_received_at -> BigInt,
        label_request_record_id -> BigInt,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    statistics_self_day (bucket_start_ms, user_id, api_key_id, primary_model_id, logical_model_id, call_kind, operation) {
        bucket_start_ms -> BigInt,
        user_id -> BigInt,
        api_key_id -> BigInt,
        primary_model_id -> BigInt,
        logical_model_id -> BigInt,
        call_kind -> Text,
        operation -> Text,
        request_count -> BigInt,
        success_count -> BigInt,
        error_count -> BigInt,
        cancelled_count -> BigInt,
        uncached_sum -> BigInt,
        uncached_known_count -> BigInt,
        uncached_unknown_count -> BigInt,
        cache_write_sum -> BigInt,
        cache_write_known_count -> BigInt,
        cache_write_unknown_count -> BigInt,
        cache_read_sum -> BigInt,
        cache_read_known_count -> BigInt,
        cache_read_unknown_count -> BigInt,
        output_sum -> BigInt,
        output_known_count -> BigInt,
        output_unknown_count -> BigInt,
        cache_ratio_read_sum -> BigInt,
        cache_ratio_input_sum -> BigInt,
        cache_ratio_valid_count -> BigInt,
        wallet_debit_picos -> BigInt,
        wallet_known_count -> BigInt,
        wallet_unknown_count -> BigInt,
        wallet_partial_count -> BigInt,
        wallet_currency -> Text,
        primary_label -> Text,
        logical_label -> Text,
        key_label -> Text,
        label_received_at -> BigInt,
        label_request_record_id -> BigInt,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    statistics_lifetime (id) {
        id -> BigInt,
        request_count -> BigInt,
        success_count -> BigInt,
        error_count -> BigInt,
        cancelled_count -> BigInt,
        uncached_input_sum -> BigInt,
        cache_write_input_sum -> BigInt,
        cache_read_input_sum -> BigInt,
        output_sum -> BigInt,
        cache_ratio_read_sum -> BigInt,
        cache_ratio_input_sum -> BigInt,
        cache_ratio_valid_count -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    statistics_ingest_state (request_record_id, family, amount_kind, schema_epoch) {
        request_record_id -> BigInt,
        family -> Text,
        amount_kind -> Text,
        schema_epoch -> BigInt,
        source_fingerprint -> Binary,
        status -> Text,
        ingested_at -> BigInt,
    }
}

diesel::table! {
    statistics_rebuild_state (id) {
        id -> BigInt,
        schema_epoch -> BigInt,
        status -> Text,
        upper_received_at -> Nullable<BigInt>,
        upper_request_record_id -> Nullable<BigInt>,
        cursor_received_at -> Nullable<BigInt>,
        cursor_request_record_id -> Nullable<BigInt>,
        last_success_at -> Nullable<BigInt>,
        updated_at -> BigInt,
    }
}

diesel::table! {
    user_group (id) {
        id -> BigInt,
        name -> Text,
        description -> Nullable<Text>,
        default_action -> Text,
        is_enabled -> Bool,
        revision -> BigInt,
        created_at -> BigInt,
        updated_at -> BigInt,
        deleted_at -> Nullable<BigInt>,
    }
}

diesel::table! {
    user_group_model_rule (id) {
        id -> BigInt,
        group_id -> BigInt,
        effect -> Text,
        target_kind -> Text,
        provider_id -> Nullable<BigInt>,
        model_id -> Nullable<BigInt>,
        logical_model_id -> Nullable<BigInt>,
    }
}

diesel::table! {
    user_group_member (user_id, group_id) {
        user_id -> BigInt,
        group_id -> BigInt,
        created_at -> BigInt,
    }
}

diesel::table! {
    user_model_access_policy (id) {
        id -> Integer,
        default_group_id -> Nullable<BigInt>,
        access_revision -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    user_sensitive_content_policy (user_id) {
        user_id -> BigInt,
        policy_revision -> BigInt,
        payload_format_version -> Integer,
        ciphertext -> Binary,
        nonce -> Binary,
        secret_format_version -> Integer,
        key_fingerprint -> Text,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    request_sensitive_content_summary (request_record_id) {
        request_record_id -> BigInt,
        schema_version -> Integer,
        summary_payload -> Text,
        summary_sha256 -> Binary,
    }
}

diesel::table! {
    user_key_policy (id) {
        id -> Integer,
        max_keys_per_user -> Integer,
        revision -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    users (id) {
        id -> BigInt,
        username -> Text,
        nickname -> Text,
        is_enabled -> Bool,
        rate_limit_rpm -> Nullable<Integer>,
        max_concurrent_requests -> Nullable<Integer>,
        revision -> BigInt,
        created_at -> BigInt,
        updated_at -> BigInt,
        role -> Text,
        password_verifier -> Nullable<Text>,
        credential_epoch -> Text,
        credential_revision -> BigInt,
        credential_created_at -> Nullable<BigInt>,
        credential_updated_at -> Nullable<BigInt>,
    }
}

diesel::joinable!(api_key_credential -> api_key (api_key_id));
diesel::joinable!(api_key -> users (user_id));
diesel::joinable!(api_key_version_acl_rule -> api_key_version (api_key_version_id));
diesel::joinable!(api_key_version_acl_rule -> logical_model (logical_model_id));
diesel::joinable!(api_key_version_acl_rule -> model (model_id));
diesel::joinable!(api_key_version_acl_rule -> provider (provider_id));
diesel::joinable!(cost_analysis_component_projection -> cost_analysis_request_projection (request_record_id));
diesel::joinable!(cost_analysis_request_projection -> request_record (request_record_id));
diesel::joinable!(cost_fact -> request_record (request_record_id));
diesel::joinable!(cost_usd_fact -> cost_fact (request_record_id));
diesel::joinable!(credit_account -> users (user_id));
diesel::joinable!(credit_adjustment_receipt -> credit_account (credit_account_id));
diesel::joinable!(credit_balance_projection -> credit_account (credit_account_id));
diesel::joinable!(credit_replenishment_cycle -> credit_account (credit_account_id));
diesel::joinable!(credit_replenishment_cycle -> credit_replenishment_plan_version (plan_version_id));
diesel::joinable!(credit_replenishment_plan -> credit_account (credit_account_id));
diesel::joinable!(credit_replenishment_plan_version -> credit_replenishment_plan (plan_id));
diesel::joinable!(credit_settlement -> credit_account (credit_account_id));
diesel::joinable!(credit_settlement -> request_record (request_record_id));
diesel::joinable!(credit_settlement_component -> credit_settlement (request_record_id));
diesel::joinable!(credit_transaction -> credit_account (credit_account_id));
diesel::joinable!(credit_transaction -> request_record (request_record_id));
diesel::joinable!(diagnostic_settings -> api_key (default_api_key_id));
diesel::joinable!(fx_rate_fact -> fx_rate_observation (observation_id));
diesel::joinable!(logical_model_version -> model (target_model_id));
diesel::joinable!(logical_model_version_capability -> logical_model_version (logical_model_version_id));
diesel::joinable!(metric_ingested_request_record -> request_record (request_record_id));
diesel::joinable!(model -> provider (provider_id));
diesel::joinable!(model_billing_profile -> model (model_id));
diesel::joinable!(model_billing_profile_version -> rate_card (rate_card_id));
diesel::joinable!(model_version_capability -> model_version (model_version_id));
diesel::joinable!(pricing_adjustment -> model (model_id));
diesel::joinable!(provider_credential -> provider (provider_id));
diesel::joinable!(rate_image_spec_price -> rate_price_item (price_item_id));
diesel::joinable!(rate_price_band -> rate_price_profile (price_profile_id));
diesel::joinable!(rate_price_item -> rate_price_band (price_band_id));
diesel::joinable!(rate_price_profile -> rate_card_version (rate_card_version_id));
diesel::joinable!(rate_schedule_window -> rate_price_profile (price_profile_id));
diesel::joinable!(request_artifact -> request_record (request_record_id));
diesel::joinable!(request_channel_api_snapshot -> request_record (request_record_id));
diesel::joinable!(request_diagnostic_context -> request_record (request_record_id));
diesel::joinable!(request_diagnostic -> request_record (request_record_id));
diesel::joinable!(request_execution_component -> request_record (request_record_id));
diesel::joinable!(request_patch_variant -> provider (provider_id));
diesel::joinable!(request_record_detail -> request_record (request_record_id));
diesel::joinable!(request_transform_issue_projection -> request_record (request_record_id));
diesel::joinable!(request_transform_segment_projection -> request_record (request_record_id));
diesel::joinable!(request_usage_fact -> request_record (request_record_id));
diesel::joinable!(user_auth_session -> users (user_id));
diesel::joinable!(user_group_member -> user_group (group_id));
diesel::joinable!(user_group_member -> users (user_id));
diesel::joinable!(user_group_model_rule -> user_group (group_id));
diesel::joinable!(user_group_model_rule -> logical_model (logical_model_id));
diesel::joinable!(user_group_model_rule -> model (model_id));
diesel::joinable!(user_group_model_rule -> provider (provider_id));
diesel::joinable!(user_model_access_policy -> user_group (default_group_id));
diesel::joinable!(user_totp -> users (user_id));
diesel::joinable!(user_totp_recovery_code -> user_totp (user_id));

diesel::joinable!(user_sensitive_content_policy -> users (user_id));
diesel::joinable!(request_sensitive_content_summary -> request_record (request_record_id));

diesel::allow_tables_to_appear_in_same_query!(
    user_sensitive_content_policy,
    request_sensitive_content_summary,
    api_key,
    api_key_credential,
    api_key_version,
    api_key_version_acl_rule,
    cost_analysis_component_projection,
    cost_analysis_projection_state,
    cost_analysis_request_projection,
    cost_component,
    cost_component_schedule_ref,
    cost_fact,
    cost_issue,
    cost_line,
    cost_usd_backfill_run,
    cost_usd_component,
    cost_usd_fact,
    credit_account,
    credit_adjustment_receipt,
    credit_balance_projection,
    credit_replenishment_cycle,
    credit_replenishment_plan,
    credit_replenishment_plan_version,
    credit_settlement,
    credit_settlement_component,
    credit_transaction,
    diagnostic_settings,
    fx_rate_fact,
    fx_rate_observation,
    fx_rate_source_state,
    logical_model,
    logical_model_version,
    logical_model_version_capability,
    user_auth_session,
    user_group,
    user_group_member,
    user_group_model_rule,
    user_model_access_policy,
    user_key_policy,
    user_totp,
    user_totp_recovery_code,
    metric_http_status_rollup_minute,
    metric_ingested_request_record,
    metric_request_rollup_minute,
    metric_usage_rollup_minute,
    model,
    model_billing_profile,
    model_billing_profile_version,
    model_version,
    model_version_capability,
    pricing_adjustment,
    pricing_schedule,
    pricing_schedule_version,
    pricing_schedule_rule,
    pricing_schedule_interval,
    pricing_schedule_include_date,
    pricing_schedule_exclude_date,
    provider,
    provider_credential,
    provider_version,
    rate_card,
    rate_card_version,
    rate_card_schedule_ref,
    rate_image_spec_price,
    rate_price_band,
    rate_price_item,
    rate_price_profile,
    rate_schedule_window,
    request_artifact,
    request_channel_api_snapshot,
    request_diagnostic_context,
    request_diagnostic,
    request_execution_component,
    request_image_result,
    request_image_spec,
    request_patch_variant,
    request_patch_variant_version,
    request_record,
    request_record_detail,
    request_transform_issue_projection,
    request_transform_segment_projection,
    request_usage_fact,
    request_usage_quantity,
    statistics_request_minute,
    statistics_usage_minute,
    statistics_money_minute,
    statistics_request_day,
    statistics_usage_day,
    statistics_money_day,
    statistics_self_minute,
    statistics_self_day,
    statistics_lifetime,
    statistics_ingest_state,
    statistics_rebuild_state,
    users,
);

diesel::table! {
    operation_audit (id) {
        id -> BigInt,
        actor_user_id -> BigInt,
        actor_role -> Text,
        actor_username -> Text,
        operation_kind -> Text,
        permission -> Text,
        boundary -> Text,
        target_kind -> Text,
        target_key -> Text,
        occurred_at -> BigInt,
        revision -> Nullable<BigInt>,
        parent_operation_id -> Nullable<BigInt>,
        request_id -> Nullable<Text>,
        schema_version -> BigInt,
        denied -> Bool,
        root_payload -> Text,
        first_stage_sequence -> BigInt,
    }
}
diesel::table! {
    operation_audit_stage (operation_id, sequence) {
        operation_id -> BigInt,
        sequence -> BigInt,
        phase -> Text,
        result -> Text,
        occurred_at -> BigInt,
        request_id -> Nullable<Text>,
        stage_payload -> Text,
    }
}

diesel::table! {
    statistics_operations_key (row_key) {
        row_key -> Text,
        bucket_width_ms -> BigInt,
        bucket_start_ms -> BigInt,
        group_id -> BigInt,
        user_id -> BigInt,
        api_key_id -> BigInt,
        primary_model_id -> BigInt,
        primary_provider_id -> BigInt,
        logical_model_id -> BigInt,
        single_model_id -> BigInt,
        single_provider_id -> BigInt,
        model_filter -> BigInt,
        provider_filter -> BigInt,
        view -> Text,
        storage_mode -> Text,
        group_kind -> Text,
        primary_api -> Text,
        single_api -> Text,
        api_filter -> Text,
        protocol -> Text,
        operation -> Text,
        status -> Text,
        response_mode -> Text,
        traffic_source -> Text,
        failure_category -> Text,
        user_name -> Nullable<Text>,
        key_name -> Nullable<Text>,
        primary_name -> Nullable<Text>,
        provider_name -> Nullable<Text>,
        logical_name -> Nullable<Text>,
        single_name -> Nullable<Text>,
        label_received_at -> BigInt,
        label_record_id -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    statistics_operations_request (row_key) {
        row_key -> Text,
        success_count -> BigInt,
        error_count -> BigInt,
        cancelled_count -> BigInt,
        output_rate_valid_count -> BigInt,
        output_rate_missing_count -> BigInt,
        output_rate_na_count -> BigInt,
        invalid_timing_count -> BigInt,
        upstream_429_count -> BigInt,
        upstream_availability_failure_count -> BigInt,
        output_rate_tokens_0 -> BigInt,
        output_rate_tokens_1 -> BigInt,
        output_rate_tokens_2 -> BigInt,
        output_rate_tokens_3 -> BigInt,
        output_rate_tokens_4 -> BigInt,
        output_rate_tokens_5 -> BigInt,
        output_rate_tokens_6 -> BigInt,
        output_rate_tokens_7 -> BigInt,
        output_rate_interval_ms_0 -> BigInt,
        output_rate_interval_ms_1 -> BigInt,
        output_rate_interval_ms_2 -> BigInt,
        output_rate_interval_ms_3 -> BigInt,
        output_rate_interval_ms_4 -> BigInt,
        output_rate_interval_ms_5 -> BigInt,
        output_rate_interval_ms_6 -> BigInt,
        output_rate_interval_ms_7 -> BigInt,
    }
}

diesel::table! {
    statistics_operations_usage (row_key) {
        row_key -> Text,
        component_count -> BigInt,
        uncached_known_count -> BigInt,
        uncached_unknown_count -> BigInt,
        cache_write_known_count -> BigInt,
        cache_write_unknown_count -> BigInt,
        cache_read_known_count -> BigInt,
        cache_read_unknown_count -> BigInt,
        output_known_count -> BigInt,
        output_unknown_count -> BigInt,
        cache_ratio_valid_count -> BigInt,
        uncached_sum_0 -> BigInt,
        uncached_sum_1 -> BigInt,
        uncached_sum_2 -> BigInt,
        uncached_sum_3 -> BigInt,
        uncached_sum_4 -> BigInt,
        uncached_sum_5 -> BigInt,
        uncached_sum_6 -> BigInt,
        uncached_sum_7 -> BigInt,
        cache_write_sum_0 -> BigInt,
        cache_write_sum_1 -> BigInt,
        cache_write_sum_2 -> BigInt,
        cache_write_sum_3 -> BigInt,
        cache_write_sum_4 -> BigInt,
        cache_write_sum_5 -> BigInt,
        cache_write_sum_6 -> BigInt,
        cache_write_sum_7 -> BigInt,
        cache_read_sum_0 -> BigInt,
        cache_read_sum_1 -> BigInt,
        cache_read_sum_2 -> BigInt,
        cache_read_sum_3 -> BigInt,
        cache_read_sum_4 -> BigInt,
        cache_read_sum_5 -> BigInt,
        cache_read_sum_6 -> BigInt,
        cache_read_sum_7 -> BigInt,
        output_sum_0 -> BigInt,
        output_sum_1 -> BigInt,
        output_sum_2 -> BigInt,
        output_sum_3 -> BigInt,
        output_sum_4 -> BigInt,
        output_sum_5 -> BigInt,
        output_sum_6 -> BigInt,
        output_sum_7 -> BigInt,
        cache_ratio_read_sum_0 -> BigInt,
        cache_ratio_read_sum_1 -> BigInt,
        cache_ratio_read_sum_2 -> BigInt,
        cache_ratio_read_sum_3 -> BigInt,
        cache_ratio_read_sum_4 -> BigInt,
        cache_ratio_read_sum_5 -> BigInt,
        cache_ratio_read_sum_6 -> BigInt,
        cache_ratio_read_sum_7 -> BigInt,
        cache_ratio_input_sum_0 -> BigInt,
        cache_ratio_input_sum_1 -> BigInt,
        cache_ratio_input_sum_2 -> BigInt,
        cache_ratio_input_sum_3 -> BigInt,
        cache_ratio_input_sum_4 -> BigInt,
        cache_ratio_input_sum_5 -> BigInt,
        cache_ratio_input_sum_6 -> BigInt,
        cache_ratio_input_sum_7 -> BigInt,
    }
}

diesel::table! {
    statistics_operations_quantity (row_key,measure,direction,modality,cache_kind,purpose,observation_scope) {
        row_key -> Text,
        measure -> Text,
        direction -> Text,
        modality -> Text,
        cache_kind -> Text,
        purpose -> Text,
        observation_scope -> Text,
        known_count -> BigInt,
        unknown_count -> BigInt,
        quantity_sum_0 -> BigInt,
        quantity_sum_1 -> BigInt,
        quantity_sum_2 -> BigInt,
        quantity_sum_3 -> BigInt,
        quantity_sum_4 -> BigInt,
        quantity_sum_5 -> BigInt,
        quantity_sum_6 -> BigInt,
        quantity_sum_7 -> BigInt,
    }
}

diesel::table! {
    statistics_operations_quality (row_key,metric) {
        row_key -> Text,
        metric -> Text,
        definition_version -> BigInt,
        histogram_version -> BigInt,
        sample_count -> BigInt,
        missing_count -> BigInt,
        na_count -> BigInt,
        sum_ms_0 -> BigInt,
        sum_ms_1 -> BigInt,
        sum_ms_2 -> BigInt,
        sum_ms_3 -> BigInt,
        sum_ms_4 -> BigInt,
        sum_ms_5 -> BigInt,
        sum_ms_6 -> BigInt,
        sum_ms_7 -> BigInt,
        min_ms -> Nullable<BigInt>,
        max_ms -> Nullable<BigInt>,
    }
}

diesel::table! {
    statistics_operations_histogram (row_key,metric,bucket_id) {
        row_key -> Text,
        metric -> Text,
        bucket_id -> BigInt,
        sample_count -> BigInt,
    }
}

diesel::table! {
    statistics_operations_money (row_key,metric,currency_code) {
        row_key -> Text,
        metric -> Text,
        currency_code -> Text,
        known_source_count -> BigInt,
        known_usd_count -> BigInt,
        unknown_amount_count -> BigInt,
        excluded_count -> BigInt,
        affected_request_count -> BigInt,
        affected_component_count -> BigInt,
        wallet_known_count -> BigInt,
        wallet_unknown_count -> BigInt,
        wallet_pending_count -> BigInt,
        wallet_partial_count -> BigInt,
        wallet_excluded_count -> BigInt,
        request_unpriced -> BigInt,
        request_unknown_usage -> BigInt,
        request_missing_fx -> BigInt,
        request_pending_settlement -> BigInt,
        request_uncertain_settlement -> BigInt,
        request_pending_projection -> BigInt,
        request_unclassified_policy -> BigInt,
        component_unpriced -> BigInt,
        component_unknown_usage -> BigInt,
        component_missing_fx -> BigInt,
        component_pending_settlement -> BigInt,
        component_uncertain_settlement -> BigInt,
        component_pending_projection -> BigInt,
        component_unclassified_policy -> BigInt,
        source_picos_0 -> BigInt,
        source_picos_1 -> BigInt,
        source_picos_2 -> BigInt,
        source_picos_3 -> BigInt,
        source_picos_4 -> BigInt,
        source_picos_5 -> BigInt,
        source_picos_6 -> BigInt,
        source_picos_7 -> BigInt,
        usd_picos_0 -> BigInt,
        usd_picos_1 -> BigInt,
        usd_picos_2 -> BigInt,
        usd_picos_3 -> BigInt,
        usd_picos_4 -> BigInt,
        usd_picos_5 -> BigInt,
        usd_picos_6 -> BigInt,
        usd_picos_7 -> BigInt,
    }
}

diesel::table! {
    statistics_operations_money_state (request_record_id) {
        request_record_id -> BigInt,
        source_fingerprint -> Binary,
        projection_fingerprint -> Binary,
        usd_mask -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    operations_notification_settings (id) {
        id -> BigInt,
        revision -> BigInt,
        settings_payload -> Text,
        secrets_payload -> Text,
        updated_at -> BigInt,
    }
}

diesel::table! {
    operations_notification_gate (id) {
        id -> BigInt,
        pending_count -> BigInt,
        dispatching_count -> BigInt,
        scan_due_at -> BigInt,
        scan_id -> BigInt,
    }
}

diesel::table! {
    operations_event (id) {
        id -> BigInt,
        event_key -> Text,
        version -> BigInt,
        row_revision -> BigInt,
        lifecycle -> Text,
        observation -> Text,
        occurred_at -> BigInt,
        last_seen -> BigInt,
        terminal_at -> Nullable<BigInt>,
        event_payload -> Text,
        next_notification_sequence -> BigInt,
    }
}

diesel::table! {
    operations_event_stage (event_id, sequence) {
        event_id -> BigInt,
        sequence -> BigInt,
        lifecycle -> Text,
        occurred_at -> BigInt,
    }
}

diesel::table! {
    operations_notification_admission (id) {
        id -> BigInt,
        event_id -> Nullable<BigInt>,
        event_version -> Nullable<BigInt>,
        phase -> Text,
        notice_sequence -> BigInt,
        settings_revision -> BigInt,
        destination_key -> Text,
        decision -> Text,
        occurred_at -> BigInt,
    }
}

diesel::table! {
    operations_notification_outbox (id) {
        id -> BigInt,
        event_id -> Nullable<BigInt>,
        settings_revision -> BigInt,
        state -> Text,
        created_at -> BigInt,
        expires_at -> BigInt,
        next_attempt_at -> BigInt,
        lease_token -> Nullable<BigInt>,
        lease_until -> Nullable<BigInt>,
        terminal_at -> Nullable<BigInt>,
        job_payload -> Text,
    }
}

diesel::table! {
    operations_notification_attempt (id) {
        id -> BigInt,
        notification_id -> BigInt,
        attempt_number -> BigInt,
        started_at -> BigInt,
        finished_at -> Nullable<BigInt>,
        outcome -> Nullable<Text>,
        result_payload -> Nullable<Text>,
    }
}

diesel::table! {
    statistics_projection_summary_control (id) {
        id -> BigInt,
        schema_epoch -> BigInt,
        initialized -> Bool,
        generation -> BigInt,
        rebuild_revision -> BigInt,
    }
}

diesel::table! {
    statistics_projection_summary_shard (shard_id) {
        shard_id -> BigInt,
        pending_count -> BigInt,
        awaiting_usd_count -> BigInt,
        ingested_count -> BigInt,
        usd_mask_sum -> BigInt,
        mutation_revision -> BigInt,
    }
}
