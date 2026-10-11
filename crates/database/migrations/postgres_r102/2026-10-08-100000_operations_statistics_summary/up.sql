-- Candidate summary storage; existing source and projection rows are retained.
CREATE TABLE statistics_projection_summary_control (
 id BIGINT PRIMARY KEY CHECK(id=1),
 schema_epoch BIGINT NOT NULL CHECK(schema_epoch=3),
 initialized BOOLEAN NOT NULL,
 generation BIGINT NOT NULL CHECK(generation>=0),
 rebuild_revision BIGINT NOT NULL CHECK(rebuild_revision>=0)
);
INSERT INTO statistics_projection_summary_control SELECT 1,schema_epoch,FALSE,1,0 FROM statistics_rebuild_state WHERE id=1;
CREATE TABLE statistics_projection_summary_shard (
 shard_id BIGINT PRIMARY KEY CHECK(shard_id BETWEEN 0 AND 15),
 pending_count BIGINT NOT NULL CHECK(pending_count>=0),
 awaiting_usd_count BIGINT NOT NULL CHECK(awaiting_usd_count>=0),
 ingested_count BIGINT NOT NULL CHECK(ingested_count>=0),
 usd_mask_sum BIGINT NOT NULL CHECK(usd_mask_sum>=0),
 mutation_revision BIGINT NOT NULL CHECK(mutation_revision>=0)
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
CREATE FUNCTION trg_statistics_summary_marker_insert_fn() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
 summary_initialized BOOLEAN;
 summary_epoch BIGINT;
BEGIN
 SELECT initialized,schema_epoch INTO summary_initialized,summary_epoch
 FROM statistics_projection_summary_control WHERE id=1;
 IF summary_initialized AND NEW.schema_epoch=summary_epoch THEN
  UPDATE statistics_projection_summary_shard SET
 pending_count=pending_count + CASE WHEN NEW.status='PENDING' THEN 1 ELSE 0 END,
 awaiting_usd_count=awaiting_usd_count + CASE WHEN NEW.status='AWAITING_USD' THEN 1 ELSE 0 END,
 ingested_count=ingested_count + CASE WHEN NEW.status IN ('INGESTED','AWAITING_USD') THEN 1 ELSE 0 END,
 mutation_revision=mutation_revision+1 WHERE shard_id=NEW.request_record_id%16;
 END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER trg_statistics_summary_marker_insert AFTER INSERT ON statistics_ingest_state FOR EACH ROW EXECUTE FUNCTION trg_statistics_summary_marker_insert_fn();
CREATE FUNCTION trg_statistics_summary_marker_update_fn() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF (SELECT initialized FROM statistics_projection_summary_control WHERE id=1)=TRUE AND (OLD.request_record_id IS DISTINCT FROM NEW.request_record_id OR OLD.family IS DISTINCT FROM NEW.family OR OLD.amount_kind IS DISTINCT FROM NEW.amount_kind OR OLD.schema_epoch IS DISTINCT FROM NEW.schema_epoch OR OLD.source_fingerprint IS DISTINCT FROM NEW.source_fingerprint OR OLD.status IS DISTINCT FROM NEW.status OR OLD.ingested_at IS DISTINCT FROM NEW.ingested_at) AND (OLD.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1) OR NEW.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1)) THEN
  UPDATE statistics_projection_summary_shard SET pending_count=pending_count - CASE WHEN (shard_id=OLD.request_record_id%16 AND OLD.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1)) AND OLD.status='PENDING' THEN 1 ELSE 0 END + CASE WHEN (shard_id=NEW.request_record_id%16 AND NEW.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1)) AND NEW.status='PENDING' THEN 1 ELSE 0 END,
 awaiting_usd_count=awaiting_usd_count - CASE WHEN (shard_id=OLD.request_record_id%16 AND OLD.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1)) AND OLD.status='AWAITING_USD' THEN 1 ELSE 0 END + CASE WHEN (shard_id=NEW.request_record_id%16 AND NEW.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1)) AND NEW.status='AWAITING_USD' THEN 1 ELSE 0 END,
 ingested_count=ingested_count - CASE WHEN (shard_id=OLD.request_record_id%16 AND OLD.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1)) AND OLD.status IN ('INGESTED','AWAITING_USD') THEN 1 ELSE 0 END + CASE WHEN (shard_id=NEW.request_record_id%16 AND NEW.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1)) AND NEW.status IN ('INGESTED','AWAITING_USD') THEN 1 ELSE 0 END,
 mutation_revision=mutation_revision+1 WHERE (shard_id=OLD.request_record_id%16 AND OLD.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1)) OR (shard_id=NEW.request_record_id%16 AND NEW.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1));
 END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER trg_statistics_summary_marker_update AFTER UPDATE ON statistics_ingest_state FOR EACH ROW EXECUTE FUNCTION trg_statistics_summary_marker_update_fn();
CREATE FUNCTION trg_statistics_summary_marker_delete_fn() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF (SELECT initialized FROM statistics_projection_summary_control WHERE id=1)=TRUE AND (OLD.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1)) THEN
  UPDATE statistics_projection_summary_shard SET pending_count=pending_count - CASE WHEN (shard_id=OLD.request_record_id%16 AND OLD.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1)) AND OLD.status='PENDING' THEN 1 ELSE 0 END,
 awaiting_usd_count=awaiting_usd_count - CASE WHEN (shard_id=OLD.request_record_id%16 AND OLD.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1)) AND OLD.status='AWAITING_USD' THEN 1 ELSE 0 END,
 ingested_count=ingested_count - CASE WHEN (shard_id=OLD.request_record_id%16 AND OLD.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1)) AND OLD.status IN ('INGESTED','AWAITING_USD') THEN 1 ELSE 0 END,
 mutation_revision=mutation_revision+1 WHERE (shard_id=OLD.request_record_id%16 AND OLD.schema_epoch=(SELECT schema_epoch FROM statistics_projection_summary_control WHERE id=1));
 END IF;
 RETURN OLD;
