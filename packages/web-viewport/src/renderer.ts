import { pdfRectToDisplay, pdfToDisplay, pageDisplaySize, renderPageCanvas, PAGE_TEXTURE_SCALE } from './page-canvas';
import type {
  BlockSummary,
  Camera,
  PagePlacement,
  PageRenderData,
  PdfRect,
  PortalState,
  SemanticLink,
} from './types';
import { wasm } from './wasm';

function bytesToBlob(bytes: Uint8Array, type: string): Blob {
  const copy = new Uint8Array(bytes.byteLength);
  copy.set(bytes);
  return new Blob([copy.buffer], { type });
}

const PAGE_GAP = 64;
const PORTAL_WIDTH = 360;
const PORTAL_HEIGHT = 460;

interface PageTextureEntry {
  texture: GPUTexture;
  bindGroup: GPUBindGroup;
  width: number;
  height: number;
  lastUsed: number;
}

interface TexturedDraw {
  bindGroup: GPUBindGroup;
  start: number;
  count: number;
}

interface SolidVertex {
  x: number;
  y: number;
  r: number;
  g: number;
  b: number;
  a: number;
}

interface TexVertex {
  x: number;
  y: number;
  u: number;
  v: number;
  r: number;
  g: number;
  b: number;
  a: number;
}

const SHADER = /* wgsl */ `
struct Uniforms {
  resolution: vec2<f32>,
  pad: vec2<f32>,
};
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var tex: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

struct VSOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) uv: vec2<f32>,
  @location(1) color: vec4<f32>,
};

@vertex
fn vs_solid(@location(0) pos: vec2<f32>, @location(1) color: vec4<f32>) -> VSOut {
  var out: VSOut;
  let ndc = vec2<f32>(pos.x / u.resolution.x * 2.0 - 1.0, 1.0 - pos.y / u.resolution.y * 2.0);
  out.pos = vec4<f32>(ndc, 0.0, 1.0);
  out.uv = vec2<f32>(0.0, 0.0);
  out.color = color;
  return out;
}

@fragment
fn fs_solid(in: VSOut) -> @location(0) vec4<f32> {
  return in.color;
}

@vertex
fn vs_tex(@location(0) pos: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) color: vec4<f32>) -> VSOut {
  var out: VSOut;
  let ndc = vec2<f32>(pos.x / u.resolution.x * 2.0 - 1.0, 1.0 - pos.y / u.resolution.y * 2.0);
  out.pos = vec4<f32>(ndc, 0.0, 1.0);
  out.uv = uv;
  out.color = color;
  return out;
}

@fragment
fn fs_tex(in: VSOut) -> @location(0) vec4<f32> {
  return textureSample(tex, samp, in.uv) * in.color;
}
`;

export interface OcrBox {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
  text: string;
  confidence?: number;
  angle_deg: number;
  ink_rgb: [number, number, number];
}

export interface SearchHighlight {
  pageIndex: number;
  rect: PdfRect;
  active: boolean;
}

export interface RendererCallbacks {
  onStatus?: (text: string) => void;
  onEditBlock?: (block: BlockSummary, screenRect: { x: number; y: number; w: number; h: number }) => void;
  onPortalChange?: (portal: PortalState | null) => void;
  onOcrBoxClick?: (pageIndex: number, box: OcrBox) => void;
}

export class SpatialRenderer {
  readonly canvas: HTMLCanvasElement;
  private callbacks: RendererCallbacks;
  private pages: PageRenderData[] = [];
  placements: PagePlacement[] = [];
  private blocks: BlockSummary[] = [];
  private links: SemanticLink[] = [];
  private camera: Camera = { panX: 0, panY: 0, zoom: 1 };
  private portals: PortalState[] = [];
  private selectedBlockId: number | null = null;
  private hoverLink: SemanticLink | null = null;
  private dirty = true;
  private raf = 0;
  private dpr = Math.max(1, window.devicePixelRatio || 1);
  private dragging = false;
  private dragMoved = 0;
  private portalDragLink: SemanticLink | null = null;
  private portalDragActive = false;
  private portalPan: {
    portal: PortalState;
    startX: number;
    startY: number;
    panX: number;
    panY: number;
  } | null = null;
  private lastPointer = { x: 0, y: 0 };
  private lastFrameTime = 0;
  private fps = 0;
  private backend: 'webgpu' | 'canvas2d' = 'canvas2d';
  private gpuReady = false;
  private portalLabels: HTMLDivElement[] = [];
  private ocrLayer: { pageIndex: number; imageWidth: number; imageHeight: number; boxes: OcrBox[] } | null = null;
  private searchHighlights: SearchHighlight[] = [];

  // WebGPU resources.
  private device: GPUDevice | null = null;
  private context: GPUCanvasContext | null = null;
  private format: GPUTextureFormat = 'bgra8unorm';
  private solidPipeline: GPURenderPipeline | null = null;
  private texturePipeline: GPURenderPipeline | null = null;
  private bindGroupLayout: GPUBindGroupLayout | null = null;
  private uniformBuffer: GPUBuffer | null = null;
  private whiteBindGroup: GPUBindGroup | null = null;
  private sampler: GPUSampler | null = null;
  private solidBuffer: GPUBuffer | null = null;
  private solidCapacity = 0;
  private texBuffer: GPUBuffer | null = null;
  private texCapacity = 0;
  private pageTextures = new Map<number, PageTextureEntry>();
  private pageTextureLoading = new Set<number>();
  private pageCanvasCache = new Map<number, HTMLCanvasElement>();
  private scannedBitmaps = new Map<number, ImageBitmap>();
  private scannedLoading = new Set<number>();

  constructor(canvas: HTMLCanvasElement, callbacks: RendererCallbacks = {}) {
    this.canvas = canvas;
    this.callbacks = callbacks;
    this.bindEvents();
    this.resize();
    void this.initWebGPU();
    this.loop();
  }

  private async initWebGPU(): Promise<void> {
    try {
      const gpu = (navigator as Navigator & { gpu?: GPU }).gpu;
      if (!gpu) {
        this.backend = 'canvas2d';
        this.callbacks.onStatus?.('Canvas2D fallback · WebGPU unavailable');
        return;
      }
      const adapter = await gpu.requestAdapter({ powerPreference: 'high-performance' });
      if (!adapter) {
        this.backend = 'canvas2d';
        this.callbacks.onStatus?.('Canvas2D fallback · no GPU adapter');
        return;
      }
      const device = await adapter.requestDevice();
      const context = this.canvas.getContext('webgpu') as GPUCanvasContext | null;
      if (!context) {
        this.backend = 'canvas2d';
        return;
      }
      this.device = device;
      this.context = context;
      this.format = gpu.getPreferredCanvasFormat();
      context.configure({ device, format: this.format, alphaMode: 'opaque' });
      this.createPipelines();
      this.backend = 'webgpu';
      this.dirty = true;
      this.callbacks.onStatus?.('WebGPU · 60fps spatial canvas');
    } catch (err) {
      console.warn('WebGPU init failed, using Canvas2D fallback', err);
      this.backend = 'canvas2d';
      this.callbacks.onStatus?.('Canvas2D fallback');
    } finally {
      this.gpuReady = true;
      this.dirty = true;
    }
  }

