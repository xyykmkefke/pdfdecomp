#!/usr/bin/env node
// Scanned-page OCR + line-box edit E2E against a running preview server and CDP endpoint.
// Usage: node tests/e2e-ocr-scan.mjs [cdpPort] [baseUrl]
import fs from 'node:fs';
import path from 'node:path';

const port = Number(process.argv[2] || 9225);
const rawBaseUrl = process.argv[3] || 'http://127.0.0.1:4173';
const baseUrl = rawBaseUrl.startsWith('http') ? rawBaseUrl : `http://${rawBaseUrl}`;
const cjkSrc = process.argv[4] || '';
const batchSrc = process.argv[5] || '';
const lowConfSrc = process.argv[6] || '';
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
  const afterOcrSummary = await evalJs(`window.__pdfdecomp.state().summary`);
  check(
    'ocr finds line boxes with confidence and writes text layer',
    layer.boxes >= 5 &&
      /OCR 识别到/.test(ocrToast) &&
      ocrToast.includes('可搜索文本层') &&
      typeof layer.first.confidence === 'number' &&
      layer.first.confidence > 0 &&
      afterOcrSummary.source_bytes_len > summary.source_bytes_len,
    JSON.stringify({
      boxes: layer.boxes,
      confidence: layer.first.confidence,
      bytesBefore: summary.source_bytes_len,
      bytesAfter: afterOcrSummary.source_bytes_len,
      toast: ocrToast,
    }),
  );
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
  check(
    'ocr box click opens edit prompt with confidence',
    !!modal && modal.value.length > 0 && modal.title.includes('修补并替换') && modal.title.includes('置信度'),
    JSON.stringify(modal),
  );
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
  check(
    'ocr box edit repairs scan and updates text layer',
    /已修补扫描页/.test(repaired) && repaired.includes('已更新可搜索文本层') && cleared === true,
    repaired,
  );
  await send('Page.captureScreenshot', { format: 'png' }).then((shot) => {
    fs.writeFileSync(path.join(outDir, '18-ocr-scan-edited.png'), Buffer.from(shot.data, 'base64'));
  });

  if (cjkSrc) {
    await send('Page.navigate', { url: `${baseUrl}/?src=${encodeURIComponent(cjkSrc)}` });
    const cjkSummary = await waitFor(
      () => evalJs(`window.__pdfdecomp && window.__pdfdecomp.state().summary`),
      'Chinese scanned document summary',
    );
    check(
      'open Chinese scanned page',
      cjkSummary.scanned_page_count > 0 && cjkSummary.page_count === 1,
      JSON.stringify(cjkSummary),
    );
    await evalJs(`document.getElementById('btn-ocr').click()`);
    const cjkLayer = await waitFor(
      () => evalJs(`(() => { const l = window.__pdfdecomp.ocrLayer(); return l && l.boxes && l.boxes.length >= 2 ? { pageIndex: l.pageIndex, boxes: l.boxes } : null; })()`),
      'Chinese OCR line layer',
      25000,
    );
    const cjkTexts = cjkLayer.boxes.map((b) => b.text);
    const cjkToast = await evalJs(`document.getElementById('toast')?.textContent || ''`);
    const cjkAfterOcr = await evalJs(`window.__pdfdecomp.state().summary`);
    check(
      'Chinese OCR finds line boxes with confidence and writes text layer',
      cjkTexts.some((t) => t.includes('中文扫描页面修补测试')) &&
        cjkTexts.some((t) => t.includes('第二行中文识别内容')) &&
        cjkLayer.boxes.every((b) => typeof b.confidence === 'number' && b.confidence > 0.5) &&
        cjkToast.includes('可搜索文本层') &&
        cjkAfterOcr.source_bytes_len > cjkSummary.source_bytes_len,
      JSON.stringify({
        boxes: cjkLayer.boxes.length,
        texts: cjkTexts,
        confidences: cjkLayer.boxes.map((b) => Number(b.confidence?.toFixed(2))),
        bytesBefore: cjkSummary.source_bytes_len,
        bytesAfter: cjkAfterOcr.source_bytes_len,
        toast: cjkToast,
      }),
    );
    await send('Page.captureScreenshot', { format: 'png' }).then((shot) => {
      fs.writeFileSync(path.join(outDir, '19-ocr-scan-cjk-layer.png'), Buffer.from(shot.data, 'base64'));
    });
    const targetBox = cjkLayer.boxes.find((b) => b.text.includes('中文扫描')) || cjkLayer.boxes[0];
    const cjkRect = await evalJs(`(() => { const d = window.__pdfdecomp; return d.ocrBoxRect(${JSON.stringify(targetBox)}); })()`);
    if (!cjkRect) throw new Error('missing Chinese OCR box rect');
    const cjkCanvasRect = await evalJs(`(() => { const r = document.getElementById('canvas').getBoundingClientRect(); return { left: r.left, top: r.top }; })()`);
    const cjkClickX = cjkCanvasRect.left + cjkRect.x + cjkRect.w / 2;
    const cjkClickY = cjkCanvasRect.top + cjkRect.y + cjkRect.h / 2;
    await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: cjkClickX, y: cjkClickY });
    await send('Input.dispatchMouseEvent', { type: 'mousePressed', x: cjkClickX, y: cjkClickY, button: 'left', clickCount: 1 });
    await send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: cjkClickX, y: cjkClickY, button: 'left', clickCount: 1 });
    const cjkModal = await waitFor(
      () => evalJs(`(() => { const input = document.querySelector('.modal-input'); return input ? { value: input.value, title: document.querySelector('.modal-title')?.textContent || '' } : null; })()`),
      'Chinese OCR edit modal',
    );
    check(
      'Chinese OCR box click opens edit prompt with confidence',
      !!cjkModal && cjkModal.value.includes('中文扫描') && cjkModal.title.includes('置信度'),
      JSON.stringify(cjkModal),
    );
    await evalJs(`(() => {
      const input = document.querySelector('.modal-input');
      input.value = '中文修补测试';
      input.dispatchEvent(new Event('input', { bubbles: true }));
      document.querySelector('.modal-actions button.primary').click();
    })()`);
    const cjkRepaired = await waitFor(
      () => evalJs(`(() => { const t = document.getElementById('toast')?.textContent || ''; return t.includes('已修补扫描页') ? t : ''; })()`),
      'Chinese scanned page repair toast',
      25000,
    );
    const cjkCleared = await evalJs(`window.__pdfdecomp.ocrLayer() === null`);
    check(
      'Chinese OCR box edit repairs scan and updates text layer',
      /已修补扫描页/.test(cjkRepaired) && cjkRepaired.includes('已更新可搜索文本层') && cjkCleared === true,
      cjkRepaired,
    );
    await send('Page.captureScreenshot', { format: 'png' }).then((shot) => {
      fs.writeFileSync(path.join(outDir, '20-ocr-scan-cjk-edited.png'), Buffer.from(shot.data, 'base64'));
    });

    await evalJs(`document.getElementById('btn-ocr').click()`);
    const cjkLayer2 = await waitFor(
      () => evalJs(`(() => { const l = window.__pdfdecomp.ocrLayer(); return l && l.boxes && l.boxes.length >= 2 ? l : null; })()`),
      'second Chinese OCR line layer',
      25000,
    );
    const secondBox = cjkLayer2.boxes.find((b) => b.text.includes('第二行中文识别内容')) || cjkLayer2.boxes[1];
    const secondRect = await evalJs(`(() => { const d = window.__pdfdecomp; return d.ocrBoxRect(${JSON.stringify(secondBox)}); })()`);
    if (!secondRect) throw new Error('missing second Chinese OCR box rect');
    const secondCanvasRect = await evalJs(`(() => { const r = document.getElementById('canvas').getBoundingClientRect(); return { left: r.left, top: r.top }; })()`);
    const secondX = secondCanvasRect.left + secondRect.x + secondRect.w / 2;
    const secondY = secondCanvasRect.top + secondRect.y + secondRect.h / 2;
    await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: secondX, y: secondY });
    await send('Input.dispatchMouseEvent', { type: 'mousePressed', x: secondX, y: secondY, button: 'left', clickCount: 1 });
    await send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: secondX, y: secondY, button: 'left', clickCount: 1 });
    await waitFor(
      () => evalJs(`!!document.querySelector('.modal-input')`),
      'second Chinese OCR edit modal',
    );
    await evalJs(`(() => {
      const input = document.querySelector('.modal-input');
      input.value = '第二行中文修补';
      input.dispatchEvent(new Event('input', { bubbles: true }));
      document.querySelector('.modal-actions button.primary').click();
    })()`);
    const cjkRepaired2 = await waitFor(
      () => evalJs(`(() => { const t = document.getElementById('toast')?.textContent || ''; return t.includes('已修补扫描页') ? t : ''; })()`),
      'second Chinese scanned page repair toast',
      25000,
    );
    const cjkCleared2 = await evalJs(`window.__pdfdecomp.ocrLayer() === null`);
    check(
      'Chinese two-line repair updates text layer',
      /已修补扫描页/.test(cjkRepaired2) && cjkRepaired2.includes('已更新可搜索文本层') && cjkCleared2 === true,
      cjkRepaired2,
    );
    const repairedB64 = await evalJs(`(() => {
      const bytes = window.__pdfdecomp.wasm.get_source_bytes();
      let raw = '';
      for (let i = 0; i < bytes.length; i += 0x8000) raw += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
      return btoa(raw);
    })()`);
    const repairedPdf = path.join(outDir, 'scan_cjk_repaired.pdf');
    fs.writeFileSync(repairedPdf, Buffer.from(repairedB64, 'base64'));
    check(
      'Chinese two-line repair exports PDF',
      repairedB64.length > 1000 && fs.readFileSync(repairedPdf).subarray(0, 5).toString() === '%PDF-',
      `bytes=${fs.statSync(repairedPdf).size}`,
    );
    const pageText = await evalJs(`window.__pdfdecomp.pageText(0)`);
    const docText = await evalJs(`window.__pdfdecomp.documentText()`);
    check(
      'in-app text extraction includes repaired OCR lines',
      pageText.includes('中文修补测试') &&
        pageText.includes('第二行中文修补') &&
        pageText.includes('PdfDecomp 2026') &&
        docText.includes('--- 第 1 页 ---') &&
        docText.includes('第二行中文修补'),
      JSON.stringify({ pageText }),
    );
    await evalJs(`(() => {
      const input = document.getElementById('search-input');
      input.value = '第二行中文修补';
      input.dispatchEvent(new Event('input', { bubbles: true }));
      document.getElementById('btn-search').click();
    })()`);
    const searchToast = await waitFor(
      () => evalJs(`(() => { const t = document.getElementById('toast')?.textContent || ''; return t.includes('找到') ? t : ''; })()`),
      'search toast',
    );
    const searchState = await evalJs(`window.__pdfdecomp.searchState()`);
    check(
      'in-app search finds repaired text',
      /找到 1 处匹配/.test(searchToast) &&
        searchToast.includes('第 1 页') &&
        searchState?.matches === 1 &&
        searchState?.activeIndex === 0 &&
        searchState?.highlights === 1 &&
        searchState?.activePage === 0,
      JSON.stringify({ searchToast, searchState }),
    );
    await evalJs(`(() => {
      const input = document.getElementById('search-input');
      input.value = '中文';
      document.getElementById('btn-search').click();
    })()`);
    const multiToast = await waitFor(
      () => evalJs(`(() => { const t = document.getElementById('toast')?.textContent || ''; return t.includes('找到 2 处匹配') ? t : ''; })()`),
      'multi-match search toast',
    );
    const multiState = await evalJs(`window.__pdfdecomp.searchState()`);
    check(
      'search reports multiple matches with highlights',
      multiToast.includes('第 1/2 处') &&
        multiState?.matches === 2 &&
        multiState?.activeIndex === 0 &&
        multiState?.highlights === 2,
      JSON.stringify({ multiToast, multiState }),
    );
    await evalJs(`(() => {
      const input = document.getElementById('search-input');
      input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    })()`);
    const nextToast = await waitFor(
      () => evalJs(`(() => { const t = document.getElementById('toast')?.textContent || ''; return t.includes('第 2/2 处') ? t : ''; })()`),
      'search next match toast',
    );
    const nextState = await evalJs(`window.__pdfdecomp.searchState()`);
    check(
      'Enter advances to the next match',
      nextToast.includes('第 2/2 处') && nextState?.activeIndex === 1 && nextState?.highlights === 2,
      JSON.stringify({ nextToast, nextState }),
    );
    await evalJs(`(() => {
      const input = document.getElementById('search-input');
      input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', shiftKey: true, bubbles: true }));
    })()`);
    const prevToast = await waitFor(
      () => evalJs(`(() => { const t = document.getElementById('toast')?.textContent || ''; return t.includes('第 1/2 处') ? t : ''; })()`),
      'search previous match toast',
    );
    const prevState = await evalJs(`window.__pdfdecomp.searchState()`);
    check(
      'Shift+Enter goes to the previous match',
      prevToast.includes('第 1/2 处') && prevState?.activeIndex === 0,
      JSON.stringify({ prevToast, prevState }),
    );
    await evalJs(`(() => {
      const input = document.getElementById('search-input');
      input.value = '不存在的文本';
      input.dispatchEvent(new Event('input', { bubbles: true }));
      document.getElementById('btn-search').click();
    })()`);
    const missToast = await waitFor(
      () => evalJs(`(() => { const t = document.getElementById('toast')?.textContent || ''; return t.includes('未找到') ? t : ''; })()`),
      'search miss toast',
    );
    const missState = await evalJs(`window.__pdfdecomp.searchState()`);
    check(
      'in-app search reports misses and clears highlights',
      missToast.includes('未找到匹配文本') && missState === null,
      JSON.stringify({ missToast, missState }),
    );
    await evalJs(`document.getElementById('btn-copy-text').click()`);
    const copyToast = await waitFor(
      () => evalJs(`(() => { const t = document.getElementById('toast')?.textContent || ''; return /已复制|复制失败/.test(t) ? t : ''; })()`),
      'copy text toast',
    );
    check('copy current page text', copyToast.includes('已复制第 1 页文本'), copyToast);
    await evalJs(`document.getElementById('btn-export-text').click()`);
    const exportToast = await waitFor(
      () => evalJs(`(() => { const t = document.getElementById('toast')?.textContent || ''; return t.includes('已导出全文文本') ? t : ''; })()`),
      'export text toast',
    );
    check('export document text', /已导出全文文本（\d+ 字符）/.test(exportToast), exportToast);
  }

  if (batchSrc) {
    await send('Page.navigate', { url: `${baseUrl}/?src=${encodeURIComponent(batchSrc)}` });
    const batchSummary = await waitFor(
      () => evalJs(`window.__pdfdecomp && window.__pdfdecomp.state().summary`),
      'batch scanned document summary',
    );
    const batchButtonVisible = await evalJs(`!document.getElementById('btn-ocr-all').hidden`);
    check(
      'open multi-page scanned PDF with batch OCR button',
      batchSummary.page_count === 2 &&
        batchSummary.scanned_page_count === 2 &&
        batchButtonVisible === true,
      JSON.stringify(batchSummary),
    );
    await evalJs(`document.getElementById('btn-ocr-all').click()`);
    const batchToast = await waitFor(
      () => evalJs(`(() => { const t = document.getElementById('toast')?.textContent || ''; return t.includes('批量 OCR 完成') ? t : ''; })()`),
      'batch OCR toast',
      45000,
    );
    const batchAfter = await evalJs(`window.__pdfdecomp.state().summary`);
    const batchLayer = await evalJs(`window.__pdfdecomp.ocrLayer()`);
    check(
      'batch OCR writes searchable text layers for all scanned pages',
      /批量 OCR 完成 2\/2 页/.test(batchToast) &&
        batchAfter.source_bytes_len > batchSummary.source_bytes_len &&
        batchLayer &&
        batchLayer.boxes.length >= 2,
      JSON.stringify({
        toast: batchToast,
        bytesBefore: batchSummary.source_bytes_len,
        bytesAfter: batchAfter.source_bytes_len,
        layerBoxes: batchLayer ? batchLayer.boxes.length : 0,
      }),
    );
    await send('Page.captureScreenshot', { format: 'png' }).then((shot) => {
      fs.writeFileSync(path.join(outDir, '21-ocr-batch.png'), Buffer.from(shot.data, 'base64'));
    });
  }

  if (lowConfSrc) {
    await send('Page.navigate', { url: `${baseUrl}/?src=${encodeURIComponent(lowConfSrc)}` });
    const lowSummary = await waitFor(
      () => evalJs(`window.__pdfdecomp && window.__pdfdecomp.state().summary`),
      'low-confidence scanned document summary',
    );
    await evalJs(`document.getElementById('btn-ocr').click()`);
    const lowLayer = await waitFor(
      () => evalJs(`(() => { const l = window.__pdfdecomp.ocrLayer(); return l && l.boxes && l.boxes.length ? l : null; })()`),
      'low-confidence OCR layer',
      25000,
    );
    const lowToast = await evalJs(`document.getElementById('toast')?.textContent || ''`);
    const lowBoxes = lowLayer.boxes.filter((b) => typeof b.confidence === 'number' && b.confidence < 0.72);
    check(
      'low-confidence OCR highlights and reports low lines',
      lowSummary.scanned_page_count > 0 &&
        lowBoxes.length >= 1 &&
        lowToast.includes('低置信度') &&
        lowToast.includes('橙色框') &&
        lowToast.includes('可搜索文本层'),
      JSON.stringify({
        boxes: lowLayer.boxes.length,
        lowBoxes: lowBoxes.length,
        confidences: lowLayer.boxes.map((b) => Number(b.confidence?.toFixed(2))),
        toast: lowToast,
      }),
    );
    await send('Page.captureScreenshot', { format: 'png' }).then((shot) => {
      fs.writeFileSync(path.join(outDir, '22-ocr-low-confidence.png'), Buffer.from(shot.data, 'base64'));
    });
  }
} catch (err) {
  check('ocr scan e2e run', false, err instanceof Error ? err.message : String(err));
}
const failed = results.filter((r) => !r.ok).length;
console.log(`\n${results.length - failed} passed, ${failed} failed`);
ws.close();
process.exit(failed ? 1 : 0);
