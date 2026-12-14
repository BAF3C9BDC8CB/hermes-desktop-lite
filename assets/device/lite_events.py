"""Lite events for Python 3. Run under the originating Lite device terminal."""
import json
import os
import subprocess


def control(command, **options):
    """Call the scoped lite-control helper. No fallback to global desktop input."""
    helper = os.environ.get("HERMES_LITE_SCOPED_CONTROL")
    if not helper or not os.environ.get("LITE_CONTROL_SESSION"):
        raise LiteError("work_screen_unavailable")
    raw = json.dumps(dict(command=command, **options), ensure_ascii=False,
                     allow_nan=False).encode("utf-8")
    result = subprocess.run([helper, "request"], input=raw, stdout=subprocess.PIPE,
                            timeout=165, creationflags=subprocess.CREATE_NO_WINDOW)
    return json.loads(result.stdout)

class LiteError(RuntimeError):
    pass


def _call(operation, **fields):
    client = os.environ.get("HERMES_LITE_EVENT_CLIENT")
    if not client or not os.environ.get("HERMES_LITE_EVENT_ENDPOINT"):
        raise LiteError("disconnected")
    raw = json.dumps(dict(op=operation, **fields), ensure_ascii=False,
                     allow_nan=False, separators=(",", ":")).encode("utf-8")
    if len(raw) > 32768:
        raise LiteError("too_large")
    try:
        result = subprocess.run([client, "--lite-event", "request"], input=raw,
                                stdout=subprocess.PIPE, timeout=30,
                                creationflags=subprocess.CREATE_NO_WINDOW)
        reply = json.loads(result.stdout)
    except (ValueError, OSError, subprocess.TimeoutExpired) as exc:
        raise LiteError("unknown") from exc
    if not reply.get("ok"):
        raise LiteError(reply.get("error", "unknown"))
    return reply


def capabilities():
    return _call("capabilities")


def channels():
    return _call("list")["channels"]


def status():
    return _call("status")


def create(name, *, until=None):
    """Optional expiry is an absolute Unix timestamp in seconds."""
    fields = {} if until is None else {"until": int(until)}
    return _call("create", name=name, **fields)["channel"]


def emit(channel, key, data):
    """Success means stored. Retry uncertain delivery with the same key and data."""
    return _call("emit", channel=channel, key=key, data=data)


def read(event_id):
    return _call("read", id=event_id)["data"]


def ack(event_id):
    return _call("ack", id=event_id)


def stop(channel):
    return _call("stop", channel=channel)
