# scripts/

构建辅助、夹具生成与本地服务脚本；测试与验收脚本已整理到 `tests/`。

| 脚本 | 作用 |
| --- | --- |
| `bridge_server.py` | 本地 WebSocket / LineageFS 桥接服务器（支持 `--scenario` 脚本化会话） |
| `generate_fixtures.py` | 生成 `tests/fixtures/` 的 31 份样本与 `manifest.json` |
| `build_fallback_font.py` | 构建紧凑回退字体子集 |
| `fetch_doclayout_model.py` | 下载可选 DocLayout-YOLO ONNX 权重到 `models/`（不入 git） |
