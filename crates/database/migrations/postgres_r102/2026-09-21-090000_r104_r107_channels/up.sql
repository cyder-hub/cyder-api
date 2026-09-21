-- R10.4/R10.7 retained-data increment: fourteen channel identities and Rules V5.
--
-- PostgreSQL keeps the tables in place and replaces only the two named
-- constraints, so every retained row, stable ID, Secret association, Provider
-- version JSON and historical Rules V3/V4 snapshot keeps its original bytes.
ALTER TABLE provider_version
    DROP CONSTRAINT provider_version_channel_type_check,
    ADD CONSTRAINT provider_version_channel_type_check CHECK (
        channel_type IN (
            'OPENAI','ANTHROPIC','GEMINI','VERTEX_AI',
            'OPENAI_COMPATIBLE','RESPONSES_COMPATIBLE',
            'ANTHROPIC_COMPATIBLE','GEMINI_COMPATIBLE',
            'DEEPSEEK','CLINEPASS','CLIPROXYAPI','SILICONFLOW',
            'OPENROUTER','OPENCODE_ZEN'
        )
    );

ALTER TABLE request_channel_api_snapshot
    DROP CONSTRAINT request_channel_api_snapshot_rules_version_check,
    ADD CONSTRAINT request_channel_api_snapshot_rules_version_check
        CHECK (rules_version IN (3,4,5));
