// Registered migration30 schema: 43 business tables, 389 columns.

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
        occurred_at -> BigInt,
        actor_user_id -> BigInt,
        operation_kind -> Text,
        result -> Text,
        target_kind -> Text,
        target_id -> Nullable<BigInt>,
        detail_json -> Text,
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
        request_source -> Text,
        upstream_request_sent_after_ms -> Nullable<BigInt>,
    }
}

diesel::table! {
    request_record_data (request_record_id) {
        request_record_id -> BigInt,
        record_format_version -> BigInt,
        first_response_body_after_ms -> Nullable<BigInt>,
        first_token_after_ms -> Nullable<BigInt>,
        primary_usage_flags -> Integer,
        primary_token_lower_bound -> BigInt,
        primary_input_tokens -> BigInt,
        primary_output_tokens -> BigInt,
        primary_uncached_input_tokens -> BigInt,
        primary_cache_read_input_tokens -> BigInt,
        primary_cache_write_input_tokens -> BigInt,
        primary_input_images -> BigInt,
        primary_output_images -> BigInt,
        primary_pricing_currency_code -> Nullable<Text>,
        wallet_currency_code -> Nullable<Text>,
        primary_amount_picos -> BigInt,
        primary_wallet_amount_picos -> BigInt,
        primary_usd_amount_picos -> BigInt,
        primary_pricing_status -> Text,
        primary_cost_status -> Text,
        primary_wallet_settlement_status -> Text,
        accounting_flags -> Integer,
        pricing_flags -> Integer,
        request_transform_status -> Text,
        response_transform_status -> Text,
        detail_json -> Text,
        billing_json -> Text,
        diagnostic_json -> Nullable<Text>,
    }
}

diesel::table! {
    request_record_tool (request_record_id, tool_ordinal) {
        request_record_id -> BigInt,
        tool_ordinal -> Integer,
        tool_kind -> Text,
        model_version_id -> Nullable<BigInt>,
        upstream_reported_model -> Nullable<Text>,
        call_count -> BigInt,
        usage_flags -> Integer,
        token_lower_bound -> BigInt,
        input_tokens -> BigInt,
        output_tokens -> BigInt,
        uncached_input_tokens -> BigInt,
        cache_read_input_tokens -> BigInt,
        cache_write_input_tokens -> BigInt,
        input_images -> BigInt,
        output_images -> BigInt,
        pricing_currency_code -> Nullable<Text>,
        amount_picos -> BigInt,
        wallet_amount_picos -> BigInt,
        usd_amount_picos -> BigInt,
        pricing_status -> Text,
        cost_status -> Text,
        wallet_settlement_status -> Text,
        accounting_flags -> Integer,
        pricing_flags -> Integer,
        detail_json -> Text,
        billing_json -> Text,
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

diesel::allow_tables_to_appear_in_same_query!(
    api_key,
    api_key_credential,
    credit_account,
    credit_adjustment_receipt,
    credit_replenishment_cycle,
    credit_replenishment_plan,
    credit_replenishment_plan_version,
    credit_transaction,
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
    pricing_adjustment,
    pricing_schedule,
    pricing_schedule_version,
    provider,
    provider_credential,
    provider_version,
    rate_card,
    rate_card_version,
    request_artifact,
    request_patch_variant,
    request_patch_variant_version,
    request_record,
    request_record_data,
    request_record_tool,
    request_sensitive_content_summary,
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
