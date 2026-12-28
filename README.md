# PdfDecomp · 活体 PDF 逆向排版引擎

PdfDecomp 把 PDF 当作可执行的「活体文档」：逆向解析内容流为统一文档中间表示（DocumentIR），在 WebGPU 空间视口中直接双击段落进行局部流式重排，并以原生增量更新（incremental update）写回 PDF，未编辑区域保持像素级稳定。

## 架构

```
crates/
  pdfdecomp-core/    纯 Rust 逆向排版内核（native + wasm32）
    parser/          内容流 tokenizer、ToUnicode CMap、编码表、字体解析、内容解释器
    ir/              DocumentIR、几何、R-Tree 空间索引
    anchor/          Sioyek 风格语义链接（图/表/公式/引用/章节）
    reflow/          Parley 断行 + Cassowary 垂直间距约束求解
    font/            allsorts 字体子集化 + 三级回退链 + Tz 水平缩放
    patcher/         外科手术式 redaction、TJ 重排、增量 PDF 写回
    scanner/         Criminisi 风格修补 + ASCII 模板 OCR + 扫描页重排
  pdfdecomp-wasm/    wasm-bindgen 绑定（浏览器/扩展/单文件 HTML）
  pdfdecomp-gpu/     空间视口 CPU 几何（顶点布局、Portal、Bezier 引线、WGSL）
  pdfdecomp-mcp/     MCP stdio 服务器 + `pdfdecomp` CLI
packages/
  web-viewport/      TypeScript + WebGPU 空间视口（Canvas2D 回退）
  shell-edge-ext/    Edge Manifest V3 扩展（PDF 导航重定向 + viewer）
  shell-desktop/     Tauri v2 桌面壳
  html-bundler/      单文件 HTML 打包器（内联 PDF + WASM + 状态）
tests/
  fixtures/          31 份高难度 PDF 样本（含 50 页基准）+ manifest.json
  real_pdfs/         10 份真实公开 PDF（arXiv / IRS，需本地下载，已 gitignore）
  regression_out/    回归测试输出与 report.json
  real_regression_out/ 真实 PDF 回归输出
  e2e_out/           浏览器端到端截图与 report.json
scripts/
  generate_fixtures.py   生成 31 份样本
  build_fallback_font.py 构建紧凑回退字体
  regression.py          31 样本回归 + 性能门禁
  real_pdf_regression.py 10 份真实 PDF 兼容性回归
  e2e-browser.mjs        Edge CDP 端到端测试
  verify.sh              一键运行单元测试 + 回归 + 性能门禁
release/                 发布产物（NSIS 安装包、单文件 HTML、SHA256SUMS）
.github/workflows/ci.yml GitHub Actions CI
```

## 快速开始

### 1. 内核与 CLI

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cargo test -p pdfdecomp-core --lib
cargo test -p pdfdecomp-gpu
cargo build --release -p pdfdecomp-mcp
./target/release/pdfdecomp.exe inspect tests/fixtures/paper_01.pdf --blocks
./target/release/pdfdecomp.exe replace tests/fixtures/paper_01.pdf 59 "龘靐齉爩䶮 活体编辑" --out out.pdf
"/c/Program Files/qpdf/bin/qpdf.exe" --check out.pdf
```

### 2. Web 视口

```bash
cd packages/web-viewport
npm install
npm run build
npm run preview   # http://127.0.0.1:4173/?src=sample.pdf
```

WASM 重建：

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cargo build -p pdfdecomp-wasm --target wasm32-unknown-unknown --release
wasm-bindgen target/wasm32-unknown-unknown/release/pdfdecomp_wasm.wasm \
  --out-dir packages/web-viewport/src/wasm/pkg --target web --out-name pdfdecomp_wasm
```

交互：拖入/打开 PDF，双击段落进入临时 DOM 编辑沙盒（实时 `preview_reflow`），`Ctrl+Enter` 提交，`Esc` 取消；点击图/表/公式/引用链接抽拉 Portal，`Esc` 关闭；`Ctrl+S` 保存（File System Access 写回原文件，或另存为/下载）；扫描页点击「OCR 扫描页」后点击行框进行修补替换。

### 3. Edge 扩展

1. 打开 `edge://extensions`，启用「开发人员模式」。
2. 「加载解压缩的扩展」选择 `packages/shell-edge-ext`。
3. 访问任意 `http(s)://…/*.pdf` 会被重定向到 `viewer.html?src=…`；点击工具栏图标可打开空视口并选择本地 PDF。

扩展包含 `manifest.json`、`background.js`（DNR 重定向规则 + 右键菜单）、`options.html/options.js`（可关闭自动重定向）、`icons/`（16/32/48/128）与 `viewer.html`/`assets/`（由 `packages/web-viewport/dist` 同步）。

