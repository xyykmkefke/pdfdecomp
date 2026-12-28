import init, * as wasm from './wasm/pkg/pdfdecomp_wasm.js';

let ready: Promise<void> | null = null;

export async function initWasm(): Promise<void> {
  if (ready) return ready;
  ready = (async () => {
    const globalB64 = (window as unknown as { __PDFDECOMP_WASM_BASE64__?: string }).__PDFDECOMP_WASM_BASE64__;
    if (globalB64) {
      const binary = atob(globalB64);
      const bytes = new Uint8Array(binary.length);
      for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
      await init(bytes);
      return;
    }
    const url = new URL('./wasm/pkg/pdfdecomp_wasm_bg.wasm', import.meta.url);
    const response = await fetch(url);
    if (!response.ok) throw new Error(`failed to fetch wasm: ${response.status}`);
    const bytes = new Uint8Array(await response.arrayBuffer());
    await init(bytes);
  })();
  return ready;
}

export { wasm };
