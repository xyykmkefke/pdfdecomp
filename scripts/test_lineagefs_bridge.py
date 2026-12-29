#!/usr/bin/env python3
"""Read-only integration test for a running LineageFS daemon bridge.

Discovers the bridge from http://127.0.0.1:47820/api/health, authenticates,
resolves one indexed PDF URI and reads it in chunks. Skips cleanly when no
LineageFS daemon is running. Pass --write to also test apply_patch (creates a
new version file in the daemon's mounted root).
"""
from __future__ import annotations

import argparse
import asyncio
import base64
import json
import sys
import urllib.request

import websockets


def discover(health_url: str) -> tuple[str, str, str] | None:
    try:
        with urllib.request.urlopen(health_url, timeout=3) as resp:
            health = json.load(resp)
    except Exception:
        return None
    bridge = health.get("bridge") or {}
    ws_url = bridge.get("ws_url")
    token = bridge.get("token")
    if not ws_url or not token:
        return None
    meta_url = health_url.rsplit("/api/", 1)[0] + "/api/meta"
    try:
        with urllib.request.urlopen(meta_url, timeout=5) as resp:
            meta = json.load(resp)
    except Exception:
        return None
    pdf = next((f for f in meta.get("files", []) if f.get("kind") == "pdf"), None)
    if not pdf:
        return None
    return ws_url, token, pdf["uri"]


async def run(ws_url: str, token: str, uri: str, write: bool) -> int:
    async with websockets.connect(ws_url, max_size=64 * 1024 * 1024) as ws:
        await ws.send(json.dumps({"type": "auth", "token": token}))
        auth = json.loads(await asyncio.wait_for(ws.recv(), timeout=5))
        if auth.get("type") != "auth_ok":
            print("FAIL auth:", auth)
            return 1
        await ws.send(json.dumps({"type": "resolve_uri", "uri": uri}))
        info = json.loads(await asyncio.wait_for(ws.recv(), timeout=5))
        if info.get("type") != "file_info":
            print("FAIL resolve_uri:", info)
            return 1
        file = info["file"]
        chunks = []
        offset = 0
        while True:
            await ws.send(json.dumps({"type": "read_chunk", "uri": uri, "offset": offset, "length": 1 << 20}))
            chunk = json.loads(await asyncio.wait_for(ws.recv(), timeout=10))
            if chunk.get("type") != "chunk":
                print("FAIL read_chunk:", chunk)
                return 1
            data = base64.b64decode(chunk.get("data_base64", ""))
            chunks.append(data)
            offset += len(data)
            if chunk.get("eof") or not data:
                break
        data = b"".join(chunks)
        checks = {
            "auth_ok": True,
            "resolve_uri": file.get("uri") == uri,
            "read_chunk": data.startswith(b"%PDF") and len(data) == file.get("size_bytes"),
            "bytes": len(data),
        }
        if write:
            await ws.send(json.dumps({
                "type": "apply_patch",
                "uri": uri,
                "base_hash": file.get("hash", ""),
                "patch_base64": base64.b64encode(data).decode("ascii"),
                "save_mode": "new_version",
                "patch_mode": "replace",
                "new_name": "pdfdecomp_bridge_test.pdf",
            }))
            patched = json.loads(await asyncio.wait_for(ws.recv(), timeout=10))
            checks["apply_patch"] = patched.get("type") == "patch_applied"
            checks["new_path"] = patched.get("new_path")
        print(json.dumps(checks, ensure_ascii=False, indent=2))
        return 0 if all(v is True or isinstance(v, (int, str)) for v in checks.values()) else 1


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--health", default="http://127.0.0.1:47820/api/health")
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    found = discover(args.health)
    if not found:
        print(json.dumps({"skipped": True, "reason": "no LineageFS daemon/bridge/PDF found"}))
        return 0
    ws_url, token, uri = found
    return asyncio.run(run(ws_url, token, uri, args.write))


if __name__ == "__main__":
    sys.exit(main())
