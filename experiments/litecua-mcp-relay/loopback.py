"""Test harness only: load pinned official request routing, substituting the surrounding runtime."""
import asyncio
import contextvars
import json
import subprocess
import sys
import threading
from pathlib import Path
from types import ModuleType, SimpleNamespace

from websockets.frames import Frame, Opcode
from websockets.streams import StreamReader

from client import Bridge
from litecua_relay.wire import PLUGIN, encode

REV = "002cf073f727b58a77ca8cf8959ea88270508f2f"
_authority = contextvars.ContextVar("profile")
interrupted = threading.Event()


def _module(name, **attrs):
    mod = ModuleType(name)
    mod.__dict__.update(attrs)
    sys.modules[name] = mod
    prefix, _, leaf = name.rpartition(".")
    if prefix:
        parent = sys.modules.get(prefix) or _module(prefix)
        setattr(parent, leaf, mod)
    return mod


def _official(checkout, name):
    path = name.replace(".", "/") + ".py"
    # The immutable git object id pins all executable input. Never load the user's working tree.
    code = subprocess.check_output(["git", "-C", str(checkout), "show", f"{REV}:{path}"])
    mod = _module(name)
    exec(compile(code, path, "exec"), mod.__dict__)
    return mod


class Scope:
    def __init__(self, authority):
        self.authority = authority

    def __enter__(self):
        self.token = _authority.set(self.authority)

    def __exit__(self, *_):
        _authority.reset(self.token)


def install(checkout: Path):
    # Run only in the standalone probe process. No real config, session store, gateway or LLM.
    _module("hermes_cli.plugins_ledger", PluginRegistration=object)
    _module("hermes_cli.plugins_loader", _plugin_home_scope=Scope)
    _module("hermes_cli.plugins_dispatch", resolve_plugin_command_result=None)
    _module("approval.clarify_batch", settle_batch=None)
    _module("tui_gateway.server_requests", NOT_SHOWN_CODE=4404)
    _module("persistence.core.errors", AuthorityRefusal=RuntimeError)
    _module("tools.context", is_interrupted=interrupted.is_set)
    _module("gateway.run_api", _ACTIVE_RUNNER=object())
    _module("gateway.session_authorities", active_authority=lambda runner: _authority.get())
    _module("gateway.session_prompt_hooks", request_opened=lambda *_: None, request_settled=lambda *_: None)
    _official(checkout, "hermes_cli.plugin_events")
    Context.request_client = _official(checkout, "hermes_cli.plugin_rpc").request_client
    _official(checkout, "gateway.session_plugin_rpc")
    return _official(checkout, "gateway.session_server_requests")


def ws(frame, masked):
    # Real WebSocket serialization in memory with the two wire directions' mask rules.
    wire = Frame(Opcode.TEXT, encode(frame)).serialize(mask=masked)
    reader = StreamReader()
    reader.feed_data(wire)
    parser = Frame.parse(reader.read_exact, mask=masked, max_size=8 << 20)
    try:
        next(parser)
    except StopIteration as parsed:
        return json.loads(parsed.value.data)
    raise RuntimeError("incomplete frame")


class Context:
    plugin_id = PLUGIN

    def __init__(self, profile, session):
        self.profile, self.session = profile, session
        self.enabled = False
        self.tools = {}
        self.viewers = []
        self.origin = None
        live = SimpleNamespace(event_stream=self)
        self._manager = SimpleNamespace(owner_home=SimpleNamespace(sessions={session: live}))
        self.fanout = SimpleNamespace(transports=lambda: self.viewers)

    def get_config(self, key, default):
        return self.enabled if key == "enabled" else default

    def register_tool(self, *, name, handler, **_):
        self.tools[name] = handler

    def register_rpc(self, name, handler):
        assert name == "status" and handler({})["protocol"] == 1

    def turn_client(self):
        return self.origin

    def fork_origin(self):
        return ""

    def turn_origin(self):
        return None

    def session_viewers(self):
        return [v.identity for v in self.viewers if not v.closed]

    def publish(self, session, payload, *, event_type):
        params = {"type": event_type, "session_id": session, "payload": payload}
        for viewer in self.viewers:
            viewer.write({"jsonrpc": "2.0", "method": "event", "params": params})

    async def call(self, viewer, name, args=None):
        self.origin = viewer.identity if viewer else None
        handler = self.tools["litecua_" + name]
        return await asyncio.to_thread(handler, args or {}, session_id="segment2", conversation_id=self.session)


class Viewer:
    def __init__(self, ctx, mcp, allowed, routing):
        self.ctx = ctx
        self.routing = routing
        self.loop = asyncio.get_running_loop()
        self.closed = False
        self.declined = 0
        self.frames = []
        self.allowed = allowed
        self.bridge = Bridge(ctx.profile, ctx.session, mcp, self.send, self.authorized)
        self.identity = ws({"method": "client.capabilities", "params": self.bridge.capabilities()},
                           masked=True)["params"]["client"]
        ctx.viewers.append(self)

    def authorized(self, profile, session, tool):
        return self.ctx.profile == profile and self.ctx.session == session and tool in self.allowed

    def write(self, frame):
        if self.closed:
            return False
        parsed = ws(frame, masked=False)
        self.frames.append(parsed)
        asyncio.run_coroutine_threadsafe(self.bridge.feed(self.ctx.profile, parsed), self.loop)
        return True

    async def send(self, reply):
        parsed = ws(reply, masked=True)
        if parsed.get("error", {}).get("code") == 4404:
            self.declined += 1
        self.routing.resolve(parsed, transport=self,
                             session_ok=lambda sid, events: events is self.ctx and sid == self.ctx.session)

    async def close(self):
        self.closed = True
        await self.bridge.close()
