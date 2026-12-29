#!/usr/bin/env node
// Single-file HTML E2E against a running Edge CDP endpoint.
// Usage: node scripts/e2e-single.mjs [cdpPort] [htmlPath]
import fs from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const port = Number(process.argv[2] || 9225);
const htmlPath = path.resolve(process.argv[3] || 'release/paper_01.pdfdecomp.html');
const outDir = path.resolve('tests', 'e2e_out', 'single');
fs.mkdirSync(outDir, { recursive: true });
for (const f of fs.readdirSync(outDir)) fs.rmSync(path.join(outDir, f), { force: true });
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
  await send('Browser.setDownloadBehavior', { behavior: 'allow', downloadPath: outDir });
  await send('Page.navigate', { url: pathToFileURL(htmlPath).href });
  let summary = null;
  for (let i = 0; i < 120; i++) {
    await sleep(500);
    summary = await evalJs(`window.__pdfdecomp && window.__pdfdecomp.state().summary`).catch(() => null);
    if (summary?.page_count) break;
  }
  check('open single-file', summary?.page_count === 1 && summary?.editable_block_count > 0, JSON.stringify(summary));
  const backend = await evalJs(`window.__pdfdecomp.renderer.getBackend()`);
  check('renderer backend', backend === 'webgpu' || backend === 'canvas2d', backend);
  const pngLen = await evalJs(`(async () => { const b = await window.__pdfdecomp.wasm.render_page_png(0, 1); return b ? b.length : 0; })()`);
  check('hayro png', pngLen > 1000, `${pngLen} bytes`);
  await evalJs(`document.getElementById('btn-state').click()`);
  await sleep(1500);
  const downloads = fs.readdirSync(outDir);
  const jsonFile = downloads.find((f) => f.endsWith('.json'));
  let state = null;
  if (jsonFile) {
    const parsed = JSON.parse(fs.readFileSync(path.join(outDir, jsonFile), 'utf8'));
    state = { format: parsed.format, has_bundle: !!parsed.bundle, has_summary: !!parsed.summary, patch_history: parsed.patch_history?.length };
  }
  check('export state json', state?.format === 'pdfdecomp-state/v1' && state?.has_bundle && state?.has_summary, JSON.stringify(state));
  const shot = await send('Page.captureScreenshot', { format: 'png' });
  fs.writeFileSync(path.join(outDir, '..', '16-single-file.png'), Buffer.from(shot.data, 'base64'));
} catch (err) {
  check('single e2e run', false, err instanceof Error ? err.message : String(err));
}
const failed = results.filter((r) => !r.ok).length;
console.log(`\n${results.length - failed} passed, ${failed} failed`);
ws.close();
process.exit(failed ? 1 : 0);
