#!/usr/bin/env python3
"""Local WebSocket / LineageFS bridge for PdfDecomp.

The browser viewport connects with:
  ?bridge=127.0.0.1:4180&token=secret

Protocol (JSON):
  client -> server: hello {token, summary, blocks, links, uri}
  server -> client: ping {id}
  server -> client: open {id, name, bytes_base64}
  server -> client: inspect {id}
  server -> client: replace {id, block_id, new_text, allow_overflow_shift}
  server -> client: save {id}
  client -> server: pong / open_result / inspect_result / replace_result / save_result

LineageFS mode writes the saved PDF plus a `.lineage.json` sidecar and appends
one JSON line per save to `lineage.jsonl`.
"""
from __future__ import annotations

import argparse
import asyncio
import base64
import hashlib
import json
import sys
import time
from pathlib import Path
from typing import Any

import websockets


class BridgeServer:
    def __init__(self, host: str, port: int, token: str = "", lineage_dir: Path | None = None):
        self.host = host
        self.port = port
        self.token = token
        self.lineage_dir = lineage_dir
        self.ws: Any = None
        self.hello: dict[str, Any] | None = None
        self.pending: dict[int, asyncio.Future[dict[str, Any]]] = {}
        self.next_id = 0
        self.connected = asyncio.Event()
        self.events: list[dict[str, Any]] = []

    async def handler(self, websocket: Any) -> None:
        path = getattr(getattr(websocket, "request", None), "path", "") or getattr(websocket, "path", "")
        query = path.split("?", 1)[1] if "?" in path else ""
        params = dict(part.split("=", 1) for part in query.split("&") if "=" in part)
        url_token = params.get("token", "")
        if self.token and url_token != self.token:
            await websocket.close(code=4401, reason="invalid token")
            return
        self.ws = websocket
        try:
            async for raw in websocket:
                try:
                    msg = json.loads(raw)
                except json.JSONDecodeError:
                    continue
                msg_type = msg.get("type")
                if msg_type == "hello":
                    if self.token and msg.get("token") != self.token:
                        await websocket.close(code=4401, reason="invalid token")
                        return
                    self.hello = msg
                    self.events.append({"event": "hello", "uri": msg.get("uri"), "summary": msg.get("summary")})
                    self.connected.set()
                    continue
                msg_id = msg.get("id")
                if msg_id in self.pending:
                    fut = self.pending.pop(msg_id)
                    if not fut.done():
                        fut.set_result(msg)
                self.events.append({"event": msg_type, "id": msg_id, "ok": msg.get("ok")})
        finally:
            if self.ws is websocket:
                self.ws = None

    async def request(self, msg_type: str, timeout: float = 30.0, **fields: Any) -> dict[str, Any]:
        if self.ws is None:
            raise RuntimeError("no browser client connected")
        self.next_id += 1
        msg_id = self.next_id
        fut: asyncio.Future[dict[str, Any]] = asyncio.get_running_loop().create_future()
        self.pending[msg_id] = fut
        payload = {"type": msg_type, "id": msg_id, **fields}
        await self.ws.send(json.dumps(payload))
        try:
            return await asyncio.wait_for(fut, timeout=timeout)
        finally:
            self.pending.pop(msg_id, None)

    async def open_pdf(self, pdf_path: Path) -> dict[str, Any]:
        data = pdf_path.read_bytes()
        return await self.request(
            "open",
            name=pdf_path.name,
            bytes_base64=base64.b64encode(data).decode("ascii"),
        )

    async def inspect(self) -> dict[str, Any]:
        return await self.request("inspect")

    async def replace(self, block_id: int, new_text: str, allow_overflow_shift: bool = False) -> dict[str, Any]:
        return await self.request(
            "replace",
            block_id=block_id,
            new_text=new_text,
            allow_overflow_shift=allow_overflow_shift,
        )

    async def save(self, out_path: Path) -> dict[str, Any]:
        result = await self.request("save")
        if not result.get("ok"):
            return result
        data = base64.b64decode(result.get("bytes_base64", ""))
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_bytes(data)
        lineage = {
            "saved_at": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
            "name": result.get("name"),
            "path": str(out_path),
            "bytes": len(data),
            "sha256": hashlib.sha256(data).hexdigest(),
            "uri": (self.hello or {}).get("uri"),
            "summary": (self.hello or {}).get("summary"),
            "events": self.events[-20:],
        }
        if self.lineage_dir is not None:
            self.lineage_dir.mkdir(parents=True, exist_ok=True)
            sidecar = out_path.with_suffix(out_path.suffix + ".lineage.json")
            sidecar.write_text(json.dumps(lineage, ensure_ascii=False, indent=2), encoding="utf-8")
            with (self.lineage_dir / "lineage.jsonl").open("a", encoding="utf-8") as fh:
                fh.write(json.dumps(lineage, ensure_ascii=False) + "\n")
        return {"ok": True, "bytes": len(data), "sha256": lineage["sha256"], "lineage": lineage}


