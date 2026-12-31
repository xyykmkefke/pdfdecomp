import {
  documentUri,
  parsePdfDecompUri,
  startBridge,
  startLineageFsBridge,
  type BridgeConnection,
  type BridgeStatus,
  type LineageFileInfo,
  type LineageFsBridge,
} from './bridge';
import { FluidEditor } from './editor';
import {
  BUILTIN_MODEL_TOKEN,
  configuredModelUrl,
  detectLayoutWithOnnx,
  setConfiguredModelUrl,
  type LayoutDetection,
  type LayoutDetectionResult,
  type LayoutProgress,
} from './layout-onnx';
import { pdfRectToDisplay } from './page-canvas';
import { fontStackForPdfFont, localFontsSupported, requestLocalFonts } from './local-fonts';
import { SpatialRenderer, type OcrBox } from './renderer';
import type {
  BlockSummary,
  DocumentSummary,
  PageRenderData,
  PageTextLine,
  PatchOutcome,
  ReflowResult,
  SearchMatch,
  SemanticLink,
} from './types';
import { getRenderDataZeroCopy, initWasm, wasm } from './wasm';

interface FileSystemWritableFileStream {
  write(data: BufferSource | Blob | string): Promise<void>;
  close(): Promise<void>;
}

interface FileSystemFileHandle {
  name: string;
  createWritable(): Promise<FileSystemWritableFileStream>;
  getFile(): Promise<File>;
}

interface OpenFilePickerOptions {
  types?: { description?: string; accept: Record<string, string[]> }[];
  multiple?: boolean;
}

interface SaveFilePickerOptions {
  suggestedName?: string;
  types?: { description?: string; accept: Record<string, string[]> }[];
}

interface WindowWithFileSystem extends Window {
  showOpenFilePicker?: (options?: OpenFilePickerOptions) => Promise<FileSystemFileHandle[]>;
  showSaveFilePicker?: (options?: SaveFilePickerOptions) => Promise<FileSystemFileHandle>;
  __PDFDECOMP_OPEN_BYTES__?: ArrayBuffer | Uint8Array;
  __PDFDECOMP_OPEN_NAME__?: string;
  __PDFDECOMP_FILE_HANDLE__?: FileSystemFileHandle;
  __TAURI__?: { core?: { invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown> } };
}

const canvas = document.getElementById('canvas') as HTMLCanvasElement;
const layoutOverlay = document.getElementById('layout-overlay') as HTMLCanvasElement;
const statusEl = document.getElementById('status') as HTMLDivElement;
const hintEl = document.getElementById('hint') as HTMLDivElement;
const toastEl = document.getElementById('toast') as HTMLDivElement;
const fileInput = document.getElementById('file-input') as HTMLInputElement;
const pageInfoEl = document.getElementById('page-info') as HTMLSpanElement;
const btnOpen = document.getElementById('btn-open') as HTMLButtonElement;
const btnSave = document.getElementById('btn-save') as HTMLButtonElement;
const btnSaveAs = document.getElementById('btn-save-as') as HTMLButtonElement;
const btnFit = document.getElementById('btn-fit') as HTMLButtonElement;
const btnFitAll = document.getElementById('btn-fit-all') as HTMLButtonElement;
const btnOcr = document.getElementById('btn-ocr') as HTMLButtonElement;
const btnOcrAll = document.getElementById('btn-ocr-all') as HTMLButtonElement;
const btnLayout = document.getElementById('btn-layout') as HTMLButtonElement;
const btnModel = document.getElementById('btn-model') as HTMLButtonElement;
const btnState = document.getElementById('btn-state') as HTMLButtonElement;
const btnReset = document.getElementById('btn-reset') as HTMLButtonElement;
const searchInput = document.getElementById('search-input') as HTMLInputElement;
const btnSearch = document.getElementById('btn-search') as HTMLButtonElement;
const btnCopyText = document.getElementById('btn-copy-text') as HTMLButtonElement;
const btnExportText = document.getElementById('btn-export-text') as HTMLButtonElement;

let renderer: SpatialRenderer;
let editor: FluidEditor;
let summary: DocumentSummary | null = null;
let pages: PageRenderData[] = [];
let blocks: BlockSummary[] = [];
let links: SemanticLink[] = [];
let fileName = 'document.pdf';
let sourceBytes: Uint8Array | null = null;
let bridge: BridgeConnection | null = null;
let lineageBridge: LineageFsBridge | null = null;
let lineageInfo: LineageFileInfo | null = null;
let bridgeStatus: BridgeStatus | null = null;
let fileHandle: FileSystemFileHandle | null = null;
let lastPatch: PatchOutcome | null = null;
let toastTimer = 0;
let ocrState: { pageIndex: number; png: Uint8Array; bitmap: ImageBitmap; boxes: OcrBox[] } | null = null;
let searchState: { query: string; matches: SearchMatch[]; activeIndex: number } | null = null;
let localFontsReady = false;
let layoutDetections: Record<number, LayoutDetection[]> = {};
let layoutStatus: { used: boolean; reason?: string; source?: string } | null = null;
let layoutOverlayVisible = false;
let layoutProgress = '';
let layoutProgressEvents: string[] = [];

function bytesToBuffer(bytes: Uint8Array): ArrayBuffer {
  const copy = new Uint8Array(bytes.byteLength);
  copy.set(bytes);
  return copy.buffer;
}

function bytesToBlob(bytes: Uint8Array, type: string): Blob {
  return new Blob([bytesToBuffer(bytes)], { type });
}

function promptText(title: string, initial: string): Promise<string | null> {
  return new Promise((resolve) => {
    const overlay = document.createElement('div');
    overlay.className = 'modal-overlay';
    const box = document.createElement('div');
    box.className = 'modal-box';
    const label = document.createElement('div');
    label.className = 'modal-title';
    label.textContent = title;
    const input = document.createElement('input');
    input.className = 'modal-input';
    input.value = initial;
    const actions = document.createElement('div');
    actions.className = 'modal-actions';
    const cancel = document.createElement('button');
    cancel.textContent = '取消';
    const ok = document.createElement('button');
    ok.textContent = '确定';
    ok.className = 'primary';
    actions.append(cancel, ok);
    box.append(label, input, actions);
    overlay.append(box);
    document.body.append(overlay);
    const finish = (value: string | null) => {
      overlay.remove();
      resolve(value);
    };
    ok.addEventListener('click', () => finish(input.value));
    cancel.addEventListener('click', () => finish(null));
    input.addEventListener('keydown', (ev) => {
      if (ev.key === 'Enter') {
        ev.preventDefault();
        finish(input.value);
      } else if (ev.key === 'Escape') {
        ev.preventDefault();
        finish(null);
      }
    });
    overlay.addEventListener('mousedown', (ev) => {
      if (ev.target === overlay) finish(null);
    });
    requestAnimationFrame(() => {
      input.focus();
      input.select();
    });
  });
}

