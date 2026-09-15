import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  TASK_FAILURE_CATEGORY_LABEL_KEYS,
  TASK_POLICY_BADGE_CLASSES,
  TASK_POLICY_LABEL_KEYS,
  TASK_STATE_BADGE_CLASSES,
  TASK_STATE_LABEL_KEYS,
  buildEmptyDashboard,
  useDashboardData,
} from "../src/pages/dashboard/composables/useDashboardData.ts";

const TASK_IDS_IN_SERVER_ORDER = [
  "request_evidence_persistence",
  "request_evidence_post_commit",
  "request_artifact_writer",
  "request_artifact_reconciler",
  "catalog_memory_cache_cleanup",
  "api_key_governance_reconciliation",
  "metrics_reconciliation",
  "cost_analysis_reconciliation",
  "fx_rate_refresh",
  "credit_replenishment",
  "credit_runtime_reconciliation",
  "manager_session_cleanup",
];

const TASK_STATES = [
  "RUNNING",
  "DEGRADED",
  "FAILED",
  "DISABLED",
  "STOPPING",
  "STOPPED",
  "RUNNING",
  "RUNNING",
  "RUNNING",
  "RUNNING",
  "RUNNING",
  "RUNNING",
];

function buildFullTaskSupervision() {
  return {
    evaluated_at: 1_700_000_000_000,
    summary: {
      total: 12,
      disabled: 1,
      running: 7,
      degraded: 1,
      failed: 1,
      stopping: 1,
      stopped: 1,
    },
    tasks: TASK_IDS_IN_SERVER_ORDER.map((task_id, index) => {
      const state = TASK_STATES[index];
      const disabled = state === "DISABLED";
      const failed = state === "FAILED";
      const degraded = state === "DEGRADED";
      return {
        task_id,
        policy: index === 0 ? "CRITICAL" : "DEGRADABLE",
        state,
        started_at: disabled ? null : 1_700_000_000_000 + index,
        last_success_at: disabled || failed ? null : 1_700_000_100_000 + index,
        last_failure_at:
          failed || degraded ? 1_700_000_200_000 + index : null,
        failure_category: failed
          ? "PANIC"
          : degraded
            ? "TICK_FAILED"
            : null,
      };
    }),
  };
}

function buildDashboardWithTasks() {
  return {
    ...buildEmptyDashboard(),
    task_supervision: buildFullTaskSupervision(),
  };
}

test("dashboard resources preserve the full server task order and summary", async () => {
  const dashboard = buildDashboardWithTasks();
  const state = useDashboardData({
    api: { getSystemDashboard: async () => dashboard },
  });

  await state.fetchDashboard();

  assert.deepEqual(
    state.taskSupervision.value.tasks.map((task) => task.task_id),
    TASK_IDS_IN_SERVER_ORDER,
  );
  assert.deepEqual(
    state.resourcesSection.value.task_supervision,
    dashboard.task_supervision,
  );
  assert.deepEqual(state.taskSupervision.value.summary, {
    total: 12,
    disabled: 1,
    running: 7,
    degraded: 1,
    failed: 1,
    stopping: 1,
    stopped: 1,
  });
});

test("dashboard task mappings cover every closed wire enum", () => {
  assert.deepEqual(Object.keys(TASK_POLICY_LABEL_KEYS), [
    "CRITICAL",
    "DEGRADABLE",
  ]);
  assert.deepEqual(Object.keys(TASK_STATE_LABEL_KEYS), [
    "DISABLED",
    "STARTING",
    "RUNNING",
    "DEGRADED",
    "FAILED",
    "STOPPING",
    "STOPPED",
  ]);
  assert.deepEqual(Object.keys(TASK_FAILURE_CATEGORY_LABEL_KEYS), [
    "TICK_FAILED",
    "UNEXPECTED_RETURN",
    "PANIC",
    "JOIN_FAILED",
  ]);

  const state = useDashboardData({
    api: { getSystemDashboard: async () => buildDashboardWithTasks() },
  });
  assert.equal(state.taskPolicyLabel("CRITICAL"), TASK_POLICY_LABEL_KEYS.CRITICAL);
  assert.equal(state.taskStateLabel("FAILED"), TASK_STATE_LABEL_KEYS.FAILED);
  assert.equal(
    state.taskFailureCategoryLabel("JOIN_FAILED"),
    TASK_FAILURE_CATEGORY_LABEL_KEYS.JOIN_FAILED,
  );
  assert.equal(state.taskFailureCategoryLabel(null), "common.notAvailable");
  assert.equal(state.formatDateTime(null), "common.notAvailable");

  assert.match(TASK_POLICY_BADGE_CLASSES.CRITICAL, /gray/);
  assert.match(TASK_STATE_BADGE_CLASSES.FAILED, /red/);
  assert.match(TASK_STATE_BADGE_CLASSES.DEGRADED, /orange/);
  assert.match(TASK_STATE_BADGE_CLASSES.DISABLED, /gray/);
});

