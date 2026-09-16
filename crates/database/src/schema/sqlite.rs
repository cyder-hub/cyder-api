// @generated automatically by Diesel CLI.

diesel::table! {
    api_key (id) {
        id -> Int8,
        current_version_id -> Int8,
        current_name -> Text,
        description -> Nullable<Text>,
        revision -> Int8,
        deleted_at -> Nullable<Int8>,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    api_key_credential (id) {
        id -> Int8,
        api_key_id -> Int8,
        api_key_hash -> Nullable<Text>,
        key_prefix -> Text,
        key_last4 -> Text,
        secret_ciphertext -> Nullable<Binary>,
        secret_nonce -> Nullable<Binary>,
        secret_format_version -> Nullable<Int4>,
        secret_key_fingerprint -> Nullable<Text>,
        created_at -> Int8,
        revoked_at -> Nullable<Int8>,
    }
}

diesel::table! {
    api_key_quota_rollup (api_key_id, window_kind, window_start) {
        api_key_id -> Int8,
        window_kind -> Text,
        window_start -> Int8,
        request_count -> Int8,
        known_token_lower_bound -> Int8,
        token_usage_gap_count -> Int8,
    }
}

diesel::table! {
    api_key_version (id) {
        id -> Int8,
        api_key_id -> Int8,
        version_no -> Int8,
        name -> Text,
        is_enabled -> Bool,
        expires_at -> Nullable<Int8>,
        default_action -> Text,
        rate_limit_rpm -> Nullable<Int4>,
        max_concurrent_requests -> Nullable<Int4>,
        quota_daily_requests -> Nullable<Int8>,
        quota_daily_tokens -> Nullable<Int8>,
        quota_monthly_tokens -> Nullable<Int8>,
        created_at -> Int8,
    }
}

diesel::table! {
    api_key_version_acl_rule (api_key_version_id, rule_order) {
        api_key_version_id -> Int8,
        rule_order -> Int4,
        is_enabled -> Bool,
        effect -> Text,
        target_kind -> Text,
        provider_id -> Nullable<Int8>,
        model_id -> Nullable<Int8>,
        logical_model_id -> Nullable<Int8>,
        note -> Nullable<Text>,
    }
}

diesel::table! {
    cost_analysis_measure_projection (request_record_id) {
        request_record_id -> Int8,
        token_uncached_input_quantity -> Nullable<Int8>,
        token_uncached_input_source -> Nullable<Int2>,
        token_cache_write_quantity -> Nullable<Int8>,
        token_cache_write_source -> Nullable<Int2>,
        token_cache_read_quantity -> Nullable<Int8>,
        token_cache_read_source -> Nullable<Int2>,
        token_output_quantity -> Nullable<Int8>,
        token_output_source -> Nullable<Int2>,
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
        calculated_amount_picos -> Nullable<Int8>,
        known_subtotal_amount_picos -> Nullable<Int8>,
        reported_profile -> Text,
        reported_state -> Text,
        reported_currency_code -> Nullable<Text>,
        reported_amount_picos -> Nullable<Int8>,
        detail_schema_version -> Int2,
        detail_sha256 -> Binary,
        detail_payload -> Text,
        usd_coverage -> Nullable<Text>,
        usd_amount_picos -> Nullable<Int8>,
        usd_capture_source -> Nullable<Text>,
    }
}

diesel::table! {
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
    cost_analysis_request_projection (request_record_id) {
        request_record_id -> Int8,
        projection_epoch -> Int8,
        source_presence_mask -> Int2,
        source_fingerprint -> Binary,
        source_changed_at -> Int8,
        projected_at -> Int8,
        cost_event_at -> Int8,
        api_key_id -> Int8,
        provider_id -> Nullable<Int8>,
        model_id -> Nullable<Int8>,
        source_id -> Nullable<Int8>,
        logical_model_id -> Nullable<Int8>,
        requested_model_namespace -> Text,
        requested_model_variant -> Text,
        downstream_protocol -> Text,
        upstream_protocol -> Nullable<Text>,
        model_kind -> Nullable<Text>,
        request_status -> Text,
        upstream_dispatched -> Bool,
        usage_billability -> Nullable<Int2>,
        usage_completeness -> Nullable<Int2>,
        usage_finality -> Nullable<Int2>,
        rating_status -> Nullable<Text>,
        local_currency_code -> Nullable<Text>,
    }
}

diesel::table! {
    cost_fact (request_record_id) {
        request_record_id -> Int8,
        fact_schema_version -> Int2,
        detail_schema_version -> Int2,
        pricing_schema_version -> Nullable<Int2>,
        pricing_engine_version -> Int2,
        billing_mode -> Text,
        non_billable_reason -> Nullable<Text>,
        rating_status -> Text,
        context_state -> Nullable<Text>,
        pricing_at -> Nullable<Int8>,
        rate_card_id -> Nullable<Int8>,
        rate_card_version_id -> Nullable<Int8>,
        selected_price_profile -> Nullable<Text>,
        pricing_adjustment_id -> Nullable<Int8>,
        currency_code -> Nullable<Text>,
        calculated_amount_picos -> Nullable<Int8>,
        known_subtotal_amount_picos -> Nullable<Int8>,
        input_fingerprint -> Binary,
        detail_sha256 -> Binary,
        detail_payload -> Text,
        created_at -> Int8,
    }
}

diesel::table! {
    cost_usd_fact (request_record_id) {
        request_record_id -> Int8,
        schema_version -> Int4,
        source_coverage -> Text,
        source_currency_code -> Text,
        source_amount_picos -> Int8,
        pricing_at -> Int8,
        source_input_fingerprint -> Binary,
        source_detail_sha256 -> Binary,
        fx_rate_fact_id -> Nullable<Int8>,
        fx_rate_observation_id -> Nullable<Int8>,
        fx_rate_derivation -> Nullable<Text>,
        fx_rate_provider -> Nullable<Text>,
        fx_rate_numerator -> Int8,
        fx_rate_denominator -> Int8,
        fx_published_at -> Nullable<Int8>,
        fx_observed_at -> Nullable<Int8>,
        fx_effective_at -> Nullable<Int8>,
        usd_amount_picos -> Int8,
        capture_source -> Text,
        created_at -> Int8,
    }
}

diesel::table! {
    cost_usd_backfill_run (run_id) {
        run_id -> Text,
        status -> Text,
        scan_upper_created_at -> Int8,
        scan_upper_request_record_id -> Int8,
        cursor_created_at -> Nullable<Int8>,
        cursor_request_record_id -> Nullable<Int8>,
        scanned_count -> Int8,
        succeeded_count -> Int8,
        skipped_count -> Int8,
        failed_count -> Int8,
        started_at -> Int8,
        finished_at -> Nullable<Int8>,
        error_code -> Nullable<Text>,
        updated_at -> Int8,
    }
}

diesel::table! {
    request_record_usd_initial (request_record_id) {
        request_record_id -> Int8,
        payload_schema_version -> Int4,
        payload -> Text,
        payload_sha256 -> Binary,
        created_at -> Int8,
    }
}

diesel::table! {
    credit_account (id) {
        id -> Int8,
        api_key_id -> Int8,
        currency_code -> Text,
        status -> Text,
        revision -> Int8,
        created_at -> Int8,
        updated_at -> Int8,
        closed_at -> Nullable<Int8>,
    }
}

diesel::table! {
    credit_adjustment_receipt (operation_id) {
        operation_id -> Text,
        credit_account_id -> Int8,
        operation -> Text,
        requested_amount_picos -> Int8,
        applied_delta_picos -> Int8,
        resulting_available_amount_picos -> Int8,
        balance_revision -> Int8,
        reason -> Text,
        created_at -> Int8,
    }
}

diesel::table! {
    credit_balance_projection (credit_account_id) {
        credit_account_id -> Int8,
        revision -> Int8,
        available_amount_picos -> Int8,
        consumed_amount_picos -> Int8,
        unknown_exposure_count -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    credit_replenishment_cycle (id) {
        id -> Int8,
        credit_account_id -> Int8,
        plan_id -> Int8,
        plan_version_id -> Int8,
        local_cycle_key -> Text,
        scheduled_at -> Int8,
        balance_before_picos -> Int8,
        granted_amount_picos -> Int8,
        created_at -> Int8,
    }
}

diesel::table! {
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
    credit_replenishment_plan_version (id) {
        id -> Int8,
        plan_id -> Int8,
        version_no -> Int8,
        schema_version -> Int2,
        mode -> Text,
        amount_picos -> Int8,
        cap_amount_picos -> Nullable<Int8>,
        interval_kind -> Text,
        timezone -> Text,
        effective_from -> Int8,
        created_at -> Int8,
    }
}

diesel::table! {
    credit_settlement (request_record_id) {
        request_record_id -> Int8,
        schema_version -> Int2,
        api_key_id -> Int8,
        credit_account_id -> Int8,
        fx_rate_fact_id -> Int8,
        status -> Text,
        account_currency_code -> Text,
        converted_amount_picos -> Nullable<Int8>,
        failure_reason -> Nullable<Text>,
        created_at -> Int8,
    }
}

diesel::table! {
    credit_transaction (id) {
        id -> Int8,
        credit_account_id -> Int8,
        kind -> Text,
        amount_picos -> Int8,
        manager_operation_id -> Nullable<Text>,
        request_record_id -> Nullable<Int8>,
        replenishment_cycle_id -> Nullable<Int8>,
        created_at -> Int8,
    }
}

diesel::table! {
    fx_rate_fact (id) {
        id -> Int8,
        observation_id -> Int8,
        ordinal -> Int2,
        base_currency -> Text,
        quote_currency -> Text,
        rate_numerator -> Int8,
        rate_denominator -> Int8,
        derivation -> Text,
        parent_fact_id_a -> Nullable<Int8>,
        parent_fact_id_b -> Nullable<Int8>,
        effective_at -> Int8,
    }
}

diesel::table! {
    fx_rate_observation (id) {
        id -> Int8,
        kind -> Text,
        provider -> Nullable<Text>,
        provider_date -> Nullable<Text>,
        published_at -> Nullable<Int8>,
        observed_at -> Int8,
        server_local_date -> Text,
        idempotency_sha256 -> Binary,
        raw_sha256 -> Nullable<Binary>,
        manual_reason -> Nullable<Text>,
    }
}

diesel::table! {
    fx_rate_source_state (id) {
        id -> Int2,
        automatic_enabled -> Bool,
        revision -> Int8,
        last_attempt_at -> Nullable<Int8>,
        last_success_at -> Nullable<Int8>,
        last_error_code -> Nullable<Text>,
        updated_at -> Int8,
    }
}

diesel::table! {
    logical_model (id) {
        id -> Int8,
        current_version_id -> Int8,
        current_public_name -> Text,
        model_kind -> Text,
        description -> Nullable<Text>,
        revision -> Int8,
        deleted_at -> Nullable<Int8>,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    logical_model_version (id) {
        id -> Int8,
        logical_model_id -> Int8,
        version_no -> Int8,
        public_name -> Text,
        target_model_id -> Int8,
        is_enabled -> Bool,
        created_at -> Int8,
    }
}

diesel::table! {
    manager_auth_instance (id) {
        id -> Int8,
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
    manager_credential (singleton_id) {
        singleton_id -> Int2,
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
        code_verifier -> Text,
        created_at -> Int8,
    }
}

diesel::table! {
    metric_http_status_rollup_minute (bucket_start_ms, scope_type, scope_id, http_status) {
        bucket_start_ms -> Int8,
        scope_type -> Text,
        scope_id -> Text,
        http_status -> Int4,
        count -> Int8,
    }
}

diesel::table! {
    metric_ingested_request_record (request_record_id) {
        request_record_id -> Int8,
        ingested_at -> Int8,
    }
}

diesel::table! {
    metric_request_rollup_minute (bucket_start_ms, scope_type, scope_id) {
        bucket_start_ms -> Int8,
        scope_type -> Text,
        scope_id -> Text,
        scope_label -> Nullable<Text>,
        label_received_at -> Nullable<Int8>,
        label_request_record_id -> Nullable<Int8>,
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
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    metric_usage_rollup_minute (bucket_start_ms, scope_type, scope_id) {
        bucket_start_ms -> Int8,
        scope_type -> Text,
        scope_id -> Text,
        token_uncached_input_sum -> Int8,
        token_uncached_input_known_count -> Int8,
        token_cache_write_sum -> Int8,
        token_cache_write_known_count -> Int8,
        token_cache_read_sum -> Int8,
        token_cache_read_known_count -> Int8,
        token_output_sum -> Int8,
        token_output_known_count -> Int8,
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
        usage_partial_count -> Int8,
        usage_non_final_count -> Int8,
        token_usage_gap_count -> Int8,
    }
}

diesel::table! {
    model (id) {
        id -> Int8,
        provider_id -> Int8,
        current_version_id -> Int8,
        current_public_name -> Text,
        model_kind -> Text,
        billing_mode -> Text,
        current_rate_card_id -> Nullable<Int8>,
        revision -> Int8,
        deleted_at -> Nullable<Int8>,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    model_version (id) {
        id -> Int8,
        model_id -> Int8,
        provider_id -> Int8,
        version_no -> Int8,
        public_name -> Text,
        upstream_model_name -> Text,
        source_selection_mode -> Text,
        is_enabled -> Bool,
        direct_access_enabled -> Bool,
        created_at -> Int8,
    }
}

diesel::table! {
    model_version_source_binding (model_version_id, source_id) {
        model_version_id -> Int8,
        provider_id -> Int8,
        source_id -> Int8,
        is_default -> Bool,
    }
}

diesel::table! {
    portable_config_import_receipt (manifest_id) {
        manifest_id -> Text,
        package_digest -> Binary,
        container_version -> Int2,
        resource_schema_version -> Int2,
        exported_at -> Int8,
        applied_at -> Int8,
        payload_schema_version -> Int2,
        summary_payload -> Text,
        summary_sha256 -> Binary,
    }
}

diesel::table! {
    pricing_adjustment (id) {
        id -> Int8,
        model_id -> Int8,
        name -> Text,
        description -> Nullable<Text>,
        factor_ppm -> Int8,
        starts_at -> Int8,
        ends_at -> Int8,
        stopped_at -> Nullable<Int8>,
        created_at -> Int8,
    }
}

diesel::table! {
    provider (id) {
        id -> Int8,
        current_version_id -> Int8,
        provider_key -> Text,
        current_name -> Text,
        revision -> Int8,
        deleted_at -> Nullable<Int8>,
        created_at -> Int8,
        updated_at -> Int8,
        balance_query_config_json -> Nullable<Text>,
    }
}

diesel::table! {
    provider_credential (id) {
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
        is_enabled -> Bool,
        deleted_at -> Nullable<Int8>,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    provider_version (id) {
        id -> Int8,
        provider_id -> Int8,
        version_no -> Int8,
        name -> Text,
        is_enabled -> Bool,
        credential_selection_mode -> Text,
        default_source_id -> Nullable<Int8>,
        created_at -> Int8,
    }
}

diesel::table! {
    rate_card (id) {
        id -> Int8,
        name_key -> Text,
        name -> Text,
        description -> Nullable<Text>,
        model_kind -> Text,
        currency_code -> Text,
        archived_at -> Nullable<Int8>,
        revision -> Int8,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    rate_card_version (id) {
        id -> Int8,
        rate_card_id -> Int8,
        version_no -> Int8,
        effective_from -> Int8,
        pricing_schema_version -> Int2,
        pricing_payload -> Text,
        payload_hash -> Binary,
        cancelled_at -> Nullable<Int8>,
        cancellation_reason -> Nullable<Text>,
        created_at -> Int8,
    }
}

diesel::table! {
    reported_cost_evidence (request_record_id) {
        request_record_id -> Int8,
        schema_version -> Int2,
        profile -> Text,
        state -> Text,
        currency_code -> Text,
        amount_picos -> Nullable<Int8>,
        observed_at -> Int8,
        evidence_payload_schema_version -> Int2,
        evidence_payload -> Text,
    }
}

diesel::table! {
    request_artifact (request_record_id, artifact_kind) {
        request_record_id -> Int8,
        artifact_kind -> Text,
        capture_outcome -> Text,
        storage_backend -> Nullable<Text>,
        object_state -> Text,
        object_state_updated_at -> Int8,
        last_verified_at -> Nullable<Int8>,
        manifest_schema_version -> Int2,
        manifest_payload -> Text,
        manifest_sha256 -> Binary,
    }
}

diesel::table! {
    request_diagnostic (request_record_id) {
        request_record_id -> Int8,
        payload_schema_version -> Int4,
        timeline_payload -> Text,
    }
}

diesel::table! {
    request_patch_variant (id) {
        id -> Int8,
        source_id -> Int8,
        model_id -> Nullable<Int8>,
        current_version_id -> Int8,
        current_suffix -> Nullable<Text>,
        revision -> Int8,
        deleted_at -> Nullable<Int8>,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    request_patch_variant_version (id) {
        id -> Int8,
        variant_id -> Int8,
        version_no -> Int8,
        suffix -> Nullable<Text>,
        is_enabled -> Bool,
        expose_in_models -> Bool,
        rules_schema_version -> Int2,
        rules_payload -> Text,
        payload_hash -> Binary,
        created_at -> Int8,
    }
}

diesel::table! {
    request_record (record_id) {
        record_id -> Int8,
        request_id -> Text,
        client_request_id -> Nullable<Text>,
        api_key_id -> Int8,
        api_key_version_id -> Int8,
        api_key_credential_id -> Int8,
        logical_model_id -> Nullable<Int8>,
        logical_model_version_id -> Nullable<Int8>,
        provider_id -> Nullable<Int8>,
        provider_version_id -> Nullable<Int8>,
        model_id -> Nullable<Int8>,
        model_version_id -> Nullable<Int8>,
        source_id -> Nullable<Int8>,
        source_version_id -> Nullable<Int8>,
        provider_credential_id -> Nullable<Int8>,
        operation -> Text,
        downstream_protocol -> Text,
        upstream_protocol -> Nullable<Text>,
        stream_mode -> Text,
        requested_model_name -> Nullable<Text>,
        requested_model_namespace -> Text,
        requested_model_variant -> Text,
        status -> Text,
        terminal_stage -> Text,
        visibility -> Text,
        error_code -> Nullable<Text>,
        received_at -> Int8,
        persisted_at -> Int8,
        total_duration_ms -> Int8,
        upstream_request_sent_after_ms -> Nullable<Int8>,
        first_response_body_after_ms -> Nullable<Int8>,
        first_token_after_ms -> Nullable<Int8>,
    }
}

diesel::table! {
    request_record_detail (request_record_id) {
        request_record_id -> Int8,
        evidence_schema_version -> Int4,
        evidence_content_sha256 -> Binary,
        client_ip -> Nullable<Text>,
        downstream_route_id -> Text,
        base_requested_model_name -> Nullable<Text>,
        resolved_patch_suffix -> Nullable<Text>,
        source_selection_reason -> Nullable<Text>,
        upstream_request_target -> Nullable<Text>,
        upstream_request_target_truncated -> Nullable<Bool>,
        upstream_request_target_original_bytes -> Nullable<Int8>,
        upstream_outcome -> Text,
        actual_response_mode -> Text,
        upstream_http_status -> Nullable<Int4>,
        downstream_http_status -> Nullable<Int4>,
        error_http_status -> Nullable<Int4>,
        timeout_phase -> Nullable<Text>,
        retry_after_seconds -> Nullable<Int8>,
        error_summary -> Nullable<Text>,
        error_summary_truncated -> Nullable<Bool>,
        error_summary_original_bytes -> Nullable<Int8>,
        upstream_request_sent_at -> Nullable<Int8>,
        upstream_response_headers_after_ms -> Nullable<Int8>,
        upstream_first_body_chunk_after_ms -> Nullable<Int8>,
        max_upstream_response_idle_ms -> Nullable<Int8>,
    }
}

diesel::table! {
    request_transform_issue_projection (request_record_id, segment, issue_ordinal) {
        request_record_id -> Int8,
        segment -> Text,
        issue_ordinal -> Int4,
        outcome -> Text,
        action -> Text,
        reason_code -> Text,
        failure_origin -> Nullable<Text>,
        occurrence_count -> Int8,
    }
}

diesel::table! {
    request_transform_segment_projection (request_record_id, segment) {
        request_record_id -> Int8,
        segment -> Text,
        highest_outcome -> Text,
    }
}

diesel::table! {
    upstream_source (id) {
        id -> Int8,
        provider_id -> Int8,
        current_version_id -> Int8,
        wire_family -> Text,
        profile_type -> Text,
        revision -> Int8,
        deleted_at -> Nullable<Int8>,
        created_at -> Int8,
        updated_at -> Int8,
    }
}

diesel::table! {
    upstream_source_version (id) {
        id -> Int8,
        source_id -> Int8,
        version_no -> Int8,
        is_enabled -> Bool,
        reported_cost_profile -> Text,
        base_url -> Text,
        use_proxy -> Bool,
        chat_completions_enabled -> Nullable<Bool>,
        chat_completions_path_override -> Nullable<Text>,
        embeddings_enabled -> Nullable<Bool>,
        embeddings_path_override -> Nullable<Text>,
        rerank_enabled -> Nullable<Bool>,
        rerank_path_override -> Nullable<Text>,
        created_at -> Int8,
    }
}

diesel::table! {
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
        known_token_lower_bound -> Int8,
    }
}

diesel::joinable!(api_key_credential -> api_key (api_key_id));
diesel::joinable!(api_key_quota_rollup -> api_key (api_key_id));
diesel::joinable!(api_key_version_acl_rule -> api_key_version (api_key_version_id));
diesel::joinable!(api_key_version_acl_rule -> logical_model (logical_model_id));
diesel::joinable!(api_key_version_acl_rule -> model (model_id));
diesel::joinable!(api_key_version_acl_rule -> provider (provider_id));
diesel::joinable!(cost_analysis_measure_projection -> cost_analysis_request_projection (request_record_id));
diesel::joinable!(cost_analysis_request_projection -> request_record (request_record_id));
diesel::joinable!(cost_fact -> pricing_adjustment (pricing_adjustment_id));
diesel::joinable!(cost_fact -> rate_card (rate_card_id));
diesel::joinable!(cost_fact -> request_record (request_record_id));
diesel::joinable!(cost_usd_fact -> cost_fact (request_record_id));
diesel::joinable!(cost_usd_fact -> fx_rate_fact (fx_rate_fact_id));
diesel::joinable!(cost_usd_fact -> fx_rate_observation (fx_rate_observation_id));
diesel::joinable!(request_record_usd_initial -> request_record (request_record_id));
diesel::joinable!(credit_account -> api_key (api_key_id));
diesel::joinable!(credit_adjustment_receipt -> credit_account (credit_account_id));
diesel::joinable!(credit_balance_projection -> credit_account (credit_account_id));
diesel::joinable!(credit_replenishment_plan -> credit_account (credit_account_id));
diesel::joinable!(credit_replenishment_plan_version -> credit_replenishment_plan (plan_id));
diesel::joinable!(credit_settlement -> cost_fact (request_record_id));
diesel::joinable!(credit_settlement -> fx_rate_fact (fx_rate_fact_id));
diesel::joinable!(credit_transaction -> credit_account (credit_account_id));
diesel::joinable!(fx_rate_fact -> fx_rate_observation (observation_id));
diesel::joinable!(logical_model_version -> model (target_model_id));
diesel::joinable!(metric_ingested_request_record -> request_record (request_record_id));
diesel::joinable!(model -> provider (provider_id));
diesel::joinable!(pricing_adjustment -> model (model_id));
diesel::joinable!(provider_credential -> provider (provider_id));
diesel::joinable!(rate_card_version -> rate_card (rate_card_id));
diesel::joinable!(reported_cost_evidence -> request_record (request_record_id));
diesel::joinable!(request_artifact -> request_record (request_record_id));
diesel::joinable!(request_diagnostic -> request_record (request_record_id));
diesel::joinable!(request_patch_variant -> model (model_id));
diesel::joinable!(request_patch_variant -> upstream_source (source_id));
diesel::joinable!(request_record_detail -> request_record (request_record_id));
diesel::joinable!(request_transform_segment_projection -> request_diagnostic (request_record_id));
diesel::joinable!(upstream_source -> provider (provider_id));
diesel::joinable!(usage_fact -> request_record (request_record_id));

diesel::allow_tables_to_appear_in_same_query!(
    api_key,
    api_key_credential,
    api_key_quota_rollup,
    api_key_version,
    api_key_version_acl_rule,
    cost_analysis_measure_projection,
    cost_analysis_projection_state,
    cost_analysis_request_projection,
    cost_fact,
    cost_usd_backfill_run,
    cost_usd_fact,
    credit_account,
    credit_adjustment_receipt,
    credit_balance_projection,
    credit_replenishment_cycle,
    credit_replenishment_plan,
    credit_replenishment_plan_version,
    credit_settlement,
    credit_transaction,
    fx_rate_fact,
    fx_rate_observation,
    fx_rate_source_state,
    logical_model,
    logical_model_version,
    manager_auth_instance,
    manager_credential,
    manager_totp_recovery_code,
    metric_http_status_rollup_minute,
    metric_ingested_request_record,
    metric_request_rollup_minute,
    metric_usage_rollup_minute,
    model,
    model_version,
    model_version_source_binding,
    portable_config_import_receipt,
    pricing_adjustment,
    provider,
    provider_credential,
    provider_version,
    rate_card,
    rate_card_version,
    reported_cost_evidence,
    request_artifact,
    request_diagnostic,
    request_patch_variant,
    request_patch_variant_version,
    request_record,
    request_record_detail,
    request_record_usd_initial,
    request_transform_issue_projection,
    request_transform_segment_projection,
    upstream_source,
    upstream_source_version,
    usage_fact,
);
