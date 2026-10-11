-- Candidate summary storage; existing source and projection rows are retained.
CREATE TABLE statistics_projection_summary_control (
 id BIGINT PRIMARY KEY CHECK(id=1),
 schema_epoch BIGINT NOT NULL CHECK(schema_epoch=3),
 initialized BOOLEAN NOT NULL CHECK(initialized IN (0,1) AND typeof(initialized)='integer'),
 generation BIGINT NOT NULL CHECK(generation>=0 AND typeof(generation)='integer'),
 rebuild_revision BIGINT NOT NULL CHECK(rebuild_revision>=0 AND typeof(rebuild_revision)='integer')
);
INSERT INTO statistics_projection_summary_control SELECT 1,schema_epoch,0,1,0 FROM statistics_rebuild_state WHERE id=1;
CREATE TABLE statistics_projection_summary_shard (
 shard_id BIGINT PRIMARY KEY CHECK(shard_id BETWEEN 0 AND 15 AND typeof(shard_id)='integer'),
 pending_count BIGINT NOT NULL CHECK(pending_count>=0 AND typeof(pending_count)='integer'),
 awaiting_usd_count BIGINT NOT NULL CHECK(awaiting_usd_count>=0 AND typeof(awaiting_usd_count)='integer'),
 ingested_count BIGINT NOT NULL CHECK(ingested_count>=0 AND typeof(ingested_count)='integer'),
 usd_mask_sum BIGINT NOT NULL CHECK(usd_mask_sum>=0 AND typeof(usd_mask_sum)='integer'),
 mutation_revision BIGINT NOT NULL CHECK(mutation_revision>=0 AND typeof(mutation_revision)='integer')
);
INSERT INTO statistics_projection_summary_shard VALUES
 (0,0,0,0,0,0),
 (1,0,0,0,0,0),
 (2,0,0,0,0,0),
 (3,0,0,0,0,0),
 (4,0,0,0,0,0),
 (5,0,0,0,0,0),
 (6,0,0,0,0,0),
 (7,0,0,0,0,0),
 (8,0,0,0,0,0),
 (9,0,0,0,0,0),
 (10,0,0,0,0,0),
 (11,0,0,0,0,0),
 (12,0,0,0,0,0),
 (13,0,0,0,0,0),
 (14,0,0,0,0,0),
 (15,0,0,0,0,0);
CREATE INDEX idx_statistics_ingest_state_epoch_time ON statistics_ingest_state(schema_epoch,ingested_at);
CREATE INDEX idx_statistics_ingest_state_epoch_cursor ON statistics_ingest_state(schema_epoch,request_record_id,family,amount_kind);
CREATE INDEX idx_statistics_ingest_state_epoch_status_time ON statistics_ingest_state(schema_epoch,status,ingested_at);
CREATE INDEX idx_statistics_operations_money_state_updated ON statistics_operations_money_state(updated_at);
CREATE TRIGGER trg_statistics_summary_marker_insert AFTER INSERT ON statistics_ingest_state WHEN (SELECT initialized FROM statistics_projection_summary_control WHERE id=1)=1 AND (NEW.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1)) BEGIN
UPDATE statistics_projection_summary_shard SET
 pending_count=pending_count + CASE WHEN NEW.status='PENDING' THEN 1 ELSE 0 END,
 awaiting_usd_count=awaiting_usd_count + CASE WHEN NEW.status='AWAITING_USD' THEN 1 ELSE 0 END,
 ingested_count=ingested_count + CASE WHEN NEW.status IN ('INGESTED','AWAITING_USD') THEN 1 ELSE 0 END,
 mutation_revision=mutation_revision+1 WHERE shard_id=NEW.request_record_id%16;
END;
CREATE TRIGGER trg_statistics_summary_marker_update AFTER UPDATE ON statistics_ingest_state WHEN (SELECT initialized FROM statistics_projection_summary_control WHERE id=1)=1 AND (OLD.request_record_id IS NOT NEW.request_record_id OR OLD.family IS NOT NEW.family OR OLD.amount_kind IS NOT NEW.amount_kind OR OLD.schema_epoch IS NOT NEW.schema_epoch OR OLD.source_fingerprint IS NOT NEW.source_fingerprint OR OLD.status IS NOT NEW.status OR OLD.ingested_at IS NOT NEW.ingested_at) AND (OLD.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1) OR NEW.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1)) BEGIN
UPDATE statistics_projection_summary_shard SET pending_count=pending_count - CASE WHEN (shard_id=OLD.request_record_id%16 AND OLD.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1)) AND OLD.status='PENDING' THEN 1 ELSE 0 END + CASE WHEN (shard_id=NEW.request_record_id%16 AND NEW.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1)) AND NEW.status='PENDING' THEN 1 ELSE 0 END,
 awaiting_usd_count=awaiting_usd_count - CASE WHEN (shard_id=OLD.request_record_id%16 AND OLD.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1)) AND OLD.status='AWAITING_USD' THEN 1 ELSE 0 END + CASE WHEN (shard_id=NEW.request_record_id%16 AND NEW.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1)) AND NEW.status='AWAITING_USD' THEN 1 ELSE 0 END,
 ingested_count=ingested_count - CASE WHEN (shard_id=OLD.request_record_id%16 AND OLD.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1)) AND OLD.status IN ('INGESTED','AWAITING_USD') THEN 1 ELSE 0 END + CASE WHEN (shard_id=NEW.request_record_id%16 AND NEW.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1)) AND NEW.status IN ('INGESTED','AWAITING_USD') THEN 1 ELSE 0 END,
 mutation_revision=mutation_revision+1 WHERE (shard_id=OLD.request_record_id%16 AND OLD.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1)) OR (shard_id=NEW.request_record_id%16 AND NEW.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1));
