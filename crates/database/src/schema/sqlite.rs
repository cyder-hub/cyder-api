// Registered migration29 schema: 55 business tables, 489 columns.

diesel::table! {
    api_key (id) {
        id -> BigInt,
        user_id -> BigInt,
        name -> Text,
        description -> Nullable<Text>,
        is_enabled -> Bool,
        expires_at -> Nullable<BigInt>,
        revision -> BigInt,
        revoked_at -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    api_key_credential (id) {
        id -> BigInt,
        api_key_id -> BigInt,
        api_key_hash -> Nullable<Text>,
        key_mask -> Text,
        secret_ciphertext -> Nullable<Binary>,
        secret_nonce -> Nullable<Binary>,
        secret_format_version -> Nullable<Integer>,
        secret_key_fingerprint -> Nullable<Text>,
        created_at -> BigInt,
        revoked_at -> Nullable<BigInt>,
    }
}

diesel::table! {
    credit_account (user_id) {
        user_id -> BigInt,
        currency_code -> Text,
        available_amount_picos -> BigInt,
        consumed_amount_picos -> BigInt,
        unknown_exposure_count -> BigInt,
        revision -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    credit_adjustment_receipt (operation_id) {
        operation_id -> Text,
        user_id -> BigInt,
        operation -> Text,
        requested_amount_picos -> BigInt,
        resulting_available_amount_picos -> BigInt,
        balance_revision -> BigInt,
        reason -> Text,
        created_at -> BigInt,
    }
}

diesel::table! {
    credit_replenishment_cycle (id) {
        id -> BigInt,
        user_id -> BigInt,
        plan_version_id -> BigInt,
        local_cycle_key -> Text,
        balance_before_picos -> BigInt,
        execution_reason -> Text,
        executed_at -> BigInt,
    }
}

diesel::table! {
    credit_replenishment_plan (user_id) {
        user_id -> BigInt,
        current_version_id -> BigInt,
        revision -> BigInt,
        enabled -> Bool,
        last_processed_cycle_key -> Nullable<Text>,
        next_scheduled_at -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    credit_replenishment_plan_version (id) {
        id -> BigInt,
        user_id -> BigInt,
        mode -> Text,
        amount_picos -> BigInt,
        cap_amount_picos -> Nullable<BigInt>,
        interval_kind -> Text,
        timezone -> Text,
        created_at -> BigInt,
    }
}

diesel::table! {
    credit_transaction (id) {
        id -> BigInt,
        user_id -> BigInt,
        kind -> Text,
        amount_picos -> BigInt,
        adjustment_operation_id -> Nullable<Text>,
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
        base_currency -> Text,
        quote_currency -> Text,
        rate_numerator -> BigInt,
        rate_denominator -> BigInt,
        source -> Text,
        provider_date -> Nullable<Text>,
        manual_reason -> Nullable<Text>,
        effective_at -> BigInt,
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
        accounting_mode -> Text,
        rate_card_id -> Nullable<BigInt>,
        created_at -> BigInt,
    }
}

diesel::table! {
    model_version (id) {
        id -> BigInt,
        model_id -> BigInt,
        provider_id -> BigInt,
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
    operations_notification_gate (id) {
        id -> BigInt,
        pending_count -> BigInt,
        dispatching_count -> BigInt,
        scan_due_at -> BigInt,
        scan_id -> BigInt,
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
    operations_notification_settings (id) {
        id -> BigInt,
        revision -> BigInt,
        settings_payload -> Text,
        secrets_payload -> Text,
        updated_at -> BigInt,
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
        ends_at -> BigInt,
        stopped_at -> Nullable<BigInt>,
        created_at -> BigInt,
    }
}

diesel::table! {
    pricing_schedule (id) {
        id -> BigInt,
        name -> Text,
        description -> Nullable<Text>,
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
        effective_from -> BigInt,
        schema_version -> Integer,
        schedule_payload -> Text,
        canonical_sha256 -> Binary,
        cancelled_at -> Nullable<BigInt>,
        cancellation_reason -> Nullable<Text>,
        created_at -> BigInt,
    }
}

diesel::table! {
    provider (id) {
        id -> BigInt,
        current_version_id -> BigInt,
        provider_key -> Text,
        name -> Text,
        revision -> BigInt,
        deleted_at -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    provider_credential (id) {
        id -> BigInt,
        provider_id -> BigInt,
        description -> Nullable<Text>,
        key_mask -> Text,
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
        revision -> BigInt,
    }
}

diesel::table! {
    provider_version (id) {
        id -> BigInt,
        provider_id -> BigInt,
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
        effective_from -> BigInt,
        pricing_schema_version -> BigInt,
        pricing_payload -> Text,
        schedule_id -> Nullable<BigInt>,
        canonical_sha256 -> Binary,
        cancelled_at -> Nullable<BigInt>,
        cancellation_reason -> Nullable<Text>,
        created_at -> BigInt,
    }
}

diesel::table! {
    request_artifact (request_record_id, artifact_kind) {
        request_record_id -> BigInt,
        artifact_kind -> Text,
        storage_backend -> Nullable<Text>,
        object_state -> Text,
        object_state_updated_at -> BigInt,
        captured_at -> BigInt,
        partial_reason -> Nullable<Text>,
        failure_code -> Nullable<Text>,
        content_type -> Text,
        content_encoding -> Text,
        original_size_bytes -> Nullable<BigInt>,
        stored_size_bytes -> Nullable<BigInt>,
        content_sha256 -> Nullable<Text>,
        object_sha256 -> Nullable<Text>,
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
    request_patch_variant (id) {
        id -> BigInt,
        provider_id -> BigInt,
        request_contract -> Text,
        model_id -> Nullable<BigInt>,
        current_version_id -> BigInt,
        current_suffix -> Nullable<Text>,
        revision -> BigInt,
        deleted_at -> Nullable<BigInt>,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    request_patch_variant_version (id) {
        id -> BigInt,
        variant_id -> BigInt,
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
        api_key_id -> BigInt,
        api_key_credential_id -> BigInt,
        logical_model_id -> Nullable<BigInt>,
        logical_model_version_id -> Nullable<BigInt>,
        model_id -> Nullable<BigInt>,
        model_version_id -> Nullable<BigInt>,
        provider_id -> Nullable<BigInt>,
        provider_version_id -> Nullable<BigInt>,
        provider_credential_id -> Nullable<BigInt>,
        api_id -> Nullable<Text>,
        requested_model_name -> Nullable<Text>,
        resolved_patch_suffix -> Nullable<Text>,
        upstream_reported_model -> Nullable<Text>,
        operation -> Text,
        downstream_protocol -> Text,
        status -> Text,
        visibility -> Text,
        error_code -> Nullable<Text>,
        upstream_outcome -> Text,
        actual_response_mode -> Text,
        upstream_http_status -> Nullable<BigInt>,
        received_at -> BigInt,
        persisted_at -> BigInt,
        total_duration_ms -> BigInt,
    }
}

diesel::table! {
    request_record_data (request_record_id) {
        request_record_id -> BigInt,
        record_format_version -> BigInt,
        upstream_request_sent_after_ms -> Nullable<BigInt>,
        first_response_body_after_ms -> Nullable<BigInt>,
        first_token_after_ms -> Nullable<BigInt>,
        usage_status -> Nullable<Text>,
        known_token_lower_bound -> Nullable<BigInt>,
        known_input_tokens -> Nullable<BigInt>,
        known_cache_read_input_tokens -> Nullable<BigInt>,
        known_output_tokens -> Nullable<BigInt>,
        known_input_images -> Nullable<BigInt>,
        known_output_images -> Nullable<BigInt>,
        primary_output_tokens -> Nullable<BigInt>,
        pricing_currency_code -> Nullable<Text>,
        wallet_currency_code -> Nullable<Text>,
        pricing_amount_picos -> Nullable<BigInt>,
        cost_amount_picos -> Nullable<BigInt>,
        wallet_amount_picos -> BigInt,
        pricing_usd_amount_picos -> Nullable<BigInt>,
        cost_usd_amount_picos -> Nullable<BigInt>,
        wallet_usd_amount_picos -> Nullable<BigInt>,
        pricing_status -> Text,
        cost_status -> Text,
        wallet_settlement_status -> Text,
        has_pricing_adjustment -> Bool,
        primary_pricing_issue_flags -> BigInt,
        detail_json -> Text,
        billing_json -> Text,
    }
}

diesel::table! {
    request_record_tool (request_record_id) {
        request_record_id -> BigInt,
        tool_model_version_id -> BigInt,
        tool_pricing_usd_amount_picos -> Nullable<BigInt>,
        tool_cost_usd_amount_picos -> Nullable<BigInt>,
        tool_wallet_usd_amount_picos -> Nullable<BigInt>,
        primary_pricing_status -> Text,
        tool_pricing_status -> Text,
        primary_cost_status -> Text,
        tool_cost_status -> Text,
        primary_wallet_settlement_status -> Text,
        tool_wallet_settlement_status -> Text,
        tool_pricing_issue_flags -> BigInt,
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
    system_setting (setting_key) {
        setting_key -> Text,
        value_json -> Text,
        schema_version -> Integer,
        revision -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    user_admission_policy (user_id) {
        user_id -> BigInt,
        rate_limit_rpm -> Nullable<Integer>,
        max_concurrent_requests -> Nullable<Integer>,
        revision -> BigInt,
        created_at -> BigInt,
        updated_at -> BigInt,
    }
}

diesel::table! {
    user_auth_session (id) {
        id -> BigInt,
        user_id -> BigInt,
        current_refresh_jti -> Text,
        refresh_generation -> BigInt,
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
    user_group_member (user_id, group_id) {
        user_id -> BigInt,
        group_id -> BigInt,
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
    }
}

diesel::table! {
    users (id) {
        id -> BigInt,
        username -> Text,
        nickname -> Text,
        is_enabled -> Bool,
        revision -> BigInt,
        created_at -> BigInt,
        updated_at -> BigInt,
        role -> Text,
        password_verifier -> Nullable<Text>,
        credential_epoch -> Text,
        credential_revision -> BigInt,
    }
}

diesel::joinable!(credit_account -> users (user_id));
diesel::joinable!(credit_adjustment_receipt -> credit_account (user_id));
diesel::joinable!(credit_replenishment_cycle -> credit_replenishment_plan (user_id));
diesel::joinable!(credit_replenishment_plan -> credit_account (user_id));
diesel::joinable!(credit_replenishment_plan_version -> credit_replenishment_plan (user_id));
diesel::joinable!(credit_transaction -> credit_account (user_id));
diesel::joinable!(credit_transaction -> credit_adjustment_receipt (adjustment_operation_id));
diesel::joinable!(credit_transaction -> request_record (request_record_id));
diesel::joinable!(credit_transaction -> credit_replenishment_cycle (replenishment_cycle_id));
diesel::joinable!(request_artifact -> request_record (request_record_id));
diesel::joinable!(request_record -> users (user_id));
diesel::joinable!(request_record_data -> request_record (request_record_id));
diesel::joinable!(request_record_tool -> request_record (request_record_id));
diesel::joinable!(request_record_tool -> model_version (tool_model_version_id));

diesel::allow_tables_to_appear_in_same_query!(
    api_key,
    api_key_credential,
    credit_account,
    credit_adjustment_receipt,
    credit_replenishment_cycle,
    credit_replenishment_plan,
    credit_replenishment_plan_version,
    credit_transaction,
    diagnostic_settings,
    fx_rate_fact,
    logical_model,
    logical_model_version,
    logical_model_version_capability,
    model,
    model_billing_profile,
    model_billing_profile_version,
    model_version,
    model_version_capability,
    operation_audit,
    operation_audit_stage,
    operations_event,
    operations_event_stage,
    operations_notification_admission,
    operations_notification_attempt,
    operations_notification_gate,
    operations_notification_outbox,
    operations_notification_settings,
    pricing_adjustment,
    pricing_schedule,
    pricing_schedule_version,
    provider,
    provider_credential,
    provider_version,
    rate_card,
    rate_card_version,
    request_artifact,
    request_diagnostic_context,
    request_patch_variant,
    request_patch_variant_version,
    request_record,
    request_record_data,
    request_record_tool,
    request_sensitive_content_summary,
    request_transform_issue_projection,
    request_transform_segment_projection,
    system_setting,
    user_admission_policy,
    user_auth_session,
    user_group,
    user_group_member,
    user_group_model_rule,
    user_sensitive_content_policy,
    user_totp,
    user_totp_recovery_code,
    users,
);