  private createPipelines(): void {
    const device = this.device;
    if (!device) return;
    const module = device.createShaderModule({ code: SHADER });
    const bindGroupLayout = device.createBindGroupLayout({
      entries: [
        { binding: 0, visibility: GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT, buffer: { type: 'uniform' } },
        { binding: 1, visibility: GPUShaderStage.FRAGMENT, texture: { sampleType: 'float' } },
        { binding: 2, visibility: GPUShaderStage.FRAGMENT, sampler: { type: 'filtering' } },
      ],
    });
    this.bindGroupLayout = bindGroupLayout;
    const pipelineLayout = device.createPipelineLayout({ bindGroupLayouts: [bindGroupLayout] });
    this.solidPipeline = device.createRenderPipeline({
      layout: pipelineLayout,
      vertex: {
        module,
        entryPoint: 'vs_solid',
        buffers: [
          {
            arrayStride: 24,
            attributes: [
              { shaderLocation: 0, offset: 0, format: 'float32x2' },
              { shaderLocation: 1, offset: 8, format: 'float32x4' },
            ],
          },
        ],
      },
      fragment: {
        module,
        entryPoint: 'fs_solid',
        targets: [
          {
            format: this.format,
            blend: {
              color: { srcFactor: 'src-alpha', dstFactor: 'one-minus-src-alpha', operation: 'add' },
              alpha: { srcFactor: 'one', dstFactor: 'one-minus-src-alpha', operation: 'add' },
            },
          },
        ],
      },
      primitive: { topology: 'triangle-list' },
    });
    this.texturePipeline = device.createRenderPipeline({
      layout: pipelineLayout,
      vertex: {
        module,
        entryPoint: 'vs_tex',
        buffers: [
          {
            arrayStride: 32,
            attributes: [
              { shaderLocation: 0, offset: 0, format: 'float32x2' },
              { shaderLocation: 1, offset: 8, format: 'float32x2' },
              { shaderLocation: 2, offset: 16, format: 'float32x4' },
            ],
          },
        ],
      },
      fragment: {
        module,
        entryPoint: 'fs_tex',
        targets: [
          {
            format: this.format,
            blend: {
              color: { srcFactor: 'src-alpha', dstFactor: 'one-minus-src-alpha', operation: 'add' },
              alpha: { srcFactor: 'one', dstFactor: 'one-minus-src-alpha', operation: 'add' },
            },
          },
        ],
      },
      primitive: { topology: 'triangle-list' },
    });
    this.uniformBuffer = device.createBuffer({
      size: 16,
      usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
    });
    this.sampler = device.createSampler({
      magFilter: 'linear',
      minFilter: 'linear',
      addressModeU: 'clamp-to-edge',
      addressModeV: 'clamp-to-edge',
    });
    const white = device.createTexture({
      size: [1, 1],
      format: 'rgba8unorm',
      usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST,
    });
    device.queue.writeTexture({ texture: white }, new Uint8Array([255, 255, 255, 255]), { bytesPerRow: 4 }, [1, 1]);
    this.whiteBindGroup = device.createBindGroup({
      layout: bindGroupLayout,
      entries: [
        { binding: 0, resource: { buffer: this.uniformBuffer } },
        { binding: 1, resource: white.createView() },
        { binding: 2, resource: this.sampler },
      ],
    });
  }

  setDocument(pages: PageRenderData[], blocks: BlockSummary[], links: SemanticLink[]): void {
    this.pages = pages;
    this.blocks = blocks;
    this.links = links;
    this.portals = [];
    this.selectedBlockId = null;
    this.hoverLink = null;
    this.searchHighlights = [];
    this.pageTextures.forEach((entry) => entry.texture.destroy());
    this.pageTextures.clear();
    this.pageCanvasCache.clear();
    this.scannedBitmaps.clear();
    this.scannedLoading.clear();
    this.pageTextureLoading.clear();
    this.computePlacements();
    this.fitPage(0);
    this.dirty = true;
  }

  refreshDocument(pages: PageRenderData[], blocks: BlockSummary[], links: SemanticLink[]): void {
    this.pages = pages;
    this.blocks = blocks;
    this.links = links;
    this.pageTextures.forEach((entry) => entry.texture.destroy());
    this.pageTextures.clear();
    this.pageCanvasCache.clear();
    this.pageTextureLoading.clear();
    this.computePlacements();
    this.dirty = true;
  }

  setScannedBitmap(pageIndex: number, bitmap: ImageBitmap): void {
    this.scannedBitmaps.set(pageIndex, bitmap);
    this.pageCanvasCache.delete(pageIndex);
    const entry = this.pageTextures.get(pageIndex);
    if (entry) {
      entry.texture.destroy();
      this.pageTextures.delete(pageIndex);
    }
    this.dirty = true;
  }

  setOcrLayer(pageIndex: number, imageWidth: number, imageHeight: number, boxes: OcrBox[]): void {
    this.ocrLayer = { pageIndex, imageWidth, imageHeight, boxes };
    this.dirty = true;
  }

  clearOcrLayer(): void {
    this.ocrLayer = null;
    this.dirty = true;
  }

  getOcrLayer(): { pageIndex: number; imageWidth: number; imageHeight: number; boxes: OcrBox[] } | null {
    return this.ocrLayer ? { ...this.ocrLayer } : null;
  }

  getOcrBoxScreenRect(box: OcrBox): { x: number; y: number; w: number; h: number } | null {
    if (!this.ocrLayer) return null;
    const r = this.ocrBoxDisplayRect(box);
    if (!r) return null;
    const a = this.displayToScreen(this.ocrLayer.pageIndex, r.x0, r.y0);
    const b = this.displayToScreen(this.ocrLayer.pageIndex, r.x1, r.y1);
    return { x: a.x, y: a.y, w: b.x - a.x, h: b.y - a.y };
  }

  setSearchHighlights(highlights: SearchHighlight[]): void {
    this.searchHighlights = highlights.map((h) => ({ ...h, rect: { ...h.rect } }));
    this.dirty = true;
  }

  clearSearchHighlights(): void {
    if (this.searchHighlights.length === 0) return;
    this.searchHighlights = [];
    this.dirty = true;
  }

  getSearchHighlights(): SearchHighlight[] {
    return this.searchHighlights.map((h) => ({ ...h, rect: { ...h.rect } }));
  }

  focusPageRect(pageIndex: number, rect: PdfRect): void {
    this.fitPage(pageIndex);
    const page = this.pages[pageIndex];
    const p = this.getPlacement(pageIndex);
    if (!page || !p) return;
    const d = pdfRectToDisplay(page, rect);
    const cx = p.x + (d.x0 + d.x1) * 0.5;
    const cy = p.y + (d.y0 + d.y1) * 0.5;
    const cw = this.canvas.clientWidth;
    const ch = this.canvas.clientHeight;
    this.camera.panX = cw * 0.5 - cx * this.camera.zoom;
    this.camera.panY = ch * 0.5 - cy * this.camera.zoom;
    this.dirty = true;
  }

  private linkSourcePage(link: SemanticLink): number {
    const block = this.blocks.find((b) => b.block_id === link.source_block_id);
    return block ? block.page_index : 0;
  }

