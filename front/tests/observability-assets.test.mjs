import test from "node:test";
import assert from "node:assert/strict";
import { readFile, readdir } from "node:fs/promises";

const root = new URL("../../", import.meta.url);
const read = path => readFile(new URL(path, root), "utf8");
async function rustSources(path) {
  const parts = await Promise.all((await readdir(new URL(path, root), { withFileTypes: true })).map(entry => entry.isDirectory() ? rustSources(`${path}/${entry.name}`) : entry.name.endsWith(".rs") ? read(`${path}/${entry.name}`) : ""));
  return parts.join("\n");
}
const dashboard = JSON.parse(await read("deploy/observability/grafana-dashboard.json"));
const rules = await read("deploy/observability/prometheus.rules.yaml");
const samples = JSON.parse(await read("deploy/observability/prometheus.rules.test.yaml"));
const source = await rustSources("server/src/service/metrics/process");
const metrics = text => [...new Set(text.match(/\bcyder_api_[a-z0-9_]+\b/g) ?? [])];

test("dashboard panels and external rules reference registered native metric families only", () => {
  for (const name of metrics(JSON.stringify(dashboard)+rules)) {
    const base = name.slice("cyder_api_".length);
    const variants = [base, base.replace(/_total$/, ""), base.replace(/_(bucket|sum|count)$/, "").replace(/_seconds$/, ""), base.replace(/_seconds$/, "")];
    assert.ok(variants.some(value => source.includes(`"${value}"`)), `unregistered family: ${name}`);
  }
  assert.equal(dashboard.panels.length, 6);
  assert.equal(new Set(dashboard.panels.map(p=>p.id)).size, dashboard.panels.length);
  assert.ok(dashboard.panels.every(p=>p.targets.length>0 && p.datasource.type==="prometheus"));
  assert.match(dashboard.panels.find(p=>p.title.includes("P95")).description, /different|Different/);
});

test("assets preserve eight-task catalog and minimum samples without retired notification series", () => {
  assert.match(rules, /!= 8/);
  assert.match(rules, /state=~"DEGRADED\|FAILED"/);
  assert.match(rules, /increase\(cyder_api_proxy_requests_completed_total.*>= 20/);
  assert.doesNotMatch(rules+JSON.stringify(dashboard)+JSON.stringify(samples), /cyder_api_operations_|ops_event_evaluation|ops_notification_delivery|CyderNotification/);
  assert.doesNotMatch(rules+JSON.stringify(dashboard), /or\s+vector\(0\)|fill\s*\(0\)/);
  for (const label of ["user_id","api_key_id","credential_id","request_id","recipient","email","url","header","error_message"]) {
    assert.doesNotMatch(rules+JSON.stringify(dashboard), new RegExp(`${label}\\s*=`));
  }
});

test("synthetic samples cover every rule in every scenario and distinguish absence, reset and no traffic", async () => {
  const names = [...rules.matchAll(/- alert: (\w+)/g)].map(m=>m[1]);
  assert.equal(names.length, 7); assert.equal(samples.tests.length, 10);
  for (const scenario of samples.tests) {
    assert.deepEqual(scenario.alert_rule_test.map(t=>t.alertname).sort(), [...names].sort());
    assert.ok(scenario.alert_rule_test.every(t=>Array.isArray(t.exp_alerts)));
  }
  for (const text of ["absent","reset","no traffic","budget","small sample","eight","seven"]) assert.ok(samples.tests.some(t=>t.name.includes(text)), text);
  const healthy = samples.tests.find(t=>t.name==="healthy eight tasks");
  assert.equal(healthy.input_series.filter(s=>s.series.startsWith("cyder_api_supervised_task_state{")).length, 8);
  const missing = samples.tests.find(t=>t.name==="seven catalog entries is a contract error");
  assert.equal(missing.input_series.filter(s=>s.series.startsWith("cyder_api_supervised_task_state{")).length, 7);
  const catalogSource = await read("server/src/service/lifecycle/supervision.rs");
  const expectedTasks = [...catalogSource.matchAll(/=> \("([a-z_]+)", (Critical|Degradable)\)/g)].map(match=>match[1]).sort();
  assert.equal(expectedTasks.length, 8);
  const actualTasks = healthy.input_series.flatMap(sample=>[...sample.series.matchAll(/task_id="([a-z_]+)"/g)].map(match=>match[1])).sort();
  assert.deepEqual(actualTasks, expectedTasks);
  assert.ok(healthy.alert_rule_test.every(t=>t.exp_alerts.length===0));
  assert.deepEqual(samples.rule_files, ["prometheus.rules.yaml"]);
});

test("operator instructions pin validators and distinguish process and retained history", async () => {
  const readme = await read("deploy/observability/README.md");
  assert.match(readme, /prom\/prometheus:v3\.5\.0/); assert.doesNotMatch(readme, /:latest/);
  assert.doesNotMatch(readme, /Notification pending|sender slots|management event\/delivery|SMTP acceptance/);
  assert.match(readme, /request-statistics integer histograms/);
  assert.match(readme, /Million-scale.*skipped/);
  assert.match(readme, /credentials_file/);
});
