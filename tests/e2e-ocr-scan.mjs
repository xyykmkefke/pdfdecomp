#!/usr/bin/env node
// Scanned-page OCR + line-box edit E2E against a running preview server and CDP endpoint.
// Usage: node tests/e2e-ocr-scan.mjs [cdpPort] [baseUrl]
import fs from 'node:fs';
import path from 'node:path';

const port = Number(process.argv[2] || 9225);
const rawBaseUrl = process.argv[3] || 'http://127.0.0.1:4173';
const baseUrl = rawBaseUrl.startsWith('http') ? rawBaseUrl : `http://${rawBaseUrl}`;
const outDir = path.resolve('tests', 'e2e_out');
fs.mkdirSync(outDir, { recursive: true });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
const target =
  list.find((t) => t.type === 'page' && !t.url.startsWith('edge://') && !t.url.startsWith('chrome-extension://')) ||
  list.find((t) => t.type === 'page');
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
const send = (method, params = {}) =>
  new Promise((resolve, reject) => {
    const i = ++id;
    pending.set(i, { resolve, reject });
    ws.send(JSON.stringify({ id: i, method, params }));
  });
const evalJs = async (expression) => {
  const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true, userGesture: true });
  if (r.exceptionDetails) {
    throw new Error(r.exceptionDetails.text + ' ' + (r.exceptionDetails.exception?.description || ''));
  }
  return r.result?.value;
};
const waitFor = async (fn, label, timeoutMs = 12000) => {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    const v = await fn();
    if (v) return v;
    await sleep(150);
  }
  throw new Error(`timeout waiting for ${label}`);
};
const results = [];
const check = (name, ok, detail = '') => {
  results.push({ name, ok, detail });
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name}${detail ? ' — ' + detail : ''}`);
};

try {
  await send('Page.enable');
  await send('Runtime.enable');
  await send('Page.navigate', { url: `${baseUrl}/?src=/scan_01.pdf` });
  const summary = await waitFor(
    () => evalJs(`window.__pdfdecomp && window.__pdfdecomp.state().summary`),
    'scanned document summary',
  );
  check('open scanned page', summary.scanned_page_count > 0 && summary.page_count === 1, JSON.stringify(summary));
  const ocrButtonVisible = await evalJs(`!document.getElementById('btn-ocr').hidden`);
  check('ocr button visible', ocrButtonVisible === true);
  await evalJs(`document.getElementById('btn-ocr').click()`);
  const layer = await waitFor(
    () => evalJs(`(() => { const l = window.__pdfdecomp.ocrLayer(); return l && l.boxes && l.boxes.length ? { pageIndex: l.pageIndex, boxes: l.boxes.length, first: l.boxes[0] } : null; })()`),
    'ocr line layer',
    20000,
  );
  const ocrToast = await evalJs(`document.getElementById('toast')?.textContent || ''`);
  check('ocr finds line boxes', layer.boxes >= 5 && /OCR 识别到/.test(ocrToast), JSON.stringify({ boxes: layer.boxes, toast: ocrToast }));
  await send('Page.captureScreenshot', { format: 'png' }).then((shot) => {
    fs.writeFileSync(path.join(outDir, '17-ocr-scan-layer.png'), Buffer.from(shot.data, 'base64'));
  });

  const rect = await evalJs(`(() => { const d = window.__pdfdecomp; const l = d.ocrLayer(); return l ? d.ocrBoxRect(l.boxes[0]) : null; })()`);
  if (!rect) throw new Error('missing OCR box rect');
  const canvasRect = await evalJs(`(() => { const r = document.getElementById('canvas').getBoundingClientRect(); return { left: r.left, top: r.top }; })()`);
  const clickX = canvasRect.left + rect.x + rect.w / 2;
  const clickY = canvasRect.top + rect.y + rect.h / 2;
  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: clickX, y: clickY });
  await send('Input.dispatchMouseEvent', { type: 'mousePressed', x: clickX, y: clickY, button: 'left', clickCount: 1 });
  await send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: clickX, y: clickY, button: 'left', clickCount: 1 });
  const modal = await waitFor(
    () => evalJs(`(() => { const input = document.querySelector('.modal-input'); return input ? { value: input.value, title: document.querySelector('.modal-title')?.textContent || '' } : null; })()`),
    'ocr edit modal',
  );
  check('ocr box click opens edit prompt', !!modal && modal.value.length > 0 && modal.title.includes('修补并替换'), JSON.stringify(modal));
  await evalJs(`(() => {
    const input = document.querySelector('.modal-input');
    input.value = 'OCR TEST';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    document.querySelector('.modal-actions button.primary').click();
  })()`);
  const repaired = await waitFor(
    () => evalJs(`(() => { const t = document.getElementById('toast')?.textContent || ''; return t.includes('已修补扫描页') ? t : ''; })()`),
    'scanned page repair toast',
    20000,
  );
  const cleared = await evalJs(`window.__pdfdecomp.ocrLayer() === null`);
  check('ocr box edit repairs scan', /已修补扫描页/.test(repaired) && cleared === true, repaired);
  await send('Page.captureScreenshot', { format: 'png' }).then((shot) => {
    fs.writeFileSync(path.join(outDir, '18-ocr-scan-edited.png'), Buffer.from(shot.data, 'base64'));
  });
} catch (err) {
  check('ocr scan e2e run', false, err instanceof Error ? err.message : String(err));
}
const failed = results.filter((r) => !r.ok).length;
console.log(`\n${results.length - failed} passed, ${failed} failed`);
ws.close();
process.exit(failed ? 1 : 0);
