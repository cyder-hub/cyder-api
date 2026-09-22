ALTER TABLE request_diagnostic_context
    DROP CONSTRAINT request_diagnostic_context_template_version_check,
    ADD CONSTRAINT request_diagnostic_context_template_version_check CHECK (template_version IN (1, 2));
