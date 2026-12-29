#!/usr/bin/env python3
"""Offline protocol test for scripts/bridge_server.py (no browser required)."""
from __future__ import annotations

import asyncio
import base64
import json
import sys
import tempfile
from pathlib import Path

import websockets

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / 'scripts'))
from bridge_server import BridgeServer  # noqa: E402


async def fake_client(ws, pdf_bytes: bytes) -> None:
    async for raw in ws:
        msg = json.loads(raw)
        ty = msg.get("type")
        if ty == "open":
            await ws.send(json.dumps({"type": "open_result", "id": msg.get("id"), "ok": True}))
        elif ty == "inspect":
            await ws.send(json.dumps({
                "type": "inspect_result",
                "id": msg.get("id"),
                "ok": True,
                "uri": "pdfdecomp://doc/test",
                "blocks": [{"block_id": 1}],
                "links": [],
            }))
        elif ty == "replace":
            await ws.send(json.dumps({
                "type": "replace_result",
                "id": msg.get("id"),
                "ok": True,
                "outcome": {"record": {"new_text": msg.get("new_text")}},
                "summary": {"patch_count": 1},
            }))
        elif ty == "save":
            await ws.send(json.dumps({
                "type": "save_result",
                "id": msg.get("id"),
                "ok": True,
                "name": "test.pdf",
                "bytes_base64": base64.b64encode(pdf_bytes).decode("ascii"),
            }))


async def run() -> int:
    pdf = b"%PDF-1.4\n% fake bridge test\n%%EOF\n"
    with tempfile.TemporaryDirectory() as tmp:
        tmp_path = Path(tmp)
        server = BridgeServer("127.0.0.1", 0, token="secret", lineage_dir=tmp_path / "lineage")
        async with websockets.serve(server.handler, "127.0.0.1", 0, max_size=8 * 1024 * 1024) as ws_server:
            port = ws_server.sockets[0].getsockname()[1]
            # bad token is rejected
            rejected = False
            try:
                async with websockets.connect(f"ws://127.0.0.1:{port}/?token=wrong") as bad:
                    await bad.recv()
            except Exception:
                rejected = True
            if not rejected:
                print("FAIL bad token was not rejected")
                return 1

            async with websockets.connect(f"ws://127.0.0.1:{port}/?token=secret") as ws:
                client = asyncio.create_task(fake_client(ws, pdf))
                await ws.send(json.dumps({"type": "hello", "token": "secret", "summary": {"doc_id": "test"}}))
                await asyncio.wait_for(server.connected.wait(), timeout=5)
                open_res = await server.open_pdf(Path("tests/fixtures/paper_01.pdf"))
                inspect_res = await server.inspect()
                replace_res = await server.replace(1, "桥接测试", False)
                out_path = tmp_path / "out.pdf"
                save_res = await server.save(out_path)
                client.cancel()
                checks = {
                    "open": open_res.get("ok") is True,
                    "inspect": inspect_res.get("uri") == "pdfdecomp://doc/test",
                    "replace": replace_res.get("ok") is True,
                    "save": save_res.get("ok") is True and out_path.read_bytes() == pdf,
                    "sidecar": (tmp_path / "out.pdf.lineage.json").exists(),
                    "lineage_log": (tmp_path / "lineage" / "lineage.jsonl").exists(),
                }
                print(json.dumps(checks, ensure_ascii=False, indent=2))
                return 0 if all(checks.values()) else 1


if __name__ == "__main__":
    sys.exit(asyncio.run(run()))