function handleBridgeStatus(status: BridgeStatus): void {
  bridgeStatus = status;
  if (status.state === 'reconnecting') {
    toast(`桥接重连中（第 ${status.attempt ?? 1} 次）…`, 1800);
  } else if (status.state === 'open') {
    toast('桥接已连接');
  } else if (status.state === 'error') {
    toast(`桥接错误：${status.detail || '连接失败'}`, 3000);
  } else if (status.state === 'closed') {
    toast('桥接已断开');
  }
}

function reconnectBridge(): void {
  lineageBridge?.reconnect();
  bridge?.reconnect();
}

function toast(text: string, duration = 2600): void {
  toastEl.textContent = text;
  toastEl.classList.add('show');
  if (toastTimer) window.clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => toastEl.classList.remove('show'), duration);
}

function setStatus(text: string): void {
  statusEl.textContent = text;
}

function updateStatus(): void {
  const backend = renderer.getBackend();
  const fps = Math.round(renderer.getFps());
  const parts = [`PdfDecomp`, backend === 'webgpu' ? 'WebGPU' : 'Canvas2D'];
  if (summary) {
    parts.push(`${summary.page_count} 页`, `${summary.editable_block_count} 可编辑块`, `${summary.semantic_link_count} 语义链接`);
    if (summary.patch_count > 0) parts.push(`${summary.patch_count} 处补丁`);
  }
  if (layoutProgress) {
    parts.push(layoutProgress);
  } else if (layoutStatus?.used) {
    const count = Object.values(layoutDetections).reduce((n, list) => n + list.length, 0);
    const source = layoutSourceLabel(layoutStatus.source);
    parts.push(`ONNX ${count} 区域${source ? ` · ${source}` : ''}`);
  } else if (layoutStatus?.reason && configuredModelUrl()) {
    parts.push('ONNX 回退');
  }
  if (fps > 0) parts.push(`${fps} fps`);
  statusEl.title = layoutStatus?.reason || (layoutStatus?.source ? `来源：${layoutSourceLabel(layoutStatus.source)}` : '');
  setStatus(parts.join(' · '));
}

function updatePageInfo(): void {
  if (pages.length === 0) {
    pageInfoEl.textContent = '';
    return;
  }
  const cam = renderer.getCamera();
  const cx = (canvas.clientWidth / 2 - cam.panX) / cam.zoom;
  const cy = (canvas.clientHeight / 2 - cam.panY) / cam.zoom;
  let current = 0;
  let best = Infinity;
  for (const p of renderer.placements) {
    const dx = Math.max(p.x - cx, 0, cx - (p.x + p.width));
    const dy = Math.max(p.y - cy, 0, cy - (p.y + p.height));
    const d = dx * dx + dy * dy;
    if (d < best) {
      best = d;
      current = p.pageIndex;
    }
  }
  pageInfoEl.textContent = `第 ${current + 1} / ${pages.length} 页 · ${Math.round(cam.zoom * 100)}%`;
}

function refreshFromWasm(resetCamera: boolean): void {
  summary = JSON.parse(wasm.get_summary()) as DocumentSummary;
  pages = getRenderDataZeroCopy();
  blocks = JSON.parse(wasm.get_blocks()) as BlockSummary[];
  links = JSON.parse(wasm.get_links()) as SemanticLink[];
  if (resetCamera) {
    renderer.setDocument(pages, blocks, links);
  } else {
    renderer.refreshDocument(pages, blocks, links);
  }
  btnOcr.hidden = summary.scanned_page_count === 0;
  btnOcrAll.hidden = summary.scanned_page_count <= 1;
  if (searchState) {
    const query = searchState.query;
    const matches = findSearchMatches(query);
    if (matches.length > 0) {
      searchState = {
        query,
        matches,
        activeIndex: Math.min(searchState.activeIndex, matches.length - 1),
      };
    } else {
      searchState = null;
    }
    refreshSearchHighlights();
  }
  updateStatus();
  updatePageInfo();
}

async function openPdfBytes(bytes: Uint8Array, name: string, handle: FileSystemFileHandle | null = null): Promise<boolean> {
  try {
    setStatus('解析 PDF…');
    const t0 = performance.now();
    wasm.open_document(bytes);
    sourceBytes = bytes;
    fileName = name || 'document.pdf';
    fileHandle = handle;
    lastPatch = null;
    layoutDetections = {};
    layoutStatus = null;
    ocrState = null;
    searchState = null;
    renderer.clearOcrLayer();
    renderer.clearSearchHighlights();
    refreshFromWasm(true);
    const ms = Math.round(performance.now() - t0);
    hintEl.classList.add('hidden');
    const decrypted = summary?.was_encrypted ? ' · 已解密（保存后为未加密 PDF）' : '';
    toast(`已打开 ${fileName} · ${summary?.page_count ?? 0} 页 · ${ms}ms${decrypted}`);
    if (configuredModelUrl()) void runOnnxLayout(0);
    if (localFontsSupported() && !localFontsReady) {
      localFontsReady = true;
      void requestLocalFonts();
    }
    return true;
  } catch (err) {
    console.error(err);
    setStatus('打开失败');
    const msg = err instanceof Error ? err.message : String(err);
    const display = /encrypted/i.test(msg)
      ? 'PDF 已加密或加密格式不受支持（当前仅支持标准空用户密码加密 PDF 自动解密）'
      : msg;
    toast(`打开失败：${display}`, 6000);
    return false;
  }
}

const LAYOUT_COLORS: Record<string, string> = {
  title: '#f6c177',
  'plain text': '#6ea8fe',
  figure: '#7dd3fc',
  table: '#f472b6',
  isolate_formula: '#a78bfa',
  formula: '#a78bfa',
  abandon: '#94a3b8',
};

function drawLayoutOverlay(): void {
  const dpr = Math.max(1, window.devicePixelRatio || 1);
  const w = window.innerWidth;
  const h = window.innerHeight;
  if (layoutOverlay.width !== Math.round(w * dpr) || layoutOverlay.height !== Math.round(h * dpr)) {
    layoutOverlay.width = Math.round(w * dpr);
    layoutOverlay.height = Math.round(h * dpr);
  }
  const ctx = layoutOverlay.getContext('2d');
  if (!ctx) return;
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, w, h);
  if (!layoutOverlayVisible) return;
  const cam = renderer.getCamera();
  for (const [pageIndexText, detections] of Object.entries(layoutDetections)) {
    const pageIndex = Number(pageIndexText);
    const page = pages[pageIndex];
    const placement = renderer.getPlacement(pageIndex);
    if (!page || !placement || detections.length === 0) continue;
    for (const det of detections) {
      const r = pdfRectToDisplay(page, det.bbox);
      const x0 = (placement.x + r.x0) * cam.zoom + cam.panX;
      const y0 = (placement.y + r.y0) * cam.zoom + cam.panY;
      const x1 = (placement.x + r.x1) * cam.zoom + cam.panX;
      const y1 = (placement.y + r.y1) * cam.zoom + cam.panY;
      const color = LAYOUT_COLORS[det.class_name] || '#f6c177';
      ctx.strokeStyle = color;
      ctx.lineWidth = 1.5;
      ctx.strokeRect(x0, y0, x1 - x0, y1 - y0);
      const label = `${det.class_name} ${(det.confidence * 100).toFixed(0)}%`;
      ctx.font = '11px "Noto Sans SC", "Microsoft YaHei", sans-serif';
      const tw = ctx.measureText(label).width + 8;
      ctx.fillStyle = 'rgba(14, 17, 22, 0.82)';
      ctx.fillRect(x0, Math.max(0, y0 - 16), tw, 16);
      ctx.fillStyle = color;
      ctx.fillText(label, x0 + 4, Math.max(11, y0 - 4));
    }
  }
}