  private ocrBoxDisplayRect(box: OcrBox): { x0: number; y0: number; x1: number; y1: number } | null {
    const layer = this.ocrLayer;
    if (!layer) return null;
    const page = this.pages[layer.pageIndex];
    if (!page) return null;
    const size = pageDisplaySize(page);
    const sx = size.width / Math.max(1, layer.imageWidth);
    const sy = size.height / Math.max(1, layer.imageHeight);
    return { x0: box.x0 * sx, y0: box.y0 * sy, x1: box.x1 * sx, y1: box.y1 * sy };
  }

  private ocrBoxAtScreen(sx: number, sy: number): OcrBox | null {
    const layer = this.ocrLayer;
    if (!layer) return null;
    const hit = this.screenToDisplay(sx, sy);
    if (!hit || hit.pageIndex !== layer.pageIndex) return null;
    for (const box of layer.boxes) {
      const r = this.ocrBoxDisplayRect(box);
      if (r && hit.dx >= r.x0 && hit.dx <= r.x1 && hit.dy >= r.y0 && hit.dy <= r.y1) return box;
    }
    return null;
  }

  private computePlacements(): void {
    let x = 0;
    this.placements = this.pages.map((page) => {
      const size = pageDisplaySize(page);
      const placement: PagePlacement = {
        pageIndex: page.page_index,
        x,
        y: 0,
        width: size.width,
        height: size.height,
        pdfWidth: page.media_box.x1 - page.media_box.x0,
        pdfHeight: page.media_box.y1 - page.media_box.y0,
        rotation: page.rotation,
        media: page.media_box,
      };
      x += size.width + PAGE_GAP;
      return placement;
    });
  }

  getPlacement(pageIndex: number): PagePlacement | undefined {
    return this.placements.find((p) => p.pageIndex === pageIndex);
  }

  getCamera(): Camera {
    return { ...this.camera };
  }

  fitPage(pageIndex: number): void {
    const p = this.getPlacement(pageIndex) ?? this.placements[0];
    if (!p) return;
    const cw = this.canvas.clientWidth;
    const ch = this.canvas.clientHeight;
    const zoom = Math.min((cw - 96) / p.width, (ch - 96) / p.height);
    this.camera.zoom = Math.max(0.1, Math.min(6, zoom));
    this.camera.panX = (cw - p.width * this.camera.zoom) / 2 - p.x * this.camera.zoom;
    this.camera.panY = (ch - p.height * this.camera.zoom) / 2 - p.y * this.camera.zoom;
    this.dirty = true;
  }

  fitAll(): void {
    if (this.placements.length === 0) return;
    const minX = Math.min(...this.placements.map((p) => p.x));
    const maxX = Math.max(...this.placements.map((p) => p.x + p.width));
    const minY = Math.min(...this.placements.map((p) => p.y));
    const maxY = Math.max(...this.placements.map((p) => p.y + p.height));
    const cw = this.canvas.clientWidth;
    const ch = this.canvas.clientHeight;
    const zoom = Math.min((cw - 96) / (maxX - minX), (ch - 96) / (maxY - minY));
    this.camera.zoom = Math.max(0.05, Math.min(6, zoom));
    this.camera.panX = (cw - (maxX - minX) * this.camera.zoom) / 2 - minX * this.camera.zoom;
    this.camera.panY = (ch - (maxY - minY) * this.camera.zoom) / 2 - minY * this.camera.zoom;
    this.dirty = true;
  }

  pdfToScreen(pageIndex: number, x: number, y: number): { x: number; y: number } {
    const page = this.pages[pageIndex];
    const p = this.getPlacement(pageIndex);
    if (!page || !p) return { x: 0, y: 0 };
    const d = pdfToDisplay(page, x, y);
    return {
      x: (p.x + d.x) * this.camera.zoom + this.camera.panX,
      y: (p.y + d.y) * this.camera.zoom + this.camera.panY,
    };
  }

  displayToScreen(pageIndex: number, dx: number, dy: number): { x: number; y: number } {
    const p = this.getPlacement(pageIndex);
    if (!p) return { x: 0, y: 0 };
    return {
      x: (p.x + dx) * this.camera.zoom + this.camera.panX,
      y: (p.y + dy) * this.camera.zoom + this.camera.panY,
    };
  }

  screenToDisplay(sx: number, sy: number): { pageIndex: number; dx: number; dy: number } | null {
    for (const p of this.placements) {
      const x = (sx - this.camera.panX) / this.camera.zoom - p.x;
      const y = (sy - this.camera.panY) / this.camera.zoom - p.y;
      if (x >= 0 && y >= 0 && x <= p.width && y <= p.height) {
        return { pageIndex: p.pageIndex, dx: x, dy: y };
      }
    }
    return null;
  }

  blockAtScreen(sx: number, sy: number): BlockSummary | null {
    const hit = this.screenToDisplay(sx, sy);
    if (!hit) return null;
    const page = this.pages[hit.pageIndex];
    if (!page) return null;
    for (const block of this.blocks) {
      if (block.page_index !== hit.pageIndex) continue;
      const r = pdfRectToDisplay(page, block.bbox);
      if (hit.dx >= r.x0 - 2 && hit.dx <= r.x1 + 2 && hit.dy >= r.y0 - 2 && hit.dy <= r.y1 + 2) {
        return block;
      }
    }
    return null;
  }

  linkAtScreen(sx: number, sy: number): SemanticLink | null {
    const hit = this.screenToDisplay(sx, sy);
    if (!hit) return null;
    const page = this.pages[hit.pageIndex];
    if (!page) return null;
    for (const link of this.links) {
      if (link.source_block_id && !this.blockAtScreen(sx, sy)) continue;
      const r = pdfRectToDisplay(page, link.source_bbox);
      if (hit.dx >= r.x0 - 3 && hit.dx <= r.x1 + 3 && hit.dy >= r.y0 - 3 && hit.dy <= r.y1 + 3) {
        return link;
      }
    }
    return null;
  }

  getBlockScreenRect(block: BlockSummary): { x: number; y: number; w: number; h: number } {
    const page = this.pages[block.page_index];
    if (!page) return { x: 0, y: 0, w: 0, h: 0 };
    const r = pdfRectToDisplay(page, block.bbox);
    const a = this.displayToScreen(block.page_index, r.x0, r.y0);
    const b = this.displayToScreen(block.page_index, r.x1, r.y1);
    return { x: a.x, y: a.y, w: b.x - a.x, h: b.y - a.y };
  }

  setSelectedBlock(blockId: number | null): void {
    this.selectedBlockId = blockId;
    this.dirty = true;
  }

  openPortal(link: SemanticLink): void {
    const source = this.pdfToScreen(this.linkSourcePage(link), link.source_bbox.x0, link.source_bbox.y1);
    this.openPortalAt(link, source.x + 90, source.y - 120);
  }

