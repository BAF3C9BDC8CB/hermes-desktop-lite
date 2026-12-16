"""One bridge per profile-bound WS and active conversation. No listener or network credentials."""
import asyncio
import contextlib
import json
import subprocess
from pathlib import Path

from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey

from litecua_relay.wire import (
    MAX_ARG, MAX_LINE, METHOD, PLUGIN, catalog, channel, encode, label, seal, unseal,
)


class NativeMCP:
    def __init__(self, executable: Path):
        self.command = (str(executable.resolve(strict=True)), "mcp")
        self.process = None
        self.seq = 0
        self.pending = None
        self.names = set()

    async def _write(self, method, params, seq=None):
        frame = {"jsonrpc": "2.0", "method": method, "params": params}
        if seq is not None:
            frame["id"] = seq
        raw = encode(frame)
        if len(raw) > MAX_ARG:
            raise ValueError("MCP request too large")
        self.process.stdin.write(raw + b"\n")
        await self.process.stdin.drain()

    async def _request(self, method, params):
        self.seq += 1
        self.pending = self.seq
        await self._write(method, params, self.seq)
        line = await self.process.stdout.readline()
        if not line or len(line) > MAX_LINE:
            raise ValueError("missing or oversized MCP response")
        reply = json.loads(line)
        if reply.get("jsonrpc") != "2.0" or reply.get("id") != self.pending:
            raise ValueError("unexpected MCP response")
        self.pending = None
        return reply["result"]

    async def start(self):
        self.process = await asyncio.create_subprocess_exec(
            *self.command, stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE,
            stderr=asyncio.subprocess.DEVNULL, limit=MAX_LINE,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        )
        hello = await self._request("initialize", {
            "protocolVersion": "2025-06-18", "clientInfo": {"name": PLUGIN, "version": "0.1"},
            "capabilities": {},
        })
        if hello["serverInfo"]["name"] != "litecua" or hello["protocolVersion"] != "2025-06-18":
            raise ValueError("unsupported MCP server")
        await self._write("notifications/initialized", {})
        tools = (await self._request("tools/list", {}))["tools"]
        if tools != catalog():
            raise ValueError("LiteCUA tool definitions differ")
        self.names = {spec["name"] for spec in tools}

    async def call(self, call, authorized):
        if not authorized():
            raise PermissionError("disabled")
        if self.process is None:
            await self.start()
        if call["name"] not in self.names or not authorized():
            raise PermissionError("tool absent or disabled")
        return await self._request("tools/call", call)

    async def close(self):
        p = self.process
        if not p:
            return
        try:
            if self.pending is not None and p.returncode is None:
                with contextlib.suppress(OSError, TimeoutError):
                    await asyncio.wait_for(self._write("notifications/cancelled", {
                        "requestId": self.pending, "reason": "withdrawn",
                    }), 0.5)
            p.stdin.close()  # Native MCP releases its task on EOF.
            try:
                await asyncio.wait_for(p.wait(), 2)
            except TimeoutError:
                if p.returncode is None:
                    p.kill()
                await p.wait()
        finally:
            self.pending = self.process = None
            self.names.clear()


class Bridge:
    """Feed parsed frames on one asyncio loop. send(frame) writes to this same socket."""
    def __init__(self, profile, session, mcp, send, authorized=None):
        if not profile or not session:
            raise ValueError("dedicated profile and session required")
        self.profile, self.session = profile, session
        self.mcp, self.send, self.authorized = mcp, send, authorized
        self.key = X25519PrivateKey.generate()
        self.name = label(self.key)
        self.seen = set()
        self.active = None
        self.closed = False

    def capabilities(self):
        return {"server_requests": True, "client": {"name": self.name, "kind": "desktop"}}

    async def feed(self, profile, frame):
        if self.closed:
            return False
        if profile != self.profile:
            await self.close()
            return False
        method = frame.get("method")
        params = frame.get("params") or {}
        if method == "event" and params.get("type") == "request.cancel":
            event = params.get("payload", {})
            if (params.get("session_id") == self.session and event.get("method") == "plugin.request"
                    and self.active and self.active[0] == event.get("id")):
                await self.close()
                return True
            return False
        if method != "plugin.request" or params.get("plugin") != PLUGIN:
            return False
        rid = frame.get("id")
        if not isinstance(rid, str) or not rid.startswith("srq-"):
            return False
        reply = {"jsonrpc": "2.0", "id": rid}
        body = params.get("payload") or {}
        if (params.get("session_id") != self.session or params.get("name") != METHOD
                or not isinstance(body, dict) or body.get("target") != self.name):
            await self.send({**reply, "error": {"code": 4404, "message": "not this viewer"}})
        elif (self.active or len(self.seen) >= 4096 or not isinstance(body.get("sender"), str)
              or body["sender"] in self.seen):
            await self.send({**reply, "result": {"ok": False, "error": "busy, expired or duplicate"}})
        else:
            self.active = (rid, asyncio.create_task(self._run(body, reply)))
        return True

    async def _run(self, body, reply):
        try:
            sender = body["sender"]
            cipher = channel(self.key, sender, self.session, self.name)
            call = unseal(cipher, b"call", body["box"], MAX_ARG)
            self.seen.add(sender)
            if set(call) != {"name", "arguments"} or not isinstance(call["arguments"], dict):
                raise ValueError("invalid call")

            def authorized():
                return (not self.closed and self.authorized is not None
                        and self.authorized(self.profile, self.session, call["name"]) is True)

            async with asyncio.timeout(20):
                result = await self.mcp.call(call, authorized)
            response = {"ok": True, "value": seal(cipher, b"result", result)}
        except asyncio.CancelledError:
            raise
        except Exception:
            await self.mcp.close()
            response = {"ok": False, "error": "LiteCUA call refused or failed"}
        if not self.closed:
            try:
                await self.send({**reply, "result": response})
            except (ConnectionError, OSError):
                self.closed = True
                await self.mcp.close()
            finally:
                self.active = None

    async def close(self):
        self.closed = True
        if self.active:
            task = self.active[1]
            task.cancel()
            with contextlib.suppress(asyncio.CancelledError):
                await task
            self.active = None
        await self.mcp.close()
