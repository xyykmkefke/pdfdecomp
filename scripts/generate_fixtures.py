"""Generate the 30-document PdfDecomp regression fixture set.

The fixtures are deterministic and cover double-column papers, nested contracts,
transparent-layer resumes, scanned pages and mixed/edge layouts. They are built
with PyMuPDF (MuPDF) so the source PDFs are real, standards-compliant files.
"""
from __future__ import annotations

import json
import math
import random
from pathlib import Path

import numpy as np
import pymupdf
from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
FIXTURES = ROOT / "tests" / "fixtures"
SANS = str(ROOT / "assets" / "fallback-sans.ttf")
SERIF = str(ROOT / "assets" / "fallback-serif.ttf")

CN_PARAS = [
    "本文提出一种局部流式重排方法，用于在不破坏原始排版的前提下修改 PDF 段落。该方法结合逆向版面分析与增量更新，使未编辑区域保持像素级稳定。",
    "实验结果表明，所提方法在双栏论文、嵌套表格与扫描文档上均能保持版面结构。与全量转换方案相比，局部流式重排显著降低了坐标漂移与字体替换带来的视觉差异。",
    "在实现层面，系统将内容流操作符逆向解码为统一文档中间表示，并通过空间索引建立跨页引用关系。用户双击段落即可进入弹性编辑沙盒，确认后以增量方式写回原始字节流。",
    "进一步地，我们引入基于约束求解的段落间距压缩策略。当新增文本导致段落高度增加时，求解器按比例压缩下方相邻段落的空白间隙，从而保证整栏底部对齐且不溢出分栏边界。",
    "如图 1 所示，系统在保持原始矢量图形与表格边框的同时，仅替换目标段落的文本指令。表 1 给出了不同文档规模下的解析与回写耗时，式 (1) 定义了版面偏移的度量方式，详见文献 [1]。",
    "需要指出的是，字体子集缺失是局部编辑面临的主要挑战之一。本文采用三级回退链，并通过水平缩放操作符对齐替补字体的平均字宽，使新旧文字混排的视觉密度保持一致。",
]

EN_PARAS = [
    "We present a local fluid reflow method for surgical edits to PDF paragraphs without converting the whole document to a reflowable format. The original content stream remains locked except for the activated semantic block.",
    "Experiments on double-column papers, nested tables and scanned pages show that the proposed method preserves layout structure and keeps untouched regions pixel-identical to the source document.",
    "The implementation decodes content-stream operators into a unified document IR, builds a spatial index for cross-page references, and writes edits back as native incremental PDF updates.",
    "A one-dimensional constraint solver compresses the vertical gaps between sibling paragraphs when an edit increases block height, keeping the column bottom aligned and preventing overflow into adjacent columns.",
    "As shown in Fig. 1, vector graphics and table borders are preserved while only the target paragraph's text operators are replaced. Table 1 reports parse and write-back latency, Eq. (1) defines the layout drift metric, and [1] gives the full specification.",
    "Font subsetting is a central challenge for in-place editing. Our three-level fallback chain aligns the average glyph width with a horizontal scaling operator so mixed old and new text keeps a consistent visual density.",
]


def register_fonts(page: pymupdf.Page, sans: bool = True, serif: bool = False) -> None:
    if sans:
        page.insert_font(fontname="F0", fontfile=SANS)
    if serif:
        page.insert_font(fontname="F1", fontfile=SERIF)


def place_para(
    page: pymupdf.Page,
    x: float,
    y: float,
    w: float,
    text: str,
    fontname: str = "F0",
    fontsize: float = 10.0,
    lineheight: float = 1.35,
    gap: float = 8.0,
    align: int = 0,
    color: tuple[float, float, float] = (0.08, 0.08, 0.08),
    max_h: float = 420.0,
) -> float:
    rect = pymupdf.Rect(x, y, x + w, y + max_h)
    rc = page.insert_textbox(
        rect,
        text,
        fontname=fontname,
        fontsize=fontsize,
        lineheight=lineheight,
        align=align,
        color=color,
    )
    if rc < 0:
        raise RuntimeError(f"textbox overflow: {text[:40]!r} rc={rc}")
    used = max_h - rc
    return y + used + gap


