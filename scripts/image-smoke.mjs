#!/usr/bin/env node
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash, randomBytes } from 'node:crypto';
import { chmodSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, lstatSync, writeFileSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { setTimeout as delay } from 'node:timers/promises';
import { parseArgs } from 'node:util';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');

export function run(argv, { expected = 0, timeout = 60_000 } = {}) {
  const result = spawnSync(argv[0], argv.slice(1), { timeout, maxBuffer: 16 * 1024 * 1024 });
  // Config inputs and tool output may contain secrets; errors expose neither.
  if (result.error || result.signal || result.status !== expected) throw new Error(`${argv[0]} failed; expected status ${expected}`);
  return result.stdout;
}

export function config() {
  return `db_url: ./data/db/cyder.sqlite\njwt_secret: '${randomBytes(48).toString('base64url')}'\nsecret_encryption:\n  encryption_key: '${randomBytes(32).toString('hex')}'\n`;
}

export function snapshot(directory) {
  const files = {};
  function visit(path) {
    for (const entry of readdirSync(path, { withFileTypes: true })) {
      const name = join(path, entry.name), info = lstatSync(name);
      assert(!info.isSymbolicLink(), 'unexpected symlink in smoke data');
      if (info.isDirectory()) visit(name);
      else if (info.isFile()) files[relative(directory, name)] = [info.mode & 0o777, createHash('sha256').update(readFileSync(name)).digest('hex')];
    }
  }
  visit(directory); return files;
}

export function verifyDatabase(path) {
  const db = new DatabaseSync(path, { readOnly: true });
  try {
    const tables = db.prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' AND name != '__diesel_schema_migrations'").all();
    assert.equal(tables.length, 43, 'fresh business table count');
    const columns = tables.reduce((sum, { name }) => sum + db.prepare(`PRAGMA table_info("${name.replaceAll('"', '""')}")`).all().length, 0);
    assert.equal(columns, 386, 'fresh business column count');
    const migrationDirectories = readdirSync(join(ROOT, 'crates/database/migrations/sqlite'), { withFileTypes: true })
      .filter(entry => entry.isDirectory() && /^\d{4}-\d{2}-\d{2}-\d{6}_/.test(entry.name));
    const versions = migrationDirectories.map(entry => entry.name.split('_', 1)[0].replaceAll('-', '')).sort();
    assert.deepEqual(db.prepare('SELECT version FROM __diesel_schema_migrations ORDER BY version').all().map(row => row.version), versions, 'complete embedded migration history');
    assert.equal(db.prepare('PRAGMA integrity_check').get().integrity_check, 'ok');
  } finally { db.close(); }
}

export async function main(argv = process.argv.slice(2)) {
  const { values: args } = parseArgs({ args: argv, options: { image: { type: 'string' }, 'output-dir': { type: 'string' }, help: { type: 'boolean' } } });
  if (args.help) { console.log('Usage: node scripts/image-smoke.mjs --image IMAGE --output-dir .tmp/image-smoke'); return; }
  assert(args.image && args['output-dir'], '--image and --output-dir are required');
  process.umask(0o077);
  const output = resolve(args['output-dir']);
  mkdirSync(dirname(output), { recursive: true, mode: 0o700 }); mkdirSync(output, { mode: 0o700 });
  const imageId = run(['docker', 'image', 'inspect', '--format', '{{.Id}}', args.image]).toString().trim();
  const checks = [];
  mkdirSync(join(ROOT, '.tmp'), { recursive: true, mode: 0o700 });
  assert.equal(realpathSync(join(ROOT, '.tmp')), join(ROOT, '.tmp'), 'temporary directory must not traverse a symlink');
  const work = mkdtempSync(join(ROOT, '.tmp/image-smoke-'));
  try {
    const valid = join(work, 'config.yaml'); writeFileSync(valid, config(), { mode: 0o600 });
    const before = snapshot(work);
    const offline = ['docker', 'run', '--rm', '--network', 'none', '--read-only', '--user', `${process.getuid()}:${process.getgid()}`, '--mount', `type=bind,src=${valid},dst=/input/config.yaml,readonly`, '--env', 'CYDER_CONFIG_PATH=/input/config.yaml', args.image];
    assert(run([...offline, '--help']).includes('check config'));
    for (const [file, flags] of [['config.example.yaml', []], ['config.example.full.yaml', ['--full']]]) {
      const example = run([...offline, 'config', 'example', ...flags]);
      assert.deepEqual(example, readFileSync(join(ROOT, file)));
      assert.deepEqual(run(['docker', 'run', '--rm', '--network', 'none', '--read-only', '--entrypoint', 'cat', args.image, `/opt/cyder/${file}`]), example);
    }
    run(['docker', 'run', '--rm', '--network', 'none', '--read-only', '--entrypoint', '/bin/sh', args.image, '-eu', '-c', 'test -x /opt/cyder/bin/cyder-api; test "$(find /opt/cyder/bin -maxdepth 1 -type f | wc -l)" -eq 1; test "$(stat -c %a /opt/cyder/config.example.yaml)" = 444']);
    assert.equal(JSON.parse(run([...offline, 'check', 'config', '--format=json'])).status, 'valid');
    assert.deepEqual(snapshot(work), before, 'offline commands changed their inputs');
    writeFileSync(valid, 'port: 0\n'); const invalidBefore = snapshot(work);
    assert.equal(JSON.parse(run([...offline, 'check', 'config', '--format=json'], { expected: 1 })).status, 'invalid');
    run([...offline, 'check', 'config', '--format=unsupported'], { expected: 2 });
    assert.deepEqual(snapshot(work), invalidBefore);
    writeFileSync(valid, 'jwt_secret: [\n'); const malformedBefore = snapshot(work);
    run([...offline, 'check', 'config'], { expected: 1 }); assert.deepEqual(snapshot(work), malformedBefore);
    delete before['config.yaml']; const after = snapshot(work); delete after['config.yaml']; assert.deepEqual(after, before);
    checks.push('offline help/example/check: immutable filesystem, no network, exit0/1/2');
    for (const command of [[], ['serve']]) {
      const data = join(work, command.length ? 'serve' : 'default'), selected = join(data, 'config.yaml');
      mkdirSync(dirname(selected), { recursive: true, mode: 0o700 }); chmodSync(data, 0o700); writeFileSync(selected, config());
      const name = `cyder-image-smoke-${randomBytes(8).toString('hex')}`;
      const container = run(['docker', 'run', '--detach', '--name', name, '--label', 'cyder.test=image-smoke', '--user', `${process.getuid()}:${process.getgid()}`, '--publish', '127.0.0.1::8000', '--mount', `type=bind,src=${data},dst=/data/cyder`, args.image, ...command]).toString().trim();
      try {
        const inspect = () => JSON.parse(run(['docker', 'inspect', container]))[0];
        const binding = inspect().NetworkSettings.Ports['8000/tcp'][0]; assert.equal(binding.HostIp, '127.0.0.1');
        const base = `http://127.0.0.1:${binding.HostPort}`, deadline = performance.now() + 60_000;
        for (;;) {
          try { const response = await fetch(`${base}/api/ready`, { signal: AbortSignal.timeout(2000) }); await response.body?.cancel(); if (response.status === 200) break; } catch { /* readiness may race startup */ }
          assert(performance.now() < deadline, 'fresh image readiness timed out'); assert(inspect().State.Running, 'fresh image stopped before readiness'); await delay(200);
        }
        const health = await fetch(`${base}/api/health`, { signal: AbortSignal.timeout(2000) }); await health.body?.cancel(); assert.equal(health.status, 200);
        run(['docker', 'stop', '--time', '30', container], { timeout: 40_000 });
        const state = inspect().State; assert(state.ExitCode === 0 && !state.OOMKilled, 'fresh image did not drain cleanly');
        const databases = Object.keys(snapshot(data)).filter(file => /\.(sqlite|db)$/.test(file));
        assert.deepEqual(databases, ['data/db/cyder.sqlite'], 'configured SQLite path'); verifyDatabase(join(data, databases[0]));
        checks.push(`${command.length ? 'serve' : 'default'}: fresh 43/386, health/ready, exit0 drain`);
      } finally {
        // Only the container ID returned by this invocation is removed.
        run(['docker', 'rm', '--force', '--volumes', container]);
      }
    }
  } finally { rmSync(work, { recursive: true, force: true }); }
  const report = { image_id: imageId, checks, temporary_resources_removed: true };
  writeFileSync(join(output, 'result.json'), JSON.stringify(report, null, 2) + '\n', { mode: 0o600 }); console.log(JSON.stringify(report));
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try { await main(); } catch (error) { console.error(`image smoke failed: ${error.name}`); process.exitCode = 1; }
}
