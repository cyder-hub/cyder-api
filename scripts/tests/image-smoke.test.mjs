import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync, chmodSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { DatabaseSync } from 'node:sqlite';
import { config, snapshot, verifyDatabase, run } from '../image-smoke.mjs';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '../..');
function temporary(t) { mkdirSync(join(root, '.tmp'), { recursive: true }); const path = mkdtempSync(join(root, '.tmp/image-test-')); t.after(() => rmSync(path, { recursive: true, force: true })); return path; }

test('offline snapshot detects content and permission changes', t => {
  const path = temporary(t), file = join(path, 'config.yaml'); writeFileSync(file, config(), { mode: 0o600 });
  const before = snapshot(path); assert.deepEqual(snapshot(path), before);
  writeFileSync(file, config()); assert.notDeepEqual(snapshot(path), before);
  const content = snapshot(path); chmodSync(file, 0o644); assert.notDeepEqual(snapshot(path), content);
});

test('image database verification reads the actual migrated 43/386 schema and rejects altered schemas', t => {
  const path = join(temporary(t), 'fresh.sqlite');
  const db = new DatabaseSync(path);
  const migrations = join(root, 'crates/database/migrations/sqlite');
  db.exec("CREATE TABLE __diesel_schema_migrations (version TEXT NOT NULL)");
  const register = db.prepare("INSERT INTO __diesel_schema_migrations VALUES (?)");
  for (const directory of readdirSync(migrations).sort()) {
    db.exec(readFileSync(join(migrations, directory, 'up.sql'), 'utf8'));
    register.run(directory.split('_', 1)[0].replaceAll('-', ''));
  }
  db.close(); verifyDatabase(path);
  const altered = new DatabaseSync(path); altered.exec('CREATE TABLE unexpected (id INTEGER)'); altered.close();
  assert.throws(() => verifyDatabase(path), /business table count/);
});

test('image command failures do not reveal command arguments or subprocess output', () => {
  assert.throws(() => run([process.execPath, '-e', 'console.error("private-secret");process.exit(7)']), error => !error.message.includes('private-secret') && error.message.includes('expected status 0'));
  assert.equal(run([process.execPath, '-e', 'process.exit(2)'], { expected: 2 }).length, 0);
});
