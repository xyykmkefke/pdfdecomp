# tests/

PdfDecomp 的测试与验收脚本。

| 脚本 | 作用 |
| --- | --- |
| `verify.sh` | 一键全量验证：单测、GPU、31 样本回归、ONNX、OCR、桥接、多编辑、release smoke |
| `regression.py` | 31 份高难度样本回归 + 50 页性能门禁（`--skip-perf` / `PDFDECOMP_SKIP_PERF=1` 跳过性能门禁） |
| `fetch_real_pdfs.py` | 按固定 URL + SHA-256 下载真实 PDF 语料到忽略目录 `tests/real_pdfs/`（`--check` 只校验） |
| `real_pdf_regression.py` | 真实公开 PDF 回归（需先运行 `fetch_real_pdfs.py`，语料不入 git） |
| `test_ocr_accuracy.py` | 扫描页 OCR 字符准确率门禁（scan_01–05 100%） |
| `test_ocr_degraded.py` | 退化扫描件 OCR 鲁棒性（低对比度/模糊/JPEG 压缩） |
| `test_ocr_multilingual.py` | Latin-1 重音字符 OCR（Café/Straße/façade 等） |
| `test_ocr_cjk.py` | 简体中文 OCR（常用字、中英数字混排、标点、扩展字、4 行页、低对比度/模糊/JPEG；8 个用例） |
| `test_ocr_layer.py` | 可搜索 OCR 文本层（中英文提取、CLI 提取、qpdf 校验、重复 OCR/第三方层替换、偏移/旋转图像几何、渲染像素不变；13 项） |
| `test_ocr_real_scan.py` | 真实扫描退化变体（倾斜 0.8°/1.5°、传感器噪声、0.75 降采样、倾斜扫描文本层；5 项） |
| `test_large_document.py` | 120 页大文档解析/编辑/全文提取延迟与峰值内存门禁（3 项） |
| `test_encrypted_pdf.py` | 加密 PDF：空用户密码 AES-256/RC4-128 自动解密与编辑、输出未加密、需密码/直接加密字典拒绝（15 项） |
| `test_lineagefs_mock.py` | 自包含 LineageFS 模拟 daemon：发现/只读/写回协议测试（3 项） |
| `test_tooling.py` | 工具链检查（OCR 字符集可复现、`rerun_ci.py --help`、`verify.sh`/E2E 脚本语法） |
| `bench_ocr_cjk.py` | 10 行中文 OCR 信息性基准（36/48/60px 耗时与精确匹配） |
| `test_layout_onnx.py` | DocLayout-YOLO 输出解码离线回归 |
| `test_bridge.py` | 本地 WebSocket 桥协议测试 |
| `test_lineagefs_bridge.py` | LineageFS 只读桥接测试（`--write` 可写隔离数据根） |
| `test_multi_edit.py` | 多轮增量编辑 + `qpdf --check` |
| `release_smoke.py` | 发布产物、WASM 体积、SHA-256 与内联检查 |
| `installer_smoke.py` | Windows NSIS 静默安装、快捷方式/协议/URI 拉起、静默卸载与协议恢复（需干净安装状态） |
| `test_build_repro.py` | `build.mjs --help` 与 `SOURCE_DATE_EPOCH` 确定性单文件 HTML 构建校验 |
| `render_compare.py` | hayro vs PyMuPDF 页面渲染对比 |
| `measure_memory.py` | 解析/编辑峰值内存测量 |
| `run_browser_e2e.py` | 本地一键浏览器 E2E 冒烟：自动启动临时 HTTP 服务 + headless Chromium/Edge，运行 editor/single/ONNX/OCR CJK/OCR scan/bridge 六套脚本并清理 |
| `run_extension_e2e.py` | 本地一键扩展 E2E 冒烟：headless 加载未打包扩展、解析扩展 ID、运行重定向/viewer/DNR/bridge 配置检查并清理 |
| `verify_release_assets.py` | 校验已发布 GitHub Release 的资产下载 SHA-256 与 `SHA256SUMS.txt`/API digest 一致 |
| `e2e-browser.mjs` | Edge CDP 浏览器端到端（编辑、重排、缺字提示、Portal、保存） |
| `e2e-onnx.mjs` | ONNX 版面 E2E（23 框、overlay、PNG、下载进度、来源标签、缓存命中、坏模型/404 回退） |
| `e2e-ocr-cjk.mjs` | 浏览器 WASM 中文 OCR（`ocr_png` 识别中文长句 18 字形并校验置信度） |
| `e2e-ocr-scan.mjs` | 扫描页 OCR 行框、可搜索文本层、搜索高亮/逐项跳转、复制/导出与点击修补（`scan_01.pdf`、中文扫描 PDF 两行修补导出 + qpdf、2 页批量 OCR、模糊低置信度；22/22） |
| `e2e-single.mjs` | 单文件 HTML `file://` 打开与状态导出 |
| `e2e-extension.mjs` | Edge 扩展重定向、DNR 开关、bridge 配置 |
| `e2e-bridge.mjs` | 桥接断线自动/手动重连 |

夹具位于 `tests/fixtures/`；测试输出（`*_out/`、`real_pdfs/`）由 `.gitignore` 忽略。浏览器 E2E 复现步骤见根目录 `README.md`。`installer_smoke.py` 仅 Windows 运行，会静默安装/卸载 NSIS 安装包，需干净的 `%LOCALAPPDATA%\\PdfDecomp` 状态；脚本会备份并恢复既有 `pdfdecomp://` 协议。
