# /// script
# requires-python = ">=3.11"
# dependencies = ["cryptography>=44,<51", "websockets==15.0.1"]
# ///
"""Exercise the relay in memory. Only --fixture-window enables window capture and input."""
import argparse
import asyncio
import base64
import copy
import json
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

from client import NativeMCP
from fixture_mcp import PIXEL
from litecua_relay import register
from litecua_relay.wire import catalog
from loopback import Context, Viewer, install, interrupted

ROOT = Path(__file__).resolve().parent


def fixture():
    native = NativeMCP(Path(sys.executable))
    native.command = (sys.executable, "-I", str(ROOT / "fixture_mcp.py"))
    return native


async def check_replay(viewer):
    bridge = viewer.bridge
    seq = bridge.mcp.seq
    frame = copy.deepcopy(viewer.frames[-1])
    replies = []

    async def record(value):
        replies.append(value)

    bridge.send = record
    try:
        frame["id"] = "srq-repeat"
        await bridge.feed(viewer.ctx.profile, frame)
        assert replies[-1]["result"]["ok"] is False and bridge.mcp.seq == seq
        frame["params"]["session_id"] = "another-chat"
        await bridge.feed(viewer.ctx.profile, frame)
        assert replies[-1]["error"]["code"] == 4404 and bridge.mcp.seq == seq
    finally:
        bridge.send = viewer.send


async def check_disconnect(ctx, viewer, routing):
    proc = viewer.bridge.mcp.process
    waiting = asyncio.create_task(ctx.call(viewer, "observe", {"window": 1}))
    async with asyncio.timeout(4):
        while viewer.bridge.mcp.pending is None:
            await asyncio.sleep(0.01)
        # Another viewer attends the same chat before the original connection drops.
        replacement = Viewer(ctx, fixture(), {"observe"}, routing)
        await viewer.close()
        assert proc.returncode == 0
        assert json.loads(await waiting)["error"] == "litecua_unanswered"
        assert replacement.identity != viewer.identity
        assert not any(f["method"] == "plugin.request" for f in replacement.frames)
        assert replacement.bridge.mcp.process is None
        await replacement.close()


async def check_window(args, routing):
    # Restrict this opt-in probe to a fresh, isolated application. No desktop screenshot.
    path = ROOT.parents[4] / "LiteCUA/work-screen/tests/Fixture/bin/Release/net8.0-windows/LiteControlFixture.exe"
    ctx = Context("window-profile", "window-only")
    ctx.enabled = True
    register(ctx)
    viewer = Viewer(ctx, NativeMCP(args.exe), {"start","use_window","act","capture","finish"}, routing)
    with tempfile.TemporaryDirectory() as folder:
        app = subprocess.Popen([str(path), folder, "--primary", "--topmost"], creationflags=subprocess.CREATE_NO_WINDOW)
        try:
            state = Path(folder) / "state.json"
            async with asyncio.timeout(8):
                while not state.is_file():
                    await asyncio.sleep(0.05)
            initial = json.loads(state.read_text(encoding="utf-8-sig"))
            assert app.pid == initial["pid"] and app.poll() is None
            assert json.loads(await ctx.call(viewer,"start",{"mode":"window"}))["ok"]
            window = initial["window"]
            picture = await ctx.call(viewer, "use_window", {"pid":app.pid,"window":window,"placement":"here"})
            def verify_picture(value):
                assert value["_multimodal"]
                metadata = json.loads(value["text_summary"])
                assert metadata["target"]["pid"] == app.pid and metadata["target"]["window"] == window
                data = value["content"][1]["image_url"]["url"].split(",",1)[1]
                png = base64.b64decode(data, validate=True)
                assert png.startswith(b"\x89PNG\r\n\x1a\n")
                assert struct.unpack(">II", png[16:24]) == (metadata["width"],metadata["height"])
                return metadata["revision"]
            revision = verify_picture(picture)
            assert app.poll() is None
            result = json.loads(await ctx.call(viewer, "act", {"action":"click", "window":window,
                              "revision":revision, "x":85, "y":170}))
            assert result["ok"], result.get("code", result.get("error", "click failed"))
            again = await ctx.call(viewer, "capture", {"window":window})
            assert verify_picture(again) != revision
            final = json.loads(state.read_text(encoding="utf-8-sig"))
            assert final["downs"] == final["ups"] == 1
            assert json.loads(await ctx.call(viewer, "finish"))["ok"]
            print("PASS  real fixture capture -> Hermes image block -> one paired background click -> recapture and finish")
        finally:
            await viewer.close()
            (Path(folder) / "close").write_text("done")
            try:
                await asyncio.wait_for(asyncio.to_thread(app.wait), 4)
            except TimeoutError:
                app.terminate()
                await asyncio.to_thread(app.wait)


