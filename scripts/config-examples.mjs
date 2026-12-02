import { execFileSync } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const root = new URL('../', import.meta.url);
const check = process.argv[2] === '--check';
const binary = check ? process.argv[3] : undefined;
if (process.argv.length > (check ? 4 : 2)) throw new Error('Usage: node scripts/config-examples.mjs [--check [binary]]');

function example(...args) {
  const prefix = binary ? [] : ['run', '--quiet', '--locked', '-p', 'cyder-api', '--bin', 'cyder-api', '--'];
  return execFileSync(binary ?? 'cargo', [...prefix, 'config', 'example', ...args], {
    cwd: fileURLToPath(root), encoding: 'utf8',
  });
}

const minimal = example();
const fullDeployment = minimal.replace(/^db_url: .*$/m,
  'db_url: postgres://cyder-api:REPLACE_WITH_POSTGRES_PASSWORD@postgres:5432/cyder-api') + `
# Compose full layout. Replace each dependency password with its value from .env.
redis:
  url: redis://default:REPLACE_WITH_REDIS_PASSWORD@redis:6379/0
request_artifact:
  backend:
    type: S3
    endpoint_url: http://minio:9000
    region: us-east-1
    bucket: cyder-api
    access_key_id: cyder-api
    secret_access_key: REPLACE_WITH_MINIO_ROOT_PASSWORD
cache:
  catalog:
    backend: redis
runtime_state:
  backend: redis
  fallback_to_memory: false
`;

for (const [name, contents] of [
  ['config.example.yaml', minimal],
  ['config.example.full.yaml', example('--full')],
  ['deploy/minimal/config.example.yaml', minimal],
  ['deploy/full/config.example.yaml', fullDeployment],
]) {
  const path = new URL(name, root);
  if (check) {
    if (readFileSync(path, 'utf8') !== contents) throw new Error(`Regenerate ${name} with node scripts/config-examples.mjs`);
  } else {
    writeFileSync(path, contents);
  }
}
