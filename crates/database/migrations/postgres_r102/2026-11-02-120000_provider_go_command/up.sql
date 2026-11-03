-- Bootstrap owns the outer transaction and registration.
SELECT 1;
-- PROVIDER32_AFTER_COPY
ALTER TABLE provider_version DROP CONSTRAINT provider_version_channel_type_check;
ALTER TABLE provider_version ADD CONSTRAINT provider_version_channel_type_check CHECK ((channel_type = ANY (ARRAY['OPENAI'::text, 'ANTHROPIC'::text, 'GEMINI'::text, 'VERTEX_AI'::text, 'OPENAI_COMPATIBLE'::text, 'RESPONSES_COMPATIBLE'::text, 'ANTHROPIC_COMPATIBLE'::text, 'GEMINI_COMPATIBLE'::text, 'DEEPSEEK'::text, 'CLINEPASS'::text, 'CLIPROXYAPI'::text, 'SILICONFLOW'::text, 'OPENROUTER'::text, 'OPENCODE_ZEN'::text, 'XAI'::text, 'NEW_API'::text, 'OPENCODE_GO'::text, 'COMMAND_CODE'::text])));
ALTER TABLE provider_version DROP CONSTRAINT provider_version_check;
ALTER TABLE provider_version ADD CONSTRAINT provider_version_check CHECK (((channel_type <> ALL (ARRAY['XAI'::text, 'NEW_API'::text, 'OPENCODE_GO'::text, 'COMMAND_CODE'::text])) OR (config_structure_version = 2)));
