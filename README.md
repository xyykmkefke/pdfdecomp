# PdfDecomp · 活体 PDF 逆向排版引擎

PdfDecomp 把 PDF 当作可执行的「活体文档」：逆向解析内容流为统一文档中间表示（DocumentIR），在 WebGPU 空间视口中直接双击段落进行局部流式重排，并以原生增量更新（incremental update）写回 PDF，未编辑区域保持像素级稳定。

## 目录

- [立项信息](#立项信息)
- [交付物](#交付物)
- [架构](#架构)
- [快速开始](#快速开始)
- [验证结果](#验证结果)
- [自打磨记录](#自打磨记录)
- [已知限制](#已知限制)
- [目录](#目录)

## 立项信息

| 项目 | 内容 |
| --- | --- |
| 项目名 | PdfDecomp · 活体 PDF 逆向排版引擎 |
| 版本 | v0.1.7 |
| 仓库位置 | 工作区子目录 `pdfdecomp/` |
| 状态 | 核心、Web/扩展/桌面/单文件/MCP/桥接/ONNX/CJK OCR 与可搜索 OCR 文本层完成，已完成二十轮打磨与构建/CI/测试覆盖收尾 |
| 交付形态 | Rust 内核 + WASM + WebGPU 视口 + Edge 扩展 + Tauri 桌面壳 + 单文件 HTML + MCP/CLI |
| 仓库约定 | 根目录保留源码、构建脚本、测试与文档；工作区报告/截图在仓库外；`release/` 为本地构建产物，不纳入 git |

## 交付物

- `crates/pdfdecomp-core/`：纯 Rust 逆向排版内核（native + wasm32）。
- `crates/pdfdecomp-wasm/`、`crates/pdfdecomp-gpu/`、`crates/pdfdecomp-mcp/`：WASM 绑定、wgpu 合成器、MCP/CLI。
- `packages/web-viewport/`：TypeScript + WebGPU 空间视口。
- `packages/shell-edge-ext/`：Edge Manifest V3 扩展。
- `packages/shell-desktop/`：Tauri v2 桌面壳与 NSIS 安装包。
- `packages/html-bundler/`：单文件 HTML 打包器。
- `build.mjs`：标准构建入口（WASM → Web → 壳资源同步 → 单文件 HTML）。
- `tests/`：回归、E2E、OCR、桥接、发布 smoke 与 31 份夹具。
- `scripts/`：夹具生成、回退字体、模型下载、本地桥接服务。
- `README.md`、`CHANGELOG.md`、`THIRD_PARTY_NOTICES.md`、`.github/workflows/ci.yml`。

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
    render/          hayro 纯 Rust 高精页面光栅化（PNG）
    layout_onnx/     DocLayout-YOLO ONNX 预处理/解码/NMS + 启发式回退
    scanner/         Criminisi 风格修补 + ASCII/CJK 模板 OCR + 扫描页重排
  pdfdecomp-wasm/    wasm-bindgen 绑定（浏览器/扩展/单文件 HTML）
  pdfdecomp-gpu/     空间视口 CPU 几何 + wgpu headless 合成器（顶点布局、Portal、Bezier 引线、WGSL）
  pdfdecomp-mcp/     MCP stdio 服务器 + `pdfdecomp` CLI
packages/
  web-viewport/      TypeScript + WebGPU 空间视口（Canvas2D 回退、hayro 页面纹理、Portal 拖拽、LineageFS 桥）
  shell-edge-ext/    Edge Manifest V3 扩展（PDF 导航重定向 + viewer）
  shell-desktop/     Tauri v2 桌面壳
  html-bundler/      单文件 HTML 打包器（内联 PDF + WASM + 状态）
tests/
  verify.sh              一键运行单元测试 + 回归 + 性能门禁
  regression.py          31 样本回归 + 性能门禁
  real_pdf_regression.py 10 份真实 PDF 兼容性回归
  fetch_real_pdfs.py     按固定 URL + SHA-256 下载真实 PDF 语料
  test_ocr_accuracy.py   扫描页 OCR 准确率门禁
  test_ocr_degraded.py   退化扫描件 OCR 鲁棒性（低对比度/模糊/JPEG）
  test_ocr_multilingual.py Latin-1 重音字符 OCR 回归
  test_ocr_cjk.py        简体中文 OCR 回归（常用字/中英数字混排/标点/扩展字/多行/退化）
  test_ocr_layer.py      可搜索 OCR 文本层（中英文提取/qpdf/幂等替换/第三方层替换/图像放置几何/渲染像素不变）
  test_ocr_real_scan.py  真实扫描退化变体（倾斜/噪声/低 DPI + 倾斜扫描文本层）
  test_large_document.py 120 页大文档解析/编辑/全文提取延迟与峰值内存门禁
  test_encrypted_pdf.py  加密 PDF：空用户密码加密自动解密、编辑后输出未加密、需密码/直接加密字典明确报错
  test_lineagefs_mock.py 自包含 LineageFS 模拟 daemon 协议集成测试（发现/读取/写回）
  test_tooling.py        工具链测试（字符集生成可复现/CI 重跑脚本/脚本语法）
  bench_ocr_cjk.py       中文多行 OCR 信息性基准
  test_layout_onnx.py    ONNX 输出解码离线回归
  test_bridge.py         本地 WebSocket 桥协议测试
  test_lineagefs_bridge.py LineageFS 桥接测试（只读/隔离写）
  test_multi_edit.py     多轮增量编辑测试
  release_smoke.py       发布产物 smoke
  installer_smoke.py     Windows NSIS 安装/URI/卸载 smoke
  test_build_repro.py    构建脚本帮助与确定性 HTML 校验
  render_compare.py      hayro vs PyMuPDF 渲染对比
  measure_memory.py      峰值内存测量
  e2e-browser.mjs        Edge CDP 端到端测试
  run_browser_e2e.py     本地一键浏览器 E2E 冒烟（editor/single/ONNX/OCR CJK/OCR scan/bridge）
  run_extension_e2e.py   本地一键扩展 E2E 冒烟（headless 加载扩展/重定向/选项页）
  verify_release_assets.py 校验已发布 GitHub Release 资产与 SHA256SUMS 一致
  e2e-onnx.mjs           ONNX 版面 E2E（23 框/overlay/PNG/进度/缓存/来源/失败回退）
  e2e-ocr-cjk.mjs        WASM 中文 OCR E2E（ocr_png 识别 18 字形/完整句与置信度）
  e2e-ocr-scan.mjs       扫描页 OCR/可搜索文本层/搜索高亮逐项跳转/复制导出/点击修补 E2E（中文、批量、低置信度）
  e2e-single.mjs         单文件 HTML E2E（file:// + 状态导出）
  e2e-extension.mjs      Edge 扩展 E2E（重定向/DNR 开关/bridge 配置）
  e2e-bridge.mjs         桥接断线重连 E2E
  fixtures/              31 份高难度 PDF 样本（含 50 页基准）+ manifest.json
  real_pdfs/             10 份真实公开 PDF（本地下载，已 gitignore）
  *_out/                 测试输出（已 gitignore）
scripts/
  bridge_server.py       本地 WebSocket / LineageFS 桥接服务器
  generate_fixtures.py   生成 31 份样本
  build_fallback_font.py 构建紧凑回退字体
  build_ocr_charset.py  从 jieba 词频生成主/扩展汉字 OCR 字符集（2000 + 1500）
  rerun_ci.py           重跑 GitHub Actions 失败/取消的作业
  fetch_doclayout_model.py 下载可选 DocLayout-YOLO 权重
build.mjs                标准构建入口（WASM → Web → 壳资源 → 单文件 HTML）
package.json             构建/测试脚本入口
release/                 本地发布产物（不纳入 git：NSIS、单文件 HTML、SHA256SUMS）
.github/workflows/ci.yml GitHub Actions CI
```

## 快速开始

### 1. 内核与 CLI

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cargo test -p pdfdecomp-core --release --lib
cargo test -p pdfdecomp-gpu --release
cargo build --release -p pdfdecomp-mcp
./target/release/pdfdecomp inspect tests/fixtures/paper_01.pdf --blocks   # Windows 为 pdfdecomp.exe
./target/release/pdfdecomp replace tests/fixtures/paper_01.pdf 59 "龘靐齉爩䶮 活体编辑" --out out.pdf
./target/release/pdfdecomp render-page tests/fixtures/paper_01.pdf 0 --scale 2 --out page.png
"/c/Program Files/qpdf/bin/qpdf.exe" --check out.pdf
```

### 2. Web 视口

```bash
cd packages/web-viewport
npm install
npm run build
npm run preview   # http://127.0.0.1:4173/?src=sample.pdf
```

标准构建（WASM → Web → 扩展/桌面壳资源 → 单文件 HTML）：

```bash
export PATH="$HOME/.cargo/bin:$PATH"
node build.mjs              # 完整构建（WASM + Web + 壳资源 + 单文件 HTML）
node build.mjs --skip-wasm  # 仅重建 Web/壳资源/单文件 HTML
node build.mjs --skip-wasm --installer  # 追加 NSIS 安装包
node build.mjs --installer  # 完整构建并追加 NSIS 安装包
node build.mjs --help       # 查看选项与环境变量
SOURCE_DATE_EPOCH=1700000000 node build.mjs --skip-wasm  # 可复现单文件 HTML 时间戳
```

WASM 手动重建：

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cargo build -p pdfdecomp-wasm --target wasm32-unknown-unknown --profile wasm-release
wasm-bindgen target/wasm32-unknown-unknown/wasm-release/pdfdecomp_wasm.wasm \
  --out-dir packages/web-viewport/src/wasm/pkg --target web --out-name pdfdecomp_wasm
```

交互：拖入/打开 PDF，双击段落进入临时 DOM 编辑沙盒（实时 `preview_reflow`），`Ctrl+Enter` 提交，`Esc` 取消；提交遇到回退字体不支持的字符时，编辑器与 toast 会显示「缺少字形」提示并保留编辑内容；点击或按住拖拽图/表/公式/引用链接抽拉 Portal，`Esc` 关闭；`Ctrl+S` 保存（File System Access 写回原文件，或另存为/下载）；扫描页点击「OCR 扫描页」后自动写入不可见（`3 Tr`）可搜索文本层并显示行框；点击行框修补替换会同步更新文本层。多页扫描件可点击「OCR 全部扫描页」批量识别并写入文本层；行框显示识别置信度，低置信度行以橙色高亮，修补弹窗显示「置信度 XX%」，toast 汇总低置信度行数。工具栏支持 `搜索文本`/`Ctrl+F` 查找（跨页匹配、页面上高亮全部命中并居中当前项，`Enter`/`Shift+Enter` 逐条前后跳转）、`复制文本`（当前页）与 `导出文本`（全文 TXT）。

页面纹理由 hayro 在 WASM 内光栅化为 PNG 后交给 WebGPU；若 hayro 对某页失败会自动回退 Canvas2D。

### 2.1 本地 WebSocket / LineageFS 桥

```bash
# 本地通用桥（open / inspect / replace / save）
python scripts/bridge_server.py --port 4180 --token secret --scenario \
  --pdf tests/fixtures/paper_01.pdf --out tests/e2e_out/bridge_out.pdf --block-id 59

# 浏览器连接
# http://127.0.0.1:4173/?bridge=127.0.0.1:4180&token=secret
```

LineageFS 桥（`lineagefs-bridge/v1`）支持直接打开 `lineagefs://file/<blake3>`，编辑后通过 `apply_patch` 写回新版本：

```
http://127.0.0.1:4173/?bridge=ws://127.0.0.1:60341/bridge&token=<token>&uri=lineagefs://file/<hash>
```

也支持 LineageFS 生成的启动 URI：`pdfdecomp://open?bridge=...&token=...&uri=...`，在控制台可调用 `window.__pdfdecomp.openUri(uri)`；文档内 URI 为 `pdfdecomp://doc/<doc_id>#block=<id>`。

### 2.2 可选 DocLayout-YOLO ONNX

默认使用启发式版面；配置 `?layoutModel=./models/doclayout-yolo.onnx`（可选 `&ortUrl=...`）、扩展选项中的 `layoutModel`，或点击界面「模型」按钮设置模型 URL（`builtin` 使用内置 ModelScope/HuggingFace 源；保存到 localStorage，跨刷新复用；留空清除），未配置时点击「版面」也会提示输入。配置后浏览器流式下载并显示进度、校验内置模型 SHA-256、缓存到 Cache Storage，用 `onnxruntime-web` 运行 DocLayout-YOLO；WASM 负责 letterbox 预处理、YOLO 输出解码、NMS 与页面坐标映射；模型/运行时不可用时状态栏显示回退并自动使用启发式版面。内置 `builtin` 的 ModelScope 与 HuggingFace 源均已实测可下载并推理（23 区域，缓存命中/进度/失败回退由 E2E 覆盖）。详见 `models/README.md`。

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

产物位于 `packages/shell-desktop/src-tauri/target/release/bundle/nsis/PdfDecomp_0.1.7_x64-setup.exe`，已复制到 `packages/shell-desktop/dist/` 与 `release/`。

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
- `render_page`：用 hayro 将指定页渲染为 PNG（返回 base64）
- `decode_layout_output`：解码 DocLayout-YOLO ONNX 输出张量（支持 YOLOv10 端到端 `[1,300,6]` 与 `[1,15,N]`/`[1,N,15]`）

### 7. 发布与许可证

- 许可证：MIT（见 `LICENSE`）；第三方依赖许可见 `THIRD_PARTY_NOTICES.md`。
- 推送 `v*` tag 自动触发 `.github/workflows/release.yml`：在 Windows 标准 Runner 构建 WASM/Web/HTML/NSIS，运行 release smoke 与 installer smoke，并创建 GitHub Release，上传安装包、单文件 HTML 与 `SHA256SUMS.txt`。
- 示例：`git tag v0.1.7 && git push origin v0.1.7`。
- 手工验收清单见 `docs/manual-verification.md`。

## 验证结果

一键验证：`bash tests/verify.sh`

- 本地 v0.1.7 全量验证：退出 0（301.1s）；core 37/37、GPU 7/7、回归 31/31（50 页解析中位数 132.7ms / 编辑 2.7ms）、真实 PDF 10/10、OCR 全通过、真实扫描 5/5、大文档 3/3（120 页解析 126.7ms、编辑 2.5ms、全文提取 472.7ms、峰值 RSS 165.4MB）、加密 PDF 15/15、tooling 通过、LineageFS mock 3/3、release smoke 16/16、可复现构建通过
- `cargo test -p pdfdecomp-core --release --lib`：37 passed（含 ONNX 9 项、表格边界 2 项、回退字体 6 项、OCR 3 项、tokenizer fuzz/嵌套、渲染/管线错误路径）
- `cargo test -p pdfdecomp-gpu --release`：7 passed（含真实 wgpu headless 合成器测试）
- `python tests/regression.py`：31/31 passed（30 份要求样本 + 50 页基准）
  - 每份文本样本：解析 → 同长度替换 → `qpdf --check` → PyMuPDF 打开/文本提取 → 目标块外像素差为 0
  - 每份扫描样本：OCR 识别 → 行级修补重排 → 修补框外像素差为 0 → 增量替换图像 XObject 并通过 `qpdf --check`
  - 性能门禁（第三轮优化后）：50 页解析平均 127.3ms（独立 bench，10 次）/ 135.5ms（`regression.py`）；编辑平均 2.5ms / 3.22ms（门禁 <400ms / <15ms；本机负载竞争时解析可升至 250–355ms，门禁保留足够余量）；优化前为 204.5ms / 11.0ms，外部 rustc 构建竞争时曾升至 257–355ms。第三轮通过去除非必要 glyph/line/page/region 克隆、复用 ttf_parser Face、惰性 fontdue 解析，将 layout 176→59ms、edit 21→3.6ms
- `python tests/real_pdf_regression.py`：10/10 passed（6 篇 arXiv 论文 + IRS 1040/W-4/W-9/Pub 15）
  - 覆盖 2–100 页、双栏/表单/大文件；替换后 `qpdf --check`、PyMuPDF 打开/文本提取、目标块外像素稳定
- 加密 PDF：`tests/test_encrypted_pdf.py` 15 项通过（qpdf 生成的标准空用户密码 AES-256/RC4-128 加密 PDF 自动解密打开并可编辑，输出为未加密 PDF；需用户密码与 MuPDF 直接 `/Encrypt` 字典返回明确加密错误，不再静默打开 0 页）
- 浏览器 E2E（Edge CDP）：`e2e-browser.mjs` 17/17、`e2e-single.mjs` 4/4、`e2e-onnx.mjs` 12/12、`e2e-ocr-cjk.mjs` 4/4、`e2e-ocr-scan.mjs` 22/22（含中文两行修补导出 qpdf、搜索高亮与逐项跳转/复制/导出）、`e2e-bridge.mjs` 4/4、`e2e-extension.mjs` 7/7
  - 打开、双击编辑、实时重排预览、`Ctrl+Enter` 提交、Portal 抽拉/缩放/平移/多 Portal/ARIA/关闭、保存 PDF
  - WebGPU 后端在启用 `--enable-unsafe-webgpu` 的 Edge 中验证通过；无 GPU 时自动回退 Canvas2D
  - 页面纹理使用 hayro WASM 光栅化；Portal 按住拖拽抽拉通过 CDP 验证
  - ONNX 真实模型：23 个检测框、`layoutStatus.used=true`、`#layout-overlay` 绘制（alpha 像素 32,397）、hayro PNG 79,862 B；下载进度事件、最终状态栏、来源标签、二次加载缓存命中、坏模型/404 失败回退均有断言
  - 中文 OCR：浏览器 WASM `ocr_png` 识别中文长句（18 字形，含标点归一化与置信度）；扫描页 `scan_01.pdf` OCR 识别 9 行/343 字形、写入可搜索文本层并点击行框修补替换成功；生成的中文扫描 PDF 识别 3 行（置信度 0.82/0.84/0.92）并完成中文修补；2 页批量 OCR 写入文本层；模糊扫描件触发低置信度橙色框与 toast 提示
  - 单文件 `file://`：WebGPU 打开、状态导出 `pdfdecomp-state/v1` 含 bundle/summary
  - 扩展：`.pdf` 重定向到 `viewer.html?src=…`、选项页 DNR 关闭/开启（0/1 条规则）、`bridgeUrl`/`bridgeUri`/`bridgeToken` 持久化
  - 桥接：open → reconnecting → 自动重连 open → 手动 `reconnectBridge()` open
  - 扫描页 OCR 行框与行级修补在浏览器中验证通过；渲染数据通过 `prepare_render_buffer` 零拷贝线性内存视图读取
  - 缺字提示：输入回退字体不支持的 `😀` 时提交失败但编辑器保留，badge 与 toast 显示「缺少字形」，`Esc` 取消且补丁数不变
- 本地桥接：`scripts/bridge_server.py` 的 open/inspect/replace/save 全通过；断线自动重连 open→reconnecting→open 与手动 `reconnectBridge()` 验证通过；真实 LineageFS 桥只读 auth/resolve/read 通过；`pdfdecomp://open?...` URI 打开验证通过
- ONNX 真实推理：`scripts/fetch_doclayout_model.py` 下载 DocLayout-YOLO 权重（75,324,598 B，SHA-256 `fece9af0…5b21`，不入 git）；浏览器加载后 `detectLayout(0)` 返回 23 个检测框，`layoutStatus.used=true`，`#layout-overlay` 绘制检测框，`apply_layout_detections` 应用区域；内置 `builtin` 源已实测 ModelScope（34.7s）与 HuggingFace（83.2s）均下载校验成功、缓存键指向对应 URL 并返回 23 个检测框；`tests/test_layout_onnx.py` 离线回归通过；无模型/运行时/空检测时回退启发式版面
- Edge 扩展：加载后访问 `.pdf` 成功重定向到 `viewer.html?src=…` 并渲染文档；选项页可关闭/开启重定向并同步 DNR 规则；`bridgeUrl`/`bridgeUri`/`bridgeToken` 持久化并自动连接本地桥
- 单文件 HTML：`file://` 离线打开并渲染成功；「导出状态」生成 `pdfdecomp-state/v1` JSON
- MCP：`initialize` / `tools/list` / `inspect_document_structure` / `fluid_replace_text` / `extract_semantic_links` 验证通过，输出通过 `qpdf --check`
- 浏览器 E2E 复现（Windows/MSYS）：
  - 一键冒烟：`python tests/run_browser_e2e.py`（自动启动临时 HTTP 服务与 headless Edge/Chromium，依次运行 editor/single/ONNX/OCR CJK/OCR scan/bridge 并清理；无浏览器时跳过）
  - 扩展一键冒烟：`python tests/run_extension_e2e.py`（加载未打包扩展、自动解析扩展 ID、运行重定向/viewer/DNR/bridge 配置 7 项检查；无浏览器时跳过）
  - `cd packages/web-viewport && npm run preview -- --port 4173 --strictPort`
  - 启动 Edge：`msedge.exe --headless=new --remote-debugging-port=9225 --user-data-dir=<temp> --enable-unsafe-webgpu --window-size=1440,900 "http://127.0.0.1:4173/?src=/sample.pdf"`
  - `node tests/e2e-browser.mjs 9225 127.0.0.1:4173`、`node tests/e2e-onnx.mjs 9225 127.0.0.1:4173`、`node tests/e2e-single.mjs 9225 release/paper_01.pdfdecomp.html`、`node tests/e2e-bridge.mjs 9225 127.0.0.1:4173 4181`
  - 扩展：优先 `python tests/run_extension_e2e.py`；手动复现时在 `tests/fixtures` 运行 `python -m http.server 4180 --bind 127.0.0.1`，Edge 9224 加 `--disable-extensions-except=packages/shell-edge-ext --load-extension=packages/shell-edge-ext`，运行 `node tests/e2e-extension.mjs 9224 4180 <extensionId>`
- NSIS 安装/卸载：静默安装到 `%LOCALAPPDATA%\PdfDecomp` 成功，创建桌面/开始菜单快捷方式与 `pdfdecomp://` 协议注册，安装版 exe 通过 URI 拉起并响应；静默卸载后文件、快捷方式、协议与卸载注册表项清理干净，测试后已恢复原开发版协议注册。
- 发布产物（v0.1.7 本地）：`release/PdfDecomp_0.1.7_x64-setup.exe` 11,440,924 B、`release/paper_01.pdfdecomp.html` 19,433,439 B、WASM 14,447,763 B（gzip 约 8.09 MB）与 `SHA256SUMS.txt`（不纳入 git，以该文件为准）；`tests/release_smoke.py` 16/16、本地 installer smoke 22/22、浏览器 E2E 18/4/12/4/22/4 全通过；`node build.mjs` 完整构建与 `--installer` 安装包构建通过。

## 自打磨记录

- **第一轮 · 核心与渲染**：逆向解析/IR/重排/增量写回、hayro 光栅化、WebGPU 视口与 Portal、Edge 扩展、Tauri 桌面壳、单文件 HTML、MCP/CLI。
- **第二轮 · 桥接与交互**：本地 WebSocket/LineageFS 桥指数退避重连、深链、Portal 缩放/平移/多 Portal、CLI `layout-detect`/`bridge`、WASM `wasm-release` 体积优化。
- **第三轮 · 性能与工程**：去除非必要 glyph/line/page/region 克隆、移动 `Line`、惰性 `fontdue`、复用 `ttf_parser::Face`；50 页解析 204.5→179–181ms（独立 bench 最低 153ms）、编辑 11.0→3.3ms；项目 crate clippy 0 warning；新增 ONNX/单文件/扩展/桥接 E2E 与 OCR 准确率脚本。
- **第四轮 · OCR 与安装包**：修复倾斜样本 `re`/`ro`/`ri` 合并字形误判与超大 `?` 噪声框，scan_01/04/05 准确率 100%；NSIS 静默安装/卸载、快捷方式/协议注册、安装版 URI 拉起闭环验证；50 页解析 127–181ms、编辑 2.5–3.3ms。
- **第五轮 · 标准仓库**：测试脚本归入 `tests/`、新增根 `build.mjs`/`package.json`、README 立项信息/交付物/验收/自打磨/目录、CI 与路径同步、GitHub 远端配置。
- **第六轮 · 构建与跨平台收尾**：`build.mjs` 自动解析 `cargo`/`wasm-bindgen`/`npm`（含 Windows 系统 npm 与 `CARGO_HOME`），完整构建与 `--installer` 通过；测试跨平台选择 CLI 可执行文件名；CI 两作业通过。
- **第七轮 · Windows CI 与安装包自动验收**：新增 `windows-core` CI 作业与 `windows-installer` 手动作业；新增 `tests/installer_smoke.py`，本地验证静默安装、快捷方式/协议/卸载项、URI 拉起、静默卸载与协议恢复共 22 项检查。
- **第八轮 · 语料与可复现构建**：OCR 门禁扩展到 scan_01–05 全部 100%；`regression.py --skip-perf` 支持 Windows CI；新增 `tests/fetch_real_pdfs.py`（固定 URL + SHA-256）并复跑真实 PDF 10/10；单文件 HTML 支持 `SOURCE_DATE_EPOCH` 可复现时间戳；`build.mjs --help`；新增 `tests/run_browser_e2e.py` 一键浏览器 E2E（single 4/4、ONNX 5/5、bridge 4/4）；clippy 项目 crate 0 warning。
- **第九轮 · 浏览器 E2E CI 与发布同步**：新增 `browser-e2e` 手动作业与 `tests/test_build_repro.py`（接入 `verify.sh`）；用最终源码重建 WASM/Web/HTML/NSIS，确定性 HTML 与 release 一致；`verify.sh` 通过（111.3s；50 页 parse 163.2ms / edit 3.3ms）。
- **第十轮 · macOS CI**：新增 `macos-core` 标准 Runner 作业并验证通过；公开仓库 CI 在 Windows/macOS/Linux 全绿。
- **第十一轮 · 浏览器 E2E 全覆盖**：`run_browser_e2e.py` 接入 `e2e-browser.mjs`（15/15：编辑/Portal/保存），与 single 4/4、ONNX 5/5、bridge 4/4 一起一键运行。
- **第十二轮 · 发布与工程收尾**：新增 MIT `LICENSE`、tag 触发的 `release.yml`（含 binaryen/wasm-opt 固定校验安装）、`SECURITY.md`/`CONTRIBUTING.md`/issue 模板/手动验证清单；新增 `run_extension_e2e.py`（7/7）接入 `browser-e2e`；新增每周 `audit.yml`（cargo audit 0 漏洞/2 unmaintained 警告、npm audit 0 漏洞）；性能门禁改为 3 次中位数；ONNX 模型 URL 界面提示并持久化；Dependabot 忽略 semver-major。
- **第十三轮 · v0.1.1 发布**：ONNX 一键 `builtin` 源、流式下载进度、SHA-256 校验与 Cache Storage 缓存；OCR 支持 Latin-1 与退化扫描鲁棒性；回退字体扩展 Latin Extended-A/希腊/西里尔；发布 v0.1.1 资产并通过 `verify_release_assets.py`。
- **第十四轮 · 中文 OCR 与 CI/细节收尾**：新增常用 2000 汉字 CJK OCR（延迟构建 32×40 模板、投影跨段 DP 合并部件、中文标点归一化）与 `test_ocr_cjk.py`（3/3 100%），scan_01–05 与 Latin-1/退化门禁保持通过；内置 ModelScope/HuggingFace 源均完成浏览器实测；缺字提示进入编辑器 badge/toast；浏览器 E2E 扩展到 editor 17/17、ONNX 9/9（进度/失败回退）；macOS CI 重跑通过并新增 `scripts/rerun_ci.py`；`gh release upload --clobber` 幂等分支实测通过。
- **第二十一轮 · 加密 PDF 与发布收尾**：标准空用户密码加密 PDF（qpdf 生成的 AES-256/RC4-128）自动解密打开并支持增量编辑，保存输出未加密 PDF；新增 `tests/test_encrypted_pdf.py`（15 项）接入 verify 与三平台 CI；需密码或直接 `/Encrypt` 字典的 PDF 返回明确错误；README 已知限制补充加密 PDF、编辑范围、ONNX 模型与字体子集；发布 v0.1.7 包含 v0.1.6 后的缺字形警告竞态修复与跨 OS E2E 稳定性修复。
- **第二十轮 · 大文档门禁、真实扫描变体、字体/依赖审计与环境限制解法**：新增 120 页大文档解析/编辑/全文提取延迟与峰值内存门禁；新增倾斜/噪声/低 DPI 扫描 OCR 变体与倾斜扫描文本层测试；回退字体构建脚本显式包含 OCR 主/扩展字符集并新增覆盖单测；`cargo audit` 对两条无修复版本的上游 unmaintained 告警加入有依据的忽略配置；新增可选 Windows 安装包签名脚本与 Release 流水线步骤、GitHub Windows 无 WebView2 安装测试作业、Windows/macOS 跨系统浏览器 E2E 作业；新增 LineageFS 模拟 daemon 协议测试。
- **第十九轮 · 搜索高亮/逐项跳转与 OCR 文本层图像几何**：核心新增 `extract_page_text_lines`（带 UTF-16 偏移与字形框）、WASM `get_page_text_lines`；网页搜索支持跨页逐条匹配、`Enter`/`Shift+Enter` 前后跳转、页面高亮全部命中并居中当前项、`window.__pdfdecomp.searchState()`；`ImageRegion` 记录图像放置矩阵，`add_ocr_text_layer` 按实际图像矩阵映射文本层（支持偏移/缩放/旋转图像）；`test_ocr_layer.py` 13/13、`e2e-ocr-scan.mjs` 22/22。
- **第十八轮 · 应用内搜索/复制/导出与第三方文本层替换**：核心新增 `extract_page_text`（含不可见 OCR 层）、CLI `extract-text` 与 WASM `get_page_text`；网页新增 `Ctrl+F` 搜索/复制当前页/导出 TXT；`add_ocr_text_layer` 会清理已有第三方 `Tr 3` 不可见文本层；`test_ocr_layer.py` 11/11、`e2e-ocr-scan.mjs` 19/19。
- **第十七轮 · 可搜索 OCR 文本层与批量 OCR**：新增增量写回的不可见（`3 Tr`）OCR 文本层（字体子集 + ToUnicode + 水平 Tz 拟合，重复 OCR/修补自动替换旧层不重复）；新增 CLI `ocr-layer` 与 WASM `add_ocr_text_layer`；网页端 OCR 自动写入/更新文本层并新增「OCR 全部扫描页」批量 OCR；中文扫描页连续修补两行并导出 PDF，`qpdf --check` 与文本提取验证通过；`test_ocr_layer.py` 11/11、`e2e-ocr-scan.mjs` 19/19；CI 增加每日 18:00 UTC 定时触发重作业；36px 中文基准通过低置信度上下文修正（雨→第）达到 36/48/60px 全部精确，core 36/36。
- **第十六轮 · OCR 置信度与中文扫描 PDF E2E**：OCR 字形/行框携带 0–1 置信度，低置信度行（<0.72）橙色高亮、toast 统计、修补弹窗显示置信度；`e2e-ocr-cjk.mjs` 扩展到 4/4；`e2e-ocr-scan.mjs` 扩展到 9/9（新增生成中文扫描 PDF 的 OCR→点击行框→中文修补全流程）；`run_browser_e2e.py` 强制 UTF-8 输出修复 Windows GBK 控制台 emoji 崩溃。
- **第十五轮 · OCR 缓存/扩展与浏览器 E2E**：OCR 增加页级 Latin/CJK 模板缓存与预计算模板范数；CJK 常用字扩展为 2000 主集 + 1500 扩展集（低分二次匹配）；`test_ocr_cjk.py` 扩展到 8 个用例（常用/中英数字/标点/扩展字/多行/低对比度/模糊/JPEG）全部 100%；新增浏览器 `e2e-ocr-cjk.mjs`（3/3）与 `e2e-ocr-scan.mjs`（5/5）；ONNX E2E 扩展到 12/12（来源标签/缓存命中/坏模型回退）；新增 `test_tooling.py` 与 `ci-retry.yml` 自动重试取消作业。

## 已知限制

- 加密 PDF：支持标准 `/Encrypt` 引用且用户密码为空的加密 PDF（RC4-128、AES-128、AES-256，常见于权限限制/禁止复制打印类文档）在打开时自动解密；编辑保存后输出未加密 PDF，不保留原加密与权限设置。需要用户密码的 PDF 以及 MuPDF 风格直接写入 trailer 的 `/Encrypt<<…>>` 字典会返回明确错误，不会静默打开空文档。
- 编辑范围：当前仅支持文本块的内容替换与局部重排；不支持图片/矢量/表格结构编辑、页面合并/拆分/重排/裁剪、表单填写、注释/书签/大纲编辑。跨区域（如表格）重叠由硬裁剪边界保护，空间不足时返回错误。
- 回退字体为紧凑子集（ASCII、Latin-1、Latin Extended-A、希腊/西里尔、标点 + 常用 3500 汉字 + OCR 主/扩展 3517 字 + 样本与生僻字；共 4267 字符，单测覆盖全部 OCR 字符），超出覆盖范围的字符会返回字体错误。
- hayro 光栅化对样本 paper_01 的公式中一个字形显示为缺字框；根因是 fixture 字体子集缺少 μ 字形（glyph 0x0000），不是 hayro 缺陷；页面纹理失败时自动回退 Canvas2D。非嵌入标准字体与 CJK 已通过自定义回退字体解析器渲染。
- DocLayout-YOLO 模型权重未随仓库分发（`models/*.onnx` 已忽略）；未配置 `layoutModel` 时使用启发式版面，配置后需可访问 `onnxruntime-web`（默认 jsDelivr CDN，可用 `ortUrl` 覆盖）。桌面安装包不内置 75 MB 权重，避免安装包膨胀。
- NSIS 安装包已用最新 `packages/shell-desktop/ui` 重建；本机静默安装/卸载/URI 拉起验证通过；CI `windows-no-webview2` 在无预装 WebView2 的 GitHub Windows Runner 上通过安装/启动/卸载 smoke 并验证 bootstrapper 恢复运行时；本机干净 Windows VM/Windows Sandbox 仍作为人工复测项保留。
- OCR 置信度：核心/WASM/CLI 输出每字形 0–1 置信度，前端按行平均；低于 0.72 的行以橙色框高亮并在 toast 提示，修补弹窗显示百分比；置信度为模板相关度启发值，非校准概率。
- 可搜索 OCR 文本层：扫描页 OCR 后以增量更新追加不可见（`3 Tr`）文本流，使用回退字体子集 + ToUnicode CMap，并按行框宽度做 `Tz` 拟合；重复 OCR/修补会替换旧文本层，并清理页面中已有的第三方不可见文本操作符（`Tr 3` 下的 `Tj`/`TJ`/`'`/`"`）避免叠加。文本层定位跟随页面中最大图像 XObject 的实际放置矩阵（支持非整页偏移、缩放与旋转图像），缺失时回退到 MediaBox；页面裁剪框仍按 MediaBox 显示，搜索/复制/提取与渲染像素保持不变（测试覆盖）。
- 扫描页 OCR 为轻量模板匹配（ASCII + Latin-1 重音字符 + 常用 3500 汉字与中文标点，主集 2000 字 + 扩展集 1500 字低分二次匹配；页级 Latin/CJK 模板缓存与预计算范数；行内 Otsu 阈值、逐行字号估计、双线性去斜、投影斜率细化、自适应模板分辨率、投影跨段 DP 合并 CJK 部件、粘连字形拆分、i/I 点隙判别、中文标点上下文归一化）；scan_01–05 字符准确率均为 100%（343 框；阈值 99.5%/99.5%/99.5%/99%/99%），Latin-1 基础句 100%、扩展词 81–86%，退化扫描（低对比度/模糊/JPEG）98.5–99.7%；简体中文 8 个用例（常用字、中英数字混排、带标点长句、扩展字、4 行页、低对比度/模糊/JPEG）均 100%；10 行基准 36/48/60px 全部精确匹配（36px 通过低置信度上下文修正解决已知 第→雨 混淆，其他低分辨率混淆仍可能出现）；模板仅覆盖常用 3500 汉字与中文标点，生僻字/繁体字可能回退或识别为相近字；已修复倾斜样本中 `re`/`ro`/`ri` 合并字形误判为 `m`/`h` 的问题，并过滤超大低置信度噪声框；扫描页修补结果会以增量更新替换图像 XObject 并随 `Ctrl+S` 保存。
- 溢出吸收：Tier 1 间距下限为原间距 65%；Tier 2 字号/行距按 98%/96%/94%/92% 逐级缩放；Tier 3 在编辑器显示琥珀色虚线预警与「向下顺延并提交」按钮。
- 长文本编辑触发 Cassowary 兄弟段落顺移时，仅移动同区域文本块；跨区域（如表格）重叠由硬裁剪边界保护，空间不足时返回错误。
- Tauri 壳已完成 `cargo check`、release 构建与 NSIS 安装包构建；预编译二进制位于 `packages/shell-desktop/dist/pdfdecomp-desktop.exe`，安装包位于 `packages/shell-desktop/dist/PdfDecomp_0.1.7_x64-setup.exe` 与 `release/`。已验证 `HKCU\Software\Classes\pdfdecomp` 注册与 `pdfdecomp://open?...` URI 拉起（进程响应、窗口标题正确）；`save_pdf` 临时目录单测通过。
- 仓库已配置 GitHub 公开远端 `https://github.com/xyykmkefke/pdfdecomp`（`origin`/`main`）与 GitHub Actions CI（`windows-core`、`macos-core`、`core-and-regression`、`wasm-and-web`，以及 `workflow_dispatch`/每日定时触发的 `windows-installer`/`real-pdfs`/`browser-e2e` 可选任务）；另有每周定时 + 手动触发的 `audit.yml`（cargo audit + npm audit）、`ci-retry.yml`（push CI 仅因作业被取消时自动重跑，最多 3 次尝试），以及 `ci.yml` 每日 18:00 UTC 定时运行真实 PDF/浏览器 E2E/Windows 安装包 smoke。未创建 PR。`macos-core` 偶发 Runner 排队取消，重跑后已验证通过（run 52746745025）；可用 `python scripts/rerun_ci.py` 自动重跑失败/取消作业。真实 PDF 语料可用 `python tests/fetch_real_pdfs.py` 下载到忽略目录 `tests/real_pdfs/` 后复跑。CI 额外提供 `windows-no-webview2`（在 GitHub Windows Runner 卸载 WebView2 后跑安装/启动/卸载 smoke 并验证 bootstrapper 恢复）与 `browser-e2e-cross-os`（Windows/macOS 浏览器 E2E），以及可选签名步骤 `scripts/sign_windows.ps1`（配置 `WINDOWS_CERTIFICATE_BASE64`/`WINDOWS_CERTIFICATE_PASSWORD` 或 `WINDOWS_CERTIFICATE_THUMBPRINT` 即启用，未配置时自动跳过并输出 `signed=false`）。
- 新增 CLI 子命令：`ocr-layer`（OCR 扫描页并写入可搜索文本层）、`extract-text`（提取页面文本，含不可见 OCR 层）、`layout-detect`（解码 ONNX 输出 JSON）、`bridge`（探测本地桥端点）；桌面壳注册 `pdfdecomp://` 协议并监听深链；`tests/measure_memory.py` 可测峰值内存。
- 依赖审计：`cargo audit` 0 漏洞；两条无修复版本的上游 unmaintained 告警（`paste` 经 wgpu 22→metal 仅 macOS、`ttf-parser` 直接/fontdue 字体度量）记录在 `.cargo/audit.toml` 与 `SECURITY.md`，升级上游后移除忽略。
- 其他脚本：`tests/test_bridge.py`（6/6）、`tests/test_lineagefs_bridge.py`（只读 auth/resolve/read 796 B；隔离临时 daemon 写回 57,118 B 通过）、`tests/test_lineagefs_mock.py`（模拟 daemon 发现/读取/写回 3/3）、`tests/test_multi_edit.py`（5 轮 qpdf 通过）、`tests/test_ocr_accuracy.py`（scan_01–05 均 100%）、`tests/test_ocr_cjk.py`（8/8 均 100%）、`tests/test_ocr_layer.py`（13/13）、`tests/test_ocr_real_scan.py`（5/5）、`tests/test_large_document.py`（3/3）、`tests/test_tooling.py`（全部通过）、`tests/bench_ocr_cjk.py`（信息性基准）、`tests/installer_smoke.py`（Windows 22/22）、`tests/fetch_real_pdfs.py`（10 份固定 SHA-256 校验）、`tests/e2e-onnx.mjs`（12/12）、`tests/e2e-browser.mjs`（17/17）、`tests/e2e-single.mjs`（4/4）、`tests/e2e-ocr-cjk.mjs`（4/4）、`tests/e2e-ocr-scan.mjs`（22/22）、`tests/e2e-extension.mjs`（7/7）、`tests/e2e-bridge.mjs`（4/4）、`tests/render_compare.py`（hayro vs PyMuPDF MAE 1.46–3.28）、`tests/release_smoke.py`（16/16）。
- 许可证：MIT，见 `LICENSE`；第三方许可证见 `THIRD_PARTY_NOTICES.md`；体积/懒加载实验见 `PdfDecomp-体积与懒加载实验.md`。

## 目录

```text
.
├─ crates/
│  ├─ pdfdecomp-core/    逆向排版内核
│  ├─ pdfdecomp-wasm/    WASM 绑定
│  ├─ pdfdecomp-gpu/     wgpu 合成器
│  └─ pdfdecomp-mcp/     MCP/CLI
├─ packages/
│  ├─ web-viewport/      WebGPU 空间视口
│  ├─ shell-edge-ext/    Edge 扩展
│  ├─ shell-desktop/     Tauri 桌面壳
│  └─ html-bundler/      单文件 HTML 打包器
├─ tests/                回归/E2E/OCR/桥接/smoke + fixtures
├─ scripts/              夹具生成/字体/模型/桥接服务
├─ build.mjs             标准构建入口
├─ package.json          构建/测试脚本
├─ Cargo.toml / Cargo.lock
├─ README.md / CHANGELOG.md / THIRD_PARTY_NOTICES.md
├─ .github/workflows/ci.yml
└─ release/              本地发布产物（不纳入 git）
```