def add_header_footer(page: pymupdf.Page, title: str, page_no: int, total: int) -> None:
    w = page.rect.width
    h = page.rect.height
    page.insert_text((48, 28), title, fontname="F0", fontsize=7.5, color=(0.35, 0.35, 0.35))
    page.insert_text((w - 120, 28), "PdfDecomp Benchmark", fontname="F0", fontsize=7.5, color=(0.35, 0.35, 0.35))
    page.insert_text((w / 2 - 20, h - 22), f"{page_no} / {total}", fontname="F0", fontsize=8, color=(0.35, 0.35, 0.35))


def draw_figure(page: pymupdf.Page, x: float, y: float, w: float, h: float, caption: str) -> float:
    page.draw_rect(pymupdf.Rect(x, y, x + w, y + h), color=(0.2, 0.25, 0.35), fill=(0.94, 0.96, 0.99), width=0.8)
    # Simple vector chart.
    for i in range(5):
        bx = x + 18 + i * (w - 36) / 5
        bh = (h - 36) * (0.25 + 0.13 * ((i * 3 + 1) % 5))
        page.draw_rect(pymupdf.Rect(bx, y + h - 16 - bh, bx + (w - 36) / 7, y + h - 16), color=None, fill=(0.25, 0.45, 0.75), width=0)
    page.draw_line((x + 12, y + h - 16), (x + w - 12, y + h - 16), color=(0.2, 0.2, 0.2), width=0.8)
    page.draw_line((x + 12, y + 12), (x + 12, y + h - 16), color=(0.2, 0.2, 0.2), width=0.8)
    return place_para(page, x, y + h + 4, w, caption, fontname="F0", fontsize=8.5, lineheight=1.2, gap=10, align=1)


def draw_table(
    page: pymupdf.Page,
    x: float,
    y: float,
    col_widths: list[float],
    row_heights: list[float],
    cells: dict[tuple[int, int], str],
    fontname: str = "F0",
    fontsize: float = 8.0,
    merged: dict[tuple[int, int], tuple[int, int]] | None = None,
) -> float:
    merged = merged or {}
    total_w = sum(col_widths)
    total_h = sum(row_heights)
    xs = [x]
    for cw in col_widths:
        xs.append(xs[-1] + cw)
    ys = [y]
    for rh in row_heights:
        ys.append(ys[-1] + rh)
    # Grid.
    for yy in ys:
        page.draw_line((x, yy), (x + total_w, yy), color=(0.25, 0.25, 0.25), width=0.7)
    for xx in xs:
        page.draw_line((xx, y), (xx, y + total_h), color=(0.25, 0.25, 0.25), width=0.7)
    # Merged cells: white-out inner lines and draw outer border.
    for (r, c), (rs, cs) in merged.items():
        rect = pymupdf.Rect(xs[c], ys[r], xs[min(c + cs, len(xs) - 1)], ys[min(r + rs, len(ys) - 1)])
        page.draw_rect(rect, color=None, fill=(1, 1, 1), width=0)
        page.draw_rect(rect, color=(0.25, 0.25, 0.25), width=0.7)
    for (r, c), text in cells.items():
        if r >= len(row_heights) or c >= len(col_widths):
            continue
        rs, cs = merged.get((r, c), (1, 1))
        rect = pymupdf.Rect(xs[c] + 3, ys[r] + 2, xs[min(c + cs, len(xs) - 1)] - 3, ys[min(r + rs, len(ys) - 1)] - 2)
        page.insert_textbox(rect, text, fontname=fontname, fontsize=fontsize, lineheight=1.15, align=0, color=(0.08, 0.08, 0.08))
    return y + total_h + 10


