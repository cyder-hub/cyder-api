import { spawnSync } from 'node:child_process';
import { readFileSync, statSync } from 'node:fs';
import { resolve } from 'node:path';
import { parseEnv } from 'node:util';

const configPath = 'docker-build.local.conf';
const proxyKeys = ['HTTP_PROXY', 'HTTPS_PROXY', 'NO_PROXY'];
const tagPattern = /^[\w][\w.-]{0,127}$/;

function imageName(tag) {
  if (tagPattern.test(tag)) return `cyder-api:${tag}`;
  const colon = tag.lastIndexOf(':');
  if (colon <= 0 || colon < tag.lastIndexOf('/') || tag.includes('@') || !tagPattern.test(tag.slice(colon + 1))) {
    throw new Error('Expected a tag or an image name with an explicit tag.');
  }
  return tag;
}

function localConfig() {
  let content;
  try {
    content = readFileSync(configPath, 'utf8');
  } catch (error) {
    if (error.code === 'ENOENT') return {};
    throw error;
  }
  const config = parseEnv(content);
  for (const key of Object.keys(config)) {
    if (![...proxyKeys, 'CARGO_SPARSE_INDEX', 'CARGO_VENDOR_DIR'].includes(key)) {
      throw new Error(`Unknown key ${key} in ${configPath}.`);
    }
  }
  return config;
}

function build(tag, symbols) {
  if (symbols) {
    const separator = tag.lastIndexOf(':');
    tag = tag.slice(0, separator) + '-symbols' + tag.slice(separator);
  }
  const config = localConfig();
  const proxy = Object.fromEntries(proxyKeys.filter(key => key in config).map(key => [key, config[key]]));
  const index = config.CARGO_SPARSE_INDEX;
  const vendor = config.CARGO_VENDOR_DIR;
  if (index && vendor) throw new Error(`Choose one of CARGO_SPARSE_INDEX and CARGO_VENDOR_DIR in ${configPath}.`);

  if (!index && !vendor) {
    const args = Object.keys(proxy).flatMap(key => ['--build-arg', key]);
    return spawnSync('docker', ['build', ...args, ...(symbols ? ['--target', 'symbols'] : []), '-t', tag, '.'], {
      env: { ...process.env, ...proxy }, stdio: 'inherit',
    });
  }

  const localTools = {
    context: '.', dockerfile: 'Dockerfile.local', target: vendor ? 'vendor' : 'registry',
    contexts: { 'production-tools': 'target:production-tools' },
  };
  if (vendor) {
    const directory = resolve(vendor);
    if (!statSync(directory).isDirectory()) throw new Error('CARGO_VENDOR_DIR must be a directory produced by cargo vendor.');
    localTools.contexts['vendor-source'] = directory;
  } else {
    const url = URL.parse(index);
    if (!url || !['http:', 'https:'].includes(url.protocol) || !url.pathname.endsWith('/') ||
        url.username || url.password || url.search || url.hash) {
      throw new Error('CARGO_SPARSE_INDEX requires a credential-free HTTP(S) index URL ending in /.');
    }
    localTools.args = { CARGO_SPARSE_INDEX: url.href };
  }

  // Only the Rust toolchain context changes. The image target executes the production Dockerfile.
  const plan = { target: {
    'production-tools': { context: '.', dockerfile: 'Dockerfile', target: 'rust-tools', args: proxy },
    'local-tools': localTools,
    image: { context: '.', dockerfile: 'Dockerfile', args: proxy, tags: [tag], contexts: { 'rust-tools': 'target:local-tools' }, ...(symbols && { target: 'symbols' }) },
  } };
  return spawnSync('docker', ['buildx', 'bake', '-f', '-', '--load', 'image'], {
    input: JSON.stringify(plan), stdio: ['pipe', 'inherit', 'inherit'],
  });
}

try {
  const symbols = process.argv.length === 4 && process.argv[3] === '--symbols';
  if (process.argv.length !== 3 && !symbols) throw new Error('Usage: node scripts/docker-build.mjs <tag> [--symbols]');
  const result = build(imageName(process.argv[2]), symbols);
  if (result.error) throw result.error;
  process.exitCode = result.status ?? 1;
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
