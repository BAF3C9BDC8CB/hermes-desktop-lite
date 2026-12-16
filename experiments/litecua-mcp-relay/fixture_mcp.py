"""No desktop access. Emit one synthetic pixel or wait for cancellation."""
import json
import sys
from pathlib import Path

PIXEL = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="


def main():
    waiting = None
    for line in sys.stdin:
        req = json.loads(line)
        method = req["method"]
        if method == "initialize":
            result = {"serverInfo": {"name": "litecua"}, "protocolVersion": "2025-06-18"}
        elif method == "notifications/initialized":
            continue
        elif method == "tools/list":
            result = json.loads(Path(__file__).with_name("litecua_relay").joinpath("tools.json").read_bytes())
        elif method == "notifications/cancelled":
            if waiting != req["params"]["requestId"]:
                return 2
            return 0
        elif method == "tools/call" and req["params"]["name"] == "capture":
            result = {"isError": False, "content": [
                {"type": "text", "text": '{"ok":true,"source":"fixture"}'},
                {"type": "image", "mimeType": "image/png", "data": PIXEL},
            ]}
        elif method == "tools/call" and req["params"]["name"] == "observe":
            waiting = req["id"]
            continue
        else:
            return 3
        print(json.dumps({"jsonrpc": "2.0", "id": req["id"], "result": result}), flush=True)
    return 4 if waiting else 0


if __name__ == "__main__":
    sys.exit(main())