END; $$;
CREATE TRIGGER trg_statistics_summary_marker_delete AFTER DELETE ON statistics_ingest_state FOR EACH ROW EXECUTE FUNCTION trg_statistics_summary_marker_delete_fn();
CREATE FUNCTION trg_statistics_summary_money_insert_fn() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF (SELECT initialized FROM statistics_projection_summary_control WHERE id=1)=TRUE THEN
  UPDATE statistics_projection_summary_shard SET usd_mask_sum=usd_mask_sum + CASE WHEN (shard_id=NEW.request_record_id%16) THEN NEW.usd_mask ELSE 0 END,
 mutation_revision=mutation_revision+1 WHERE (shard_id=NEW.request_record_id%16);
 END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER trg_statistics_summary_money_insert AFTER INSERT ON statistics_operations_money_state FOR EACH ROW EXECUTE FUNCTION trg_statistics_summary_money_insert_fn();
CREATE FUNCTION trg_statistics_summary_money_update_fn() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF (SELECT initialized FROM statistics_projection_summary_control WHERE id=1)=TRUE AND (OLD.request_record_id IS DISTINCT FROM NEW.request_record_id OR OLD.source_fingerprint IS DISTINCT FROM NEW.source_fingerprint OR OLD.projection_fingerprint IS DISTINCT FROM NEW.projection_fingerprint OR OLD.usd_mask IS DISTINCT FROM NEW.usd_mask OR OLD.updated_at IS DISTINCT FROM NEW.updated_at) THEN
  UPDATE statistics_projection_summary_shard SET usd_mask_sum=usd_mask_sum - CASE WHEN (shard_id=OLD.request_record_id%16) THEN OLD.usd_mask ELSE 0 END + CASE WHEN (shard_id=NEW.request_record_id%16) THEN NEW.usd_mask ELSE 0 END,
 mutation_revision=mutation_revision+1 WHERE (shard_id=OLD.request_record_id%16) OR (shard_id=NEW.request_record_id%16);
 END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER trg_statistics_summary_money_update AFTER UPDATE ON statistics_operations_money_state FOR EACH ROW EXECUTE FUNCTION trg_statistics_summary_money_update_fn();
CREATE FUNCTION trg_statistics_summary_money_delete_fn() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF (SELECT initialized FROM statistics_projection_summary_control WHERE id=1)=TRUE THEN
  UPDATE statistics_projection_summary_shard SET usd_mask_sum=usd_mask_sum - CASE WHEN (shard_id=OLD.request_record_id%16) THEN OLD.usd_mask ELSE 0 END,
 mutation_revision=mutation_revision+1 WHERE (shard_id=OLD.request_record_id%16);
 END IF;
 RETURN OLD;
END; $$;
CREATE TRIGGER trg_statistics_summary_money_delete AFTER DELETE ON statistics_operations_money_state FOR EACH ROW EXECUTE FUNCTION trg_statistics_summary_money_delete_fn();
CREATE FUNCTION trg_statistics_summary_rebuild_insert_fn() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF (SELECT initialized FROM statistics_projection_summary_control WHERE id=1)=TRUE THEN
  UPDATE statistics_projection_summary_control SET rebuild_revision=rebuild_revision+1 WHERE id=1;
 END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER trg_statistics_summary_rebuild_insert AFTER INSERT ON statistics_rebuild_state FOR EACH ROW EXECUTE FUNCTION trg_statistics_summary_rebuild_insert_fn();
CREATE FUNCTION trg_statistics_summary_rebuild_update_fn() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF (SELECT initialized FROM statistics_projection_summary_control WHERE id=1)=TRUE AND (OLD.id IS DISTINCT FROM NEW.id OR OLD.schema_epoch IS DISTINCT FROM NEW.schema_epoch OR OLD.status IS DISTINCT FROM NEW.status OR OLD.upper_received_at IS DISTINCT FROM NEW.upper_received_at OR OLD.upper_request_record_id IS DISTINCT FROM NEW.upper_request_record_id OR OLD.cursor_received_at IS DISTINCT FROM NEW.cursor_received_at OR OLD.cursor_request_record_id IS DISTINCT FROM NEW.cursor_request_record_id OR OLD.last_success_at IS DISTINCT FROM NEW.last_success_at OR OLD.updated_at IS DISTINCT FROM NEW.updated_at) THEN
  UPDATE statistics_projection_summary_control SET rebuild_revision=rebuild_revision+1 WHERE id=1;
 END IF;
 RETURN NEW;
END; $$;
CREATE TRIGGER trg_statistics_summary_rebuild_update AFTER UPDATE ON statistics_rebuild_state FOR EACH ROW EXECUTE FUNCTION trg_statistics_summary_rebuild_update_fn();
CREATE FUNCTION trg_statistics_summary_rebuild_delete_fn() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF (SELECT initialized FROM statistics_projection_summary_control WHERE id=1)=TRUE THEN
  UPDATE statistics_projection_summary_control SET rebuild_revision=rebuild_revision+1 WHERE id=1;
 END IF;
 RETURN OLD;
END; $$;
CREATE TRIGGER trg_statistics_summary_rebuild_delete AFTER DELETE ON statistics_rebuild_state FOR EACH ROW EXECUTE FUNCTION trg_statistics_summary_rebuild_delete_fn();