def make_paper(path: Path, index: int, chinese: bool, pages: int = 1, rare_target: bool = False) -> None:
    doc = pymupdf.open()
    title = f"局部流式重排与增量回写方法研究（样本 {index:02d}）" if chinese else f"Surgical Local Reflow for Living PDF Documents (Sample {index:02d})"
    paras = CN_PARAS if chinese else EN_PARAS
    font = "F0" if chinese else "F1"
    for pno in range(pages):
        page = doc.new_page(width=595, height=842)
        register_fonts(page, sans=True, serif=not chinese)
        add_header_footer(page, title, pno + 1, pages)
        y = 52
        page.insert_textbox(pymupdf.Rect(48, y, 547, y + 40), title, fontname=font, fontsize=17 if chinese else 15, align=1, lineheight=1.2, color=(0.05, 0.05, 0.05))
        y += 42
        authors = "张三  李四  王五    计算机视觉与文档智能实验室" if chinese else "Alice Zhang, Bob Li, Carol Wang    Document Intelligence Lab"
        page.insert_textbox(pymupdf.Rect(48, y, 547, y + 18), authors, fontname=font, fontsize=9, align=1, color=(0.25, 0.25, 0.25))
        y += 22
        abstract = (
            "摘要：本文研究活体文档运行时中的局部流式重排问题。通过全局坐标锁定与局部流态化，系统仅解冻用户激活的语义段落，并在编辑完成后以增量更新写回原始 PDF 字节流。"
            if chinese
            else "Abstract. We study local fluid reflow in a living document runtime. Global coordinates stay locked while only the activated semantic paragraph is unfrozen and written back as an incremental PDF update."
        )
        y = place_para(page, 48, y, 499, abstract, fontname=font, fontsize=8.8, lineheight=1.3, gap=10, align=0, color=(0.2, 0.2, 0.2))
        col_y = max(y + 4, 150)
        left_x, right_x, col_w = 48, 307, 240
        # Left column.
        ly = col_y
        for i in range(2):
            text = paras[(index + i) % len(paras)]
            if rare_target and pno == 0 and i == 0:
                text = "本文提出一种局部流式重排方法，用于在不破坏原始排版的前提下修改 PDF 段落。该方法结合逆向版面分析与增量更新，使未编辑区域保持像素级稳定。"
            ly = place_para(page, left_x, ly, col_w, text, fontname=font, fontsize=9.6, lineheight=1.38, gap=9)
        # Footnote.
        if pno == 0:
            place_para(page, left_x, 770, col_w, "[1] 脚注：增量更新仅追加变更对象与交叉引用表。" if chinese else "[1] Footnote: incremental updates append only changed objects and a new xref section.", fontname=font, fontsize=7.8, lineheight=1.2, gap=4, color=(0.3, 0.3, 0.3))
        # Right column.
        ry = col_y
        if pno == 0:
            ry = draw_figure(page, right_x, ry, col_w, 92, "图 1  局部流式重排流程示意" if chinese else "Fig. 1  Local fluid reflow pipeline")
            ry = place_para(page, right_x, ry, col_w, paras[(index + 2) % len(paras)], fontname=font, fontsize=9.6, lineheight=1.38, gap=8)
            cells = {
                (0, 0): "方法" if chinese else "Method",
                (0, 1): "耗时/ms" if chinese else "Latency/ms",
                (0, 2): "偏移/px" if chinese else "Drift/px",
                (1, 0): "局部重排" if chinese else "Local reflow",
                (1, 1): "12.4",
                (1, 2): "0",
                (2, 0): "全量转换" if chinese else "Full convert",
                (2, 1): "186.0",
                (2, 2): "37",
            }
            ry = draw_table(page, right_x, ry, [100, 70, 70], [18, 18, 18], cells, fontname=font, fontsize=7.8)
            ry = place_para(page, right_x, ry, col_w, "表 1  不同方法的性能对比" if chinese else "Table 1  Performance comparison", fontname=font, fontsize=8.5, lineheight=1.2, gap=8, align=1)
            eq = "∑ x_i = μ   (1)" if chinese else "E = ∑ x_i   (1)"
            ry = place_para(page, right_x, ry, col_w, eq, fontname=font, fontsize=10.5, lineheight=1.2, gap=8, align=1)
            ry = place_para(page, right_x, ry, col_w, paras[(index + 3) % len(paras)], fontname=font, fontsize=9.6, lineheight=1.38, gap=8)
        else:
            for i in range(3):
                ry = place_para(page, right_x, ry, col_w, paras[(index + i + 1) % len(paras)], fontname=font, fontsize=9.6, lineheight=1.38, gap=9)
        if pno == pages - 1:
            ref_y = 742 if pno == 0 else 760
            refs = (
                "[1] 张三, 李四. 活体文档运行时与逆向排版. 2026.\n[2] A. Author, B. Author. Incremental PDF Editing. 2025."
                if chinese
                else "[1] A. Author, B. Author. Incremental PDF Editing. 2025.\n[2] C. Author. Spatial Document Interfaces. 2026."
            )
            place_para(page, right_x, ref_y, col_w, refs, fontname=font, fontsize=7.6, lineheight=1.25, gap=4, color=(0.25, 0.25, 0.25))
    doc.subset_fonts()
    doc.save(str(path), garbage=3, deflate=True)
    doc.close()


