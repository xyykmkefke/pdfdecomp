import type { PageRenderData } from './types';
import { wasm } from './wasm';

export interface LayoutDetection {
  class_id: number;
  class_name: string;
  confidence: number;
  bbox: { x0: number; y0: number; x1: number; y1: number };
}

export interface LayoutDetectionResult {
  used: boolean;
  detections: LayoutDetection[];
  reason?: string;
  source?: string;
}

export type LayoutProgressStage = 'runtime' | 'cache' | 'download' | 'verify' | 'session' | 'detect';

export interface LayoutProgress {
  stage: LayoutProgressStage;
  loaded?: number;
  total?: number;
  source?: string;
}

export interface LayoutOnnxOptions {
  conf?: number;
  iou?: number;
  onProgress?: (progress: LayoutProgress) => void;
}

export const BUILTIN_MODEL_TOKEN = 'builtin';
export const LAYOUT_MODEL_SHA256 = 'fece9af02f618b603ff7921ccec6861d13e7e1f9830e091dfb7e8ad9311e5b21';
export const DEFAULT_LAYOUT_MODEL_SOURCES = [
  {
    label: 'ModelScope',
    url: 'https://www.modelscope.cn/models/AI-ModelScope/DocLayout-YOLO-DocStructBench-onnx/resolve/master/doclayout_yolo_docstructbench_imgsz1024.onnx',
  },
  {
    label: 'HuggingFace',
    url: 'https://huggingface.co/wybxc/DocLayout-YOLO-DocStructBench-onnx/resolve/main/doclayout_yolo_docstructbench_imgsz1024.onnx',
  },
] as const;

const TARGET_SIZE = 1024;
const LAYOUT_MODEL_STORAGE_KEY = 'pdfdecomp.layoutModel';
const MODEL_CACHE_NAME = 'pdfdecomp-layout-model-v1';

interface OrtTensor {
  data: Float32Array;
  dims: readonly number[];
}

interface OrtSession {
  inputNames?: readonly string[];
  outputNames?: readonly string[];
  run(feeds: Record<string, unknown>): Promise<Record<string, OrtTensor>>;
}

interface OrtNamespace {
  Tensor: new (type: string, data: Float32Array, dims: number[]) => unknown;
  InferenceSession: {
    create(model: Uint8Array, options?: Record<string, unknown>): Promise<OrtSession>;
  };
}

let ortPromise: Promise<OrtNamespace> | null = null;
let sessionPromise: Promise<{ session: OrtSession; source: string } | null> | null = null;
let sessionKey = '';

function queryParam(name: string): string | null {
  return new URLSearchParams(window.location.search).get(name);
}

function storedModelUrl(): string | null {
  try {
    const value = window.localStorage.getItem(LAYOUT_MODEL_STORAGE_KEY)?.trim();
    return value ? value : null;
  } catch {
    return null;
  }
}

export function configuredModelUrl(): string | null {
  const w = window as unknown as { __PDFDECOMP_LAYOUT_MODEL__?: string };
  return queryParam('layoutModel') || w.__PDFDECOMP_LAYOUT_MODEL__ || storedModelUrl();
}

export function setConfiguredModelUrl(url: string | null): void {
  const value = url?.trim() || '';
  try {
    if (value) window.localStorage.setItem(LAYOUT_MODEL_STORAGE_KEY, value);
    else window.localStorage.removeItem(LAYOUT_MODEL_STORAGE_KEY);
  } catch {
    console.warn('layout model URL persistence unavailable');
  }
  sessionPromise = null;
  sessionKey = '';
}

function isBuiltinModelUrl(url: string): boolean {
  return DEFAULT_LAYOUT_MODEL_SOURCES.some((source) => source.url === url);
}

function modelUrls(): string[] {
  const configured = configuredModelUrl();
  if (!configured) return [];
  if (configured === BUILTIN_MODEL_TOKEN || configured === 'auto' || configured === 'default') {
    return DEFAULT_LAYOUT_MODEL_SOURCES.map((source) => source.url);
  }
  if (isBuiltinModelUrl(configured)) {
    return [configured, ...DEFAULT_LAYOUT_MODEL_SOURCES.map((source) => source.url).filter((url) => url !== configured)];
  }
  return [configured];
}

