export interface BridgeOptions {
  host?: string;
  port?: number;
  token: string;
  wsUrl?: string;
  uri?: string;
  mode?: 'local' | 'lineagefs';
}

export type BridgeStatusState = 'connecting' | 'open' | 'reconnecting' | 'closed' | 'error';

export interface BridgeStatus {
  state: BridgeStatusState;
  attempt?: number;
  detail?: string;
}

export interface BridgeHandlers {
  openDocument: (bytes: Uint8Array, name: string) => Promise<void>;
  inspect: () => { summary: unknown; blocks: unknown; links: unknown; uri: string };
  save: () => { name: string; bytes: Uint8Array };
  replace: (blockId: number, text: string, allowOverflowShift: boolean) => Promise<unknown>;
  onLineageFile?: (info: LineageFileInfo) => void;
  onLineageSaved?: (result: LineagePatchResult) => void;
  onLineageFileChanged?: (paths: string[]) => void;
  onBridgeStatus?: (status: BridgeStatus) => void;
}

export interface BridgeConnection {
  close: () => void;
  reconnect: () => void;
}

export interface LineageFileInfo {
  id: number;
  uri: string;
  path: string;
  name: string;
  extension: string;
  kind: string;
  size_bytes: number;
  modified_at_ms: number;
  island_id: number;
  version_stack_id: number;
  hash: string;
}

export interface LineagePatchResult {
  type: 'patch_applied';
  save_mode: string;
  new_path: string;
  new_hash: string;
  bytes: number;
  source_uri: string;
}

export interface ParsedPdfDecompUri {
  kind: 'open' | 'doc';
  wsUrl?: string;
  token?: string;
  uri?: string;
  docId?: string;
  blockId?: number | null;
}

export function documentUri(docId: string, blockId?: number | null): string {
  return `pdfdecomp://doc/${docId}${blockId != null ? `#block=${blockId}` : ''}`;
}