def make_contract(path: Path, index: int) -> None:
    doc = pymupdf.open()
    pages = 2 if index % 2 == 0 else 1
    for pno in range(pages):
        page = doc.new_page(width=595, height=842)
        register_fonts(page, sans=True, serif=False)
        add_header_footer(page, f"技术服务合同（样本 {index:02d}）", pno + 1, pages)
        if pno == 0:
            page.insert_textbox(pymupdf.Rect(48, 50, 547, 86), f"技术服务合同（样本 {index:02d}）", fontname="F0", fontsize=18, align=1, color=(0.05, 0.05, 0.05))
            y = 100
            y = place_para(page, 48, y, 499, "甲方（委托方）：星海智能科技有限公司\n乙方（受托方）：逆排版引擎工作室\n签订地点：上海市浦东新区", fontname="F0", fontsize=9.5, lineheight=1.5, gap=12)
            y = place_para(page, 48, y, 499, "第一条 服务内容。乙方为甲方提供活体文档运行时、局部流式重排与增量回写模块的研发服务，并保证输出 PDF 可被标准阅读器正常打开。", fontname="F0", fontsize=9.5, lineheight=1.45, gap=10)
            cells = {
                (0, 0): "序号", (0, 1): "交付物", (0, 2): "数量", (0, 3): "验收标准",
                (1, 0): "1", (1, 1): "pdfdecomp-core", (1, 2): "1", (1, 3): "qpdf --check 通过",
                (2, 0): "2", (2, 1): "WebGPU 空间视口", (2, 2): "1", (2, 3): "60fps 稳定渲染",
                (3, 0): "3", (3, 1): "MCP Server", (3, 2): "1", (3, 3): "工具调用成功率 100%",
                (4, 0): "备注", (4, 1): "所有交付物均需通过 30 份极端样本回归测试，且未编辑区域像素差分严格为 0。",
            }
            merged = {(4, 1): (1, 3)}
            y = draw_table(page, 48, y, [42, 150, 52, 255], [20, 24, 24, 24, 34], cells, fontname="F0", fontsize=8.2, merged=merged)
            y = place_para(page, 48, y, 499, "第二条 价款与支付。合同总价为人民币壹拾贰万元整，分三期支付。乙方应在每期交付后提供增量更新日志与回归测试报告。", fontname="F0", fontsize=9.5, lineheight=1.45, gap=10)
            y = place_para(page, 48, y, 499, "第三条 知识产权。双方约定，项目产生的核心算法与工程代码归乙方所有，甲方获得永久、非独占的使用许可。", fontname="F0", fontsize=9.5, lineheight=1.45, gap=10)
            # Red stamp.
            cx, cy = 450, 690
            page.draw_circle((cx, cy), 46, color=(0.82, 0.1, 0.1), width=2.2, fill=(0.95, 0.2, 0.2), fill_opacity=0.08)
            page.insert_textbox(pymupdf.Rect(cx - 40, cy - 18, cx + 40, cy + 20), "合同专用章", fontname="F0", fontsize=10, align=1, color=(0.82, 0.1, 0.1))
            page.insert_text((cx - 32, cy + 30), "2026-12-28", fontname="F0", fontsize=7, color=(0.82, 0.1, 0.1))
        else:
            y = 70
            y = place_para(page, 48, y, 499, "第四条 保密条款。双方对在履行合同过程中知悉的对方商业秘密负有保密义务，保密期限为合同终止后五年。", fontname="F0", fontsize=9.5, lineheight=1.45, gap=12)
            cells = {
                (0, 0): "阶段", (0, 1): "里程碑", (0, 2): "计划日期",
                (1, 0): "M1", (1, 1): "核心手术闭环", (1, 2): "2027-01-15",
                (2, 0): "M2", (2, 1): "版面逆向与引用图谱", (2, 2): "2027-02-15",
                (3, 0): "M3", (3, 1): "WebGPU 空间视口", (3, 2): "2027-03-15",
                (4, 0): "M4", (4, 1): "多端外壳与全量基准", (4, 2): "2027-04-15",
            }
            y = draw_table(page, 48, y, [70, 260, 169], [22, 26, 26, 26, 26], cells, fontname="F0", fontsize=8.5)
            y = place_para(page, 48, y, 499, "第五条 争议解决。因本合同引起的争议，双方应友好协商解决；协商不成的，提交上海仲裁委员会仲裁。", fontname="F0", fontsize=9.5, lineheight=1.45, gap=12)
    doc.subset_fonts()
    doc.save(str(path), garbage=3, deflate=True)
    doc.close()


