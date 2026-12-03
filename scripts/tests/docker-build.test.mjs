import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { delimiter, join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

const script = fileURLToPath(new URL('../docker-build.mjs', import.meta.url));
const tmp = fileURLToPath(new URL('../../.tmp/', import.meta.url));

test('local Docker settings select a Cargo source while the product Dockerfile owns the image', t => {
  mkdirSync(tmp, { recursive: true });
  const cwd = mkdtempSync(join(tmp, 'docker-command-'));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  writeFileSync(join(cwd, 'docker'), `#!/usr/bin/env node
const fs = require('node:fs');
console.log(JSON.stringify({args: process.argv.slice(2), proxy: process.env.HTTPS_PROXY, input: fs.readFileSync(0, 'utf8')}));
`, { mode: 0o755 });

  function run(tag, ...options) {
    return spawnSync(process.execPath, [script, tag, ...options], {
      cwd, env: { ...process.env, PATH: cwd + delimiter + process.env.PATH },
      input: '', encoding: 'utf8',
    });
  }
  const config = join(cwd, 'docker-build.local.conf');
  assert.deepEqual(JSON.parse(run('beta.1').stdout).args, ['build', '-t', 'cyder-api:beta.1', '.']);
  assert.deepEqual(JSON.parse(run('beta.1', '--symbols').stdout).args, ['build', '--target', 'symbols', '-t', 'cyder-api-symbols:beta.1', '.']);
  assert.notEqual(run('registry:5000/team/image').status, 0);

  writeFileSync(config, 'HTTPS_PROXY="http://proxy.example:1081"\n');
  const image = 'registry:5000/team/image:beta.1';
  const normal = JSON.parse(run(image).stdout);
  assert.deepEqual(normal.args, ['build', '--build-arg', 'HTTPS_PROXY', '-t', image, '.']);
  assert.equal(normal.proxy, 'http://proxy.example:1081');

  for (const [key, value, target] of [
    ['CARGO_SPARSE_INDEX', 'https://mirror.example/index/', 'registry'],
    ['CARGO_VENDOR_DIR', 'vendor', 'vendor'],
  ]) {
    if (target === 'vendor') mkdirSync(join(cwd, 'vendor'));
    writeFileSync(config, `HTTPS_PROXY=http://proxy.example:1081\n${key}=${value}\n`);
    const { args, input } = JSON.parse(run(image).stdout);
    assert.deepEqual(args, ['buildx', 'bake', '-f', '-', '--load', 'image']);
    const plan = JSON.parse(input).target;
    assert.equal(plan['production-tools'].target, 'rust-tools');
    assert.equal(plan['local-tools'].target, target);
    assert.equal(plan['local-tools'].contexts['production-tools'], 'target:production-tools');
    if (target === 'registry') assert.equal(plan['local-tools'].args.CARGO_SPARSE_INDEX, value);
    else assert.equal(plan['local-tools'].contexts['vendor-source'], join(cwd, value));
    assert.equal(plan.image.dockerfile, 'Dockerfile');
    assert.equal(plan.image.args.HTTPS_PROXY, normal.proxy);
    assert.equal(plan.image.contexts['rust-tools'], 'target:local-tools');
    assert.deepEqual(plan.image.tags, [image]);
    const symbols = JSON.parse(JSON.parse(run(image, '--symbols').stdout).input).target.image;
    assert.equal(symbols.target, 'symbols');
    assert.deepEqual(symbols.tags, ['registry:5000/team/image-symbols:beta.1']);
    assert.deepEqual(symbols.contexts, plan.image.contexts);
  }

  writeFileSync(config, 'CARGO_SPARSE_INDEX=https://mirror.example/index/\nCARGO_VENDOR_DIR=vendor\n');
  const conflict = run(image);
  assert.notEqual(conflict.status, 0);
  assert.match(conflict.stderr, /Choose one/);
  assert.equal(conflict.stdout, '');
});
