#!/usr/bin/env node
// Bridge reconnect E2E: open -> kill server -> reconnecting -> restart -> open.
// Requires preview server and Edge CDP endpoint.
// Usage: node scripts/e2e-bridge.mjs [cdpPort] [baseUrl] [bridgePort]
import { spawn } from 'node:child_process';
import path from 'node:path';

const port = Number(process.argv[2] || 9225);
const rawBaseUrl = process.argv[3] || 'http://127.0.0.1:4173';
const baseUrl = rawBaseUrl.startsWith('http') ? rawBaseUrl : `http://${rawBaseUrl}`;
const bridgePort = Number(process.argv[4] || 4181);
const root = process.cwd();
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function startBridge() {
  return spawn('python', ['scripts/bridge_server.py', '--port', String(bridgePort), '--token', 'secret'], {
    cwd: root,
    stdio: 'ignore',
  });
}
function killBridge(proc) {
  if (!proc || proc.killed) return;
  if (process.platform === 'win32') {
    spawn('taskkill', ['/PID', String(proc.pid), '/T', '/F'], { stdio: 'ignore' });
  } else {
    proc.kill('SIGKILL');
  }
}

const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
const target = list.find((t) => t.type === 'page' && !t.url.startsWith('edge://') && !t.url.startsWith('chrome-extension://')) || list.find((t) => t.type === 'page');
if (!target) throw new Error('no page target found');
const ws = new WebSocket(target.webSocketDebuggerUrl);
let id = 0;
const pending = new Map();
ws.addEventListener('message', (ev) => {
  const m = JSON.parse(ev.data);
  if (m.id && pending.has(m.id)) {
    const p = pending.get(m.id);
    pending.delete(m.id);
    m.error ? p.reject(new Error(JSON.stringify(m.error))) : p.resolve(m.result);
  }
});
await new Promise((r) => ws.addEventListener('open', r));
const send = (method, params = {}) => new Promise((resolve, reject) => {
  const i = ++id;
  pending.set(i, { resolve, reject });
  ws.send(JSON.stringify({ id: i, method, params }));
});
const evalJs = async (expression) => {
  const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw new Error(r.exceptionDetails.text);
  return r.result?.value;
};
const results = [];
const check = (name, ok, detail = '') => {
  results.push({ name, ok, detail });
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name}${detail ? ' — ' + detail : ''}`);
};
const waitStatus = async (expected, timeoutMs = 15000) => {
  const start = Date.now();
  let status = null;
  while (Date.now() - start < timeoutMs) {
    status = await evalJs(`window.__pdfdecomp && window.__pdfdecomp.state().bridgeStatus`).catch(() => null);
    if (status && status.state === expected) return status;
    await sleep(250);
  }
  return status;
};

let bridge = null;
try {
  await send('Page.enable');
  await send('Runtime.enable');
  bridge = startBridge();
  await sleep(1200);
  await send('Page.navigate', { url: `${baseUrl}/?src=/sample.pdf&bridge=127.0.0.1:${bridgePort}&token=secret` });
  const open1 = await waitStatus('open');
  check('bridge initial open', open1?.state === 'open', JSON.stringify(open1));
  killBridge(bridge);
  bridge = null;
  const reconnecting = await waitStatus('reconnecting', 10000);
  check('bridge reconnecting', reconnecting?.state === 'reconnecting', JSON.stringify(reconnecting));
  bridge = startBridge();
  await sleep(1200);
  const open2 = await waitStatus('open', 15000);
  check('bridge auto reconnect', open2?.state === 'open', JSON.stringify(open2));
  const manual = await evalJs(`(() => { window.__pdfdecomp.reconnectBridge(); return typeof window.__pdfdecomp.reconnectBridge; })()`);
  await sleep(800);
  const open3 = await waitStatus('open', 10000);
  check('bridge manual reconnect', manual === 'function' && open3?.state === 'open', JSON.stringify(open3));
} catch (err) {
  check('bridge e2e run', false, err instanceof Error ? err.message : String(err));
} finally {
  killBridge(bridge);
}
const failed = results.filter((r) => !r.ok).length;
console.log(`\n${results.length - failed} passed, ${failed} failed`);
ws.close();
process.exit(failed ? 1 : 0);
