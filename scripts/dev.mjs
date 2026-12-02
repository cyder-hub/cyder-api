// Run from the repository root through `just dev`.
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { createServer } from 'node:net';
import { resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { text } from 'node:stream/consumers';

const env = { ...process.env, CYDER_CONFIG_PATH: resolve(process.env.CYDER_CONFIG_PATH || 'config.yaml') };
const cargo = ['run', '--locked', '-p', 'cyder-api', '--bin', 'cyder-api', '--'];
const children = new Set();
const publicSocket = createServer(socket => socket.destroy());
let stopping = false;

function stop(code) {
  if (stopping) return;
  stopping = true;
  process.exitCode = code;
  if (publicSocket.listening) publicSocket.close();
  for (const child of children) {
    if (!child.pid) continue;
    try {
      process.kill(-child.pid, 'SIGTERM');
    } catch (error) {
      if (error.code !== 'ESRCH') throw error;
    }
  }
}

function launch(command, args, options) {
  const child = spawn(command, args, { detached: true, stdio: 'inherit', ...options });
  children.add(child);
  child.once('close', () => children.delete(child));
  child.once('error', error => {
    console.error(error.message);
    stop(1);
  });
  return child;
}

async function dev() {
  const check = launch('cargo', [...cargo, 'check', 'config', '--format=json'], {
    env, stdio: ['ignore', 'pipe', 'inherit'],
  });
  const [output, [code]] = await Promise.all([text(check.stdout), once(check, 'close')]);
  if (stopping) return;
  if (code !== 0) {
    if (output) process.stderr.write(output);
    stop(code ?? 1);
    return;
  }

  const { host, port } = JSON.parse(output).effective_config;
  // Reserve the public port before opening the database or asking the OS for a backend port.
  publicSocket.listen({ host, port, exclusive: true });
  await once(publicSocket, 'listening');
  if (stopping) {
    publicSocket.close();
    return;
  }
  const publicPort = publicSocket.address().port;
  const backend = launch('cargo', [...cargo, 'serve'], {
    env: { ...env, CYDER_HOST: '127.0.0.1', CYDER_PORT: '0' },
    stdio: ['ignore', 'inherit', 'pipe'],
  });
  backend.once('close', code => stop(code ?? 1));
  for await (const line of createInterface({ input: backend.stderr })) {
    console.error(line);
    const bound = /^Listening on http:\/\/127\.0\.0\.1:(\d+)$/.exec(line);
    if (!bound || !publicSocket.listening || stopping) continue;
    await new Promise(done => publicSocket.close(done));
    if (stopping) return;
    const vite = launch(process.execPath, ['node_modules/vite/bin/vite.js', '--host', host, '--port', String(publicPort)], {
      cwd: 'front',
      env: { ...env, CYDER_DEV_BACKEND_PORT: bound[1] },
    });
    vite.once('close', code => stop(code ?? 1));
  }
}

process.on('SIGINT', () => stop(130));
process.on('SIGTERM', () => stop(143));
try {
  await dev();
} catch (error) {
  console.error(error.message);
  stop(1);
}
