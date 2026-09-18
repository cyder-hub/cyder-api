"""SQL-only R103 sentinels; guarded native runners own all resources.
These placeholders exercise storage constraints, not domain hash admission.
"""
import json

APIS = {
    "OPENAI": ["responses", "chat_completions"], "ANTHROPIC": ["messages"],
    "GEMINI": ["generate_content", "openai_chat"], "VERTEX_AI": ["generate_content"],
    "OPENAI_COMPATIBLE": ["chat_completions"], "RESPONSES_COMPATIBLE": ["responses"],
    "ANTHROPIC_COMPATIBLE": ["messages"], "GEMINI_COMPATIBLE": ["generate_content"],
    "DEEPSEEK": ["chat_completions", "responses", "messages"], "CLINEPASS": ["chat_completions"],
}


def quoted(value):
    return "'" + json.dumps(value, sort_keys=True, separators=(",", ":")).replace("'", "''") + "'"


def cases(contract):
    result = []
    for channel, apis in APIS.items():
        policies = [("valid", {"default_api": apis[0], "disabled_apis": []}, True),
                    ("unknown", {"default_api": "unknown", "disabled_apis": []}, False),
                    ("utility", {"default_api": "count_tokens", "disabled_apis": []}, False),
                    ("default_disabled", {"default_api": apis[0], "disabled_apis": [apis[0]]}, False),
                    ("missing_default", {"disabled_apis": []}, False),
                    ("invalid_disabled_shape", {"default_api": apis[0], "disabled_apis": {}}, False)]
        if len(apis) > 1:
            policies += [("valid_disabled", {"default_api": apis[0], "disabled_apis": [apis[1]]}, True),
                         ("duplicate_disabled", {"default_api": apis[0], "disabled_apis": [apis[1], apis[1]]}, False)]
        for name, policy, valid in policies:
            config = {"base_url_override": None, "use_proxy": False, "generation_api_policy": policy}
            sql = "INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) VALUES(12,1,2,'R103',{{TRUE}},'QUEUE',1,'"+channel+"',2,"+quoted(config)+");"
            result.append(("r103_policy_"+channel.lower()+"_"+name, sql, valid))
    return result + snapshot_cases(contract) + projection_cases(contract)


def snapshot_cases(contract):
    policy = {"schema_version": 1, "provider_id": 1, "provider_version_id": 11,
              "channel_type": "OPENAI", "rules_version": 2,
              "policy": {"default_api": "responses", "disabled_apis": []}}
    proof = {"policy": policy, "model_id": 2, "model_version_id": 22,
             "downstream_protocol": "OPENAI", "selected_api": "responses",
             "selection_reason": "INSTANCE_DEFAULT", "candidates": [
                {"api_id": "responses", "disposition": {"eligibility": "ELIGIBLE", "loss": "LOSSLESS"}},
                {"api_id": "chat_completions", "disposition": {"eligibility": "EXCLUDED", "reason": "SEMANTIC_REJECTED"}}]}
    record = (contract.FIXTURE / "dispatched_record.sql").read_text()
    detail = "INSERT INTO request_record_detail(request_record_id,evidence_schema_version,evidence_content_sha256,downstream_route_id,upstream_outcome,actual_response_mode,upstream_request_sent_at) VALUES(100,16,{{BLOB32}},'OPENAI_CHAT_COMPLETIONS','SUCCEEDED','NON_STREAMING',1001);"
    columns = ",generation_api_policy_schema_version,generation_api_policy_payload,generation_api_policy_sha256,generation_selection_schema_version,generation_selection_payload,generation_selection_sha256"
    record = record.replace("INSERT INTO request_channel_api_snapshot (", detail + "\nINSERT INTO request_channel_api_snapshot (")
    record = record.replace("actual_upstream_url_truncated, actual_upstream_url_original_bytes", "actual_upstream_url_truncated, actual_upstream_url_original_bytes" + columns)
    record = record.replace("'RESPONSES', 1, 'CHANNEL_DEFAULT'", "'RESPONSES', 2, 'INSTANCE_DEFAULT'")
    def sql(policy, proof):
        return record.replace("{{FALSE}}, 51", "{{FALSE}}, 51,1,"+quoted(policy)+",{{BLOB32}},1,"+quoted(proof)+",{{BLOB32}}")
    result = [("r103_current_snapshot_from_v1_config", sql(policy, proof), True)]
    import copy
    for field, value in [("provider_id", 6), ("provider_version_id", 66), ("rules_version", 1), ("schema_version", 2), ("channel_type", "GEMINI")]:
        changed = copy.deepcopy(policy); changed[field] = value
        changed_proof = copy.deepcopy(proof); changed_proof["policy"] = changed
        result.append(("r103_snapshot_foreign_policy_"+field, sql(changed, changed_proof), False))
    changed = copy.deepcopy(policy); changed["policy"]["default_api"] = "chat_completions"
    changed_proof = copy.deepcopy(proof); changed_proof["policy"] = changed
    result.append(("r103_snapshot_forged_instance_default", sql(changed, changed_proof), False))
    for field, value in [("model_id", 7), ("model_version_id", 77), ("downstream_protocol", "GEMINI"), ("selected_api", "chat_completions"), ("selection_reason", "PROTOCOL_MATCH")]:
        changed = copy.deepcopy(proof); changed[field] = value
        result.append(("r103_snapshot_foreign_proof_"+field, sql(policy, changed), False))
    changed = copy.deepcopy(proof); changed["policy"]["policy"]["default_api"] = "chat_completions"
    result.append(("r103_snapshot_cross_policy_proof", sql(policy, changed), False))
    good = sql(policy, proof)
    timeline = {"schema_version": 3, "request_id": "7a24ee24-6268-47f0-89ce-e76e501ef101", "events": []}
    def diagnostic(schema, payload):
        return good + "INSERT INTO request_diagnostic VALUES(100,"+str(schema)+","+quoted(payload)+");"
    result += [("r103_current_timeline", diagnostic(3,timeline), True),
               ("r103_old_timeline_with_v16", diagnostic(2,{}), False),
               ("r103_current_timeline_wrong_request", diagnostic(3,{**timeline,"request_id":"wrong"}), False),
               ("r103_current_timeline_wrong_schema", diagnostic(3,{**timeline,"schema_version":2}), False),
               ("r103_current_timeline_old_event", diagnostic(3,{**timeline,"events":[{"event_schema_version":4,"request_id":timeline["request_id"]}]}), False)]
    return result


def projection_cases(contract):
    record = (contract.FIXTURE / "dispatched_record.sql").read_text()
    columns = "request_record_id,projection_epoch,source_presence_mask,source_fingerprint,source_changed_at,projected_at,cost_event_at,api_key_id,provider_id,model_id,requested_model_namespace,requested_model_variant,downstream_protocol,upstream_protocol,request_status,upstream_dispatched,channel_type,api_id"
    values = "100,1,0,{{BLOB32}},0,0,0,1,1,2,'PHYSICAL','BASE','OPENAI','OPENAI','SUCCESS',{{TRUE}},'{channel}','chat_completions'"
    return [("r103_cost_projection_" + channel.lower(),
             record + "INSERT INTO cost_analysis_request_projection(" + columns + ") VALUES(" + values.replace("{channel}", channel) + ");", valid)
            for channel, valid in [("DEEPSEEK", True), ("CLINEPASS", True), ("UNKNOWN", False)]]
