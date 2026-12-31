import type { BlockSummary, ReflowResult } from './types';

export type CommitResult = 'committed' | 'needs_shift' | 'failed';

export interface FluidEditorCallbacks {
  onPreview: (blockId: number, text: string) => Promise<ReflowResult | null>;
  onCommit: (block: BlockSummary, text: string, allowShift: boolean) => Promise<CommitResult>;
  onCancel: () => void;
}

export class FluidEditor {
  private el: HTMLDivElement | null = null;
  private badge: HTMLDivElement | null = null;
  private block: BlockSummary | null = null;
  private originalText = '';
  private previewTimer = 0;
  private committing = false;
  private overflowWarning = false;
  private callbacks: FluidEditorCallbacks;
  private zoom = 1;

  constructor(callbacks: FluidEditorCallbacks) {
    this.callbacks = callbacks;
  }

  isOpen(): boolean {
    return this.el !== null;
  }

  open(block: BlockSummary, rect: { x: number; y: number; w: number; h: number }, zoom: number, fontFamily: string): void {
    this.close();
    this.block = block;
    this.originalText = block.text;
    this.zoom = zoom;
    this.overflowWarning = false;

    const el = document.createElement('div');
    el.className = 'fluid-editor';
    el.contentEditable = 'plaintext-only';
    el.spellcheck = false;
    el.textContent = block.text;
    el.style.left = `${Math.max(4, rect.x)}px`;
    el.style.top = `${Math.max(4, rect.y)}px`;
    el.style.width = `${Math.max(120, rect.w)}px`;
    el.style.minHeight = `${Math.max(24, rect.h)}px`;
    el.style.fontSize = `${Math.max(9, block.font_size_pt * zoom)}px`;
    el.style.lineHeight = '1.35';
    el.style.fontFamily = fontFamily;
    el.style.padding = '2px 4px';
    document.body.appendChild(el);
    this.el = el;

    const badge = document.createElement('div');
    badge.className = 'editor-badge';
    badge.textContent = 'Ctrl+Enter 提交 · Esc 取消';
    document.body.appendChild(badge);
    this.badge = badge;
    this.positionBadge();

    el.addEventListener('input', () => {
      this.clearGlyphWarning();
      this.schedulePreview();
      this.positionBadge();
    });
    el.addEventListener('keydown', (ev) => {
      if (ev.key === 'Escape') {
        ev.preventDefault();
        ev.stopPropagation();
        this.cancel();
      } else if (ev.key === 'Enter' && (ev.ctrlKey || ev.metaKey)) {
        ev.preventDefault();
        ev.stopPropagation();
        void this.commit();
      }
    });
    el.addEventListener('blur', () => {
      if (!this.committing && this.el && this.block) {
        void this.commit();
      }
    });

    requestAnimationFrame(() => {
      el.focus();
      const range = document.createRange();
      range.selectNodeContents(el);
      range.collapse(false);
      const sel = window.getSelection();
      sel?.removeAllRanges();
      sel?.addRange(range);
    });
  }

  private positionBadge(): void {
    if (!this.el || !this.badge) return;
    const r = this.el.getBoundingClientRect();
    this.badge.style.left = `${Math.max(4, r.left)}px`;
    this.badge.style.top = `${Math.max(4, r.top - 26)}px`;
  }

  private schedulePreview(): void {
    if (this.previewTimer) window.clearTimeout(this.previewTimer);
    this.previewTimer = window.setTimeout(async () => {
      if (!this.block || !this.el) return;
      const text = this.el.innerText.replace(/\n$/, '');
      const result = await this.callbacks.onPreview(this.block.block_id, text);
      if (!result || !this.el || !this.badge || this.committing || this.badge.classList.contains('glyph-warning')) return;
      this.clearOverflowWarning();
      const overflow = result.overflow ? ' · 溢出' : '';
      this.badge.textContent = `${result.line_count} 行 · ${result.engine}${overflow} · Ctrl+Enter 提交`;
      const lineHeight = Math.max(9, this.block.font_size_pt * this.zoom) * 1.35;
      const needed = Math.max(24, result.line_count * lineHeight + 8);
      this.el.style.minHeight = `${needed}px`;
      this.positionBadge();
    }, 120);
  }

  async commit(allowShift = false): Promise<void> {
    if (!this.el || !this.block || this.committing) return;
    const block = this.block;
    const text = this.el.innerText.replace(/\n$/, '');
    if (text === this.originalText) {
      this.cancel();
      return;
    }
    if (this.previewTimer) {
      window.clearTimeout(this.previewTimer);
      this.previewTimer = 0;
    }
    this.committing = true;
    try {
      const result = await this.callbacks.onCommit(block, text, allowShift);
      if (result === 'committed') {
        this.close();
      } else if (result === 'needs_shift') {
        this.showOverflowWarning();
      }
    } finally {
      this.committing = false;
    }
  }

  private clearOverflowWarning(): void {
    this.overflowWarning = false;
    this.el?.classList.remove('overflow-warning');
    this.badge?.classList.remove('overflow-warning');
  }

  private clearGlyphWarning(): void {
    this.el?.classList.remove('glyph-warning');
    this.badge?.classList.remove('glyph-warning');
  }

  showGlyphWarning(message: string): void {
    if (!this.el || !this.badge) return;
    if (this.previewTimer) {
      window.clearTimeout(this.previewTimer);
      this.previewTimer = 0;
    }
    this.clearOverflowWarning();
    this.el.classList.add('glyph-warning');
    this.badge.classList.add('glyph-warning');
    this.badge.textContent = message;
    this.positionBadge();
  }

  private showOverflowWarning(): void {
    if (!this.el || !this.badge) return;
    this.clearGlyphWarning();
    this.overflowWarning = true;
    this.el.classList.add('overflow-warning');
    this.badge.classList.add('overflow-warning');
    this.badge.textContent = '空间不足 · 可向下顺延 ';
    const btn = document.createElement('button');
    btn.className = 'overflow-confirm';
    btn.textContent = '向下顺延并提交';
    btn.addEventListener('mousedown', (ev) => {
      ev.preventDefault();
      ev.stopPropagation();
    });
    btn.addEventListener('click', (ev) => {
      ev.preventDefault();
      ev.stopPropagation();
      void this.commit(true);
    });
    this.badge.appendChild(btn);
    this.positionBadge();
  }

  cancel(): void {
    if (!this.el) return;
    this.callbacks.onCancel();
    this.close();
  }

  close(): void {
    if (this.previewTimer) {
      window.clearTimeout(this.previewTimer);
      this.previewTimer = 0;
    }
    const el = this.el;
    this.el = null;
    this.block = null;
    this.badge?.remove();
    this.badge = null;
    el?.remove();
  }
}
