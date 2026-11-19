#!/usr/bin/env node
import { copyFile, mkdir, realpath } from 'node:fs/promises';
import { spawnSync } from 'node:child_process';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '../..');
const environment = join(root, '.tmp/connection-examples');
await mkdir(environment, { recursive: true, mode: 0o700 });
if (await realpath(environment) !== environment) throw new Error('verification environment must not traverse a symlink');
for (const name of ['package.json', 'package-lock.json']) {
  await copyFile(join(root, 'tests/connection-examples', name), join(environment, name));
}
for (const [program, args] of [
  ['npm', ['ci', '--ignore-scripts', '--prefix', environment]],
  ['python3', ['-m', 'venv', join(environment, '.venv')]],
  [join(environment, '.venv/bin/python'), ['-m', 'pip', 'install', '-r', join(root, 'tests/connection-examples/requirements.txt')]],
]) {
  const result = spawnSync(program, args, { cwd: root, stdio: 'inherit', timeout: 600_000 });
  if (result.error || result.status !== 0) throw new Error('connection example dependency setup failed');
}