async def probe(args):
    routing = install(args.hermes)
    ctx = Context("profile-one", "chat")
    register(ctx)
    assert not ctx.tools
    ctx.enabled = True
    register(ctx)
    assert len(ctx.tools) == len(catalog()) + 3 and "litecua_task" in ctx.tools
    other = Context("profile-two", "chat")
    other.enabled = True
    register(other)
    first = Viewer(ctx, fixture(), {"capture", "observe"}, routing)
    native = Viewer(ctx, NativeMCP(args.exe), {"status"}, routing)
    foreign = Viewer(other, fixture(), {"capture", "observe"}, routing)
    try:
        assert json.loads(await ctx.call(None, "status"))["error"] == "no_originating_desktop"
        saved = first.identity
        first.identity = native.identity
        assert json.loads(await ctx.call(native, "status"))["error"] == "missing_or_ambiguous_viewer"
        first.identity = saved
        assert not first.frames and not native.frames
        status = json.loads(await ctx.call(native, "status"))
        assert status.get("ok") is True, status.get("error", "native status failed")
        assert set(native.bridge.mcp.names) == {tool["name"] for tool in catalog()}
        assert first.declined == 1 and first.bridge.mcp.process is None and not foreign.frames
        assert "status" not in json.dumps(first.frames)
        print("PASS  real LiteCUA stdio initialize / tools/list / tools/call status")
        print("PASS  disabled, missing origin, duplicate labels, viewer 4404 and profile isolation")
        picture = await ctx.call(first, "capture", {"window": 1})
        assert picture["_multimodal"] and picture["content"][1]["image_url"]["url"] == "data:image/png;base64," + PIXEL
        assert len(native.frames) == 1
        assert (await other.call(foreign, "capture", {"window": 1})) == picture
        assert len(foreign.frames) == 1
        print("PASS  synthetic 1x1 PNG through MCP / WS / Hermes multimodal envelope")
        await check_replay(first)
        await check_disconnect(other, foreign, routing)
        print("PASS  duplicate packet and wrong session rejected, no failover on disconnect")
        ctx.enabled = False
        assert json.loads(await ctx.call(native, "status"))["error"] == "litecua_unavailable"
        ctx.enabled = True
        native.allowed.clear()
        assert json.loads(await ctx.call(native, "status"))["error"] == "litecua_relay_failed"
        assert native.bridge.mcp.process is None
        print("PASS  disabling the plugin and withdrawing client authorization")
        proc = first.bridge.mcp.process
        waiting = asyncio.create_task(ctx.call(first, "observe", {"window": 1}))
        async with asyncio.timeout(4):
            while first.bridge.mcp.pending is None:
                await asyncio.sleep(0.01)
            interrupted.set()
            result = json.loads(await waiting)
            assert result["error"] == "litecua_unanswered"
            assert await proc.wait() == 0
            assert first.bridge.closed and not native.bridge.closed
        assert any(f["params"].get("type") == "request.cancel" for f in first.frames)
        print("PASS  official request.cancel -> MCP notifications/cancelled and subprocess exit")
    finally:
        interrupted.clear()
        await asyncio.gather(*(v.close() for v in [first, native, foreign]))
    if args.fixture_window:
        await check_window(args, routing)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("probe assertions require normal Python mode")
    parser = argparse.ArgumentParser()
    parser.add_argument("--fixture-window", action="store_true", help="Windows only. Open the test fixture and verify window-only capture/input.")
    parser.add_argument("--hermes", type=Path, default=ROOT.parents[3])
    parser.add_argument("--exe", type=Path, default=ROOT.parents[4] / "LiteCUA/dist/LiteCUA.exe")
    asyncio.run(probe(parser.parse_args()))
