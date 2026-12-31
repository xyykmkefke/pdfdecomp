#!/usr/bin/env node
// End-to-end browser check against a running Edge/Chrome CDP endpoint.
// Usage: node tests/e2e-browser.mjs [cdpPort] [urlSubstring]
import fs from 'node:fs';
import path from 'node:path';

const port = Number(process.argv[2] || 9222);
const urlSub = process.argv[3] || '127.0.0.1:4173';
const outDir = path.resolve('tests', 'e2e_out');
fs.mkdirSync(outDir, { recursive: true });

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function findTarget() {
  for (let i = 0; i < 40; i++) {
    try {
      const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
      const target = list.find((t) => t.type === 'page' && t.url.includes(urlSub));
      if (target) return target;
    } catch {
      // retry
    }
    await sleep(250);
  }
  throw new Error('no page target found');
}

class CDP {
  constructor(wsUrl) {
    this.ws = new WebSocket(wsUrl);
    this.id = 0;
    this.pending = new Map();
    this.events = [];
    this.ready = new Promise((resolve, reject) => {
      this.ws.addEventListener('open', resolve);
      this.ws.addEventListener('error', reject);
    });
    this.ws.addEventListener('message', (ev) => {
      const msg = JSON.parse(ev.data);
      if (msg.id && this.pending.has(msg.id)) {
        const { resolve, reject } = this.pending.get(msg.id);
        this.pending.delete(msg.id);
        if (msg.error) reject(new Error(JSON.stringify(msg.error)));
        else resolve(msg.result);
      } else if (msg.method) {
        this.events.push(msg);
      }
    });
  }
  async send(method, params = {}) {
    await this.ready;
    const id = ++this.id;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }
  async eval(expression, awaitPromise = true) {
    const res = await this.send('Runtime.evaluate', {
      expression,
      awaitPromise,
      returnByValue: true,
      userGesture: true,
    });
    if (res.exceptionDetails) {
      throw new Error(`eval failed: ${res.exceptionDetails.text} ${res.exceptionDetails.exception?.description || ''}`);
    }
    return res.result?.value;
  }
  async screenshot(name) {
    const res = await this.send('Page.captureScreenshot', { format: 'png' });
    const file = path.join(outDir, name);
    fs.writeFileSync(file, Buffer.from(res.data, 'base64'));
    return file;
  }
  async mouseWheel(x, y, deltaY) {
    await this.send('Input.dispatchMouseEvent', { type: 'mouseWheel', x, y, deltaX: 0, deltaY });
  }
  async mouseDrag(x0, y0, x1, y1, steps = 6) {
    await this.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: x0, y: y0 });
    await this.send('Input.dispatchMouseEvent', { type: 'mousePressed', x: x0, y: y0, button: 'left', clickCount: 1 });
    for (let i = 1; i <= steps; i++) {
      const x = x0 + ((x1 - x0) * i) / steps;
      const y = y0 + ((y1 - y0) * i) / steps;
      await this.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y, button: 'left', buttons: 1 });
    }
    await this.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: x1, y: y1, button: 'left', clickCount: 1 });
  }
  async mouseClick(x, y, clickCount = 1) {
    await this.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y });
    for (let i = 1; i <= clickCount; i++) {
      await this.send('Input.dispatchMouseEvent', { type: 'mousePressed', x, y, button: 'left', clickCount: i });
      await this.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x, y, button: 'left', clickCount: i });
    }
  }
  async keyChord(modifiers, key, code, vk) {
    await this.send('Input.dispatchKeyEvent', {
      type: 'keyDown',
      modifiers,
      key,
      code,
      windowsVirtualKeyCode: vk,
      nativeVirtualKeyCode: vk,
    });
    await this.send('Input.dispatchKeyEvent', {
      type: 'keyUp',
      modifiers,
      key,
      code,
      windowsVirtualKeyCode: vk,
      nativeVirtualKeyCode: vk,
    });
  }
}

