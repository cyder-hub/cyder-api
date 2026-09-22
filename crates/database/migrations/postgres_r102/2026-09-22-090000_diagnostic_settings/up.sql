CREATE TABLE diagnostic_settings (
    id SMALLINT PRIMARY KEY NOT NULL CHECK (id = 1),
    default_api_key_id BIGINT NULL REFERENCES api_key(id) ON DELETE SET NULL,
    revision BIGINT NOT NULL CHECK (revision >= 0),
    updated_at BIGINT NOT NULL CHECK (updated_at >= 0)
);

INSERT INTO diagnostic_settings(id, default_api_key_id, revision, updated_at)
VALUES(1, NULL, 0, 0);
