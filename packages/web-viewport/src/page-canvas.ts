import type { PageRenderData, PdfRect, RenderGlyph, RenderPath, VectorSegment } from './types';

export const PAGE_TEXTURE_SCALE = 2;

export interface DisplaySize {
  width: number;
  height: number;
}

export function pageDisplaySize(page: PageRenderData): DisplaySize {
  const w = page.media_box.x1 - page.media_box.x0;
  const h = page.media_box.y1 - page.media_box.y0;
  const rot = ((page.rotation % 360) + 360) % 360;
  return rot === 90 || rot === 270 ? { width: h, height: w } : { width: w, height: h };
}

/** Convert a PDF user-space point into display points (top-left origin, y down). */
export function pdfToDisplay(page: PageRenderData, x: number, y: number): { x: number; y: number } {
  const m = page.media_box;
  const w = m.x1 - m.x0;
  const h = m.y1 - m.y0;
  const px = x - m.x0;
  const py = y - m.y0;
  const rot = ((page.rotation % 360) + 360) % 360;
  switch (rot) {
    case 90:
      return { x: py, y: px };
    case 180:
      return { x: w - px, y: py };
    case 270:
      return { x: h - py, y: w - px };
    default:
      return { x: px, y: h - py };
  }
}

export function pdfRectToDisplay(page: PageRenderData, r: PdfRect): PdfRect {
  const pts = [
    pdfToDisplay(page, r.x0, r.y0),
    pdfToDisplay(page, r.x1, r.y0),
    pdfToDisplay(page, r.x1, r.y1),
    pdfToDisplay(page, r.x0, r.y1),
  ];
  return {
    x0: Math.min(...pts.map((p) => p.x)),
    y0: Math.min(...pts.map((p) => p.y)),
    x1: Math.max(...pts.map((p) => p.x)),
    y1: Math.max(...pts.map((p) => p.y)),
  };
}

function rgba(c: [number, number, number, number], alpha = 1): string {
  return `rgba(${c[0]}, ${c[1]}, ${c[2]}, ${(c[3] / 255) * alpha})`;
}

function isSerifFont(fontId: string): boolean {
  return /serif|times|song|simsun|ming|roman|宋/i.test(fontId);
}

function fontString(glyph: RenderGlyph): string {
  const serif = isSerifFont(glyph.font_id);
  const family = serif
    ? '"Noto Serif SC", "SimSun", "Times New Roman", serif'
    : '"Noto Sans SC", "Microsoft YaHei", Arial, sans-serif';
  return `${Math.max(1, glyph.font_size_pt)}px ${family}`;
}

function drawPath(ctx: CanvasRenderingContext2D, page: PageRenderData, path: RenderPath): void {
  const p = new Path2D();
  let hasRect = false;
  for (const seg of path.segments) {
    drawSegment(ctx, p, page, seg, path, () => {
      hasRect = true;
    });
  }
  if (hasRect) return;
  if (path.is_stroke) {
    ctx.strokeStyle = rgba(path.color_rgba);
    ctx.lineWidth = Math.max(0.35, path.stroke_width);
    ctx.lineCap = 'round';
    ctx.lineJoin = 'round';
    ctx.stroke(p);
  } else {
    ctx.fillStyle = rgba(path.color_rgba);
    ctx.fill(p);
  }
}

function drawSegment(
  ctx: CanvasRenderingContext2D,
  p: Path2D,
  page: PageRenderData,
  seg: VectorSegment,
  path: RenderPath,
  onRect: () => void,
): void {
  switch (seg.type) {
    case 'move_to': {
      const q = pdfToDisplay(page, seg.x ?? 0, seg.y ?? 0);
      p.moveTo(q.x, q.y);
      break;
    }
    case 'line_to': {
      const q = pdfToDisplay(page, seg.x ?? 0, seg.y ?? 0);
      p.lineTo(q.x, q.y);
      break;
    }
    case 'curve_to': {
      const c1 = pdfToDisplay(page, seg.x1 ?? 0, seg.y1 ?? 0);
      const c2 = pdfToDisplay(page, seg.x2 ?? 0, seg.y2 ?? 0);
      const q = pdfToDisplay(page, seg.x ?? 0, seg.y ?? 0);
      p.bezierCurveTo(c1.x, c1.y, c2.x, c2.y, q.x, q.y);
      break;
    }
    case 'close':
      p.closePath();
      break;
    case 'rect': {
      onRect();
      const x = seg.x ?? 0;
      const y = seg.y ?? 0;
      const w = seg.w ?? 0;
      const h = seg.h ?? 0;
      const a = pdfToDisplay(page, x, y + h);
      const b = pdfToDisplay(page, x + w, y);
      const rx = Math.min(a.x, b.x);
      const ry = Math.min(a.y, b.y);
      const rw = Math.abs(b.x - a.x);
      const rh = Math.abs(b.y - a.y);
      if (path.is_stroke) {
        ctx.strokeStyle = rgba(path.color_rgba);
        ctx.lineWidth = Math.max(0.35, path.stroke_width);
        ctx.strokeRect(rx, ry, rw, rh);
      } else {
        ctx.fillStyle = rgba(path.color_rgba);
        ctx.fillRect(rx, ry, rw, rh);
      }
      break;
    }
  }
}

export function renderPageCanvas(page: PageRenderData, scannedBitmap?: ImageBitmap | null): HTMLCanvasElement {
  const size = pageDisplaySize(page);
  const scale = PAGE_TEXTURE_SCALE;
  const canvas = document.createElement('canvas');
  canvas.width = Math.max(1, Math.ceil(size.width * scale));
  canvas.height = Math.max(1, Math.ceil(size.height * scale));
  const ctx = canvas.getContext('2d');
  if (!ctx) return canvas;
  ctx.scale(scale, scale);
  ctx.fillStyle = '#ffffff';
  ctx.fillRect(0, 0, size.width, size.height);

  if (scannedBitmap) {
    ctx.drawImage(scannedBitmap, 0, 0, size.width, size.height);
    return canvas;
  }

  for (const path of page.paths) {
    drawPath(ctx, page, path);
  }

  for (const img of page.images) {
    const r = pdfRectToDisplay(page, img.bbox);
    ctx.fillStyle = 'rgba(235, 240, 248, 0.55)';
    ctx.fillRect(r.x0, r.y0, r.x1 - r.x0, r.y1 - r.y0);
    ctx.strokeStyle = 'rgba(90, 110, 140, 0.35)';
    ctx.lineWidth = 0.6;
    ctx.strokeRect(r.x0, r.y0, r.x1 - r.x0, r.y1 - r.y0);
  }

  ctx.textBaseline = 'alphabetic';
  ctx.textAlign = 'left';
  for (const glyph of page.glyphs) {
    if (!glyph.text || glyph.text === ' ' || glyph.text === '\u00a0') continue;
    const pos = pdfToDisplay(page, glyph.origin_x, glyph.origin_y);
    const rot = ((page.rotation - glyph.rotation_deg) * Math.PI) / 180;
    ctx.save();
    ctx.globalAlpha = Math.max(0, Math.min(1, glyph.opacity));
    ctx.fillStyle = rgba(glyph.color_rgba);
    ctx.font = fontString(glyph);
    ctx.translate(pos.x, pos.y);
    if (Math.abs(rot) > 1e-4) ctx.rotate(rot);
    ctx.fillText(glyph.text, 0, 0);
    ctx.restore();
  }
  return canvas;
}