END;
CREATE TRIGGER trg_statistics_summary_marker_delete AFTER DELETE ON statistics_ingest_state WHEN (SELECT initialized FROM statistics_projection_summary_control WHERE id=1)=1 AND (OLD.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1)) BEGIN
UPDATE statistics_projection_summary_shard SET pending_count=pending_count - CASE WHEN (shard_id=OLD.request_record_id%16 AND OLD.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1)) AND OLD.status='PENDING' THEN 1 ELSE 0 END,
 awaiting_usd_count=awaiting_usd_count - CASE WHEN (shard_id=OLD.request_record_id%16 AND OLD.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1)) AND OLD.status='AWAITING_USD' THEN 1 ELSE 0 END,
 ingested_count=ingested_count - CASE WHEN (shard_id=OLD.request_record_id%16 AND OLD.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1)) AND OLD.status IN ('INGESTED','AWAITING_USD') THEN 1 ELSE 0 END,
 mutation_revision=mutation_revision+1 WHERE (shard_id=OLD.request_record_id%16 AND OLD.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1));
END;
CREATE TRIGGER trg_statistics_summary_money_insert AFTER INSERT ON statistics_operations_money_state WHEN (SELECT initialized FROM statistics_projection_summary_control WHERE id=1)=1 BEGIN
UPDATE statistics_projection_summary_shard SET usd_mask_sum=usd_mask_sum + CASE WHEN (shard_id=NEW.request_record_id%16) THEN NEW.usd_mask ELSE 0 END,
 mutation_revision=mutation_revision+1 WHERE (shard_id=NEW.request_record_id%16);
END;
CREATE TRIGGER trg_statistics_summary_money_update AFTER UPDATE ON statistics_operations_money_state WHEN (SELECT initialized FROM statistics_projection_summary_control WHERE id=1)=1 AND (OLD.request_record_id IS NOT NEW.request_record_id OR OLD.source_fingerprint IS NOT NEW.source_fingerprint OR OLD.projection_fingerprint IS NOT NEW.projection_fingerprint OR OLD.usd_mask IS NOT NEW.usd_mask OR OLD.updated_at IS NOT NEW.updated_at) BEGIN
UPDATE statistics_projection_summary_shard SET usd_mask_sum=usd_mask_sum - CASE WHEN (shard_id=OLD.request_record_id%16) THEN OLD.usd_mask ELSE 0 END + CASE WHEN (shard_id=NEW.request_record_id%16) THEN NEW.usd_mask ELSE 0 END,
 mutation_revision=mutation_revision+1 WHERE (shard_id=OLD.request_record_id%16) OR (shard_id=NEW.request_record_id%16);
END;
CREATE TRIGGER trg_statistics_summary_money_delete AFTER DELETE ON statistics_operations_money_state WHEN (SELECT initialized FROM statistics_projection_summary_control WHERE id=1)=1 BEGIN
UPDATE statistics_projection_summary_shard SET usd_mask_sum=usd_mask_sum - CASE WHEN (shard_id=OLD.request_record_id%16) THEN OLD.usd_mask ELSE 0 END,
 mutation_revision=mutation_revision+1 WHERE (shard_id=OLD.request_record_id%16);
END;
CREATE TRIGGER trg_statistics_summary_rebuild_insert AFTER INSERT ON statistics_rebuild_state WHEN (SELECT initialized FROM statistics_projection_summary_control WHERE id=1)=1 BEGIN
UPDATE statistics_projection_summary_control SET rebuild_revision=rebuild_revision+1 WHERE id=1;
END;
CREATE TRIGGER trg_statistics_summary_rebuild_update AFTER UPDATE ON statistics_rebuild_state WHEN (SELECT initialized FROM statistics_projection_summary_control WHERE id=1)=1 AND (OLD.id IS NOT NEW.id OR OLD.schema_epoch IS NOT NEW.schema_epoch OR OLD.status IS NOT NEW.status OR OLD.upper_received_at IS NOT NEW.upper_received_at OR OLD.upper_request_record_id IS NOT NEW.upper_request_record_id OR OLD.cursor_received_at IS NOT NEW.cursor_received_at OR OLD.cursor_request_record_id IS NOT NEW.cursor_request_record_id OR OLD.last_success_at IS NOT NEW.last_success_at OR OLD.updated_at IS NOT NEW.updated_at) BEGIN
UPDATE statistics_projection_summary_control SET rebuild_revision=rebuild_revision+1 WHERE id=1;
END;
CREATE TRIGGER trg_statistics_summary_rebuild_delete AFTER DELETE ON statistics_rebuild_state WHEN (SELECT initialized FROM statistics_projection_summary_control WHERE id=1)=1 BEGIN
UPDATE statistics_projection_summary_control SET rebuild_revision=rebuild_revision+1 WHERE id=1;
END;
