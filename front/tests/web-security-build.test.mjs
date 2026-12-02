import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { externalVaulStyles } from "../build/vaulStyles.ts";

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
    <script type="module" src="/app/assets/index-ABC123.js"></script>
    <link rel="modulepreload" href="/app/assets/vendor-ABC123.js">
    <link rel="stylesheet" href="/app/assets/index-ABC123.css">
  </head>
  <body><div id="app"></div></body>
</html>`;

test("web security build accepts external application-prefixed assets", () => {
  assert.doesNotThrow(() => validateBuiltHtml(VALID_HTML, "valid.html"));
  assert.doesNotThrow(() =>
    validateBuiltJavaScript("const value = 1;", "valid.js"),
  );
});

test("the installed drawer dependency emits static CSS and keeps its runtime intact", async () => {
  const source = await readFile(new URL("node_modules/vaul-vue/dist/index.js", ROOT), "utf8");
  const plugin = externalVaulStyles();
  assert.throws(() => validateBuiltJavaScript(source, "vaul-inline.js"), /runtime-injected/);
  assert.equal(plugin.transform(source, "/unrelated/index.js"), null);
  const output = plugin.transform(source, "/node_modules/vaul-vue/dist/index.js");
  const cssImport = output.code.match(/^import "([^"]+\.css)";\n/)[1];
  assert.equal(output.code.slice(output.code.indexOf("\n") + 1), source.slice(source.indexOf("\n") + 1));
  assert.doesNotMatch(output.code, /createElement\("style"\)/);
  assert.doesNotThrow(() => validateBuiltJavaScript(output.code, "vaul-external.js"));
  const stylesheet = plugin.load(plugin.resolveId(cssImport));
  assert.ok(stylesheet.length > 4000);
  assert.match(stylesheet, /\[data-vaul-drawer\]/);
  assert.match(stylesheet, /@keyframes slideFromBottom/);
  assert.match(stylesheet, /@keyframes slideFromRight/);
  assert.doesNotMatch(stylesheet, /\[data-vaul-handle-hitarea\]:\{/);
  assert.equal(plugin.resolveId("unrelated.css"), null);
  assert.equal(plugin.load("unrelated.css"), null);
  assert.throws(() => plugin.transform("changed dependency", "/node_modules/vaul-vue/dist/index.js"), /injection changed/);
});

test("web security build accepts only static same-origin module Worker assets", () => {
  const source = `const worker = new Worker(new URL("/app/assets/requestPayloadAnalysis.worker-ABC123.js", import.meta.url), { type: "module", name: "cyder-request-payload-analysis" });`;
  assert.deepEqual(moduleWorkerAssetUrls(source, "worker-valid.js"), [
    "/app/assets/requestPayloadAnalysis.worker-ABC123.js",
  ]);
  assert.deepEqual(
    moduleWorkerAssetUrls(
      "new Worker(new URL(`/app/assets/requestPayloadAnalysis.worker-ABC123.js`,``+import.meta.url),{type:`module`})",
      "worker-vite-production.js",
    ),
    ["/app/assets/requestPayloadAnalysis.worker-ABC123.js"],
  );

  for (const fixture of [
    `new Worker("/app/assets/worker.js")`,
    `new Worker(new URL("blob:worker", import.meta.url), { type: "module" })`,
    `new Worker(new URL("data:text/javascript,postMessage(1)", import.meta.url), { type: "module" })`,
    `new Worker(new URL("https://cdn.example/worker.js", import.meta.url), { type: "module" })`,
    `new Worker(new URL("/app/assets/worker.js", import.meta.url), { type: "classic" })`,
  ]) {
    assert.throws(
      () => validateBuiltJavaScript(fixture, "worker-negative.js"),
      WebSecurityBuildError,
    );
  }
});

test("Web CSP, security documentation, and frontend CI share the Worker contract", async () => {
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
    "run: npm run i18n:check",
    "run: npm test",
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
    `<script src="/app/assets/app.js">inline()</script>`,
    `<script src="/app/assets/app.js" />`,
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
    `<script src="/ai/manager/ui/assets/app.js"></script>`,
    `<script src="/app/assets/app.js"></script><link rel="stylesheet" href="/assets/app.css">`,
    `<script src="/app/assets/app.js"></script><link rel="modulepreload" href="//cdn.example/vendor.js">`,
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