export function parsePdfDecompUri(input: string): ParsedPdfDecompUri | null {
  let url: URL;
  try {
    url = new URL(input);
  } catch {
    return null;
  }
  if (url.protocol !== 'pdfdecomp:') return null;
  if (url.host === 'open') {
    return {
      kind: 'open',
      wsUrl: url.searchParams.get('bridge') || url.searchParams.get('ws') || undefined,
      token: url.searchParams.get('token') || undefined,
      uri: url.searchParams.get('uri') || undefined,
    };
  }
  if (url.host === 'doc') {
    const docId = decodeURIComponent(url.pathname.replace(/^\/+/, ''));
    const hash = new URLSearchParams(url.hash.replace(/^#/, ''));
    const blockText = hash.get('block');
    return {
      kind: 'doc',
      docId,
      blockId: blockText != null && blockText !== '' ? Number(blockText) : null,
    };
  }
  return null;
}

function bytesToBase64(bytes: Uint8Array): string {
  let binary = '';
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return btoa(binary);
}

function base64ToBytes(b64: string): Uint8Array {
  const binary = atob(b64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  return bytes;
}

function resolveWsUrl(options: BridgeOptions): string | null {
  if (options.wsUrl) return options.wsUrl;
  if (!options.host || !options.port) return null;
  return `ws://${options.host}:${options.port}/`;
}

export function startBridge(options: BridgeOptions, handlers: BridgeHandlers): BridgeConnection | null {
  let url = resolveWsUrl(options);
  if (!url) return null;
  if (options.token && !url.includes('token=')) {
    url += `${url.includes('?') ? '&' : '?'}token=${encodeURIComponent(options.token)}`;
  }
  let ws: WebSocket | null = null;
  let closed = false;
  let attempts = 0;
  let timer: number | null = null;
  let generation = 0;

  const send = (payload: unknown) => {
    if (ws && ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify(payload));
  };

  const scheduleReconnect = () => {
    if (closed) return;
    attempts += 1;
    const delay = Math.min(8000, 500 * 2 ** Math.min(attempts - 1, 4));
    handlers.onBridgeStatus?.({ state: 'reconnecting', attempt: attempts, detail: `retry in ${delay}ms` });
    timer = window.setTimeout(() => {
      timer = null;
      connect();
    }, delay);
  };

  const connect = () => {
    if (closed) return;
    const gen = ++generation;
    handlers.onBridgeStatus?.({ state: attempts > 0 ? 'reconnecting' : 'connecting', attempt: attempts || undefined });
    try {
      ws = new WebSocket(url);
    } catch (err) {
      console.warn('PdfDecomp bridge: failed to create WebSocket', err);
      handlers.onBridgeStatus?.({ state: 'error', detail: String(err) });
      scheduleReconnect();
      return;
    }
    ws.addEventListener('open', () => {
      if (gen !== generation) return;
      attempts = 0;
      handlers.onBridgeStatus?.({ state: 'open' });
      send({ type: 'hello', token: options.token, ...handlers.inspect() });
    });
    ws.addEventListener('message', (ev) => {
      if (gen !== generation) return;
      let msg: Record<string, unknown>;
      try {
        msg = JSON.parse(String(ev.data)) as Record<string, unknown>;
      } catch {
        return;
      }
      const type = String(msg.type || '');
      const id = msg.id;
      if (type === 'ping') {
        send({ type: 'pong', id });
        return;
      }
      if (type === 'open') {
        const name = String(msg.name || 'document.pdf');
        const bytes = base64ToBytes(String(msg.bytes_base64 || ''));
        void handlers.openDocument(bytes, name).then(
          () => send({ type: 'open_result', id, ok: true, ...handlers.inspect() }),
          (err) => send({ type: 'open_result', id, ok: false, error: String(err) }),
        );
        return;
      }
      if (type === 'inspect') {
        send({ type: 'inspect_result', id, ...handlers.inspect() });
        return;
      }
      if (type === 'save') {
        try {
          const out = handlers.save();
          send({ type: 'save_result', id, ok: true, name: out.name, bytes_base64: bytesToBase64(out.bytes) });
        } catch (err) {
          send({ type: 'save_result', id, ok: false, error: String(err) });
        }
        return;
      }
      if (type === 'replace') {
        const blockId = Number(msg.block_id);
        const text = String(msg.new_text || '');
        const allowShift = Boolean(msg.allow_overflow_shift);
        void handlers.replace(blockId, text, allowShift).then(
          (outcome) => send({ type: 'replace_result', id, ok: true, outcome, ...handlers.inspect() }),
          (err) => send({ type: 'replace_result', id, ok: false, error: String(err) }),
        );
      }
    });
    ws.addEventListener('error', () => {
      if (gen !== generation) return;
      console.warn('PdfDecomp bridge: connection error');
      handlers.onBridgeStatus?.({ state: 'error', detail: 'connection error' });
    });
    ws.addEventListener('close', () => {
      if (gen !== generation) return;
      ws = null;
      if (closed) {
        handlers.onBridgeStatus?.({ state: 'closed' });
        return;
      }
      scheduleReconnect();
    });
  };

  connect();
  return {
    close: () => {
      closed = true;
      generation += 1;
      if (timer != null) window.clearTimeout(timer);
      timer = null;
      ws?.close();
      ws = null;
      handlers.onBridgeStatus?.({ state: 'closed' });
    },
    reconnect: () => {
      if (closed) return;
      generation += 1;
      if (timer != null) window.clearTimeout(timer);
      timer = null;
      attempts = 0;
      try {
        ws?.close();
      } catch {
        // ignore
      }
      ws = null;
      connect();
    },
  };
}

/**
 * Client for the LineageFS bridge protocol (`lineagefs-bridge/v1`).
 *
 * The bridge authenticates with `{type:"auth", token}` first, then serves
 * `resolve_uri`, `read_chunk` and `apply_patch`. PdfDecomp uses it to open a
 * `lineagefs://file/<blake3>` URI and write edits back as a new version or
 * in-place patch.
 */
export class LineageFsBridge {
  private ws: WebSocket | null = null;
  private nextId = 1;
  private pending: Array<{ expected: string; resolve: (v: Record<string, unknown>) => void; reject: (e: Error) => void }> = [];
  private authed = false;
  private authWaiters: Array<{ resolve: () => void; reject: (e: Error) => void }> = [];
  private fileInfo: LineageFileInfo | null = null;
  private handlers: BridgeHandlers;
  private options: BridgeOptions;
  private url: string;
  private closedByUser = false;
  private opened = false;
  private attempts = 0;
  private timer: number | null = null;
  private generation = 0;

  constructor(options: BridgeOptions, handlers: BridgeHandlers) {
    this.options = options;
    this.handlers = handlers;
    const url = resolveWsUrl(options);
    if (!url) throw new Error('missing bridge WebSocket URL');
    this.url = url;
    this.connect();
  }

  private connect(): void {
    if (this.closedByUser) return;
    const gen = ++this.generation;
    this.authed = false;
    this.handlers.onBridgeStatus?.({
      state: this.attempts > 0 ? 'reconnecting' : 'connecting',
      attempt: this.attempts || undefined,
    });
    let ws: WebSocket;
    try {
      ws = new WebSocket(this.url);
    } catch (err) {
      this.handlers.onBridgeStatus?.({ state: 'error', detail: String(err) });
      this.scheduleReconnect();
      return;
    }
    this.ws = ws;
    ws.addEventListener('open', () => {
      if (gen !== this.generation) return;
      ws.send(JSON.stringify({ type: 'auth', token: this.options.token }));
    });
    ws.addEventListener('message', (ev) => {
      if (gen !== this.generation) return;
      this.onMessage(ev);
    });
    ws.addEventListener('error', () => {
      if (gen !== this.generation) return;
      console.warn('PdfDecomp LineageFS bridge: connection error');
      this.handlers.onBridgeStatus?.({ state: 'error', detail: 'connection error' });
      this.rejectAll(new Error('bridge connection error'));
    });
    ws.addEventListener('close', () => {
      if (gen !== this.generation) return;
      this.ws = null;
      this.authed = false;
      this.rejectAll(new Error('bridge connection closed'));
      if (this.closedByUser) {
        this.handlers.onBridgeStatus?.({ state: 'closed' });
        return;
      }
      this.scheduleReconnect();
    });
  }

  private scheduleReconnect(): void {
    if (this.closedByUser) return;
    this.attempts += 1;
    const delay = Math.min(8000, 500 * 2 ** Math.min(this.attempts - 1, 4));
    this.handlers.onBridgeStatus?.({
      state: 'reconnecting',
      attempt: this.attempts,
      detail: `retry in ${delay}ms`,
    });
    this.timer = window.setTimeout(() => {
      this.timer = null;
      this.connect();
    }, delay);
  }

  reconnect(): void {
    if (this.closedByUser) return;
    this.generation += 1;
    if (this.timer != null) window.clearTimeout(this.timer);
    this.timer = null;
    this.attempts = 0;
    try {
      this.ws?.close();
    } catch {
      // ignore
    }
    this.ws = null;
    this.connect();
  }

  get info(): LineageFileInfo | null {
    return this.fileInfo;
  }

  private rejectAll(err: Error): void {
    for (const waiter of this.authWaiters.splice(0)) waiter.reject(err);
    for (const p of this.pending.splice(0)) p.reject(err);
  }

  private onMessage(ev: MessageEvent): void {
    let msg: Record<string, unknown>;
    try {
      msg = JSON.parse(String(ev.data)) as Record<string, unknown>;
    } catch {
      return;
    }
    const type = String(msg.type || '');
    if (type === 'auth_ok') {
      this.authed = true;
      this.attempts = 0;
      this.handlers.onBridgeStatus?.({ state: 'open' });
      for (const waiter of this.authWaiters.splice(0)) waiter.resolve();
      if (this.options.uri && !this.opened) {
        this.opened = true;
        void this.openUri(this.options.uri).catch((err) => console.warn('LineageFS open failed', err));
      }
      return;
    }
    if (type === 'error') {
      const err = new Error(String(msg.message || msg.code || 'bridge error'));
      const waiter = this.pending.shift();
      if (waiter) waiter.reject(err);
      else console.warn('LineageFS bridge error:', msg);
      return;
    }
    if (type === 'file_info') {
      const file = msg.file as LineageFileInfo | undefined;
      if (file) {
        this.fileInfo = file;
        this.handlers.onLineageFile?.(file);
      }
    }
    const waiterIndex = this.pending.findIndex((p) => p.expected === type);
    if (waiterIndex >= 0) {
      const [waiter] = this.pending.splice(waiterIndex, 1);
      waiter.resolve(msg);
    }
    if (type === 'patch_applied') {
      this.handlers.onLineageSaved?.(msg as unknown as LineagePatchResult);
    }
    if (type === 'file_changed') {
      const paths = Array.isArray(msg.paths) ? msg.paths.map(String) : [];
      this.handlers.onLineageFileChanged?.(paths);
    }
  }

  private waitAuth(timeoutMs = 8000): Promise<void> {
    if (this.authed) return Promise.resolve();
    return new Promise((resolve, reject) => {
      const timer = window.setTimeout(() => reject(new Error('LineageFS bridge auth timeout')), timeoutMs);
      this.authWaiters.push({
        resolve: () => {
          window.clearTimeout(timer);
          resolve();
        },
        reject: (err) => {
          window.clearTimeout(timer);
          reject(err);
        },
      });
    });
  }

  private async request(
    payload: Record<string, unknown>,
    expected: string,
    timeoutMs = 30000,
  ): Promise<Record<string, unknown>> {
    await this.waitAuth();
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      const entry = {
        expected,
        resolve: (v: Record<string, unknown>) => {
          window.clearTimeout(timer);
          resolve(v);
        },
        reject: (e: Error) => {
          window.clearTimeout(timer);
          reject(e);
        },
      };
      const timer = window.setTimeout(() => {
        const idx = this.pending.indexOf(entry);
        if (idx >= 0) this.pending.splice(idx, 1);
        reject(new Error(`LineageFS bridge request timeout: ${String(payload.type)}`));
      }, timeoutMs);
      if (!this.ws || this.ws.readyState !== WebSocket.OPEN) {
        window.clearTimeout(timer);
        reject(new Error('LineageFS bridge is not connected'));
        return;
      }
      this.pending.push(entry);
      this.ws.send(JSON.stringify({ ...payload, id }));
    });
  }

  async resolveUri(uri: string): Promise<LineageFileInfo> {
    const res = await this.request({ type: 'resolve_uri', uri }, 'file_info');
    const file = res.file as LineageFileInfo | undefined;
    if (!file) throw new Error('resolve_uri returned no file');
    this.fileInfo = file;
    this.handlers.onLineageFile?.(file);
    return file;
  }

  async readUri(uri: string): Promise<{ info: LineageFileInfo; bytes: Uint8Array }> {
    const info = await this.resolveUri(uri);
    const chunks: Uint8Array[] = [];
    let offset = 0;
    const length = 1024 * 1024;
    for (;;) {
      const res = await this.request({ type: 'read_chunk', uri, offset, length }, 'chunk');
      const data = base64ToBytes(String(res.data_base64 || ''));
      chunks.push(data);
      offset += data.length;
      if (res.eof || data.length === 0) break;
    }
    const total = chunks.reduce((n, c) => n + c.length, 0);
    const bytes = new Uint8Array(total);
    let pos = 0;
    for (const c of chunks) {
      bytes.set(c, pos);
      pos += c.length;
    }
    return { info, bytes };
  }

  async openUri(uri: string): Promise<void> {
    const { info, bytes } = await this.readUri(uri);
    await this.handlers.openDocument(bytes, info.name);
  }

  async applyPatch(
    bytes: Uint8Array,
    options?: { saveMode?: 'new_version' | 'in_place'; newName?: string; uri?: string; baseHash?: string },
  ): Promise<LineagePatchResult> {
    const uri = options?.uri || this.fileInfo?.uri || this.options.uri;
    if (!uri) throw new Error('no LineageFS URI is open');
    const baseHash = options?.baseHash || this.fileInfo?.hash || '';
    const res = await this.request(
      {
        type: 'apply_patch',
        uri,
        base_hash: baseHash,
        patch_base64: bytesToBase64(bytes),
        save_mode: options?.saveMode || 'new_version',
        patch_mode: 'replace',
        new_name: options?.newName,
      },
      'patch_applied',
    );
    const result = res as unknown as LineagePatchResult;
    if (result.new_hash && this.fileInfo) {
      this.fileInfo = {
        ...this.fileInfo,
        hash: options?.saveMode === 'in_place' ? result.new_hash : this.fileInfo.hash,
        path: result.new_path,
      };
    }
    this.handlers.onLineageSaved?.(result);
    return result;
  }

  async ping(): Promise<void> {
    await this.request({ type: 'ping' }, 'pong');
  }

  close(): void {
    this.closedByUser = true;
    this.generation += 1;
    if (this.timer != null) window.clearTimeout(this.timer);
    this.timer = null;
    try {
      this.ws?.close();
    } catch {
      // ignore
    }
    this.ws = null;
    this.handlers.onBridgeStatus?.({ state: 'closed' });
  }
}

export function startLineageFsBridge(options: BridgeOptions, handlers: BridgeHandlers): LineageFsBridge | null {
  try {
    return new LineageFsBridge(options, handlers);
  } catch (err) {
    console.warn('PdfDecomp LineageFS bridge: failed to start', err);
    return null;
  }
}