### 4. Tauri 桌面壳

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cargo check --manifest-path packages/shell-desktop/src-tauri/Cargo.toml
cargo build --release --manifest-path packages/shell-desktop/src-tauri/Cargo.toml
```

前端静态资源位于 `packages/shell-desktop/ui`（由 `packages/web-viewport/dist` 同步）。桌面壳提供 `core_version`、`inspect_pdf`、`save_pdf` 命令；保存时优先通过 `__TAURI__.core.invoke('save_pdf')` 写入下载目录。

NSIS 安装包构建：

```bash
cd packages/shell-desktop
export PATH="$HOME/.cargo/bin:$PATH"
npx -y @tauri-apps/cli@2 build --bundles nsis
```

产物位于 `packages/shell-desktop/src-tauri/target/release/bundle/nsis/PdfDecomp_0.1.0_x64-setup.exe`，已复制到 `packages/shell-desktop/dist/` 与 `release/`。

### 5. 单文件 HTML 打包

```bash
node packages/html-bundler/bundle.mjs tests/fixtures/paper_01.pdf packages/html-bundler/out/paper_01.pdfdecomp.html
```

产物内联 PDF（base64）、WASM（base64）、JS、CSS 与初始状态，可离线双击打开；工具栏「导出状态」可下载 `pdfdecomp-state/v1` JSON（含打包状态、summary 与补丁历史），「重置」恢复初始文档。

### 6. MCP 服务器

```bash
./target/release/pdfdecomp-mcp.exe
```

stdio JSON-RPC（MCP 2024-11-05），工具：

- `inspect_document_structure`：返回 summary、可编辑块与语义链接
- `fluid_replace_text`：替换文本块并写出增量更新 PDF
- `extract_semantic_links`：提取语义链接

## 验证结果

一键验证：`bash scripts/verify.sh`

- `cargo test -p pdfdecomp-core --lib`：14 passed
- `cargo test -p pdfdecomp-gpu`：6 passed
- `python scripts/regression.py`：31/31 passed（30 份要求样本 + 50 页基准）
  - 每份文本样本：解析 → 同长度替换 → `qpdf --check` → PyMuPDF 打开/文本提取 → 目标块外像素差为 0
  - 每份扫描样本：OCR 识别 → 行级修补重排 → 修补框外像素差为 0 → 增量替换图像 XObject 并通过 `qpdf --check`
  - 性能门禁：50 页解析平均 ~178–198ms（<250ms），编辑平均 ~9.7–12.1ms（<15ms）
- `python scripts/real_pdf_regression.py`：10/10 passed（6 篇 arXiv 论文 + IRS 1040/W-4/W-9/Pub 15）
  - 覆盖 2–100 页、双栏/表单/大文件；替换后 `qpdf --check`、PyMuPDF 打开/文本提取、目标块外像素稳定
- 浏览器 E2E（`node scripts/e2e-browser.mjs`，Edge CDP）：11/11 passed
  - 打开、双击编辑、实时重排预览、`Ctrl+Enter` 提交、Portal 抽拉/关闭、保存 PDF
  - WebGPU 后端在启用 `--enable-unsafe-webgpu` 的 Edge 中验证通过；无 GPU 时自动回退 Canvas2D
  - 扫描页 OCR 行框与行级修补在浏览器中验证通过；优化后 WASM（12.17 MB）在浏览器中验证通过；渲染数据通过 `prepare_render_buffer` 零拷贝线性内存视图读取
- Edge 扩展：加载后访问 `.pdf` 成功重定向到 `viewer.html?src=…` 并渲染文档；选项页可关闭/开启重定向并同步 DNR 规则
- 单文件 HTML：`file://` 离线打开并渲染成功；「导出状态」生成 `pdfdecomp-state/v1` JSON
- MCP：`initialize` / `tools/list` / `inspect_document_structure` / `fluid_replace_text` / `extract_semantic_links` 验证通过，输出通过 `qpdf --check`
- 发布产物：NSIS 安装包 7.9 MB、单文件 HTML 15.6 MB、优化后 WASM 12.17 MB（原 13.30 MB）

## 已知限制

- 回退字体为紧凑子集（ASCII/拉丁/标点 + 常用 3500 汉字 + 样本与生僻字），超出覆盖范围的字符会返回字体错误。
- 扫描页 OCR 为轻量 ASCII 模板匹配（Otsu 阈值、逐行字号估计、双线性去斜、粘连字形拆分、i/I 点隙判别）；无倾斜样本可完整识别正文，1.2° 倾斜样本仍有少量 b/h、i/I、0/U 混淆；扫描页修补结果会以增量更新替换图像 XObject 并随 `Ctrl+S` 保存。
- 溢出吸收：Tier 1 间距下限为原间距 65%；Tier 2 字号/行距按 98%/96%/94%/92% 逐级缩放；Tier 3 在编辑器显示琥珀色虚线预警与「向下顺延并提交」按钮。
- 长文本编辑触发 Cassowary 兄弟段落顺移时，仅移动同区域文本块；跨区域（如表格）重叠由硬裁剪边界保护，空间不足时返回错误。
- Tauri 壳已完成 `cargo check`、release 构建与 NSIS 安装包构建；预编译二进制位于 `packages/shell-desktop/dist/pdfdecomp-desktop.exe`，安装包位于 `packages/shell-desktop/dist/PdfDecomp_0.1.0_x64-setup.exe` 与 `release/`。
- 仓库已初始化 git 并配置 GitHub Actions CI；未推送远程、未创建 PR。
