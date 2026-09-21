-- Repair active models created without billing profiles. Every executable
-- capability owns one scene, and a missing scene starts as explicitly FREE.
CREATE TEMP TABLE r10407_missing_billing_profile AS
WITH required_scene AS (
    SELECT DISTINCT
        m.id AS model_id,
        m.created_at,
        CASE c.capability
            WHEN 'CONVERSATION' THEN 'CONVERSATION'
            WHEN 'IMAGE_GENERATION' THEN 'IMAGE_GENERATION'
            WHEN 'IMAGE_EDIT' THEN 'IMAGE_EDIT'
            WHEN 'EMBEDDING' THEN 'EMBEDDING'
            WHEN 'RERANK' THEN 'RERANK'
            WHEN 'COUNT_TOKENS' THEN 'COUNT_TOKENS'
            WHEN 'HOSTED_IMAGE_TOOL' THEN 'HOSTED_IMAGE_TOOL'
        END AS billing_scene
    FROM model m
    JOIN model_version_capability c ON c.model_version_id=m.current_version_id
    WHERE m.deleted_at IS NULL
      AND c.capability IN (
          'CONVERSATION','IMAGE_GENERATION','IMAGE_EDIT','EMBEDDING',
          'RERANK','COUNT_TOKENS','HOSTED_IMAGE_TOOL'
      )
), missing AS (
    SELECT required_scene.*
    FROM required_scene
    WHERE NOT EXISTS (
        SELECT 1
        FROM model_billing_profile profile
        WHERE profile.model_id=required_scene.model_id
          AND profile.billing_scene=required_scene.billing_scene
    )
), numbered AS (
    SELECT *, ROW_NUMBER() OVER (ORDER BY model_id,billing_scene) AS ordinal
    FROM missing
)
SELECT
    model_id,
    billing_scene,
    created_at,
    (SELECT COALESCE(MAX(id),0) FROM model_billing_profile)+ordinal AS profile_id,
    (SELECT COALESCE(MAX(id),0) FROM model_billing_profile_version)+ordinal AS version_id
FROM numbered;

INSERT INTO model_billing_profile (
    id,model_id,billing_scene,current_version_id,revision,created_at,updated_at
)
SELECT profile_id,model_id,billing_scene,version_id,0,created_at,created_at
FROM r10407_missing_billing_profile
ORDER BY model_id,billing_scene;

INSERT INTO model_billing_profile_version (
    id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at
)
SELECT version_id,profile_id,model_id,1,'FREE',NULL,created_at
FROM r10407_missing_billing_profile
ORDER BY model_id,billing_scene;

DROP TABLE r10407_missing_billing_profile;
