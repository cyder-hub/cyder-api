import test from "node:test";
import assert from "node:assert/strict";
import { readFile, access } from "node:fs/promises";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawnSync } from "node:child_process";

const root = new URL("../../", import.meta.url);

test("CI and image detection cover shared crates, configuration and paired test inputs", async () => {
  const temporary = mkdtempSync(join(tmpdir(), "cyder-ci-inputs-"));
  try {
    for (const [file, step, scenarios] of [
      [".github/workflows/ci.yml", "Detect changed paths", [
        ["crates/database/src/bootstrap/mod.rs", ["run_backend=true", "run_postgres_contracts=true", "run_docker_smoke=true"]],
        ["crates/database/tests/contracts.rs", ["run_backend=true", "run_postgres_contracts=true", "run_docker_smoke=false"]],
        ["front/tests/connection-guide.test.mjs", ["run_backend=false", "run_frontend=true"]],
        ["front/tests/fixtures/record-detail.json", ["run_backend=true", "run_frontend=true"]],
        ["front/tests/browser/console.mjs", ["run_backend=true", "run_frontend=true"]],
        ["front/README.md", ["run_backend=false", "run_frontend=false", "run_docker_smoke=false"]],
        ["config.example.full.yaml", ["run_backend=true", "run_docker_smoke=true"]],
        ["deploy/full/config.example.yaml", ["run_backend=true"]],
        ["scripts/image-smoke.mjs", ["run_docker_smoke=true"]],
        ["deploy/full/compose.yaml", ["run_s3_conformance=true"]],
        ["scripts/benchmark/run.mjs", ["run_backend=false", "run_benchmark=true"]],
        ["scripts/benchmark/frontend.mjs", ["run_backend=false", "run_benchmark=true"]],
        ["benchmarks/contract.md", ["run_backend=false", "run_benchmark=true"]],
        ["scripts/connection-examples/check.mjs", ["run_frontend=true", "run_benchmark=false"]],
        ["tests/connection-examples/package-lock.json", ["run_frontend=true", "run_benchmark=false"]],
        ["front/tests/browser/helpers/cdp.mjs", ["run_benchmark=true"]],
        ["front/build/vaulStyles.ts", ["run_benchmark=true"]],
        ["server/benches/baseline_support/dataset.rs", ["run_benchmark=true"]],
        ["docs/operation-audit.md", ["run_benchmark=false"]],
      ]],
      [".github/workflows/master-image.yml", "Detect image changes", [
        ["crates/domain/src/credit/wallet.rs", ["run_build=true"]],
        ["crates/database/migrations/sqlite/20261106000000_base/up.sql", ["run_build=true"]],
        ["config.example.yaml", ["run_build=true"]],
        ["config.example.full.yaml", ["run_build=true"]],
        ["server/tests/management_http.rs", ["run_build=false"]],
        ["server/benches/baseline.rs", ["run_build=false"]],
        ["crates/transform/benches/transform_benchmark.rs", ["run_build=false"]],
        ["crates/object-store/tests/contracts.rs", ["run_build=false"]],
        ["front/tests/ci-test-targets.test.mjs", ["run_build=false"]],
        ["front/README.md", ["run_build=false"]],
        ["server/tests/management_http.rs\nserver/src/main.rs", ["run_build=true"]],
        ["README.md", ["run_build=false"]],
      ]],
    ]) {
      const workflow = await readFile(new URL(file, root), "utf8");
      const block = workflow.slice(workflow.indexOf(`- name: ${step}`)).split("        run: |\n")[1];
      const script = block.split("\n").slice(0, block.split("\n").findIndex(line => line.trim() && !line.startsWith("          "))).map(line => line.slice(10)).join("\n");
      assert.ok(script.includes("run_build=") || script.includes("run_backend="));
      for (const [changed, expected] of scenarios) {
        const input = join(temporary, "changed"), output = join(temporary, "output");
        writeFileSync(input, changed + "\n"); writeFileSync(output, "");
        const result = spawnSync("bash", ["-eu", "-c", `git() { case "$1" in cat-file) return 0;; diff|diff-tree) cat "$FIXTURE_CHANGED_FILES";; *) return 1;; esac; }\n${script}`], {
          encoding: "utf8", timeout: 10000,
          env: { ...process.env, EVENT_NAME: file.includes("master-image") ? "push" : "pull_request", BASE_SHA: "base", HEAD_SHA: "head", FIXTURE_CHANGED_FILES: input, TMPDIR: temporary, GITHUB_OUTPUT: output, GITHUB_STEP_SUMMARY: join(temporary, "summary") },
        });
        assert.equal(result.status, 0, result.stderr);
        const flags = readFileSync(output, "utf8").split("\n");
        for (const flag of expected) assert.ok(flags.includes(flag), `${file}: ${changed} requires ${flag}`);
      }
    }
  } finally { rmSync(temporary, { recursive: true, force: true }); }
});

test("CI selects registered native HTTP and external contract executables", async () => {
  const workflow = await readFile(new URL(".github/workflows/ci.yml", root), "utf8");
  const targets = new Set([...workflow.matchAll(/ci-rust-tests\.mjs run (\S+\/test\/\w+)/g)].map(match => match[1]));
  const loop = /for target in ([^;]+); do\s+node scripts\/ci-rust-tests\.mjs list "server\/test\/\$target"/.exec(workflow);
  assert.ok(loop, "discover HTTP and process contracts before accepting zero selected tests");
  for (const name of loop[1].trim().split(/\s+/)) targets.add("server/test/" + name);
  assert.deepEqual([...targets].sort(), [
    "crates/database/test/contracts", "crates/object-store/test/contracts", "server/test/artifact_s3",
    "server/test/config_cli", "server/test/lifecycle_process", "server/test/management_http",
    "server/test/personal_http", "server/test/proxy_http", "server/test/runtime_redis",
  ]);
  for (const target of targets) {
    const [crate, name] = target.split("/test/");
    await access(new URL(crate + "/tests/" + name + ".rs", root));
    const manifest = await readFile(new URL(crate + "/Cargo.toml", root), "utf8");
    if (/^autotests\s*=\s*false/m.test(manifest)) assert.ok(manifest.includes('name = "' + name + '"'));
  }
});

test("CI and deployment use the same pinned public MinIO mirror", async () => {
  const workflow = await readFile(new URL(".github/workflows/ci.yml", root), "utf8");
  const compose = await readFile(new URL("deploy/full/compose.yaml", root), "utf8");
  const ciImages = [...workflow.matchAll(/^\s*MINIO_IMAGE: (\S+)$/gm)].map(match => match[1]);
  const deploymentImage = /MINIO_IMAGE:-([^}]+)/.exec(compose)?.[1];
  assert.match(deploymentImage, /^ghcr\.1ms\.run\/netvark\/minio@sha256:[a-f0-9]{64}$/);
  assert.deepEqual(ciImages, [deploymentImage.replace("ghcr.1ms.run/", "ghcr.io/")],
    "GitHub runners must pull the deployment artifact directly from GHCR");
});