async function loadOrt(onProgress?: (progress: LayoutProgress) => void): Promise<OrtNamespace> {
  const w = window as unknown as { ort?: OrtNamespace };
  if (w.ort) return w.ort;
  if (!ortPromise) {
    onProgress?.({ stage: 'runtime' });
    const url =
      queryParam('ortUrl') ||
      'https://cdn.jsdelivr.net/npm/onnxruntime-web@1.19.2/dist/ort.min.js';
    ortPromise = new Promise<OrtNamespace>((resolve, reject) => {
      const script = document.createElement('script');
      script.src = url;
      script.async = true;
      script.onload = () => {
        if (w.ort) resolve(w.ort);
        else reject(new Error('onnxruntime-web loaded without global ort'));
      };
      script.onerror = () => reject(new Error('failed to load onnxruntime-web'));
      document.head.appendChild(script);
    }).catch((err) => {
      ortPromise = null;
      throw err;
    });
  }
  return ortPromise;
}

async function sha256Hex(bytes: Uint8Array): Promise<string | null> {
  if (typeof crypto === 'undefined' || !crypto.subtle) return null;
  try {
    const input = new Uint8Array(bytes.byteLength);
    input.set(bytes);
    const digest = await crypto.subtle.digest('SHA-256', input);
    return Array.from(new Uint8Array(digest))
      .map((byte) => byte.toString(16).padStart(2, '0'))
      .join('');
  } catch {
    return null;
  }
}

async function openModelCache(): Promise<Cache | null> {
  try {
    if (typeof caches === 'undefined') return null;
    return await caches.open(MODEL_CACHE_NAME);
  } catch {
    return null;
  }
}

async function downloadModel(
  url: string,
  onProgress?: (progress: LayoutProgress) => void,
): Promise<Uint8Array> {
  const response = await fetch(url);
  if (!response.ok) throw new Error(`HTTP ${response.status}`);
  const total = Number(response.headers.get('Content-Length') || 0);
  let lastEmit = 0;
  let lastLoaded = 0;
  const emit = (loaded: number, force = false) => {
    const now = performance.now();
    if (!force && now - lastEmit < 200 && loaded - lastLoaded < 1_000_000) return;
    lastEmit = now;
    lastLoaded = loaded;
    onProgress?.({ stage: 'download', loaded, total, source: url });
  };
  emit(0, true);
  if (!response.body) {
    const bytes = new Uint8Array(await response.arrayBuffer());
    emit(bytes.length, true);
    return bytes;
  }
  const reader = response.body.getReader();
  const chunks: Uint8Array[] = [];
  let loaded = 0;
  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    if (value) {
      chunks.push(value);
      loaded += value.length;
      emit(loaded);
    }
  }
  const bytes = new Uint8Array(loaded);
  let offset = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, offset);
    offset += chunk.length;
  }
  emit(loaded, true);
  return bytes;
}

async function loadModelBytes(
  onProgress?: (progress: LayoutProgress) => void,
): Promise<{ bytes: Uint8Array; url: string; cached: boolean } | null> {
  const urls = modelUrls();
  if (urls.length === 0) return null;
  const cache = await openModelCache();
  for (const url of urls) {
    if (!cache) break;
    try {
      const hit = await cache.match(url);
      if (!hit) continue;
      const bytes = new Uint8Array(await hit.arrayBuffer());
      if (isBuiltinModelUrl(url)) {
        onProgress?.({ stage: 'verify', loaded: bytes.length, total: bytes.length, source: url });
        const digest = await sha256Hex(bytes);
        if (digest && digest !== LAYOUT_MODEL_SHA256) {
          await cache.delete(url);
          continue;
        }
      }
      onProgress?.({ stage: 'cache', loaded: bytes.length, total: bytes.length, source: url });
      return { bytes, url, cached: true };
    } catch {
      continue;
    }
  }
  let lastError: unknown = null;
  for (const url of urls) {
    try {
      const bytes = await downloadModel(url, onProgress);
      if (isBuiltinModelUrl(url)) {
        onProgress?.({ stage: 'verify', loaded: bytes.length, total: bytes.length, source: url });
        const digest = await sha256Hex(bytes);
        if (digest && digest !== LAYOUT_MODEL_SHA256) {
          throw new Error(`SHA-256 mismatch: ${digest.slice(0, 12)}…`);
        }
      }
      if (cache) {
        try {
          const copy = new Uint8Array(bytes.byteLength);
          copy.set(bytes);
          await cache.put(url, new Response(copy, { headers: { 'Content-Type': 'application/octet-stream' } }));
        } catch {
          console.warn('layout model cache write failed');
        }
      }
      return { bytes, url, cached: false };
    } catch (err) {
      lastError = err;
    }
  }
  throw lastError ?? new Error('layout model download failed');
}