  openPortalAt(link: SemanticLink, sx: number, sy: number): void {
    const cw = this.canvas.clientWidth;
    const ch = this.canvas.clientHeight;
    let x = sx + 40;
    if (sx > cw * 0.55) x = cw - PORTAL_WIDTH - 20;
    x = Math.max(20, Math.min(cw - PORTAL_WIDTH - 20, x));
    const y = Math.max(20, Math.min(ch - PORTAL_HEIGHT - 20, sy - PORTAL_HEIGHT / 2));
    const existing = this.portals.find(
      (p) => p.targetPage === link.target_page_index && p.link.label === link.label,
    );
    if (existing) {
      existing.rect = { x, y, w: PORTAL_WIDTH, h: PORTAL_HEIGHT };
      existing.zoom = 1;
      existing.panX = 0;
      existing.panY = 0;
      existing.open = true;
      this.callbacks.onPortalChange?.(existing);
      this.dirty = true;
      return;
    }
    const portal: PortalState = {
      link,
      rect: { x, y, w: PORTAL_WIDTH, h: PORTAL_HEIGHT },
      zoom: 1,
      panX: 0,
      panY: 0,
      open: true,
      targetPage: link.target_page_index,
    };
    this.portals.push(portal);
    if (this.portals.length > 3) this.portals.shift();
    this.callbacks.onPortalChange?.(portal);
    this.dirty = true;
  }

  closePortal(): void {
    if (this.portals.length === 0) return;
    this.portals = [];
    this.portalPan = null;
    this.callbacks.onPortalChange?.(null);
    this.dirty = true;
  }

  getPortal(): PortalState | null {
    return this.portals[0] ?? null;
  }

  getPortals(): PortalState[] {
    return this.portals;
  }

  private portalAt(sx: number, sy: number): PortalState | null {
    for (let i = this.portals.length - 1; i >= 0; i -= 1) {
      if (this.pointInRect(sx, sy, this.portals[i].rect)) return this.portals[i];
    }
    return null;
  }

  private portalCropRect(target: PageRenderData, portal: PortalState): { x0: number; y0: number; x1: number; y1: number } {
    const size = pageDisplaySize(target);
    const tr = pdfRectToDisplay(target, portal.link.target_bbox);
    const margin = 18;
    const baseW = Math.max(1, tr.x1 - tr.x0 + margin * 2);
    const baseH = Math.max(1, tr.y1 - tr.y0 + margin * 2);
    const zoom = Math.max(0.4, Math.min(4, portal.zoom || 1));
    const cropW = baseW / zoom;
    const cropH = baseH / zoom;
    const cx = (tr.x0 + tr.x1) / 2 + (portal.panX ?? 0);
    const cy = (tr.y0 + tr.y1) / 2 + (portal.panY ?? 0);
    const x0 = Math.max(0, Math.min(size.width - cropW, cx - cropW / 2));
    const y0 = Math.max(0, Math.min(size.height - cropH, cy - cropH / 2));
    return {
      x0,
      y0,
      x1: Math.min(size.width, x0 + cropW),
      y1: Math.min(size.height, y0 + cropH),
    };
  }

  private bindEvents(): void {
    this.canvas.addEventListener('wheel', (ev) => {
      ev.preventDefault();
      const rect = this.canvas.getBoundingClientRect();
      const sx = ev.clientX - rect.left;
      const sy = ev.clientY - rect.top;
      const portal = this.portalAt(sx, sy);
      if (portal) {
        portal.zoom = Math.max(0.4, Math.min(4, portal.zoom * (ev.deltaY < 0 ? 1.12 : 0.89)));
        this.dirty = true;
        return;
      }
      const factor = ev.deltaY < 0 ? 1.12 : 0.89;
      const before = { x: (sx - this.camera.panX) / this.camera.zoom, y: (sy - this.camera.panY) / this.camera.zoom };
      this.camera.zoom = Math.max(0.08, Math.min(8, this.camera.zoom * factor));
      this.camera.panX = sx - before.x * this.camera.zoom;
      this.camera.panY = sy - before.y * this.camera.zoom;
      this.dirty = true;
    }, { passive: false });

    this.canvas.addEventListener('pointerdown', (ev) => {
      if (ev.button !== 0) return;
      const rect = this.canvas.getBoundingClientRect();
      const sx = ev.clientX - rect.left;
      const sy = ev.clientY - rect.top;
      const portal = this.portalAt(sx, sy);
      this.portalPan = portal
        ? {
            portal,
            startX: ev.clientX,
            startY: ev.clientY,
            panX: portal.panX ?? 0,
            panY: portal.panY ?? 0,
          }
        : null;
      this.portalDragLink = portal ? null : this.linkAtScreen(sx, sy);
      this.portalDragActive = false;
      this.dragging = true;
      this.dragMoved = 0;
      this.lastPointer = { x: ev.clientX, y: ev.clientY };
      this.canvas.classList.add('dragging');
      this.canvas.setPointerCapture(ev.pointerId);
    });

    this.canvas.addEventListener('pointermove', (ev) => {
      const rect = this.canvas.getBoundingClientRect();
      const sx = ev.clientX - rect.left;
      const sy = ev.clientY - rect.top;
      if (this.dragging) {
        const dx = ev.clientX - this.lastPointer.x;
        const dy = ev.clientY - this.lastPointer.y;
        this.dragMoved += Math.abs(dx) + Math.abs(dy);
        if (this.portalPan) {
          const { portal, startX, startY, panX, panY } = this.portalPan;
          const target = this.pages[portal.targetPage];
          if (target) {
            const size = pageDisplaySize(target);
            const tr = pdfRectToDisplay(target, portal.link.target_bbox);
            const baseW = Math.max(1, tr.x1 - tr.x0 + 36);
            const scale = baseW / (portal.rect.w * Math.max(0.4, portal.zoom || 1));
            const nextPanX = panX - (ev.clientX - startX) * scale;
            const nextPanY = panY - (ev.clientY - startY) * scale;
            portal.panX = Math.max(-size.width, Math.min(size.width, nextPanX));
            portal.panY = Math.max(-size.height, Math.min(size.height, nextPanY));
          }
          this.lastPointer = { x: ev.clientX, y: ev.clientY };
          this.dirty = true;
          return;
        }
        if (this.portalDragLink) {
          if (this.dragMoved >= 5) {
            this.portalDragActive = true;
            this.openPortalAt(this.portalDragLink, sx, sy);
          }
        } else {
          this.camera.panX += dx;
          this.camera.panY += dy;
        }
        this.lastPointer = { x: ev.clientX, y: ev.clientY };
        this.dirty = true;
      } else {
        const link = this.linkAtScreen(sx, sy);
        const ocrBox = this.ocrBoxAtScreen(sx, sy);
        if (link !== this.hoverLink) {
          this.hoverLink = link;
          this.dirty = true;
        }
        this.canvas.style.cursor = link || ocrBox ? 'pointer' : 'grab';
      }
    });

    const endDrag = (ev: PointerEvent) => {
      if (!this.dragging) return;
      this.dragging = false;
      this.canvas.classList.remove('dragging');
      try {
        this.canvas.releasePointerCapture(ev.pointerId);
      } catch {
        // ignore
      }
      const rect = this.canvas.getBoundingClientRect();
      const sx = ev.clientX - rect.left;
      const sy = ev.clientY - rect.top;
      if (this.portalPan) {
        this.portalPan = null;
        return;
      }
      if (this.portalDragLink) {
        if (this.portalDragActive) {
          this.openPortalAt(this.portalDragLink, sx, sy);
        } else if (this.dragMoved < 5) {
          this.openPortal(this.portalDragLink);
        }
        this.portalDragLink = null;
        this.portalDragActive = false;
        return;
      }
      if (this.dragMoved < 5) {
        if (this.portals.length > 0 && !this.portalAt(sx, sy)) {
          this.closePortal();
        }
        const ocrBox = this.ocrBoxAtScreen(sx, sy);
        if (ocrBox && this.ocrLayer) {
          this.callbacks.onOcrBoxClick?.(this.ocrLayer.pageIndex, ocrBox);
          return;
        }
        const link = this.linkAtScreen(sx, sy);
        if (link) {
          this.openPortal(link);
        }
      }
    };
    this.canvas.addEventListener('pointerup', endDrag);
    this.canvas.addEventListener('pointercancel', endDrag);

    this.canvas.addEventListener('dblclick', (ev) => {
      const rect = this.canvas.getBoundingClientRect();
      const sx = ev.clientX - rect.left;
      const sy = ev.clientY - rect.top;
      const block = this.blockAtScreen(sx, sy);
      if (block && block.is_editable) {
        this.selectedBlockId = block.block_id;
        this.callbacks.onEditBlock?.(block, this.getBlockScreenRect(block));
        this.dirty = true;
      }
    });

    window.addEventListener('resize', () => {
      this.resize();
      this.dirty = true;
    });
  }