def make_resume(path: Path, index: int) -> None:
    doc = pymupdf.open()
    page = doc.new_page(width=595, height=842)
    register_fonts(page, sans=True, serif=False)
    # Transparent sidebar and accent layers.
    page.draw_rect(pymupdf.Rect(0, 0, 190, 842), color=None, fill=(0.12, 0.24, 0.38), fill_opacity=0.92, width=0)
    page.draw_rect(pymupdf.Rect(190, 0, 595, 110), color=None, fill=(0.85, 0.91, 0.97), fill_opacity=0.55, width=0)
    page.draw_circle((520, 760), 70, color=(0.2, 0.45, 0.7), fill=(0.3, 0.55, 0.8), fill_opacity=0.18, width=1.2)
    page.insert_textbox(pymupdf.Rect(24, 36, 170, 80), f"候选人 {index:02d}", fontname="F0", fontsize=20, color=(1, 1, 1))
    page.insert_textbox(pymupdf.Rect(24, 84, 170, 108), "高级文档引擎工程师", fontname="F0", fontsize=9.5, color=(0.85, 0.92, 1))
    side = "联系方式\n电话：138-0000-0000\n邮箱：candidate@example.com\n\n技能栈\nRust / WebAssembly\nWebGPU / WGSL\nPDF 逆向解析\n字体子集与排版\n\n教育背景\n计算机科学 硕士\n2018 - 2021"
    page.insert_textbox(pymupdf.Rect(24, 130, 170, 520), side, fontname="F0", fontsize=9, lineheight=1.5, color=(0.92, 0.95, 1))
    y = 130
    page.insert_textbox(pymupdf.Rect(215, y, 560, y + 28), "工作经历", fontname="F0", fontsize=15, color=(0.12, 0.24, 0.38))
    y += 34
    y = place_para(page, 215, y, 345, "2021 - 至今  某文档智能公司  高级工程师\n负责活体文档运行时与局部流式重排引擎研发，主导 Rust/WASM 核心、WebGPU 空间视口与增量 PDF 回写模块。", fontname="F0", fontsize=9.5, lineheight=1.45, gap=12)
    y = place_para(page, 215, y, 345, "2019 - 2021  某排版软件公司  排版算法工程师\n实现多栏版面分析与约束求解器，支持双栏论文、嵌套表格与扫描件的局部编辑。", fontname="F0", fontsize=9.5, lineheight=1.45, gap=12)
    page.insert_textbox(pymupdf.Rect(215, y, 560, y + 28), "项目经历", fontname="F0", fontsize=15, color=(0.12, 0.24, 0.38))
    y += 34
    y = place_para(page, 215, y, 345, "PdfDecomp 活体文档运行时\n设计统一文档中间表示与跨页引用图谱，实现非欧几里得空间门户抽拉视口，支持 30 份极端样本回归测试。", fontname="F0", fontsize=9.5, lineheight=1.45, gap=12)
    # Vector stamp.
    page.draw_rect(pymupdf.Rect(430, 700, 550, 742), color=(0.75, 0.15, 0.15), width=1.5, fill=(0.95, 0.3, 0.3), fill_opacity=0.12)
    page.insert_textbox(pymupdf.Rect(436, 708, 544, 736), "已核验 · VERIFIED", fontname="F0", fontsize=9, align=1, color=(0.75, 0.15, 0.15))
    # Transparent watermark.
    page.insert_text((300, 640), "CONFIDENTIAL", fontname="F0", fontsize=42, rotate=0, color=(0.6, 0.6, 0.6), fill_opacity=0.12)
    doc.subset_fonts()
    doc.save(str(path), garbage=3, deflate=True)
    doc.close()