function layoutOverlayLoop(): void {
  drawLayoutOverlay();
  requestAnimationFrame(layoutOverlayLoop);
}

const LAYOUT_MODEL_PROMPT = 'ONNX 版面模型 URL（builtin=内置 ModelScope/HuggingFace，留空清除）';

async function ensureLayoutModelConfigured(): Promise<boolean> {
  if (configuredModelUrl()) return true;
  const entered = await promptText(LAYOUT_MODEL_PROMPT, BUILTIN_MODEL_TOKEN);
  if (entered === null) return false;
  const url = entered.trim();
  setConfiguredModelUrl(url || null);
  if (url) {
    toast(url === BUILTIN_MODEL_TOKEN ? '已选择内置 ONNX 模型源' : '已保存 ONNX 版面模型地址');
    return true;
  }
  toast('未配置 ONNX 模型，继续使用启发式版面');
  return false;
}

async function configureLayoutModel(): Promise<void> {
  const current = configuredModelUrl() || '';
  const entered = await promptText(LAYOUT_MODEL_PROMPT, current || BUILTIN_MODEL_TOKEN);
  if (entered === null) return;
  const url = entered.trim();
  if (url === current) return;
  setConfiguredModelUrl(url || null);
  layoutDetections = {};
  layoutStatus = null;
  layoutOverlayVisible = false;
  btnLayout.classList.remove('active');
  updateStatus();
  if (!url) {
    toast('已清除 ONNX 模型，使用启发式版面');
    return;
  }
  toast(url === BUILTIN_MODEL_TOKEN ? '已选择内置 ONNX 模型源' : '已保存 ONNX 模型地址');
  if (pages.length > 0) await runOnnxLayout(currentPageIndex());
}

async function toggleLayoutOverlay(): Promise<void> {
  if (!layoutOverlayVisible) {
    const pageIndex = currentPageIndex();
    if (!layoutDetections[pageIndex] || layoutDetections[pageIndex].length === 0) {
      if (!(await ensureLayoutModelConfigured())) return;
      await runOnnxLayout(pageIndex);
    }
    if (!layoutDetections[pageIndex] || layoutDetections[pageIndex].length === 0) {
      toast(layoutStatus?.reason || '未检测到版面区域（未配置 layoutModel 时使用启发式版面）', 4000);
      return;
    }
  }
  layoutOverlayVisible = !layoutOverlayVisible;
  btnLayout.classList.toggle('active', layoutOverlayVisible);
}