async function waitFor(fn, label, timeoutMs = 8000) {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    const v = await fn();
    if (v) return v;
    await sleep(150);
  }
  throw new Error(`timeout waiting for ${label}`);
}

const target = await findTarget();
const cdp = new CDP(target.webSocketDebuggerUrl);
await cdp.send('Runtime.enable');
await cdp.send('Page.enable');
await cdp.send('Log.enable');
await cdp.send('Browser.setDownloadBehavior', { behavior: 'allow', downloadPath: outDir });

const results = [];
const check = (name, ok, detail = '') => {
  results.push({ name, ok, detail });
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name}${detail ? ' — ' + detail : ''}`);
};

try {
  const summary = await waitFor(
    () => cdp.eval(`window.__pdfdecomp && window.__pdfdecomp.state().summary`),
    'document summary',
  );
  check('open document', summary.page_count === 1 && summary.editable_block_count > 0, JSON.stringify(summary));
  const backend = await cdp.eval(`window.__pdfdecomp.renderer.getBackend()`);
  check('renderer backend', backend === 'webgpu' || backend === 'canvas2d', backend);

  // Double-click block 59 to open the transient editor.
  const rect = await cdp.eval(`(() => {
    const d = window.__pdfdecomp;
    const b = d.state().blocks.find((b) => b.block_id === 59);
    return d.renderer.getBlockScreenRect(b);
  })()`);
  await cdp.mouseClick(rect.x + rect.w / 2, rect.y + rect.h / 2, 2);
  const editorOpen = await waitFor(
    () => cdp.eval(`!!document.querySelector('.fluid-editor')`),
    'fluid editor',
  );
  check('double-click opens editor', editorOpen === true);
  await cdp.screenshot('01-editor-open.png');

  // Replace text, trigger preview, commit with Ctrl+Enter.
  const newText = '活体编辑端到端验证：龘靐齉爩䶮。';
  await cdp.eval(`(() => {
    const el = document.querySelector('.fluid-editor');
    el.focus();
    el.innerText = ${JSON.stringify(newText)};
    el.dispatchEvent(new InputEvent('input', { bubbles: true, inputType: 'insertText', data: 'x' }));
  })()`);
  const badge = await waitFor(
    () => cdp.eval(`(() => { const t = document.querySelector('.editor-badge')?.textContent || ''; return /行/.test(t) ? t : ''; })()`),
    'preview reflow badge',
    5000,
  );
  check('preview reflow badge', /行/.test(badge), badge);
  await cdp.screenshot('02-editor-preview.png');
  await cdp.keyChord(2, 'Enter', 'Enter', 13);
  const patch = await waitFor(
    () => cdp.eval(`window.__pdfdecomp.state().lastPatch`),
    'patch outcome',
  );
  check('commit replace_text', patch && patch.record.new_text === newText, `lines=${patch?.reflow?.line_count} fallback=${patch?.fallback_font_used}`);
  const after = await cdp.eval(`window.__pdfdecomp.state().summary`);
  check('patch count incremented', after.patch_count === 1, `patch_count=${after.patch_count}`);
  const toast = await cdp.eval(`document.getElementById('toast').textContent`);
  check('commit toast', /已替换/.test(toast), toast);
  await cdp.screenshot('03-after-edit.png');

  // Missing glyph hint: an unsupported character keeps the editor open with a visible warning.
  const rect2 = await cdp.eval(`(() => {
    const d = window.__pdfdecomp;
    const blocks = d.state().blocks;
    const b = blocks.find((x) => (x.text || '').includes('活体编辑')) || blocks.find((x) => x.block_id === 59) || blocks[0];
    return b ? d.renderer.getBlockScreenRect(b) : null;
  })()`);
  if (!rect2) throw new Error('no block found for missing-glyph test');
  await cdp.mouseClick(rect2.x + rect2.w / 2, rect2.y + rect2.h / 2, 2);
  await waitFor(() => cdp.eval(`!!document.querySelector('.fluid-editor')`), 'fluid editor reopened');
  await cdp.eval(`(() => {
    const el = document.querySelector('.fluid-editor');
    el.focus();
    el.innerText = ${JSON.stringify(newText + '😀')};
    el.dispatchEvent(new InputEvent('input', { bubbles: true, inputType: 'insertText', data: '😀' }));
  })()`);
  await cdp.keyChord(2, 'Enter', 'Enter', 13);
  const glyphToast = await waitFor(
    () => cdp.eval(`(() => { const t = document.getElementById('toast')?.textContent || ''; return t.includes('缺少字形') ? t : ''; })()`),
    'missing glyph toast',
    5000,
  );
  await waitFor(
    () => cdp.eval(`(() => { const b = document.querySelector('.editor-badge')?.textContent || ''; return b.includes('缺少字形') ? b : ''; })()`),
    'missing glyph badge',
    5000,
  );
  const glyphState = await cdp.eval(`(() => {
    const ed = document.querySelector('.fluid-editor');
    const badge = document.querySelector('.editor-badge');
    return { open: !!ed, badge: badge?.textContent || '', cls: badge?.className || '', patchCount: window.__pdfdecomp.state().summary.patch_count };
  })()`);
  check(
    'missing glyph hint',
    glyphToast.includes('😀') && glyphState.open && glyphState.badge.includes('缺少字形') && glyphState.cls.includes('glyph-warning') && glyphState.patchCount === 1,
    `${glyphToast} | ${JSON.stringify(glyphState)}`,
  );
  await cdp.screenshot('03b-missing-glyph.png');
  await cdp.keyChord(0, 'Escape', 'Escape', 27);
  const editorClosed = await waitFor(
    () => cdp.eval(`!document.querySelector('.fluid-editor')`),
    'editor closed after missing glyph cancel',
  );
  check('Escape cancels missing glyph edit', editorClosed === true);

  // Click a semantic link to open the portal.
  const linkPoint = await cdp.eval(`(() => {
    const d = window.__pdfdecomp;
    const link = d.state().links[0];
    const page = d.state().pages[link.source_page_index ?? 0];
    const block = d.state().blocks.find((b) => b.block_id === link.source_block_id);
    const pageIndex = block ? block.page_index : 0;
    const p = d.renderer.getPlacement(pageIndex);
    const pg = d.state().pages[pageIndex];
    const m = pg.media_box;
    const w = m.x1 - m.x0, h = m.y1 - m.y0;
    const cx = (link.source_bbox.x0 + link.source_bbox.x1) / 2;
    const cy = (link.source_bbox.y0 + link.source_bbox.y1) / 2;
    const dx = cx - m.x0, dy = h - (cy - m.y0);
    return { x: (p.x + dx) * d.renderer.getCamera().zoom + d.renderer.getCamera().panX,
             y: (p.y + dy) * d.renderer.getCamera().zoom + d.renderer.getCamera().panY,
             label: link.label, type: link.link_type };
  })()`);
  await cdp.mouseClick(linkPoint.x, linkPoint.y, 1);
  const portal = await waitFor(
    () => cdp.eval(`(() => { const p = window.__pdfdecomp.renderer.getPortal(); return p ? { label: p.link.label, targetPage: p.targetPage } : null; })()`),
    'portal open',
  );
  check('semantic portal opens', !!portal, JSON.stringify(portal));
  await cdp.screenshot('04-portal.png');

  const portalA11y = await cdp.eval(`(() => {
    const el = document.querySelector('.portal-label');
    return el ? { role: el.getAttribute('role'), aria: el.getAttribute('aria-label'), tabIndex: el.tabIndex } : null;
  })()`);
  check('portal ARIA label', portalA11y?.role === 'dialog' && !!portalA11y?.aria && portalA11y?.tabIndex === 0, JSON.stringify(portalA11y));

  const portalPoint = await cdp.eval(`(() => {
    const d = window.__pdfdecomp;
    const p = d.renderer.getPortal();
    const r = d.renderer.canvas.getBoundingClientRect();
    return { x: r.left + p.rect.x + p.rect.w / 2, y: r.top + p.rect.y + p.rect.h / 2 };
  })()`);
  await cdp.mouseWheel(portalPoint.x, portalPoint.y, -240);
  const zoomed = await waitFor(
    () => cdp.eval(`(() => { const p = window.__pdfdecomp.renderer.getPortal(); return p && p.zoom > 1.01 ? p.zoom : 0; })()`),
    'portal zoom',
  );
  check('portal wheel zoom', zoomed > 1.01, `zoom=${zoomed}`);

  await cdp.mouseDrag(portalPoint.x, portalPoint.y, portalPoint.x + 40, portalPoint.y + 24);
  const panned = await waitFor(
    () => cdp.eval(`(() => { const p = window.__pdfdecomp.renderer.getPortal(); return p && (Math.abs(p.panX || 0) > 0.01 || Math.abs(p.panY || 0) > 0.01) ? { panX: p.panX, panY: p.panY } : null; })()`),
    'portal pan',
  );
  check('portal drag pan', !!panned, JSON.stringify(panned));

  const multi = await cdp.eval(`(() => {
    const d = window.__pdfdecomp;
    const links = d.state().links;
    if (links.length > 1) d.renderer.openPortal(links[1]);
    return d.renderer.getPortals().length;
  })()`);
  check('multiple portals coexist', multi >= 2, `count=${multi}`);

  await cdp.keyChord(0, 'Escape', 'Escape', 27);
  const portalClosed = await waitFor(
    () => cdp.eval(`window.__pdfdecomp.renderer.getPortal() === null`),
    'portal close',
  );
  check('Escape closes portal', portalClosed === true);

  // Save via toolbar (force download fallback in headless).
  await cdp.eval(`window.__PDFDECOMP_FORCE_DOWNLOAD__ = true; document.getElementById('btn-save').click()`);
  await sleep(1500);
  const downloads = fs.readdirSync(outDir).filter((f) => f.endsWith('.pdf'));
  check('save produces PDF', downloads.length > 0, downloads.join(', '));
  if (downloads.length > 0) {
    const saved = path.join(outDir, downloads[0]);
    const size = fs.statSync(saved).size;
    check('saved PDF non-empty', size > 1000, `${size} bytes`);
  }

  const encrypted = await cdp.eval(`(async () => {
    const res = await fetch('/encrypted.pdf');
    if (!res.ok) return { skipped: true };
    const bytes = new Uint8Array(await res.arrayBuffer());
    const opened = await window.__pdfdecomp.openPdfBytes(bytes, 'encrypted.pdf');
    return { opened, summary: window.__pdfdecomp.state().summary, toast: document.getElementById('toast')?.textContent || '' };
  })()`);
  if (!encrypted?.skipped) {
    check(
      'encrypted PDF decrypts on open',
      encrypted.opened === true && encrypted.summary?.was_encrypted === true && encrypted.toast.includes('已解密'),
      JSON.stringify({ opened: encrypted.opened, was_encrypted: encrypted.summary?.was_encrypted, toast: encrypted.toast }),
    );
  }
} catch (err) {
  check('e2e run', false, err instanceof Error ? err.message : String(err));
  try {
    await cdp.screenshot('99-failure.png');
  } catch {
    // ignore
  }
}

const failed = results.filter((r) => !r.ok).length;
console.log(`\n${results.length - failed} passed, ${failed} failed`);
fs.writeFileSync(path.join(outDir, 'report.json'), JSON.stringify(results, null, 2));
process.exit(failed ? 1 : 0);
