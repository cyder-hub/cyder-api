import test from "node:test";
import assert from "node:assert/strict";
import {createInitialRead} from "../src/services/initialRead.ts";

test("first read waits for verification, later same-identity restoration never reloads",(t)=>{
  t.mock.timers.enable({apis:["setTimeout","setInterval"]});
  let blocked=true,reads=0;
  const initial=createInitialRead(()=>reads++,()=>blocked);
  initial();assert.equal(reads,0);blocked=false;initial();initial();assert.equal(reads,1);
  for(const ms of [5000,15000,60000]) {t.mock.timers.tick(ms);blocked=true;initial();blocked=false;initial();assert.equal(reads,1);}
  const nextAccount=createInitialRead(()=>reads++,()=>false);nextAccount();assert.equal(reads,2);
  t.mock.timers.reset();
});
