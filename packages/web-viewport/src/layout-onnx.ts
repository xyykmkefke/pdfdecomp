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
}

const TARGET_SIZE = 1024;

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

const LAYOUT_MODEL_STORAGE_KEY = 'pdfdecomp.layoutModel';

let ortPromise: Promise<OrtNamespace> | null = null;
let sessionPromise: Promise<OrtSession | null> | null = null;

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
}

function modelUrl(): string | null {
  return configuredModelUrl();
}

async function loadOrt(): Promise<OrtNamespace> {
  const w = window as unknown as { ort?: OrtNamespace };
  if (w.ort) return w.ort;
  if (!ortPromise) {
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
    });
  }
  return ortPromise;
}

async function loadSession(): Promise<OrtSession | null> {
  const url = modelUrl();
  if (!url) return null;
  if (!sessionPromise) {
    sessionPromise = (async () => {
      const ort = await loadOrt();
      const response = await fetch(url);
      if (!response.ok) throw new Error(`layout model fetch failed: HTTP ${response.status}`);
      const bytes = new Uint8Array(await response.arrayBuffer());
      return ort.InferenceSession.create(bytes, { executionProviders: ['wasm'] });
    })();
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
  options?: { conf?: number; iou?: number },
): Promise<LayoutDetectionResult> {
  try {
    const session = await loadSession();
    if (!session) {
      return { used: false, detections: [], reason: 'no layoutModel configured; using heuristic layout' };
    }
    const { rgba, width, height } = await pageRgba(pageIndex);
    const input = wasm.doclayout_preprocess_rgba(rgba, width, height, TARGET_SIZE);
    const ort = await loadOrt();
    const tensor = new ort.Tensor('float32', input, [1, 3, TARGET_SIZE, TARGET_SIZE]);
    const inputName = session.inputNames?.[0] || 'images';
    const results = await session.run({ [inputName]: tensor });
    const outputName = session.outputNames?.[0] || Object.keys(results)[0];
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
    };
  } catch (err) {
    return {
      used: false,
      detections: [],
      reason: `${err instanceof Error ? err.message : String(err)}; using heuristic layout`,
    };
  }
}
