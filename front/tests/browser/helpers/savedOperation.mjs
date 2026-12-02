import assert from "node:assert/strict";
import { database } from "./nativeConsole.mjs";

export function operationRecord(app, kind) {
  const saved = database(app.dbPath, String.raw`import sqlite3,sys,json
c=sqlite3.connect(sys.argv[1]); rows=c.execute("SELECT actor_user_id,result,target_kind,target_id,detail_json FROM operation_audit WHERE operation_kind=?",(sys.argv[2],)).fetchall(); assert len(rows)==1,rows
actor,result,kind,target,detail=rows[0]; print(json.dumps({'actor':str(actor),'result':result,'target_kind':kind,'target_id':None if target is None else str(target),'detail':json.loads(detail)})); c.close()`, [kind]);
  assert.equal(saved.result, "SUCCESS");
  assert.deepEqual(Object.keys(saved.detail), ["content"]);
  assert.equal(saved.detail.content.kind, "APPLIED");
  assert.doesNotMatch(JSON.stringify(saved), /root_payload|stage_payload|actor_role|actor_username|parent_operation_id|requested_amount_picos|amount_picos|plaintext|ciphertext/);
  return saved;
}
