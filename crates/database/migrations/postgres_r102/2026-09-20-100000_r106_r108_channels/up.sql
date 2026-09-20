-- R10.6/R10.8 retained-data increment: twelve channel identities and Rules V4.
ALTER TABLE provider_version
    DROP CONSTRAINT provider_version_channel_type_check,
    ADD CONSTRAINT provider_version_channel_type_check CHECK (
        channel_type IN (
            'OPENAI','ANTHROPIC','GEMINI','VERTEX_AI',
            'OPENAI_COMPATIBLE','RESPONSES_COMPATIBLE',
            'ANTHROPIC_COMPATIBLE','GEMINI_COMPATIBLE',
            'DEEPSEEK','CLINEPASS','CLIPROXYAPI','SILICONFLOW'
        )
    );

ALTER TABLE request_channel_api_snapshot
    DROP CONSTRAINT request_channel_api_snapshot_rules_version_check,
    ADD CONSTRAINT request_channel_api_snapshot_rules_version_check
        CHECK (rules_version IN (3,4));