  private pointInRect(x: number, y: number, r: { x: number; y: number; w: number; h: number }): boolean {
    return x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h;
  }

  private resize(): void {
    this.dpr = Math.max(1, window.devicePixelRatio || 1);
    const w = Math.max(1, Math.floor(this.canvas.clientWidth * this.dpr));
    const h = Math.max(1, Math.floor(this.canvas.clientHeight * this.dpr));
    if (this.canvas.width !== w || this.canvas.height !== h) {
      this.canvas.width = w;
      this.canvas.height = h;
    }
  }

  private loop = (): void => {
    this.raf = requestAnimationFrame(this.loop);
    if (!this.gpuReady || !this.dirty) return;
    this.dirty = false;
    const now = performance.now();
    if (this.lastFrameTime > 0) {
      const dt = now - this.lastFrameTime;
      if (dt > 0) this.fps = this.fps * 0.9 + (1000 / dt) * 0.1;
    }
    this.lastFrameTime = now;
    if (this.backend === 'webgpu' && this.device && this.context) {
      this.renderWebGPU();
    } else {
      this.render2D();
    }
    this.updatePortalLabels();
  };

  private updatePortalLabels(): void {
    while (this.portalLabels.length < this.portals.length) {
      const el = document.createElement('div');
      el.className = 'portal-label';
      document.body.appendChild(el);
      this.portalLabels.push(el);
    }
    for (let i = 0; i < this.portalLabels.length; i++) {
      const el = this.portalLabels[i];
      const portal = this.portals[i];
      if (!portal) {
        el.style.display = 'none';
        continue;
      }
      el.style.display = 'block';
      el.style.left = `${portal.rect.x + 10}px`;
      el.style.top = `${portal.rect.y + 8}px`;
      el.textContent = `${portal.link.label} → p.${portal.link.target_page_index + 1} · ${Math.round((portal.zoom || 1) * 100)}% · Esc 关闭`;
      el.setAttribute('role', 'dialog');
      el.setAttribute('aria-label', `语义 Portal：${portal.link.label}，目标第 ${portal.link.target_page_index + 1} 页，缩放 ${Math.round((portal.zoom || 1) * 100)}%`);
      el.tabIndex = 0;
      el.title = '滚轮缩放 · 拖动平移 · Esc 关闭';
    }
  }

  private visiblePlacements(): PagePlacement[] {
    const cw = this.canvas.clientWidth;
    const ch = this.canvas.clientHeight;
    return this.placements.filter((p) => {
      const x0 = p.x * this.camera.zoom + this.camera.panX;
      const y0 = p.y * this.camera.zoom + this.camera.panY;
      const x1 = (p.x + p.width) * this.camera.zoom + this.camera.panX;
      const y1 = (p.y + p.height) * this.camera.zoom + this.camera.panY;
      return x1 >= -40 && y1 >= -40 && x0 <= cw + 40 && y0 <= ch + 40;
    });
  }

  private async ensurePageCanvas(pageIndex: number): Promise<HTMLCanvasElement | null> {
    const cached = this.pageCanvasCache.get(pageIndex);
    if (cached) return cached;
    const page = this.pages[pageIndex];
    if (!page) return null;
    if (!page.is_scanned_image) {
      try {
        const png = wasm.render_page_png(pageIndex, PAGE_TEXTURE_SCALE);
        if (png && png.length > 0) {
          const bitmap = await createImageBitmap(bytesToBlob(png, 'image/png'));
          const canvas = document.createElement('canvas');
          canvas.width = bitmap.width;
          canvas.height = bitmap.height;
          const ctx = canvas.getContext('2d');
          if (ctx) {
            ctx.drawImage(bitmap, 0, 0);
            bitmap.close();
            this.pageCanvasCache.set(pageIndex, canvas);
            return canvas;
          }
          bitmap.close();
        }
      } catch (err) {
        console.warn('hayro render failed, falling back to Canvas2D', err);
      }
    }
    let bitmap: ImageBitmap | null = null;
    if (page.is_scanned_image) {
      bitmap = this.scannedBitmaps.get(pageIndex) ?? null;
      if (!bitmap) {
        if (!this.scannedLoading.has(pageIndex)) {
          this.scannedLoading.add(pageIndex);
          try {
            const png = wasm.get_page_image_png(pageIndex);
            if (png && png.length > 0) {
              const blob = bytesToBlob(png, 'image/png');
              bitmap = await createImageBitmap(blob);
              this.scannedBitmaps.set(pageIndex, bitmap);
            }
          } catch (err) {
            console.warn('scanned image decode failed', err);
          } finally {
            this.scannedLoading.delete(pageIndex);
          }
        }
        if (!bitmap) return null;
      }
    }
    const canvas = renderPageCanvas(page, bitmap);
    this.pageCanvasCache.set(pageIndex, canvas);
    return canvas;
  }

  private async ensurePageTexture(pageIndex: number): Promise<PageTextureEntry | null> {
    const cached = this.pageTextures.get(pageIndex);
    if (cached) {
      cached.lastUsed = performance.now();
      return cached;
    }
    if (this.pageTextureLoading.has(pageIndex)) return null;
    const device = this.device;
    const layout = this.bindGroupLayout;
    const uniformBuffer = this.uniformBuffer;
    const sampler = this.sampler;
    if (!device || !layout || !uniformBuffer || !sampler) return null;
    this.pageTextureLoading.add(pageIndex);
    try {
      const canvas = await this.ensurePageCanvas(pageIndex);
      if (!canvas) return null;
      const texture = device.createTexture({
        size: [canvas.width, canvas.height],
        format: 'rgba8unorm',
        usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST | GPUTextureUsage.RENDER_ATTACHMENT,
      });
      device.queue.copyExternalImageToTexture({ source: canvas }, { texture }, [canvas.width, canvas.height]);
      const bindGroup = device.createBindGroup({
        layout,
        entries: [
          { binding: 0, resource: { buffer: uniformBuffer } },
          { binding: 1, resource: texture.createView() },
          { binding: 2, resource: sampler },
        ],
      });
      const entry: PageTextureEntry = {
        texture,
        bindGroup,
        width: canvas.width,
        height: canvas.height,
        lastUsed: performance.now(),
      };
      this.pageTextures.set(pageIndex, entry);
      this.evictTextures();
      this.dirty = true;
      return entry;
    } finally {
      this.pageTextureLoading.delete(pageIndex);
    }
  }

