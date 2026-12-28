import init, * as wasm from './wasm/pkg/pdfdecomp_wasm.js';
import type { PageRenderData } from './types';

let ready: Promise<void> | null = null;
let wasmMemory: WebAssembly.Memory | null = null;

export async function initWasm(): Promise<void> {
  if (ready) return ready;
  ready = (async () => {
    const globalB64 = (window as unknown as { __PDFDECOMP_WASM_BASE64__?: string }).__PDFDECOMP_WASM_BASE64__;
    if (globalB64) {
      const binary = atob(globalB64);
      const bytes = new Uint8Array(binary.length);
      for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
      const out = await init({ module_or_path: bytes });
      wasmMemory = out.memory;
      return;
    }
    const url = new URL('./wasm/pkg/pdfdecomp_wasm_bg.wasm', import.meta.url);
    const response = await fetch(url);
    if (!response.ok) throw new Error(`failed to fetch wasm: ${response.status}`);
    const bytes = new Uint8Array(await response.arrayBuffer());
    const out = await init({ module_or_path: bytes });
    wasmMemory = out.memory;
  })();
  return ready;
}

export function getRenderDataZeroCopy(): PageRenderData[] {
  if (!wasmMemory) throw new Error('WASM memory is not initialized');
  const ptr = wasm.prepare_render_buffer();
  const len = wasm.render_buffer_len();
  const view = new Uint8Array(wasmMemory.buffer, ptr, len);
  return JSON.parse(new TextDecoder().decode(view)) as PageRenderData[];
}

export { wasm };
