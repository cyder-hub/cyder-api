import test from "node:test";
import assert from "node:assert/strict";
import { readFile, readdir, access } from "node:fs/promises";

const root = new URL("../../", import.meta.url);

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