async function loadSession(
  onProgress?: (progress: LayoutProgress) => void,
): Promise<{ session: OrtSession; source: string } | null> {
  const urls = modelUrls();
  if (urls.length === 0) return null;
  const key = urls.join('|');
  if (sessionKey !== key) {
    sessionPromise = null;
    sessionKey = key;
  }
  if (!sessionPromise) {
    sessionPromise = (async () => {
      const ort = await loadOrt(onProgress);
      const model = await loadModelBytes(onProgress);
      if (!model) return null;
      onProgress?.({ stage: 'session', source: model.url });
      const session = await ort.InferenceSession.create(model.bytes, { executionProviders: ['wasm'] });
      return { session, source: model.url };
    })().catch((err) => {
      sessionPromise = null;
      throw err;
    });
  }
  return sessionPromise;
}

async function pageRgba(pageIndex: number): Promise<{ rgba: Uint8Array; width: number; height: number }> {
  const png = wasm.render_page_png(pageIndex, 1);
  const bitmap = await createImageBitmap(new Blob([new Uint8Array(png)], { type: 'image/png' }));
  const canvas = document.createElement('canvas');
  canvas.width = bitmap.width;
  canvas.height = bitmap.height;
  const ctx = canvas.getContext('2d', { willReadFrequently: true });
  if (!ctx) {
    bitmap.close();
    throw new Error('2d context unavailable');
  }
  ctx.drawImage(bitmap, 0, 0);
  bitmap.close();
  const image = ctx.getImageData(0, 0, canvas.width, canvas.height);
  return { rgba: new Uint8Array(image.data.buffer), width: canvas.width, height: canvas.height };
}

export async function detectLayoutWithOnnx(
  pageIndex: number,
  page: PageRenderData,
  options?: LayoutOnnxOptions,
): Promise<LayoutDetectionResult> {
  try {
    const loaded = await loadSession(options?.onProgress);
    if (!loaded) {
      return { used: false, detections: [], reason: 'no layoutModel configured; using heuristic layout' };
    }
    options?.onProgress?.({ stage: 'detect', source: loaded.source });
    const { rgba, width, height } = await pageRgba(pageIndex);
    const input = wasm.doclayout_preprocess_rgba(rgba, width, height, TARGET_SIZE);
    const ort = await loadOrt(options?.onProgress);
    const tensor = new ort.Tensor('float32', input, [1, 3, TARGET_SIZE, TARGET_SIZE]);
    const inputName = loaded.session.inputNames?.[0] || 'images';
    const results = await loaded.session.run({ [inputName]: tensor });
    const outputName = loaded.session.outputNames?.[0] || Object.keys(results)[0];
    const output = results[outputName];
    if (!output) throw new Error('layout model returned no output tensor');
    const dims = new Uint32Array(Array.from(output.dims));
    const m = page.media_box;
    const json = wasm.doclayout_decode(
      output.data,
      dims,
      m.x0,
      m.y0,
      m.x1,
      m.y1,
      width,
      height,
      TARGET_SIZE,
      options?.conf ?? 0.25,
      options?.iou ?? 0.45,
    );
    const detections = JSON.parse(json) as LayoutDetection[];
    return {
      used: detections.length > 0,
      detections,
      reason: detections.length > 0 ? undefined : 'no detections above threshold; using heuristic layout',
      source: loaded.source,
    };
  } catch (err) {
    return {
      used: false,
      detections: [],
      reason: `${err instanceof Error ? err.message : String(err)}; using heuristic layout`,
    };
  }
}