  private evictTextures(): void {
    const max = 10;
    if (this.pageTextures.size <= max) return;
    const entries = [...this.pageTextures.entries()].sort((a, b) => a[1].lastUsed - b[1].lastUsed);
    for (let i = 0; i < entries.length - max; i++) {
      const [key, entry] = entries[i];
      entry.texture.destroy();
      this.pageTextures.delete(key);
    }
  }

  private ensureSolidBuffer(floats: number): void {
    const device = this.device;
    if (!device) return;
    if (floats <= this.solidCapacity) return;
    this.solidBuffer?.destroy();
    this.solidCapacity = Math.max(floats, 4096);
    this.solidBuffer = device.createBuffer({
      size: this.solidCapacity * 4,
      usage: GPUBufferUsage.VERTEX | GPUBufferUsage.COPY_DST,
    });
  }

  private ensureTexBuffer(floats: number): void {
    const device = this.device;
    if (!device) return;
    if (floats <= this.texCapacity) return;
    this.texBuffer?.destroy();
    this.texCapacity = Math.max(floats, 8192);
    this.texBuffer = device.createBuffer({
      size: this.texCapacity * 4,
      usage: GPUBufferUsage.VERTEX | GPUBufferUsage.COPY_DST,
    });
  }

  private pushSolidQuad(arr: SolidVertex[], x0: number, y0: number, x1: number, y1: number, c: [number, number, number, number]): void {
    const [r, g, b, a] = c;
    arr.push(
      { x: x0, y: y0, r, g, b, a },
      { x: x1, y: y0, r, g, b, a },
      { x: x1, y: y1, r, g, b, a },
      { x: x0, y: y0, r, g, b, a },
      { x: x1, y: y1, r, g, b, a },
      { x: x0, y: y1, r, g, b, a },
    );
  }

  private pushSolidLine(arr: SolidVertex[], x0: number, y0: number, x1: number, y1: number, width: number, c: [number, number, number, number]): void {
    const dx = x1 - x0;
    const dy = y1 - y0;
    const len = Math.hypot(dx, dy);
    if (len < 1e-4) return;
    const nx = (-dy / len) * (width / 2);
    const ny = (dx / len) * (width / 2);
    const [r, g, b, a] = c;
    arr.push(
      { x: x0 + nx, y: y0 + ny, r, g, b, a },
      { x: x1 + nx, y: y1 + ny, r, g, b, a },
      { x: x1 - nx, y: y1 - ny, r, g, b, a },
      { x: x0 + nx, y: y0 + ny, r, g, b, a },
      { x: x1 - nx, y: y1 - ny, r, g, b, a },
      { x: x0 - nx, y: y0 - ny, r, g, b, a },
    );
  }

  private pushTexQuad(arr: TexVertex[], x0: number, y0: number, x1: number, y1: number, u0: number, v0: number, u1: number, v1: number, c: [number, number, number, number]): void {
    const [r, g, b, a] = c;
    arr.push(
      { x: x0, y: y0, u: u0, v: v0, r, g, b, a },
      { x: x1, y: y0, u: u1, v: v0, r, g, b, a },
      { x: x1, y: y1, u: u1, v: v1, r, g, b, a },
      { x: x0, y: y0, u: u0, v: v0, r, g, b, a },
      { x: x1, y: y1, u: u1, v: v1, r, g, b, a },
      { x: x0, y: y1, u: u0, v: v1, r, g, b, a },
    );
  }

