import test from "node:test";
import assert from "node:assert/strict";
import { readFile, readdir, access } from "node:fs/promises";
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
        ["scripts/connection-examples/check.mjs", ["run_frontend=true"]],
        ["tests/connection-examples/package-lock.json", ["run_frontend=true"]],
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

test("CI literal and paired Cargo test targets exist in the current manifests", async () => {
  const workflow = await readFile(new URL(".github/workflows/ci.yml", root), "utf8");
  const targets = new Map();
  for (const [packageName, path] of [["cyder-database", "crates/database/"], ["cyder-api", "server/"]]) {
    const manifest = await readFile(new URL(`${path}Cargo.toml`, root), "utf8");
    const declared = new Map();
    for (const section of manifest.split(/^\[\[test\]\]\s*$/m).slice(1)) {
      const block = section.split(/^\[/m)[0];
      const name = /^name\s*=\s*"([^"]+)"/m.exec(block)?.[1];
      const file = /^path\s*=\s*"([^"]+)"/m.exec(block)?.[1];
      if (name && file) declared.set(name, new URL(path + file, root));
    }
    if (!/^autotests\s*=\s*false/m.test(manifest)) {
      for (const file of await readdir(new URL(`${path}tests/`, root))) {
        if (file.endsWith(".rs") && !declared.has(file.slice(0, -3))) {
          declared.set(file.slice(0, -3), new URL(`${path}tests/${file}`, root));
        }
      }
    }
    targets.set(packageName, declared);
  }
  let checked = 0;
  async function exists(packageName, name) {
    const file = targets.get(packageName)?.get(name);
    assert.ok(file, `${packageName} --test ${name} must be registered`);
    await access(file);
    checked++;
  }
  for (const match of workflow.matchAll(/cargo test[^\n]*?-p\s+(cyder-(?:database|api))[^\n]*?--test\s+([a-z][\w-]*)/g)) {
    await exists(match[1], match[2]);
  }
  for (const match of workflow.matchAll(/for target in ([^;\n]+); do([\s\S]*?)\n\s*done/g)) {
    const packageName = /cargo test[^\n]*?-p\s+(cyder-(?:database|api))[^\n]*?--test\s+"\$target"/.exec(match[2])?.[1];
    if (packageName) {
      for (const name of match[1].trim().split(/\s+/)) await exists(packageName, name);
    }
  }
  for (const match of workflow.matchAll(/for pair in ([^;]+); do/g)) {
    for (const pair of match[1].trim().split(/\s+/)) {
      const [name, database] = pair.split(":");
      assert.ok(database?.startsWith("cyder_"));
      await exists("cyder-database", name);
    }
  }
  assert.ok(checked >= 10, "mandatory PostgreSQL targets must be checked");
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