def make_scan(path: Path, index: int, skew: float = 0.0) -> None:
    rng = random.Random(1000 + index)
    w, h = 1240, 1754
    base = np.full((h, w, 3), (244, 241, 234), dtype=np.int16)
    noise = np.random.default_rng(2000 + index).integers(-8, 9, size=(h, w, 1))
    base = np.clip(base + noise, 0, 255).astype(np.uint8)
    img = Image.fromarray(base, "RGB")
    draw = ImageDraw.Draw(img)
    title_font = ImageFont.truetype(SANS, 46)
    body_font = ImageFont.truetype(SANS, 28)
    small_font = ImageFont.truetype(SANS, 22)
    draw.text((110, 100), f"SCANNED DOCUMENT {index:02d}", font=title_font, fill=(28, 28, 30))
    draw.text((110, 166), "PdfDecomp scanned-page inpainting benchmark", font=small_font, fill=(70, 70, 74))
    lines = [
        "This page is a raster scan with paper texture and scanner noise.",
        "The local OCR pass locates each glyph box before editing.",
        "Patch-based inpainting removes the old ink without diffusion.",
        "Replacement text is rasterized with matched ink and metrics.",
        "Invoice Number: INV-2026-0000",
        "Total Amount: 12800.00 USD",
        "Approved by: Document Runtime Lab",
    ]
    y = 270
    for i, line in enumerate(lines):
        draw.text((110, y), line, font=body_font, fill=(32 + (i % 3) * 4, 32, 34))
        y += 62
    # A few ruled lines and a stamp.
    draw.line((110, 720, 1130, 720), fill=(90, 90, 95), width=2)
    draw.ellipse((880, 820, 1080, 1020), outline=(170, 40, 40), width=5)
    draw.text((920, 900), "RECEIVED", font=body_font, fill=(170, 40, 40))
    if skew:
        img = img.rotate(skew, resample=Image.BICUBIC, expand=False, fillcolor=(244, 241, 234))
    tmp = FIXTURES / f"_scan_{index:02d}.png"
    img.save(tmp)
    doc = pymupdf.open()
    page = doc.new_page(width=595, height=842)
    page.insert_image(page.rect, filename=str(tmp))
    doc.save(str(path), garbage=3, deflate=True)
    doc.close()
    tmp.unlink(missing_ok=True)


def make_mixed(path: Path, index: int) -> None:
    doc = pymupdf.open()
    if index == 1:
        # Three-column page.
        page = doc.new_page(width=595, height=842)
        register_fonts(page, sans=True, serif=False)
        add_header_footer(page, "三栏混排样本", 1, 1)
        page.insert_textbox(pymupdf.Rect(48, 48, 547, 80), "三栏混排与跨栏引用样本", fontname="F0", fontsize=16, align=1)
        for c in range(3):
            x = 48 + c * 170
            y = 100
            for p in range(3):
                y = place_para(page, x, y, 155, CN_PARAS[(index + c + p) % len(CN_PARAS)], fontname="F0", fontsize=8.6, lineheight=1.35, gap=8)
    elif index == 2:
        # Landscape page.
        page = doc.new_page(width=842, height=595)
        register_fonts(page, sans=True, serif=False)
        add_header_footer(page, "横向页面样本", 1, 1)
        page.insert_textbox(pymupdf.Rect(48, 48, 794, 82), "横向页面与双栏重排样本", fontname="F0", fontsize=17, align=1)
        y1 = place_para(page, 48, 100, 360, CN_PARAS[0], fontname="F0", fontsize=10, lineheight=1.4, gap=10)
        place_para(page, 48, y1, 360, CN_PARAS[1], fontname="F0", fontsize=10, lineheight=1.4, gap=10)
        y2 = place_para(page, 440, 100, 354, CN_PARAS[2], fontname="F0", fontsize=10, lineheight=1.4, gap=10)
        place_para(page, 440, y2, 354, CN_PARAS[3], fontname="F0", fontsize=10, lineheight=1.4, gap=10)
    elif index == 3:
        # Rotated page.
        page = doc.new_page(width=595, height=842)
        register_fonts(page, sans=True, serif=True)
        page.insert_textbox(pymupdf.Rect(60, 60, 535, 100), "旋转页面样本 / Rotated Page", fontname="F0", fontsize=16, align=1)
        place_para(page, 60, 120, 475, CN_PARAS[4], fontname="F0", fontsize=10.5, lineheight=1.45, gap=12)
        place_para(page, 60, 260, 475, EN_PARAS[4], fontname="F1", fontsize=10.5, lineheight=1.45, gap=12)
        page.set_rotation(90)
    elif index == 4:
        # Rare CJK glyphs and mixed fonts.
        page = doc.new_page(width=595, height=842)
        register_fonts(page, sans=True, serif=True)
        add_header_footer(page, "生僻字与混排样本", 1, 1)
        page.insert_textbox(pymupdf.Rect(48, 48, 547, 82), "生僻字、混排与字体回退样本", fontname="F0", fontsize=17, align=1)
        y = place_para(page, 48, 100, 499, "龘靐齉爩䶮等生僻字在原始文档中作为标题出现，用于验证字体子集补全与水平缩放对齐。", fontname="F0", fontsize=11, lineheight=1.45, gap=12)
        y = place_para(page, 48, y, 499, CN_PARAS[5], fontname="F0", fontsize=10, lineheight=1.4, gap=12)
        place_para(page, 48, y, 499, EN_PARAS[5], fontname="F1", fontsize=10, lineheight=1.4, gap=12)
    else:
        # Large A3 page with nested table and figure.
        page = doc.new_page(width=842, height=1191)
        register_fonts(page, sans=True, serif=False)
        add_header_footer(page, "A3 大幅面样本", 1, 1)
        page.insert_textbox(pymupdf.Rect(60, 60, 782, 100), "A3 大幅面嵌套表格与图表样本", fontname="F0", fontsize=20, align=1)
        y = place_para(page, 60, 120, 722, CN_PARAS[0], fontname="F0", fontsize=11, lineheight=1.45, gap=14)
        cells = {
            (0, 0): "模块", (0, 1): "子模块", (0, 2): "状态", (0, 3): "说明",
            (1, 0): "Core", (1, 1): "Parser", (1, 2): "完成", (1, 3): "内容流逆向解码与 XY-Cut",
            (2, 0): "Core", (2, 1): "Reflow", (2, 2): "完成", (2, 3): "Parley + Cassowary",
            (3, 0): "Render", (3, 1): "WebGPU", (3, 2): "完成", (3, 3): "空间画布与 Portal 视口",
            (4, 0): "Shell", (4, 1): "MCP", (4, 2): "完成", (4, 3): "Agent 原生手术接口",
        }
        y = draw_table(page, 60, y, [90, 150, 80, 402], [26, 30, 30, 30, 30], cells, fontname="F0", fontsize=10)
        draw_figure(page, 60, y, 722, 180, "图 1  A3 页面上的矢量图表与说明")
    doc.subset_fonts()
    doc.save(str(path), garbage=3, deflate=True)
    doc.close()