test("loading failures and empty snapshots never synthesize healthy tasks", async () => {
  const empty = buildEmptyDashboard();
  assert.equal(empty.task_supervision.summary.total, 0);
  assert.deepEqual(empty.task_supervision.tasks, []);

  const state = useDashboardData({
    api: {
      getSystemDashboard: async () => {
        throw new Error("safe dashboard failure");
      },
    },
  });

  await state.fetchDashboard();

  assert.equal(state.resourcesError.value, "safe dashboard failure");
  assert.equal(state.taskSupervision.value.summary.total, 0);
  assert.deepEqual(state.taskSupervision.value.tasks, []);
});

test("task supervision component is responsive, complete, and read-only", async () => {
  const component = await readFile(
    new URL(
      "../src/pages/dashboard/components/DashboardTaskSupervision.vue",
      import.meta.url,
    ),
    "utf8",
  );
  const runtimePanel = await readFile(
    new URL(
      "../src/pages/dashboard/components/DashboardRuntimePanel.vue",
      import.meta.url,
    ),
    "utf8",
  );
  const dataSource = await readFile(
    new URL(
      "../src/pages/dashboard/composables/useDashboardData.ts",
      import.meta.url,
    ),
    "utf8",
  );

  assert.match(component, /hidden overflow-hidden md:block/);
  assert.match(component, /<Table scroll container-class="h-auto max-h-\[24rem\]"/);
  assert.match(component, /<TableHeader sticky>/);
  assert.match(component, /divide-y divide-gray-100 md:hidden/);
  assert.equal(
    [...component.matchAll(/v-for="task in props\.taskSupervision\.tasks"/g)]
      .length,
    2,
  );
  for (const field of [
    "task",
    "policy",
    "state",
    "started",
    "lastSuccess",
    "lastFailure",
    "failureCategory",
  ]) {
    assert.ok(
      component.includes(`dashboard.taskSupervision.fields.${field}`),
      `missing task field ${field}`,
    );
  }
  assert.match(component, /font-mono/);
  assert.doesNotMatch(component, /<Button|@click|router-link|useRouter/);
  assert.doesNotMatch(dataSource, /taskSupervision[^\n]*\.(?:sort|filter)\(/);
  assert.doesNotMatch(dataSource, /TASK_IDS|SUPERVISED_TASK_IDS/);
  assert.match(runtimePanel, /<DashboardTaskSupervision/);
  assert.match(runtimePanel, /class="xl:col-span-2"/);
});

test("task supervision messages are complete in English and Chinese", async () => {
  const [en, zh] = await Promise.all(
    ["en", "zh"].map((locale) =>
      readFile(
        new URL(`../src/i18n/locales/${locale}/messages.json`, import.meta.url),
        "utf8",
      ).then(JSON.parse),
    ),
  );

  for (const messages of [en, zh]) {
    const task = messages.dashboard.taskSupervision;
    assert.equal(typeof task.title, "string");
    assert.equal(typeof task.loading, "string");
    assert.equal(typeof task.loadFailed, "string");
    assert.equal(typeof task.empty, "string");
    assert.deepEqual(Object.keys(task.policy), ["CRITICAL", "DEGRADABLE"]);
    assert.deepEqual(Object.keys(task.state), [
      "DISABLED",
      "STARTING",
      "RUNNING",
      "DEGRADED",
      "FAILED",
      "STOPPING",
      "STOPPED",
    ]);
    assert.deepEqual(Object.keys(task.failureCategory), [
      "TICK_FAILED",
      "UNEXPECTED_RETURN",
      "PANIC",
      "JOIN_FAILED",
    ]);
    assert.deepEqual(Object.keys(task.fields), [
      "task",
      "policy",
      "state",
      "started",
      "lastSuccess",
      "lastFailure",
      "failureCategory",
    ]);
  }
});

test("system overview client type exposes the required task supervision snapshot", async () => {
  const source = await readFile(
    new URL("../src/services/types/dashboard.ts", import.meta.url),
    "utf8",
  );
  const overview = source.match(
    /export interface SystemOverviewStats \{(?<body>[\s\S]*?)\n\}/,
  );

  assert.ok(overview?.groups?.body);
  assert.match(overview.groups.body, /task_supervision: TaskSupervision;/);
});

test("backend, OpenAPI, metrics documentation, and Dashboard share the closed contract", async () => {
  const readWorkspace = (path) =>
    readFile(new URL(`../../${path}`, import.meta.url), "utf8");
  const [
    backend,
    openapi,
    metricsDocs,
    architectureDocs,
    dashboardTypes,
    metricsSource,
  ] = await Promise.all([
      readWorkspace("server/src/service/lifecycle/supervision.rs"),
      readWorkspace("docs/openapi/manager-system.openapi.yaml"),
      readWorkspace("docs/prometheus-metrics.md"),
      readWorkspace("docs/backend-architecture.md"),
      readWorkspace("front/src/services/types/dashboard.ts"),
      readWorkspace("server/src/service/metrics/process/runtime.rs"),
    ]);

  const backendCatalog = [
    ...(backend
      .match(/define_task_catalog! \{([\s\S]*?)\n\}/)?.[1]
      ?.matchAll(/=> \("([^"]+)", (Critical|Degradable)\)/g) ?? []),
  ].map((match) => [match[1], match[2].toUpperCase()]);
  const backendIds = backendCatalog.map(([taskId]) => taskId);
  const openapiIds = openapi
    .match(/task_id:\n\s+type: string\n\s+enum: \[([^\]]+)\]/)?.[1]
    ?.split(", ");
  const documentedCatalog = (document, start, end) => [
    ...(document
      .match(new RegExp(`${start}([\\s\\S]*?)${end}`))?.[1]
      ?.matchAll(/\| \d+ \| `([^`]+)` \| `(CRITICAL|DEGRADABLE)` \|/g) ?? []),
  ].map((match) => [match[1], match[2]]);
  const metricsCatalog = documentedCatalog(
    metricsDocs,
    "The `task_id` catalog is fixed in this exact order:",
    "`policy` is",
  );
  const architectureCatalog = documentedCatalog(
    architectureDocs,
    "fixed\\s+catalog and order\\.",
    "The Supervisor owns",
  );
  const dashboardTypeIds = [
    ...(dashboardTypes
      .match(/export type SupervisedTaskId =([\s\S]*?);/)?.[1]
      ?.matchAll(/"([^"]+)"/g) ?? []),
  ].map((match) => match[1]);

  assert.deepEqual(backendIds, TASK_IDS_IN_SERVER_ORDER);
  assert.deepEqual(openapiIds, TASK_IDS_IN_SERVER_ORDER);
  assert.deepEqual(metricsCatalog, backendCatalog);
  assert.deepEqual(architectureCatalog, backendCatalog);
  assert.deepEqual(dashboardTypeIds, TASK_IDS_IN_SERVER_ORDER);

  for (const value of Object.keys(TASK_POLICY_LABEL_KEYS)) {
    assert.match(openapi, new RegExp(`policy:.*${value}`));
    assert.match(metricsDocs, new RegExp(`\\b${value}\\b`));
  }
  for (const value of Object.keys(TASK_STATE_LABEL_KEYS)) {
    assert.match(openapi, new RegExp(`state:.*${value}`));
    assert.match(metricsDocs, new RegExp(`\\b${value}\\b`));
  }
  for (const value of Object.keys(TASK_FAILURE_CATEGORY_LABEL_KEYS)) {
    assert.match(openapi, new RegExp(`enum:.*${value}`));
    assert.match(metricsDocs, new RegExp(`\\b${value}\\b`));
  }
  for (const [sourceFamily, documentedFamily] of [
    ["supervised_task_state", "supervised_task_state"],
    [
      "supervised_task_last_success_timestamp",
      "supervised_task_last_success_timestamp_seconds",
    ],
    [
      "supervised_task_last_failure_timestamp",
      "supervised_task_last_failure_timestamp_seconds",
    ],
    ["supervised_task_failures", "supervised_task_failures"],
  ]) {
    assert.ok(
      metricsSource.includes(`"${sourceFamily}"`),
      `missing ${sourceFamily}`,
    );
    assert.ok(
      metricsDocs.includes(`\`${documentedFamily}`),
      `undocumented ${documentedFamily}`,
    );
  }
});

test("private task canary is absent from every production projection and UI copy", async () => {
  const readWorkspace = (path) =>
    readFile(new URL(`../../${path}`, import.meta.url), "utf8");
  const apiTests = await readWorkspace("server/src/controller/stat/tests.rs");
  const privateCanary = apiTests.match(
    /PRIVATE_CANARY: &str = "([A-Z0-9_]+)"/,
  )?.[1];
  assert.ok(privateCanary, "API safety test must define its unique canary");

  const productionSurfaces = await Promise.all([
    readWorkspace("server/src/controller/stat/task_supervision.rs"),
    readWorkspace("server/src/service/metrics/process/runtime.rs"),
    readWorkspace("docs/openapi/manager-system.openapi.yaml"),
    readWorkspace(
      "front/src/pages/dashboard/components/DashboardTaskSupervision.vue",
    ),
    readWorkspace("front/src/pages/dashboard/composables/useDashboardData.ts"),
    readWorkspace("front/src/services/types/dashboard.ts"),
  ]);
  for (const surface of productionSurfaces) {
    assert.ok(!surface.includes(privateCanary));
  }
  assert.doesNotMatch(productionSurfaces[3], /\{\{\s*props\.error\s*\}\}/);
});
