-- R10.5/R10.9 retained-data increment. PostgreSQL keeps all business tables
-- and immutable rows in place; only the named constraints change.
ALTER TABLE provider_version
    DROP CONSTRAINT provider_version_channel_type_check,
    ADD CONSTRAINT provider_version_channel_type_check CHECK (
        channel_type IN (
            'OPENAI','ANTHROPIC','GEMINI','VERTEX_AI',
            'OPENAI_COMPATIBLE','RESPONSES_COMPATIBLE',
            'ANTHROPIC_COMPATIBLE','GEMINI_COMPATIBLE',
            'DEEPSEEK','CLINEPASS','CLIPROXYAPI','SILICONFLOW',
            'OPENROUTER','OPENCODE_ZEN','XAI','NEW_API'
        )
    ),
    ADD CONSTRAINT provider_version_new_channels_config_v2_check
        CHECK (channel_type NOT IN ('XAI','NEW_API') OR config_structure_version = 2);

ALTER TABLE request_channel_api_snapshot
    DROP CONSTRAINT request_channel_api_snapshot_rules_version_check,
    ADD CONSTRAINT request_channel_api_snapshot_rules_version_check
        CHECK (rules_version IN (3,4,5,6)),
    ADD CONSTRAINT request_channel_api_snapshot_request_contract_check
        CHECK (rules_version <> 6 OR request_contract IN (
            'CHAT_COMPLETIONS','RESPONSES','IMAGES_GENERATIONS','IMAGES_EDITS',
            'ANTHROPIC_MESSAGES','GEMINI_GENERATE_CONTENT','GEMINI_COUNT_TOKENS',
            'OPENAI_EMBEDDINGS','COMPATIBLE_RERANK','SILICONFLOW_IMAGES',
            'OPENROUTER_IMAGES','XAI_IMAGES_GENERATIONS','XAI_IMAGES_EDITS'
        ));

ALTER TABLE request_diagnostic_context
    DROP CONSTRAINT request_diagnostic_context_template_version_check,
    ADD CONSTRAINT request_diagnostic_context_template_version_check
        CHECK (template_version IN (1,2,3)),
    ADD CONSTRAINT request_diagnostic_context_request_contract_check
        CHECK (template_version <> 3 OR request_contract IN (
            'CHAT_COMPLETIONS','RESPONSES','IMAGES_GENERATIONS','IMAGES_EDITS',
            'ANTHROPIC_MESSAGES','GEMINI_GENERATE_CONTENT','GEMINI_COUNT_TOKENS',
            'OPENAI_EMBEDDINGS','COMPATIBLE_RERANK','SILICONFLOW_IMAGES',
            'OPENROUTER_IMAGES','XAI_IMAGES_GENERATIONS','XAI_IMAGES_EDITS'
        ));