def main() -> None:
    FIXTURES.mkdir(parents=True, exist_ok=True)
    for old in FIXTURES.glob("*.pdf"):
        old.unlink()
    manifest = []
    # 10 double-column papers (5 Chinese, 5 English).
    for i in range(1, 11):
        chinese = i <= 5
        name = f"paper_{i:02d}.pdf"
        make_paper(FIXTURES / name, i, chinese, pages=1, rare_target=(i == 1))
        manifest.append({"file": name, "kind": "double_column_paper", "pages": 1, "language": "zh" if chinese else "en", "rare_target": i == 1})
    # 50-page benchmark paper.
    make_paper(FIXTURES / "paper_50_pages.pdf", 50, chinese=False, pages=50)
    manifest.append({"file": "paper_50_pages.pdf", "kind": "benchmark_50_pages", "pages": 50, "language": "en"})
    # 5 contracts.
    for i in range(1, 6):
        name = f"contract_{i:02d}.pdf"
        make_contract(FIXTURES / name, i)
        manifest.append({"file": name, "kind": "nested_contract", "pages": 2 if i % 2 == 0 else 1, "language": "zh"})
    # 5 resumes.
    for i in range(1, 6):
        name = f"resume_{i:02d}.pdf"
        make_resume(FIXTURES / name, i)
        manifest.append({"file": name, "kind": "transparent_resume", "pages": 1, "language": "zh"})
    # 5 scanned pages.
    for i in range(1, 6):
        name = f"scan_{i:02d}.pdf"
        make_scan(FIXTURES / name, i, skew=1.2 if i >= 4 else 0.0)
        manifest.append({"file": name, "kind": "scanned_page", "pages": 1, "language": "en", "skew": 1.2 if i >= 4 else 0.0})
    # 5 mixed/edge cases.
    for i in range(1, 6):
        name = f"mixed_{i:02d}.pdf"
        make_mixed(FIXTURES / name, i)
        manifest.append({"file": name, "kind": "mixed_edge", "pages": 1, "language": "zh/en"})
    (FIXTURES / "manifest.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=2), encoding="utf-8")
    print(f"generated {len(manifest)} fixtures in {FIXTURES}")


if __name__ == "__main__":
    main()