  private renderWebGPU(): void {
    const device = this.device;
    const context = this.context;
    const solidPipeline = this.solidPipeline;
    const texturePipeline = this.texturePipeline;
    const whiteBindGroup = this.whiteBindGroup;
    if (!device || !context || !solidPipeline || !texturePipeline || !whiteBindGroup) return;
    this.resize();
    const cw = this.canvas.width;
    const ch = this.canvas.height;
    const dpr = this.dpr;
    device.queue.writeBuffer(this.uniformBuffer!, 0, new Float32Array([cw, ch, 0, 0]));

    const solidUnder: SolidVertex[] = [];
    const solidOver: SolidVertex[] = [];
    const texVerts: TexVertex[] = [];
    const draws: TexturedDraw[] = [];

    const accent: [number, number, number, number] = [0.43, 0.66, 1.0, 0.95];
    const shadow: [number, number, number, number] = [0, 0, 0, 0.35];
    const white: [number, number, number, number] = [1, 1, 1, 1];

    for (const p of this.visiblePlacements()) {
      const x0 = (p.x * this.camera.zoom + this.camera.panX) * dpr;
      const y0 = (p.y * this.camera.zoom + this.camera.panY) * dpr;
      const x1 = ((p.x + p.width) * this.camera.zoom + this.camera.panX) * dpr;
      const y1 = ((p.y + p.height) * this.camera.zoom + this.camera.panY) * dpr;
      this.pushSolidQuad(solidUnder, x0 + 8 * dpr, y0 + 10 * dpr, x1 + 8 * dpr, y1 + 10 * dpr, shadow);
      this.pushSolidQuad(solidUnder, x0, y0, x1, y1, white);
      const entry = this.pageTextures.get(p.pageIndex);
      if (entry) {
        entry.lastUsed = performance.now();
        const start = texVerts.length / 8;
        this.pushTexQuad(texVerts, x0, y0, x1, y1, 0, 0, 1, 1, white);
        draws.push({ bindGroup: entry.bindGroup, start, count: 6 });
      } else {
        void this.ensurePageTexture(p.pageIndex);
      }
    }

    for (const portal of this.portals) {
      const r = portal.rect;
      const px0 = r.x * dpr;
      const py0 = r.y * dpr;
      const px1 = (r.x + r.w) * dpr;
      const py1 = (r.y + r.h) * dpr;
      this.pushSolidQuad(solidUnder, px0, py0, px1, py1, [0.055, 0.067, 0.086, 0.98]);
      const target = this.pages[portal.targetPage];
      const entry = this.pageTextures.get(portal.targetPage);
      if (target && entry) {
        entry.lastUsed = performance.now();
        const size = pageDisplaySize(target);
        const crop = this.portalCropRect(target, portal);
        const u0 = Math.max(0, crop.x0 / size.width);
        const v0 = Math.max(0, crop.y0 / size.height);
        const u1 = Math.min(1, crop.x1 / size.width);
        const v1 = Math.min(1, crop.y1 / size.height);
        const start = texVerts.length / 8;
        this.pushTexQuad(texVerts, px0 + 2, py0 + 2, px1 - 2, py1 - 2, u0, v0, u1, v1, white);
        draws.push({ bindGroup: entry.bindGroup, start, count: 6 });
      } else {
        void this.ensurePageTexture(portal.targetPage);
      }
      // Portal border.
      const bw = 1.5 * dpr;
      this.pushSolidQuad(solidOver, px0, py0, px1, py0 + bw, accent);
      this.pushSolidQuad(solidOver, px0, py1 - bw, px1, py1, accent);
      this.pushSolidQuad(solidOver, px0, py0, px0 + bw, py1, accent);
      this.pushSolidQuad(solidOver, px1 - bw, py0, px1, py1, accent);

      // Bezier leader from source anchor to portal edge.
      const src = this.pdfToScreen(this.linkSourcePage(portal.link), portal.link.source_bbox.x1, portal.link.source_bbox.y0);
      const sx = src.x * dpr;
      const sy = src.y * dpr;
      const tx = (r.x < src.x ? px1 : px0);
      const ty = py0 + (py1 - py0) * 0.35;
      const c1x = sx + (tx - sx) * 0.45;
      const c1y = sy;
      const c2x = sx + (tx - sx) * 0.55;
      const c2y = ty;
      let prevX = sx;
      let prevY = sy;
      const steps = 28;
      for (let i = 1; i <= steps; i++) {
        const t = i / steps;
        const u = 1 - t;
        const bx = u * u * u * sx + 3 * u * u * t * c1x + 3 * u * t * t * c2x + t * t * t * tx;
        const by = u * u * u * sy + 3 * u * u * t * c1y + 3 * u * t * t * c2y + t * t * t * ty;
        this.pushSolidLine(solidOver, prevX, prevY, bx, by, 1.6 * dpr, accent);
        prevX = bx;
        prevY = by;
      }
      this.pushSolidQuad(solidOver, sx - 3 * dpr, sy - 3 * dpr, sx + 3 * dpr, sy + 3 * dpr, accent);
    }

    if (this.ocrLayer) {
      const layer = this.ocrLayer;
      for (const box of layer.boxes) {
        const r = this.ocrBoxDisplayRect(box);
        if (!r) continue;
        const a = this.displayToScreen(layer.pageIndex, r.x0, r.y0);
        const b = this.displayToScreen(layer.pageIndex, r.x1, r.y1);
        const x0 = a.x * dpr;
        const y0 = a.y * dpr;
        const x1 = b.x * dpr;
        const y1 = b.y * dpr;
        const lowConfidence = typeof box.confidence === 'number' && box.confidence < 0.72;
        this.pushSolidQuad(
          solidOver,
          x0,
          y0,
          x1,
          y1,
          lowConfidence ? [1.0, 0.62, 0.18, 0.18] : [0.43, 0.66, 1.0, 0.16],
        );
        const stroke: [number, number, number, number] = lowConfidence ? [1.0, 0.68, 0.22, 0.95] : accent;
        const w = 1.2 * dpr;
        this.pushSolidQuad(solidOver, x0, y0, x1, y0 + w, stroke);
        this.pushSolidQuad(solidOver, x0, y1 - w, x1, y1, stroke);
        this.pushSolidQuad(solidOver, x0, y0, x0 + w, y1, stroke);
        this.pushSolidQuad(solidOver, x1 - w, y0, x1, y1, stroke);
      }
    }

    for (const highlight of this.searchHighlights) {
      const page = this.pages[highlight.pageIndex];
      if (!page) continue;
      const r = pdfRectToDisplay(page, highlight.rect);
      const a = this.displayToScreen(highlight.pageIndex, r.x0, r.y0);
      const b = this.displayToScreen(highlight.pageIndex, r.x1, r.y1);
      const x0 = a.x * dpr;
      const y0 = a.y * dpr;
      const x1 = b.x * dpr;
      const y1 = b.y * dpr;
      const fill: [number, number, number, number] = highlight.active
        ? [1.0, 0.55, 0.1, 0.45]
        : [1.0, 0.85, 0.2, 0.25];
      this.pushSolidQuad(solidOver, x0, y0, x1, y1, fill);
      if (highlight.active) {
        const w = 2.0 * dpr;
        const border: [number, number, number, number] = [1.0, 0.7, 0.15, 1.0];
        this.pushSolidQuad(solidOver, x0, y0, x1, y0 + w, border);
        this.pushSolidQuad(solidOver, x0, y1 - w, x1, y1, border);
        this.pushSolidQuad(solidOver, x0, y0, x0 + w, y1, border);
        this.pushSolidQuad(solidOver, x1 - w, y0, x1, y1, border);
      }
    }

    if (this.selectedBlockId != null) {
      const block = this.blocks.find((b) => b.block_id === this.selectedBlockId);
      if (block) {
        const r = this.getBlockScreenRect(block);
        const x0 = r.x * dpr;
        const y0 = r.y * dpr;
        const x1 = (r.x + r.w) * dpr;
        const y1 = (r.y + r.h) * dpr;
        const w = 1.5 * dpr;
        this.pushSolidQuad(solidOver, x0, y0, x1, y0 + w, accent);
        this.pushSolidQuad(solidOver, x0, y1 - w, x1, y1, accent);
        this.pushSolidQuad(solidOver, x0, y0, x0 + w, y1, accent);
        this.pushSolidQuad(solidOver, x1 - w, y0, x1, y1, accent);
      }
    }

    if (this.hoverLink) {
      const page = this.pages[this.linkSourcePage(this.hoverLink)];
      if (page) {
        const r = pdfRectToDisplay(page, this.hoverLink.source_bbox);
        const a = this.displayToScreen(this.linkSourcePage(this.hoverLink), r.x0, r.y1 + 1.5);
        const b = this.displayToScreen(this.linkSourcePage(this.hoverLink), r.x1, r.y1 + 1.5);
        this.pushSolidLine(solidOver, a.x * dpr, a.y * dpr, b.x * dpr, b.y * dpr, 1.2 * dpr, accent);
      }
    }

    const solidFloats = new Float32Array((solidUnder.length + solidOver.length) * 6);
    let si = 0;
    for (const v of solidUnder) {
      solidFloats[si++] = v.x;
      solidFloats[si++] = v.y;
      solidFloats[si++] = v.r;
      solidFloats[si++] = v.g;
      solidFloats[si++] = v.b;
      solidFloats[si++] = v.a;
    }
    const solidOverStart = solidUnder.length;
    for (const v of solidOver) {
      solidFloats[si++] = v.x;
      solidFloats[si++] = v.y;
      solidFloats[si++] = v.r;
      solidFloats[si++] = v.g;
      solidFloats[si++] = v.b;
      solidFloats[si++] = v.a;
    }
    const texFloats = new Float32Array(texVerts.length * 8);
    let ti = 0;
    for (const v of texVerts) {
      texFloats[ti++] = v.x;
      texFloats[ti++] = v.y;
      texFloats[ti++] = v.u;
      texFloats[ti++] = v.v;
      texFloats[ti++] = v.r;
      texFloats[ti++] = v.g;
      texFloats[ti++] = v.b;
      texFloats[ti++] = v.a;
    }
    this.ensureSolidBuffer(solidFloats.length);
    this.ensureTexBuffer(texFloats.length);
    if (solidFloats.length > 0) device.queue.writeBuffer(this.solidBuffer!, 0, solidFloats);
    if (texFloats.length > 0) device.queue.writeBuffer(this.texBuffer!, 0, texFloats);

    const encoder = device.createCommandEncoder();
    const pass = encoder.beginRenderPass({
      colorAttachments: [
        {
          view: context.getCurrentTexture().createView(),
          clearValue: { r: 0.055, g: 0.067, b: 0.086, a: 1 },
          loadOp: 'clear',
          storeOp: 'store',
        },
      ],
    });
    if (solidUnder.length > 0) {
      pass.setPipeline(solidPipeline);
      pass.setBindGroup(0, whiteBindGroup);
      pass.setVertexBuffer(0, this.solidBuffer!);
      pass.draw(solidUnder.length, 1, 0, 0);
    }
    if (draws.length > 0) {
      pass.setPipeline(texturePipeline);
      pass.setVertexBuffer(0, this.texBuffer!);
      for (const d of draws) {
        pass.setBindGroup(0, d.bindGroup);
        pass.draw(d.count, 1, d.start, 0);
      }
    }
    if (solidOver.length > 0) {
      pass.setPipeline(solidPipeline);
      pass.setBindGroup(0, whiteBindGroup);
      pass.setVertexBuffer(0, this.solidBuffer!);
      pass.draw(solidOver.length, 1, solidOverStart, 0);
    }
    pass.end();
    device.queue.submit([encoder.finish()]);
  }