function layoutSourceLabel(url?: string): string {
  if (!url) return '';
  if (url.includes('modelscope.cn')) return 'ModelScope';
  if (url.includes('huggingface.co')) return 'HuggingFace';
  const clean = url.split(/[?#]/)[0];
  return clean.split(/[\\/]/).pop() || url;
}

function progressText(progress: LayoutProgress): string {
  if (progress.stage === 'runtime') return 'ONNX 加载运行时…';
  if (progress.stage === 'cache') return 'ONNX 模型缓存命中';
  if (progress.stage === 'verify') return 'ONNX 校验 SHA-256…';
  if (progress.stage === 'session') return 'ONNX 初始化会话…';
  if (progress.stage === 'detect') return 'ONNX 检测版面…';
  if (progress.stage === 'download') {
    const loaded = progress.loaded ?? 0;
    const total = progress.total ?? 0;
    if (total > 0) return `ONNX 模型下载 ${Math.floor((loaded / total) * 100)}%`;
    return `ONNX 模型下载 ${(loaded / 1048576).toFixed(1)}MB`;
  }
  return 'ONNX 处理中…';
}

async function runOnnxLayout(pageIndex = 0): Promise<LayoutDetection[]> {
  const page = pages[pageIndex];
  if (!page) return [];
  let lastProgressAt = 0;
  let lastProgressText = '';
  const onProgress = (progress: LayoutProgress) => {
    const text = progressText(progress);
    const now = performance.now();
    if (progress.stage === 'download' && text === lastProgressText && now - lastProgressAt < 200) return;
    if (text === lastProgressText && now - lastProgressAt < 120) return;
    lastProgressText = text;
    lastProgressAt = now;
    layoutProgress = text;
    layoutProgressEvents.push(text);
    if (layoutProgressEvents.length > 40) layoutProgressEvents.shift();
    updateStatus();
  };
  layoutProgressEvents = [];
  layoutProgress = 'ONNX 准备中…';
  updateStatus();
  let result: LayoutDetectionResult;
  try {
    result = await detectLayoutWithOnnx(pageIndex, page, { onProgress });
  } finally {
    layoutProgress = '';
  }
  layoutDetections[pageIndex] = result.detections;
  layoutStatus = { used: result.used, reason: result.reason, source: result.source };
  updateStatus();
  if (result.used) {
    try {
      wasm.apply_layout_detections(pageIndex, JSON.stringify(result.detections));
      refreshFromWasm(false);
    } catch (err) {
      console.warn('apply ONNX layout detections failed', err);
    }
    layoutOverlayVisible = true;
    btnLayout.classList.add('active');
    const source = layoutSourceLabel(result.source);
    toast(`DocLayout-YOLO：第 ${pageIndex + 1} 页识别到 ${result.detections.length} 个版面区域${source ? ` · ${source}` : ''}`);
  } else if (result.reason) {
    console.info(`DocLayout-YOLO fallback: ${result.reason}`);
  }
  return result.detections;
}

async function openFile(file: File, handle: FileSystemFileHandle | null = null): Promise<void> {
  const buf = await file.arrayBuffer();
  await openPdfBytes(new Uint8Array(buf), file.name, handle);
}

async function openWithPicker(): Promise<void> {
  const w = window as WindowWithFileSystem;
  if (w.showOpenFilePicker) {
    try {
      const [handle] = await w.showOpenFilePicker({
        types: [{ description: 'PDF', accept: { 'application/pdf': ['.pdf'] } }],
        multiple: false,
      });
      const file = await handle.getFile();
      await openFile(file, handle);
      return;
    } catch (err) {
      if (err instanceof DOMException && err.name === 'AbortError') return;
      console.warn('showOpenFilePicker failed, falling back to input', err);
    }
  }
  fileInput.click();
}

async function savePdf(saveAs: boolean): Promise<void> {
  if (!summary) {
    toast('没有打开的文档');
    return;
  }
  const bytes = wasm.get_source_bytes();
  if (!bytes || bytes.length === 0) {
    toast('没有可保存的内容');
    return;
  }
  if (lineageBridge && lineageInfo) {
    try {
      const result = await lineageBridge.applyPatch(bytes, { saveMode: 'new_version' });
      toast(`已写入 LineageFS · ${result.new_path.split(/[\\/]/).pop()} · ${result.bytes} B`);
      return;
    } catch (err) {
      toast(`LineageFS 保存失败：${err instanceof Error ? err.message : String(err)}`, 5000);
      return;
    }
  }
  const w = window as WindowWithFileSystem;
  try {
    if (!saveAs && fileHandle) {
      const writable = await fileHandle.createWritable();
      await writable.write(bytesToBuffer(bytes));
      await writable.close();
      toast(`已写回 ${fileHandle.name} · ${(bytes.length / 1024).toFixed(1)} KB`);
      return;
    }
    const forceDownload = Boolean((window as unknown as { __PDFDECOMP_FORCE_DOWNLOAD__?: boolean }).__PDFDECOMP_FORCE_DOWNLOAD__);
    if (!forceDownload && w.showSaveFilePicker) {
      try {
        const suggested = fileName.replace(/\.pdf$/i, '') + (saveAs ? '.edited.pdf' : '.pdf');
        const handle = await w.showSaveFilePicker({
          suggestedName: suggested,
          types: [{ description: 'PDF', accept: { 'application/pdf': ['.pdf'] } }],
        });
        const writable = await handle.createWritable();
        await writable.write(bytesToBuffer(bytes));
        await writable.close();
        fileHandle = handle;
        fileName = handle.name;
        toast(`已保存 ${handle.name} · ${(bytes.length / 1024).toFixed(1)} KB`);
        return;
      } catch (err) {
        if (err instanceof DOMException && err.name === 'AbortError') return;
        console.warn('showSaveFilePicker failed, falling back to download', err);
      }
    }
    const tauri = w.__TAURI__;
    if (tauri?.core?.invoke) {
      try {
        let binary = '';
        const chunk = 0x8000;
        for (let i = 0; i < bytes.length; i += chunk) {
          binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
        }
        const saved = await tauri.core.invoke('save_pdf', {
          name: fileName.replace(/\.pdf$/i, '') + '.edited.pdf',
          bytesB64: btoa(binary),
        });
        toast(`已保存到 ${String(saved)}`);
        return;
      } catch (err) {
        console.warn('Tauri save_pdf failed, falling back to download', err);
      }
    }
    const blob = bytesToBlob(bytes, 'application/pdf');
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = fileName.replace(/\.pdf$/i, '') + '.edited.pdf';
    document.body.appendChild(a);
    a.click();
    a.remove();
    window.setTimeout(() => URL.revokeObjectURL(url), 4000);
    toast(`已下载 ${a.download} · ${(bytes.length / 1024).toFixed(1)} KB`);
  } catch (err) {
    console.error(err);
    toast(`保存失败：${err instanceof Error ? err.message : String(err)}`, 5000);
  }
}

function exportState(): void {
  if (!summary) {
    toast('没有打开的文档');
    return;
  }
  try {
    const ir = JSON.parse(wasm.get_document_ir()) as { patch_history?: unknown[] };
    const bundle = (window as unknown as { __PDFDECOMP_BUNDLE_STATE__?: unknown }).__PDFDECOMP_BUNDLE_STATE__ ?? null;
    const payload = {
      format: 'pdfdecomp-state/v1',
      exported_at: new Date().toISOString(),
      bundle,
      summary,
      patch_history: ir.patch_history ?? [],
    };
    const blob = bytesToBlob(new TextEncoder().encode(JSON.stringify(payload, null, 2)), 'application/json');
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = fileName.replace(/\.pdf$/i, '') + '.pdfdecomp-state.json';
    document.body.appendChild(a);
    a.click();
    a.remove();
    window.setTimeout(() => URL.revokeObjectURL(url), 4000);
    toast(`已导出状态 · ${payload.patch_history.length} 条补丁`);
  } catch (err) {
    console.error(err);
    toast(`导出状态失败：${err instanceof Error ? err.message : String(err)}`, 5000);
  }
}

function openEditor(block: BlockSummary, rect: { x: number; y: number; w: number; h: number }): void {
  const serif = /serif|times|song|simsun|ming|roman|宋/i.test(block.font_name);
  const stack = fontStackForPdfFont(block.font_name, serif);
  editor.open(block, rect, renderer.getCamera().zoom, stack);
}

function groupOcrLines(boxes: OcrBox[]): OcrBox[] {
  const sorted = [...boxes].sort((a, b) => (a.y0 + a.y1) / 2 - (b.y0 + b.y1) / 2 || a.x0 - b.x0);
  const lines: OcrBox[][] = [];
  for (const box of sorted) {
    const cy = (box.y0 + box.y1) / 2;
    const h = box.y1 - box.y0;
    let target: OcrBox[] | null = null;
    for (const line of lines) {
      const lcy = line.reduce((sum, b) => sum + (b.y0 + b.y1) / 2, 0) / line.length;
      const lh = Math.max(...line.map((b) => b.y1 - b.y0));
      if (Math.abs(cy - lcy) < Math.max(h, lh) * 0.55) {
        target = line;
        break;
      }
    }
    if (target) target.push(box);
    else lines.push([box]);
  }
  return lines.map((line) => {
    line.sort((a, b) => a.x0 - b.x0);
    const heights = line
      .map((b) => b.y1 - b.y0)
      .filter((h) => h >= 6)
      .sort((a, b) => a - b);
    const maxHeight = heights.length > 0 ? heights[heights.length - 1] : 16;
    const spaceThreshold = maxHeight * 0.29;
    let text = '';
    let prev: OcrBox | null = null;
    for (const b of line) {
      if (prev && b.x0 - prev.x1 > spaceThreshold) text += ' ';
      text += b.text;
      prev = b;
    }
    const confidences = line
      .map((b) => b.confidence)
      .filter((c): c is number => typeof c === 'number');
    const confidence =
      confidences.length > 0 ? confidences.reduce((sum, c) => sum + c, 0) / confidences.length : undefined;
    return {
      x0: Math.min(...line.map((b) => b.x0)),
      y0: Math.min(...line.map((b) => b.y0)),
      x1: Math.max(...line.map((b) => b.x1)),
      y1: Math.max(...line.map((b) => b.y1)),
      text,
      confidence,
      angle_deg: line[0].angle_deg,
      ink_rgb: line[0].ink_rgb,
    };
  });
}

async function runOcrOnPage(pageIndex: number): Promise<void> {
  try {
    const png = wasm.get_page_image_png(pageIndex);
    if (!png || png.length === 0) {
      toast('该页没有可解码的扫描图像');
      return;
    }
    const bitmap = await createImageBitmap(bytesToBlob(png, 'image/png'));
    const ocrFontSize = Math.max(12, Math.round(bitmap.height / 60));
    const glyphBoxes = JSON.parse(wasm.ocr_png(png, ocrFontSize)) as OcrBox[];
    const boxes = groupOcrLines(glyphBoxes);
    renderer.setOcrLayer(pageIndex, bitmap.width, bitmap.height, boxes);
    ocrState = { pageIndex, png, bitmap, boxes };
    let layerNote = '';
    try {
      const updated = JSON.parse(
        wasm.add_ocr_text_layer(pageIndex, JSON.stringify(boxes), bitmap.width, bitmap.height),
      ) as DocumentSummary;
      summary = updated;
      updateStatus();
      layerNote = ' · 已写入可搜索文本层';
    } catch (err) {
      console.warn('add_ocr_text_layer failed', err);
    }
    const lowCount = boxes.filter((b) => typeof b.confidence === 'number' && b.confidence < 0.72).length;
    const lowHint = lowCount > 0 ? ` · 低置信度 ${lowCount} 行（橙色框）` : '';
    toast(`OCR 识别到 ${boxes.length} 行文本（${glyphBoxes.length} 字形）${lowHint}${layerNote} · 点击行框进行修补替换`);
  } catch (err) {
    console.error(err);
    toast(`OCR 失败：${err instanceof Error ? err.message : String(err)}`, 5000);
  }
}

async function runOcrAllScannedPages(): Promise<void> {
  const scanned = pages.filter((p) => p.is_scanned_image);
  if (scanned.length === 0) {
    toast('没有可 OCR 的扫描页');
    return;
  }
  let done = 0;
  let failed = 0;
  let totalLines = 0;
  let totalGlyphs = 0;
  for (const page of scanned) {
    try {
      const png = wasm.get_page_image_png(page.page_index);
      if (!png || png.length === 0) continue;
      const bitmap = await createImageBitmap(bytesToBlob(png, 'image/png'));
      const ocrFontSize = Math.max(12, Math.round(bitmap.height / 60));
      const glyphBoxes = JSON.parse(wasm.ocr_png(png, ocrFontSize)) as OcrBox[];
      const boxes = groupOcrLines(glyphBoxes);
      const updated = JSON.parse(
        wasm.add_ocr_text_layer(page.page_index, JSON.stringify(boxes), bitmap.width, bitmap.height),
      ) as DocumentSummary;
      summary = updated;
      renderer.setOcrLayer(page.page_index, bitmap.width, bitmap.height, boxes);
      ocrState = { pageIndex: page.page_index, png, bitmap, boxes };
      done += 1;
      totalLines += boxes.length;
      totalGlyphs += glyphBoxes.length;
    } catch (err) {
      console.error('batch OCR failed', page.page_index, err);
      failed += 1;
    }
  }
  updateStatus();
  const failHint = failed > 0 ? ` · ${failed} 页失败` : '';
  toast(`批量 OCR 完成 ${done}/${scanned.length} 页 · ${totalLines} 行（${totalGlyphs} 字形）· 已写入可搜索文本层${failHint}`);
}

async function handleOcrBoxClick(pageIndex: number, box: OcrBox): Promise<void> {
  const state = ocrState;
  if (!state || state.pageIndex !== pageIndex) return;
  const confidence = typeof box.confidence === 'number' ? `（置信度 ${Math.round(box.confidence * 100)}%）` : '';
  const next = await promptText(`修补并替换 "${box.text}" 为：${confidence}`, box.text);
  if (next == null || next === box.text) return;
  try {
    const outPng = wasm.edit_scanned_png(
      state.png,
      Math.round(box.x0),
      Math.round(box.y0),
      Math.round(box.x1),
      Math.round(box.y1),
      next,
      Math.max(10, (box.y1 - box.y0) * 1.15),
    );
    const bitmap = await createImageBitmap(bytesToBlob(outPng, 'image/png'));
    renderer.setScannedBitmap(pageIndex, bitmap);
    renderer.clearOcrLayer();
    ocrState = null;
    let updated = JSON.parse(wasm.replace_scanned_image(pageIndex, outPng)) as DocumentSummary;
    let layerNote = '';
    try {
      const updatedBoxes = state.boxes.map((b) =>
        b === box || (b.x0 === box.x0 && b.y0 === box.y0 && b.text === box.text) ? { ...b, text: next } : b,
      );
      updated = JSON.parse(
        wasm.add_ocr_text_layer(pageIndex, JSON.stringify(updatedBoxes), bitmap.width, bitmap.height),
      ) as DocumentSummary;
      layerNote = ' · 已更新可搜索文本层';
    } catch (err) {
      console.warn('update OCR text layer failed', err);
    }
    summary = updated;
    updateStatus();
    toast(`已修补扫描页并重排文字${layerNote} · 可 Ctrl+S 保存`);
  } catch (err) {
    console.error(err);
    toast(`修补失败：${err instanceof Error ? err.message : String(err)}`, 5000);
  }
}

async function saveLineage(mode: 'new_version' | 'in_place' = 'new_version'): Promise<boolean> {
  if (!lineageBridge || !lineageInfo) {
    toast('当前文档未连接 LineageFS');
    return false;
  }
  const bytes = wasm.get_source_bytes();
  if (!bytes || bytes.length === 0) {
    toast('没有可保存的内容');
    return false;
  }
  try {
    const result = await lineageBridge.applyPatch(bytes, { saveMode: mode });
    toast(`已写入 LineageFS · ${result.new_path.split(/[\/]/).pop()} · ${result.bytes} B`);
    return true;
  } catch (err) {
    toast(`LineageFS 保存失败：${err instanceof Error ? err.message : String(err)}`, 5000);
    return false;
  }
}

async function openPdfDecompUri(uriString: string): Promise<boolean> {
  const parsed = parsePdfDecompUri(uriString);
  if (!parsed) return false;
  if (parsed.kind === 'doc') {
    if (parsed.blockId != null) {
      const block = blocks.find((b) => b.block_id === parsed.blockId);
      if (block) {
        renderer.setSelectedBlock(block.block_id);
        renderer.fitPage(block.page_index);
        updatePageInfo();
      }
    }
    return true;
  }
  if (!parsed.wsUrl || !parsed.uri) return false;
  lineageBridge?.close();
  lineageBridge = startLineageFsBridge(
    { wsUrl: parsed.wsUrl, token: parsed.token || '', uri: parsed.uri },
    {
      openDocument: async (bytes, name) => {
        const ok = await openPdfBytes(bytes, name);
        if (!ok) throw new Error('failed to open PDF');
      },
      inspect: () => ({
        summary,
        blocks,
        links,
        uri: lineageInfo?.uri || (summary ? documentUri(summary.doc_id) : ''),
      }),
      save: () => {
        const out = wasm.get_last_output_bytes();
        const bytes = out && out.length > 0 ? out : sourceBytes ?? new Uint8Array();
        return { name: fileName, bytes };
      },
      replace: async (blockId, text, allowOverflowShift) => {
        const outcome = JSON.parse(
          wasm.replace_text_with_options(BigInt(blockId), text, true, allowOverflowShift),
        ) as PatchOutcome;
        lastPatch = outcome;
        renderer.setSelectedBlock(null);
        refreshFromWasm(false);
        return outcome;
      },
      onLineageFile: (info) => {
        lineageInfo = info;
        toast(`LineageFS · ${info.name} · ${info.size_bytes} B`);
      },
      onLineageSaved: (result) => {
        toast(`LineageFS 已保存 · ${result.new_path.split(/[\\/]/).pop()} · ${result.bytes} B`);
      },
      onBridgeStatus: handleBridgeStatus,
    },
  );
  return true;
}

function pageText(pageIndex: number): string {
  try {
    return wasm.get_page_text(pageIndex);
  } catch (err) {
    console.warn('get_page_text failed', err);
    return '';
  }
}

function documentText(): string {
  if (!summary) return '';
  const parts: string[] = [];
  for (let i = 0; i < summary.page_count; i += 1) {
    parts.push(`--- 第 ${i + 1} 页 ---\n${pageText(i)}`);
  }
  return parts.join('\n\n');
}

function pageTextLines(pageIndex: number): PageTextLine[] {
  try {
    return JSON.parse(wasm.get_page_text_lines(pageIndex)) as PageTextLine[];
  } catch (err) {
    console.warn('get_page_text_lines failed', err);
    return [];
  }
}

function findSearchMatches(query: string): SearchMatch[] {
  const q = query.trim().toLowerCase();
  if (!q || !summary) return [];
  const matches: SearchMatch[] = [];
  for (let pageIndex = 0; pageIndex < summary.page_count; pageIndex += 1) {
    const lines = pageTextLines(pageIndex);
    for (let lineIndex = 0; lineIndex < lines.length; lineIndex += 1) {
      const line = lines[lineIndex];
      const haystack = line.text.toLowerCase();
      let idx = 0;
      while ((idx = haystack.indexOf(q, idx)) !== -1) {
        const start = idx;
        const end = idx + q.length;
        const spans = line.spans.filter((span) => span.end > start && span.start < end);
        let rect = line.bbox;
        if (spans.length > 0) {
          rect = { ...spans[0].bbox };
          for (const span of spans.slice(1)) {
            rect = {
              x0: Math.min(rect.x0, span.bbox.x0),
              y0: Math.min(rect.y0, span.bbox.y0),
              x1: Math.max(rect.x1, span.bbox.x1),
              y1: Math.max(rect.y1, span.bbox.y1),
            };
          }
        }
        matches.push({
          pageIndex,
          lineIndex,
          start,
          end,
          text: line.text.slice(start, end),
          rect,
        });
        idx += Math.max(1, q.length);
      }
    }
  }
  return matches;
}

function refreshSearchHighlights(): void {
  if (!searchState) {
    renderer.clearSearchHighlights();
    return;
  }
  renderer.setSearchHighlights(
    searchState.matches.map((match, index) => ({
      pageIndex: match.pageIndex,
      rect: match.rect,
      active: index === searchState!.activeIndex,
    })),
  );
}

function focusSearchMatch(): void {
  if (!searchState) return;
  const match = searchState.matches[searchState.activeIndex];
  if (!match) return;
  renderer.focusPageRect(match.pageIndex, match.rect);
  updatePageInfo();
}

function searchDebugState(): {
  query: string;
  activeIndex: number;
  activePage: number | null;
  matches: number;
  highlights: number;
} | null {
  if (!searchState) return null;
  const active = searchState.matches[searchState.activeIndex];
  return {
    query: searchState.query,
    activeIndex: searchState.activeIndex,
    activePage: active ? active.pageIndex : null,
    matches: searchState.matches.length,
    highlights: renderer.getSearchHighlights().length,
  };
}

function searchDocument(query: string): {
  matches: number;
  firstPage: number | null;
  items: SearchMatch[];
} {
  const trimmed = query.trim();
  const matches = findSearchMatches(trimmed);
  if (matches.length > 0) {
    searchState = { query: trimmed, matches, activeIndex: 0 };
    refreshSearchHighlights();
    focusSearchMatch();
  } else {
    searchState = null;
    renderer.clearSearchHighlights();
  }
  return {
    matches: matches.length,
    firstPage: matches.length > 0 ? matches[0].pageIndex : null,
    items: matches,
  };
}

async function copyTextToClipboard(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // fall through to execCommand fallback
  }
  try {
    const area = document.createElement('textarea');
    area.value = text;
    area.style.position = 'fixed';
    area.style.opacity = '0';
    document.body.append(area);
    area.select();
    const ok = document.execCommand('copy');
    area.remove();
    return ok;
  } catch {
    return false;
  }
}

function runSearch(advance = false, direction = 1): void {
  const query = searchInput.value.trim();
  if (!query) {
    toast('请输入搜索内容');
    return;
  }
  if (advance && searchState && searchState.query === query && searchState.matches.length > 0) {
    const count = searchState.matches.length;
    searchState.activeIndex = (searchState.activeIndex + direction + count) % count;
  } else {
    const matches = findSearchMatches(query);
    if (matches.length === 0) {
      searchState = null;
      renderer.clearSearchHighlights();
      toast(`未找到匹配文本：${query}`);
      return;
    }
    searchState = { query, matches, activeIndex: 0 };
  }
  refreshSearchHighlights();
  focusSearchMatch();
  const active = searchState.activeIndex + 1;
  const total = searchState.matches.length;
  const page = searchState.matches[searchState.activeIndex].pageIndex + 1;
  toast(`找到 ${total} 处匹配 · 第 ${active}/${total} 处 · 第 ${page} 页`);
}

async function copyCurrentPageText(): Promise<void> {
  if (!summary) return;
  const page = currentPageIndex();
  const text = pageText(page);
  if (!text.trim()) {
    toast(`第 ${page + 1} 页没有可复制文本`);
    return;
  }
  const ok = await copyTextToClipboard(text);
  toast(ok ? `已复制第 ${page + 1} 页文本（${text.length} 字符）` : '复制失败：剪贴板不可用', 4000);
}

function exportDocumentText(): void {
  if (!summary) return;
  const text = documentText();
  const blob = new Blob([text], { type: 'text/plain;charset=utf-8' });
  const url = URL.createObjectURL(blob);
  const link = document.createElement('a');
  link.href = url;
  link.download = `${fileName.replace(/\.pdf$/i, '') || 'document'}.txt`;
  document.body.append(link);
  link.click();
  link.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
  toast(`已导出全文文本（${text.length} 字符）`);
}

async function bootstrap(): Promise<void> {
  renderer = new SpatialRenderer(canvas, {
    onStatus: (text) => setStatus(text),
    onEditBlock: (block, rect) => openEditor(block, rect),
    onPortalChange: () => {
      updateStatus();
    },
    onOcrBoxClick: (pageIndex, box) => {
      void handleOcrBoxClick(pageIndex, box);
    },
  });

  editor = new FluidEditor({
    onPreview: async (blockId, text) => {
      try {
        return JSON.parse(wasm.preview_reflow(BigInt(blockId), text)) as ReflowResult;
      } catch (err) {
        console.warn('preview_reflow failed', err);
        return null;
      }
    },
    onCommit: async (block, text, allowShift) => {
      try {
        const t0 = performance.now();
        const outcome = JSON.parse(
          wasm.replace_text_with_options(BigInt(block.block_id), text, true, allowShift),
        ) as PatchOutcome;
        lastPatch = outcome;
        renderer.setSelectedBlock(null);
        refreshFromWasm(false);
        const ms = (performance.now() - t0).toFixed(1);
        const shift = outcome.shifted_blocks.length > 0 ? ` · 顺移 ${outcome.shifted_blocks.length} 块` : '';
        const fallback = outcome.fallback_font_used ? ' · 回退字体' : '';
        const scale = outcome.font_scale < 0.999 ? ` · 字号 ${Math.round(outcome.font_scale * 100)}%` : '';
        const tier = outcome.overflow_tier === 3 ? ' · 向下顺延' : '';
        toast(`已替换 · ${outcome.reflow.line_count} 行 · ${ms}ms${scale}${tier}${shift}${fallback}`);
        return 'committed';
      } catch (err) {
        const msg = err instanceof Error ? err.message : String(err);
        const missing = msg.match(/fallback font lacks glyphs[:：]\s*(.+)$/i);
        if (missing) {
          const chars = missing[1].trim();
          const hint = `缺少字形：${chars} · 回退字体不支持，请改用其他字符`;
          editor?.showGlyphWarning(hint);
          toast(hint, 6000);
          return 'failed';
        }
        if (!allowShift && /insufficient vertical space|overflow/i.test(msg)) {
          return 'needs_shift';
        }
        console.error(err);
        toast(`替换失败：${msg}`, 5000);
        return 'failed';
      }
    },
    onCancel: () => {
      renderer.setSelectedBlock(null);
    },
  });

  await initWasm();
  requestAnimationFrame(layoutOverlayLoop);
  setStatus(`PdfDecomp ${wasm.core_version()} · 就绪`);
  (window as unknown as { __pdfdecomp?: unknown }).__pdfdecomp = {
    renderer,
    editor,
    state: () => ({ summary, pages, blocks, links, lastPatch, layoutDetections, layoutStatus, layoutOverlayVisible, layoutProgress, layoutProgressEvents, lineageInfo, bridgeStatus, search: searchDebugState() }),
    uri: (blockId?: number | null) => (summary ? documentUri(summary.doc_id, blockId) : null),
    lineageUri: () => lineageInfo?.uri ?? null,
    openUri: (uri: string) => openPdfDecompUri(uri),
    openPdfBytes,
    savePdf,
    saveLineage,
    reconnectBridge,
    detectLayout: runOnnxLayout,
    ocrLayer: () => renderer.getOcrLayer(),
    ocrBoxRect: (box: OcrBox) => renderer.getOcrBoxScreenRect(box),
    pageText: (pageIndex: number) => pageText(pageIndex),
    documentText: () => documentText(),
    searchText: (query: string) => searchDocument(query),
    searchState: () => searchDebugState(),
    toggleLayoutOverlay,
    wasm,
  };

  const tauriDeepLink = (window as unknown as {
    __TAURI__?: {
      deepLink?: {
        getCurrent?: () => Promise<string[] | null>;
        onOpenUrl?: (cb: (urls: string[]) => void) => Promise<unknown>;
      };
    };
  }).__TAURI__?.deepLink;
  if (tauriDeepLink?.getCurrent) {
    void tauriDeepLink
      .getCurrent()
      .then((urls) => {
        for (const url of urls || []) void openPdfDecompUri(url);
      })
      .catch((err) => console.warn('deep-link getCurrent failed', err));
    void tauriDeepLink
      .onOpenUrl?.((urls) => {
        for (const url of urls || []) void openPdfDecompUri(url);
      })
      .catch((err) => console.warn('deep-link onOpenUrl failed', err));
  }

  const chromeStorage = (window as unknown as {
    chrome?: {
      storage?: {
        sync?: { get: (defaults: Record<string, string>, cb: (items: Record<string, string>) => void) => void };
        local?: { get: (defaults: Record<string, string>, cb: (items: Record<string, string>) => void) => void };
      };
    };
  }).chrome?.storage;
  const storageGet = (area: 'sync' | 'local', defaults: Record<string, string>) =>
    new Promise<Record<string, string>>((resolve) => {
      const store = chromeStorage?.[area];
      if (!store) {
        resolve(defaults);
        return;
      }
      store.get(defaults, (items) => resolve(items || defaults));
    });
  const storedSync = await storageGet('sync', { layoutModel: '', bridgeUrl: '', bridgeUri: '' });
  const storedLocal = await storageGet('local', { bridgeToken: '' });
  const bridgeParams = new URLSearchParams(window.location.search);
  if (storedSync.layoutModel && !bridgeParams.get('layoutModel')) {
    (window as unknown as { __PDFDECOMP_LAYOUT_MODEL__?: string }).__PDFDECOMP_LAYOUT_MODEL__ = storedSync.layoutModel;
  }
  if (window.location.protocol === 'pdfdecomp:') {
    void openPdfDecompUri(window.location.href);
  }
  const bridgeParam = bridgeParams.get('bridge') || storedSync.bridgeUrl || '';
  const bridgePort = bridgeParams.get('bridgePort');
  const bridgeToken =
    bridgeParams.get('token') || bridgeParams.get('bridgeToken') || storedLocal.bridgeToken || '';
  const bridgeUri = bridgeParams.get('uri') || storedSync.bridgeUri || '';
  const bridgeHandlers = {
    openDocument: async (bytes: Uint8Array, name: string) => {
      const ok = await openPdfBytes(bytes, name);
      if (!ok) throw new Error('failed to open PDF');
    },
    inspect: () => ({
      summary,
      blocks,
      links,
      uri: lineageInfo?.uri || (summary ? documentUri(summary.doc_id) : ''),
    }),
    save: () => {
      const out = wasm.get_last_output_bytes();
      const bytes = out && out.length > 0 ? out : sourceBytes ?? new Uint8Array();
      return { name: fileName, bytes };
    },
    replace: async (blockId: number, text: string, allowOverflowShift: boolean) => {
      const outcome = JSON.parse(
        wasm.replace_text_with_options(BigInt(blockId), text, true, allowOverflowShift),
      ) as PatchOutcome;
      lastPatch = outcome;
      renderer.setSelectedBlock(null);
      refreshFromWasm(false);
      return outcome;
    },
    onLineageFile: (info: LineageFileInfo) => {
      lineageInfo = info;
      toast(`LineageFS · ${info.name} · ${info.size_bytes} B`);
    },
    onLineageSaved: (result: { new_path: string; bytes: number }) => {
      toast(`LineageFS 已保存 · ${result.new_path.split(/[\\/]/).pop()} · ${result.bytes} B`);
    },
    onBridgeStatus: handleBridgeStatus,
  };
  const isLineage = Boolean(bridgeUri || bridgeParam.startsWith('pdfdecomp://'));
  if (isLineage) {
    let wsUrl = bridgeParam || '';
    if (wsUrl && !wsUrl.startsWith('ws://') && !wsUrl.startsWith('wss://')) {
      wsUrl = `ws://${wsUrl}/bridge`;
    }
    if (!wsUrl && bridgePort) wsUrl = `ws://127.0.0.1:${bridgePort}/bridge`;
    let uri = bridgeUri;
    if (uri.startsWith('pdfdecomp://')) {
      const parsed = parsePdfDecompUri(uri);
      if (parsed?.kind === 'open') {
        wsUrl = parsed.wsUrl || wsUrl;
        uri = parsed.uri || '';
      }
    }
    if (wsUrl) {
      lineageBridge = startLineageFsBridge({ wsUrl, token: bridgeToken, uri: uri || undefined }, bridgeHandlers);
    }
  } else if (bridgeParam || bridgePort) {
    if (bridgeParam.startsWith('ws://') || bridgeParam.startsWith('wss://')) {
      bridge = startBridge({ wsUrl: bridgeParam, token: bridgeToken }, bridgeHandlers);
    } else {
      const [host, portText] = bridgeParam ? bridgeParam.split(':') : ['127.0.0.1', bridgePort || ''];
      bridge = startBridge(
        { host: host || '127.0.0.1', port: Number(portText), token: bridgeToken },
        bridgeHandlers,
      );
    }
  }

  btnOpen.addEventListener('click', () => void openWithPicker());
  btnSave.addEventListener('click', () => void savePdf(false));
  btnSaveAs.addEventListener('click', () => void savePdf(true));
  btnFit.addEventListener('click', () => {
    renderer.fitPage(currentPageIndex());
    updatePageInfo();
  });
  btnFitAll.addEventListener('click', () => {
    renderer.fitAll();
    updatePageInfo();
  });
  btnLayout.addEventListener('click', () => void toggleLayoutOverlay());
  btnModel.addEventListener('click', () => void configureLayoutModel());
  btnOcr.addEventListener('click', () => {
    const scanned = pages.find((p) => p.is_scanned_image);
    const target = scanned ? scanned.page_index : currentPageIndex();
    void runOcrOnPage(target);
  });
  btnOcrAll.addEventListener('click', () => void runOcrAllScannedPages());
  btnSearch.addEventListener('click', () => runSearch());
  btnCopyText.addEventListener('click', () => void copyCurrentPageText());
  btnExportText.addEventListener('click', () => exportDocumentText());
  searchInput.addEventListener('keydown', (ev) => {
    if (ev.key === 'Enter') {
      ev.preventDefault();
      runSearch(true, ev.shiftKey ? -1 : 1);
    } else if (ev.key === 'Escape') {
      searchInput.blur();
    }
  });
  btnState.addEventListener('click', () => exportState());
  btnReset.addEventListener('click', () => window.location.reload());

  fileInput.addEventListener('change', () => {
    const file = fileInput.files?.[0];
    if (file) void openFile(file);
    fileInput.value = '';
  });

  window.addEventListener('keydown', (ev) => {
    if (editor.isOpen()) return;
    const mod = ev.ctrlKey || ev.metaKey;
    const target = ev.target as HTMLElement | null;
    const typing =
      target != null && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.isContentEditable);
    if (mod && ev.key.toLowerCase() === 'f') {
      ev.preventDefault();
      searchInput.focus();
      searchInput.select();
    } else if (typing) {
      return;
    } else if (mod && ev.key.toLowerCase() === 'o') {
      ev.preventDefault();
      void openWithPicker();
    } else if (mod && ev.key.toLowerCase() === 's') {
      ev.preventDefault();
      void savePdf(ev.shiftKey);
    } else if (ev.key === 'Escape') {
      renderer.closePortal();
    } else if (ev.key === 'f' || ev.key === 'F') {
      renderer.fitPage(currentPageIndex());
      updatePageInfo();
    } else if (ev.key === '0') {
      renderer.fitAll();
      updatePageInfo();
    } else if (ev.key === 'PageDown' || ev.key === 'ArrowRight') {
      renderer.fitPage(Math.min(pages.length - 1, currentPageIndex() + 1));
      updatePageInfo();
    } else if (ev.key === 'PageUp' || ev.key === 'ArrowLeft') {
      renderer.fitPage(Math.max(0, currentPageIndex() - 1));
      updatePageInfo();
    }
  });

  window.addEventListener('dragover', (ev) => {
    ev.preventDefault();
  });
  window.addEventListener('drop', (ev) => {
    ev.preventDefault();
    const file = ev.dataTransfer?.files?.[0];
    if (file && (file.type === 'application/pdf' || /\.pdf$/i.test(file.name))) {
      void openFile(file);
    } else if (file) {
      toast('请拖入 PDF 文件');
    }
  });

  window.addEventListener('message', (ev) => {
    const data = ev.data as { type?: string; bytes?: ArrayBuffer | Uint8Array; name?: string } | null;
    if (data && data.type === 'pdfdecomp-open' && data.bytes) {
      const bytes = data.bytes instanceof Uint8Array ? data.bytes : new Uint8Array(data.bytes);
      void openPdfBytes(bytes, data.name || 'document.pdf', (window as WindowWithFileSystem).__PDFDECOMP_FILE_HANDLE__ ?? null);
    }
  });

  window.setInterval(() => {
    updateStatus();
    updatePageInfo();
  }, 500);

  const w = window as WindowWithFileSystem;
  if (w.__PDFDECOMP_OPEN_BYTES__) {
    const raw = w.__PDFDECOMP_OPEN_BYTES__;
    const bytes = raw instanceof Uint8Array ? raw : new Uint8Array(raw);
    await openPdfBytes(bytes, w.__PDFDECOMP_OPEN_NAME__ || 'document.pdf', w.__PDFDECOMP_FILE_HANDLE__ ?? null);
    return;
  }

  const params = new URLSearchParams(window.location.search);
  const src = params.get('src');
  if (src) {
    try {
      const response = await fetch(src);
      if (!response.ok) throw new Error(`HTTP ${response.status}`);
      const bytes = new Uint8Array(await response.arrayBuffer());
      const name = src.split('/').pop()?.split('?')[0] || 'document.pdf';
      await openPdfBytes(bytes, name);
    } catch (err) {
      console.error(err);
      toast(`加载 ${src} 失败：${err instanceof Error ? err.message : String(err)}`, 5000);
    }
  }
}

function currentPageIndex(): number {
  if (pages.length === 0) return 0;
  const cam = renderer.getCamera();
  const cx = (canvas.clientWidth / 2 - cam.panX) / cam.zoom;
  const cy = (canvas.clientHeight / 2 - cam.panY) / cam.zoom;
  let current = 0;
  let best = Infinity;
  for (const p of renderer.placements) {
    const dx = Math.max(p.x - cx, 0, cx - (p.x + p.width));
    const dy = Math.max(p.y - cy, 0, cy - (p.y + p.height));
    const d = dx * dx + dy * dy;
    if (d < best) {
      best = d;
      current = p.pageIndex;
    }
  }
  return current;
}

void bootstrap();
