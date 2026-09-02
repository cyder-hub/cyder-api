CREATE INDEX idx_req_record_protocol_pair_time
    ON request_record (
        downstream_protocol,
        upstream_protocol,
        received_at DESC,
        record_id DESC
    );

CREATE INDEX idx_req_diag_event_record_kind
    ON request_diagnostic_event (request_record_id, kind, event_id);

CREATE INDEX idx_req_diag_segment_outcome_segment
    ON request_diagnostic_transform_segment (highest_outcome, segment, event_id);

CREATE INDEX idx_req_diag_issue_outcome_action_reason
    ON request_diagnostic_transform_issue (
        outcome,
        action,
        reason_code,
        failure_origin,
        segment,
        event_id
    );

CREATE INDEX idx_req_diag_issue_reason_segment
    ON request_diagnostic_transform_issue (reason_code, segment, event_id);