  private render2D(): void {
    const ctx = this.canvas.getContext('2d');
    if (!ctx) return;
    this.resize();
    const dpr = this.dpr;
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.fillStyle = '#0e1116';
    ctx.fillRect(0, 0, this.canvas.width, this.canvas.height);
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);

    for (const p of this.visiblePlacements()) {
      const x = p.x * this.camera.zoom + this.camera.panX;
      const y = p.y * this.camera.zoom + this.camera.panY;
      const w = p.width * this.camera.zoom;
      const h = p.height * this.camera.zoom;
      ctx.fillStyle = 'rgba(0,0,0,0.35)';
      ctx.fillRect(x + 8, y + 10, w, h);
      ctx.fillStyle = '#ffffff';
      ctx.fillRect(x, y, w, h);
      const canvas = this.pageCanvasCache.get(p.pageIndex);
      if (canvas) {
        ctx.drawImage(canvas, x, y, w, h);
      } else {
        void this.ensurePageCanvas(p.pageIndex).then((c) => {
          if (c) {
            this.pageCanvasCache.set(p.pageIndex, c);
            this.dirty = true;
          }
        });
      }
    }

    for (const portal of this.portals) {
      const r = portal.rect;
      ctx.fillStyle = 'rgba(14,17,22,0.98)';
      ctx.fillRect(r.x, r.y, r.w, r.h);
      const target = this.pages[portal.targetPage];
      const canvas = this.pageCanvasCache.get(portal.targetPage);
      if (target && canvas) {
        const size = pageDisplaySize(target);
        const crop = this.portalCropRect(target, portal);
        const sx = Math.max(0, crop.x0 / size.width) * canvas.width;
        const sy = Math.max(0, crop.y0 / size.height) * canvas.height;
        const sw = Math.max(1, (crop.x1 - crop.x0) / size.width * canvas.width);
        const sh = Math.max(1, (crop.y1 - crop.y0) / size.height * canvas.height);
        ctx.drawImage(canvas, sx, sy, sw, sh, r.x + 2, r.y + 2, r.w - 4, r.h - 4);
      } else {
        void this.ensurePageCanvas(portal.targetPage).then((c) => {
          if (c) {
            this.pageCanvasCache.set(portal.targetPage, c);
            this.dirty = true;
          }
        });
      }
      ctx.strokeStyle = 'rgba(110,168,254,0.95)';
      ctx.lineWidth = 1.5;
      ctx.strokeRect(r.x, r.y, r.w, r.h);

      const src = this.pdfToScreen(this.linkSourcePage(portal.link), portal.link.source_bbox.x1, portal.link.source_bbox.y0);
      const tx = r.x < src.x ? r.x + r.w : r.x;
      const ty = r.y + r.h * 0.35;
      ctx.beginPath();
      ctx.moveTo(src.x, src.y);
      ctx.bezierCurveTo(src.x + (tx - src.x) * 0.45, src.y, src.x + (tx - src.x) * 0.55, ty, tx, ty);
      ctx.stroke();
    }

    if (this.ocrLayer) {
      const layer = this.ocrLayer;
      ctx.font = '11px "Noto Sans SC", sans-serif';
      for (const box of layer.boxes) {
        const r = this.ocrBoxDisplayRect(box);
        if (!r) continue;
        const a = this.displayToScreen(layer.pageIndex, r.x0, r.y0);
        const b = this.displayToScreen(layer.pageIndex, r.x1, r.y1);
        const lowConfidence = typeof box.confidence === 'number' && box.confidence < 0.72;
        ctx.fillStyle = lowConfidence ? 'rgba(255,158,46,0.18)' : 'rgba(110,168,254,0.16)';
        ctx.fillRect(a.x, a.y, b.x - a.x, b.y - a.y);
        ctx.strokeStyle = lowConfidence ? 'rgba(255,173,56,0.95)' : 'rgba(110,168,254,0.95)';
        ctx.lineWidth = 1.2;
        ctx.strokeRect(a.x, a.y, b.x - a.x, b.y - a.y);
        ctx.fillStyle = '#e8edf5';
        ctx.fillText(box.text, a.x + 2, a.y - 3);
      }
    }

    for (const highlight of this.searchHighlights) {
      const page = this.pages[highlight.pageIndex];
      if (!page) continue;
      const r = pdfRectToDisplay(page, highlight.rect);
      const a = this.displayToScreen(highlight.pageIndex, r.x0, r.y0);
      const b = this.displayToScreen(highlight.pageIndex, r.x1, r.y1);
      ctx.fillStyle = highlight.active ? 'rgba(255,140,26,0.45)' : 'rgba(255,217,51,0.25)';
      ctx.fillRect(a.x, a.y, b.x - a.x, b.y - a.y);
      if (highlight.active) {
        ctx.strokeStyle = 'rgba(255,179,38,1)';
        ctx.lineWidth = 2;
        ctx.strokeRect(a.x, a.y, b.x - a.x, b.y - a.y);
      }
    }

    if (this.selectedBlockId != null) {
      const block = this.blocks.find((b) => b.block_id === this.selectedBlockId);
      if (block) {
        const r = this.getBlockScreenRect(block);
        ctx.strokeStyle = 'rgba(110,168,254,0.95)';
        ctx.lineWidth = 1.5;
        ctx.strokeRect(r.x, r.y, r.w, r.h);
      }
    }
    if (this.hoverLink) {
      const page = this.pages[this.linkSourcePage(this.hoverLink)];
      if (page) {
        const r = pdfRectToDisplay(page, this.hoverLink.source_bbox);
        const a = this.displayToScreen(this.linkSourcePage(this.hoverLink), r.x0, r.y1 + 1.5);
        const b = this.displayToScreen(this.linkSourcePage(this.hoverLink), r.x1, r.y1 + 1.5);
        ctx.strokeStyle = 'rgba(110,168,254,0.95)';
        ctx.lineWidth = 1.2;
        ctx.beginPath();
        ctx.moveTo(a.x, a.y);
        ctx.lineTo(b.x, b.y);
        ctx.stroke();
      }
    }
  }

  getBackend(): string {
    return this.backend;
  }

  getFps(): number {
    return this.fps;
  }

  destroy(): void {
    cancelAnimationFrame(this.raf);
    this.pageTextures.forEach((e) => e.texture.destroy());
    this.pageTextures.clear();
    this.solidBuffer?.destroy();
    this.texBuffer?.destroy();
    this.uniformBuffer?.destroy();
    this.portalLabels.forEach((el) => el.remove());
  }
}
