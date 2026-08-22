import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  moduleWorkerAssetUrls,
  validateBuiltHtml,
  validateBuiltJavaScript,
  WebSecurityBuildError,
} from "../scripts/check-web-security.mjs";

const ROOT = new URL("../", import.meta.url);

const VALID_HTML = `<!doctype html>
<html>
  <head>
    <script type="module" src="/ai/manager/ui/assets/index-ABC123.js"></script>
    <link rel="modulepreload" href="/ai/manager/ui/assets/vendor-ABC123.js">
    <link rel="stylesheet" href="/ai/manager/ui/assets/index-ABC123.css">
  </head>
  <body><div id="app"></div></body>
</html>`;

test("web security build accepts external manager-prefixed assets", () => {
  assert.doesNotThrow(() => validateBuiltHtml(VALID_HTML, "valid.html"));
  assert.doesNotThrow(() =>
    validateBuiltJavaScript("const value = 1;", "valid.js"),
  );
});

test("web security build accepts only static same-origin module Worker assets", () => {
  const source = `const worker = new Worker(new URL("/ai/manager/ui/assets/requestPayloadAnalysis.worker-ABC123.js", import.meta.url), { type: "module", name: "cyder-request-payload-analysis" });`;
  assert.deepEqual(moduleWorkerAssetUrls(source, "worker-valid.js"), [
    "/ai/manager/ui/assets/requestPayloadAnalysis.worker-ABC123.js",
  ]);
  assert.deepEqual(
    moduleWorkerAssetUrls(
      "new Worker(new URL(`/ai/manager/ui/assets/requestPayloadAnalysis.worker-ABC123.js`,``+import.meta.url),{type:`module`})",
      "worker-vite-production.js",
    ),
    ["/ai/manager/ui/assets/requestPayloadAnalysis.worker-ABC123.js"],
  );

  for (const fixture of [
    `new Worker("/ai/manager/ui/assets/worker.js")`,
    `new Worker(new URL("blob:worker", import.meta.url), { type: "module" })`,
    `new Worker(new URL("data:text/javascript,postMessage(1)", import.meta.url), { type: "module" })`,
    `new Worker(new URL("https://cdn.example/worker.js", import.meta.url), { type: "module" })`,
    `new Worker(new URL("/ai/manager/ui/assets/worker.js", import.meta.url), { type: "classic" })`,
  ]) {
    assert.throws(
      () => validateBuiltJavaScript(fixture, "worker-negative.js"),
      WebSecurityBuildError,
    );
  }
});

test("Manager CSP, security documentation, and frontend CI share the Worker contract", async () => {
  const [server, documentation, workflow] = await Promise.all([
    readFile(new URL("../server/src/ingress/web_security.rs", ROOT), "utf8"),
    readFile(new URL("../docs/web-security-client-identity.md", ROOT), "utf8"),
    readFile(new URL("../.github/workflows/ci.yml", ROOT), "utf8"),
  ]);
  const workerDirective = "worker-src 'self'";
  assert.ok(server.includes(workerDirective));
  assert.ok(documentation.includes(workerDirective));
  const documentedCsp = documentation
    .split("\n")
    .find((line) => line.startsWith("Content-Security-Policy:"));
  assert.ok(documentedCsp);
  assert.doesNotMatch(documentedCsp, /worker-src[^;\n]*(?:blob:|data:)/);

  const frontendJob = workflow.slice(
    workflow.indexOf("\n  frontend:"),
    workflow.indexOf("\n  docker-smoke:"),
  );
  const commands = [
    "run: npm test",
    "run: npm run i18n:check",
    "run: npm run build",
    "run: npm run security:check",
  ];
  let previous = -1;
  for (const command of commands) {
    const position = frontendJob.indexOf(command);
    assert.ok(position > previous, `${command} must follow the previous CI gate`);
    previous = position;
  }
});

test("web security build rejects inline script and style fixtures", () => {
  for (const fixture of [
    `<script>globalThis.compromised = true</script>`,
    `<script src="/ai/manager/ui/assets/app.js">inline()</script>`,
    `<script src="/ai/manager/ui/assets/app.js" />`,
    `<style>body { display: none }</style>${VALID_HTML}`,
  ]) {
    assert.throws(
      () => validateBuiltHtml(fixture, "inline-negative.html"),
      WebSecurityBuildError,
    );
  }
});

test("web security build rejects external and misplaced entry assets", () => {
  for (const fixture of [
    `<script src="https://cdn.example/app.js"></script>`,
    `<script src="/assets/app.js"></script>`,
    `<script src="/ai/manager/ui/assets/app.js"></script><link rel="stylesheet" href="/assets/app.css">`,
    `<script src="/ai/manager/ui/assets/app.js"></script><link rel="modulepreload" href="//cdn.example/vendor.js">`,
  ]) {
    assert.throws(
      () => validateBuiltHtml(fixture, "asset-negative.html"),
      WebSecurityBuildError,
    );
  }
});

test("web security build rejects dynamic JavaScript evaluation fixtures", () => {
  for (const fixture of [
    `const result = eval("1 + 1");`,
    `const factory = new Function("return 1");`,
  ]) {
    assert.throws(
      () => validateBuiltJavaScript(fixture, "javascript-negative.js"),
      WebSecurityBuildError,
    );
  }
});