async def run_scenario(server: BridgeServer, args: argparse.Namespace) -> int:
    await asyncio.wait_for(server.connected.wait(), timeout=args.connect_timeout)
    report: dict[str, Any] = {"hello": server.hello, "steps": []}
    ok = True

    def step(name: str, passed: bool, detail: Any = None) -> None:
        nonlocal ok
        ok = ok and passed
        report["steps"].append({"name": name, "ok": passed, "detail": detail})

    if args.pdf:
        res = await server.open_pdf(Path(args.pdf))
        step("open", bool(res.get("ok")), {"ok": res.get("ok"), "error": res.get("error")})
    inspect = await server.inspect()
    step("inspect", bool(inspect.get("ok", True)) and bool(inspect.get("uri")), {
        "uri": inspect.get("uri"),
        "blocks": len(inspect.get("blocks") or []),
        "links": len(inspect.get("links") or []),
    })
    if args.block_id is not None:
        res = await server.replace(args.block_id, args.text, args.shift)
        step("replace", bool(res.get("ok")), {
            "ok": res.get("ok"),
            "error": res.get("error"),
            "patch_count": (res.get("summary") or {}).get("patch_count"),
        })
    if args.out:
        res = await server.save(Path(args.out))
        step("save", bool(res.get("ok")), {
            "ok": res.get("ok"),
            "bytes": res.get("bytes"),
            "sha256": res.get("sha256"),
            "error": res.get("error"),
        })
    report["ok"] = ok
    if args.result:
        Path(args.result).write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps(report, ensure_ascii=False, indent=2))
    return 0 if ok else 1


async def main_async(args: argparse.Namespace) -> int:
    lineage_dir = Path(args.lineage_dir) if args.lineage_dir else None
    server = BridgeServer(args.host, args.port, args.token, lineage_dir)
    async with websockets.serve(server.handler, args.host, args.port, max_size=64 * 1024 * 1024):
        print(f"PdfDecomp bridge listening on ws://{args.host}:{args.port}/?token=***", flush=True)
        if args.scenario:
            return await run_scenario(server, args)
        await asyncio.Future()
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="PdfDecomp local WebSocket / LineageFS bridge")
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=4180)
    parser.add_argument("--token", default="")
    parser.add_argument("--lineage-dir", default="")
    parser.add_argument("--scenario", action="store_true", help="run one scripted session and exit")
    parser.add_argument("--connect-timeout", type=float, default=30.0)
    parser.add_argument("--pdf", default="")
    parser.add_argument("--out", default="")
    parser.add_argument("--result", default="")
    parser.add_argument("--block-id", type=int, default=None)
    parser.add_argument("--text", default="活体编辑桥接验证：龘靐齉爩䶮。")
    parser.add_argument("--shift", action="store_true")
    args = parser.parse_args()
    try:
        return asyncio.run(main_async(args))
    except KeyboardInterrupt:
        return 130


if __name__ == "__main__":
    sys.exit(main())
