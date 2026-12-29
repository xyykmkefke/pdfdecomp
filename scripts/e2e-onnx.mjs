#!/usr/bin/env node
// ONNX layout E2E against a running preview server and Edge CDP endpoint.
// Usage: node scripts/e2e-onnx.mjs [cdpPort] [baseUrl] [modelPath]
import fs from 'node:fs';
import path from 'node:path';

const port = Number(process.argv[2] || 9225);
const rawBaseUrl = process.argv[3] || 'http://127.0.0.1:4173';
const baseUrl = rawBaseUrl.startsWith('http') ? rawBaseUrl : `http://${rawBaseUrl}`;
const modelPath = process.argv[4] || '/models/doclayout_yolo_docstructbench_imgsz1024.onnx';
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
  const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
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
  const url = `${baseUrl}/?src=/sample.pdf&layoutModel=${encodeURIComponent(modelPath)}`;
  await send('Page.navigate', { url });
  let summary = null;
  for (let i = 0; i < 120; i++) {
    await sleep(500);
    summary = await evalJs(`window.__pdfdecomp && window.__pdfdecomp.state().summary`).catch(() => null);
    if (summary?.page_count) break;
  }
  check('open document', summary?.page_count === 1 && summary?.editable_block_count > 0, JSON.stringify(summary));
  let status = null;
  for (let i = 0; i < 120; i++) {
    status = await evalJs(`window.__pdfdecomp.state().layoutStatus || null`).catch(() => null);
    if (status && (status.used || status.reason)) break;
    await sleep(500);
  }
  const detections = await evalJs(`window.__pdfdecomp.state().layoutDetections || {}`);
  const detectionCount = Array.isArray(detections)
    ? detections.length
    : Object.values(detections || {}).reduce((n, list) => n + (Array.isArray(list) ? list.length : 0), 0);
  check('onnx layout used', status?.used === true, JSON.stringify(status));
  check('onnx detections', detectionCount > 0, `count=${detectionCount}`);
  const pngLen = await evalJs(`(async () => { const b = await window.__pdfdecomp.wasm.render_page_png(0, 1); return b ? b.length : 0; })()`);
  check('hayro png', pngLen > 1000, `${pngLen} bytes`);
  const overlay = await evalJs(`(() => { const c = document.getElementById('layout-overlay'); if (!c) return null; const ctx = c.getContext('2d'); const d = ctx.getImageData(0,0,c.width,c.height).data; let n=0; for (let i=3;i<d.length;i+=4) if (d[i]>0) n++; return {w:c.width,h:c.height,alphaPixels:n}; })()`);
  check('overlay drawn', !!overlay && overlay.alphaPixels > 0, JSON.stringify(overlay));
  const shot = await send('Page.captureScreenshot', { format: 'png' });
  fs.writeFileSync(path.join(outDir, '15-onnx-final.png'), Buffer.from(shot.data, 'base64'));
} catch (err) {
  check('onnx e2e run', false, err instanceof Error ? err.message : String(err));
}
const failed = results.filter((r) => !r.ok).length;
console.log(`\n${results.length - failed} passed, ${failed} failed`);
ws.close();
process.exit(failed ? 1 : 0);
