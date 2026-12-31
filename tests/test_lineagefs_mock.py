#!/usr/bin/env python3
"""Self-contained LineageFS bridge integration test using a mock daemon.

Exercises the same HTTP discovery and WebSocket protocol path as
tests/test_lineagefs_bridge.py without requiring a real LineageFS daemon.
"""
from __future__ import annotations

import asyncio
import base64
import json
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import websockets

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_lineagefs_bridge import discover, run  # noqa: E402

PDF_BYTES = (ROOT / "tests" / "fixtures" / "paper_01.pdf").read_bytes()
URI = "lineagefs://file/mockhash"
TOKEN = "mock-token"


async def main() -> int:
    state: dict[str, str] = {}

    async def ws_handler(ws) -> None:
        async for raw in ws:
            try:
                msg = json.loads(raw)
            except json.JSONDecodeError:
                continue
            msg_type = msg.get("type")
            if msg_type == "auth":
                if msg.get("token") == TOKEN:
                    await ws.send(json.dumps({"type": "auth_ok"}))
                else:
                    await ws.send(json.dumps({"type": "auth_error"}))
            elif msg_type == "resolve_uri":
                if msg.get("uri") == URI:
                    await ws.send(json.dumps({
                        "type": "file_info",
                        "file": {
                            "uri": URI,
                            "hash": "mockhash",
                            "size_bytes": len(PDF_BYTES),
                            "name": "paper_01.pdf",
                        },
                    }))
                else:
                    await ws.send(json.dumps({"type": "error", "message": "not found"}))
            elif msg_type == "read_chunk":
                offset = int(msg.get("offset", 0))
                length = int(msg.get("length", 1 << 20))
                chunk = PDF_BYTES[offset : offset + length]
                await ws.send(json.dumps({
                    "type": "chunk",
                    "data_base64": base64.b64encode(chunk).decode("ascii"),
                    "eof": offset + len(chunk) >= len(PDF_BYTES),
                }))
            elif msg_type == "apply_patch":
                await ws.send(json.dumps({
                    "type": "patch_applied",
                    "new_path": "mock://lineagefs/paper_01_bridge_test.pdf",
                    "bytes": len(base64.b64decode(msg.get("patch_base64", ""))),
                }))

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *_args) -> None:
            return

        def do_GET(self) -> None:
            if self.path == "/api/health":
                payload = {"bridge": {"ws_url": state["ws_url"], "token": TOKEN}}
            elif self.path == "/api/meta":
                payload = {
                    "files": [{
                        "uri": URI,
                        "kind": "pdf",
                        "hash": "mockhash",
                        "size_bytes": len(PDF_BYTES),
                        "name": "paper_01.pdf",
                    }]
                }
            else:
                self.send_response(404)
                self.end_headers()
                return
            body = json.dumps(payload).encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    ws_server = await websockets.serve(ws_handler, "127.0.0.1", 0)
    ws_port = ws_server.sockets[0].getsockname()[1]
    state["ws_url"] = f"ws://127.0.0.1:{ws_port}/bridge"
    httpd = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    thread = threading.Thread(target=httpd.serve_forever, daemon=True)
    thread.start()
    health_url = f"http://127.0.0.1:{httpd.server_address[1]}/api/health"
    try:
        found = discover(health_url)
        checks = {"discover": found == (state["ws_url"], TOKEN, URI)}
        if found:
            ws_url, token, uri = found
            checks["read_only"] = await run(ws_url, token, uri, False) == 0
            checks["write_patch"] = await run(ws_url, token, uri, True) == 0
        ok = all(checks.values())
        print(json.dumps({"ok": ok, "checks": checks}, ensure_ascii=False, indent=2))
        return 0 if ok else 1
    finally:
        httpd.shutdown()
        httpd.server_close()
        ws_server.close()
        await ws_server.wait_closed()


if __name__ == "__main__":
    sys.exit(asyncio.run(main()))
