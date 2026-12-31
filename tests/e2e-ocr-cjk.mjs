#!/usr/bin/env node
// Browser WASM CJK OCR E2E against a running preview server and Edge CDP endpoint.
// Usage: node tests/e2e-ocr-cjk.mjs [cdpPort] [baseUrl] [pngPath]
import fs from 'node:fs';
import path from 'node:path';

const port = Number(process.argv[2] || 9225);
const rawBaseUrl = process.argv[3] || 'http://127.0.0.1:4173';
const baseUrl = rawBaseUrl.startsWith('http') ? rawBaseUrl : `http://${rawBaseUrl}`;
const pngPath = process.argv[4] || path.resolve('tests', 'e2e_out', 'ocr_cjk_sample.png');
const expected = '这是一段中文识别样例，包含标点符号。';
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
const results = [];
const check = (name, ok, detail = '') => {
  results.push({ name, ok, detail });
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name}${detail ? ' — ' + detail : ''}`);
};

try {
  await send('Page.enable');
  await send('Runtime.enable');
  const url = `${baseUrl}/?src=/sample.pdf`;
  await send('Page.navigate', { url });
  let ready = false;
  for (let i = 0; i < 120; i++) {
    await sleep(250);
    ready = await evalJs(`!!(window.__pdfdecomp && window.__pdfdecomp.wasm)`).catch(() => false);
    if (ready) break;
  }
  check('web wasm ready', ready === true);
  const b64 = fs.readFileSync(pngPath).toString('base64');
  const result = await evalJs(`(() => {
    const raw = atob(${JSON.stringify(b64)});
    const bytes = new Uint8Array(raw.length);
    for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
    const boxes = JSON.parse(window.__pdfdecomp.wasm.ocr_png(bytes, 48));
    const confidences = boxes.map((b) => b.confidence);
    return {
      text: boxes.map((b) => b.text).join(''),
      boxes: boxes.length,
      minConfidence: Math.min(...confidences),
      meanConfidence: confidences.reduce((sum, c) => sum + c, 0) / confidences.length,
    };
  })()`);
  check('ocr_png returns Chinese boxes', result.boxes >= 16, `boxes=${result.boxes}`);
  check('ocr_png recognizes Chinese sentence', result.text === expected, result.text);
  check(
    'ocr_png reports glyph confidence',
    Number.isFinite(result.minConfidence) && result.minConfidence > 0.5 && result.meanConfidence > 0.8,
    `min=${result.minConfidence?.toFixed(3)} mean=${result.meanConfidence?.toFixed(3)}`,
  );
  const shot = await send('Page.captureScreenshot', { format: 'png' });
  fs.writeFileSync(path.join(outDir, '16-ocr-cjk.png'), Buffer.from(shot.data, 'base64'));
} catch (err) {
  check('ocr cjk e2e run', false, err instanceof Error ? err.message : String(err));
}
const failed = results.filter((r) => !r.ok).length;
console.log(`\n${results.length - failed} passed, ${failed} failed`);
ws.close();
process.exit(failed ? 1 : 0);
