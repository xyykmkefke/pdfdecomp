#!/usr/bin/env node
// Edge extension E2E: PDF redirect, viewer render, options DNR toggle.
// Usage: node scripts/e2e-extension.mjs [cdpPort] [httpPort] [extensionId]
import fs from 'node:fs';
import path from 'node:path';

const port = Number(process.argv[2] || 9224);
const httpPort = Number(process.argv[3] || 4180);
const extId = process.argv[4] || 'nhapjaaghpgjnhgjpkjmdoopcknljkfn';
const outDir = path.resolve('tests', 'e2e_out');
fs.mkdirSync(outDir, { recursive: true });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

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
  const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true, userGesture: true });
  if (r.exceptionDetails) throw new Error(r.exceptionDetails.text + ' ' + (r.exceptionDetails.exception?.description || ''));
  return r.result?.value;
};
const results = [];
const check = (name, ok, detail = '') => {
  results.push({ name, ok, detail });
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name}${detail ? ' — ' + detail : ''}`);
};

try {
  await send('Page.enable');
  await send('Runtime.enable');
  await send('Page.navigate', { url: `http://127.0.0.1:${httpPort}/paper_01.pdf` });
  await sleep(2500);
  let url = await evalJs('location.href');
  if (!url.includes('viewer.html')) {
    await send('Page.navigate', { url: `http://127.0.0.1:${httpPort}/paper_01.pdf` });
    await sleep(2500);
    url = await evalJs('location.href');
  }
  check('redirect to viewer', url.includes('viewer.html?src='), url);
  let summary = null;
  for (let i = 0; i < 80; i++) {
    await sleep(500);
    summary = await evalJs(`window.__pdfdecomp && window.__pdfdecomp.state().summary`).catch(() => null);
    if (summary?.page_count) break;
  }
  check('viewer opened document', summary?.page_count === 1 && summary?.editable_block_count > 0, JSON.stringify(summary));
  const backend = await evalJs(`window.__pdfdecomp.renderer.getBackend()`);
  check('viewer backend', backend === 'webgpu' || backend === 'canvas2d', backend);
  const pngLen = await evalJs(`(async () => { const b = await window.__pdfdecomp.wasm.render_page_png(0, 1); return b ? b.length : 0; })()`);
  check('viewer hayro png', pngLen > 1000, `${pngLen} bytes`);
  const shot = await send('Page.captureScreenshot', { format: 'png' });
  fs.writeFileSync(path.join(outDir, '06-edge-extension.png'), Buffer.from(shot.data, 'base64'));

  await send('Page.navigate', { url: `chrome-extension://${extId}/options.html` });
  await sleep(1200);
  const waitRules = async (expected) => evalJs(`(async () => {
    const deadline = Date.now() + 5000;
    let rules = [];
    while (Date.now() < deadline) {
      rules = await chrome.declarativeNetRequest.getDynamicRules();
      if (rules.length === ${expected}) break;
      await new Promise((r) => setTimeout(r, 100));
    }
    return rules.length;
  })()`);
  await evalJs(`(() => { const el = document.getElementById('redirect'); el.checked = false; document.getElementById('save').click(); })()`);
  const dnrOff = await waitRules(0);
  check('options disable DNR', dnrOff === 0, `rules=${dnrOff}`);
  await evalJs(`(() => { const el = document.getElementById('redirect'); el.checked = true; document.getElementById('save').click(); })()`);
  const dnrOn = await waitRules(1);
  check('options enable DNR', dnrOn === 1, `rules=${dnrOn}`);
  const bridgeConfig = await evalJs(`(async () => {
    document.getElementById('bridgeUrl').value = 'ws://127.0.0.1:4181/bridge';
    document.getElementById('bridgeUri').value = 'lineagefs://file/demo/paper_01.pdf';
    document.getElementById('bridgeToken').value = 'local-secret';
    document.getElementById('save').click();
    await new Promise((r) => setTimeout(r, 500));
    const sync = await chrome.storage.sync.get(['bridgeUrl', 'bridgeUri']);
    const local = await chrome.storage.local.get(['bridgeToken']);
    return { sync, local };
  })()`);
  check(
    'options bridge config',
    bridgeConfig?.sync?.bridgeUrl === 'ws://127.0.0.1:4181/bridge' &&
      bridgeConfig?.sync?.bridgeUri === 'lineagefs://file/demo/paper_01.pdf' &&
      bridgeConfig?.local?.bridgeToken === 'local-secret',
    JSON.stringify(bridgeConfig),
  );
  const shot2 = await send('Page.captureScreenshot', { format: 'png' });
  fs.writeFileSync(path.join(outDir, '07-extension-options.png'), Buffer.from(shot2.data, 'base64'));
} catch (err) {
  check('extension e2e run', false, err instanceof Error ? err.message : String(err));
}
const failed = results.filter((r) => !r.ok).length;
console.log(`\n${results.length - failed} passed, ${failed} failed`);
ws.close();
process.exit(failed ? 1 : 0);
