"""Manage the bundled desktop relay in one explicitly selected Hermes profile."""
import hashlib
import json
from pathlib import Path
import re
import shutil
import socket
import subprocess
import tempfile


def deploy(request):
    profile = request["profile"] or "default"
    if not re.fullmatch(r"[\w][\w.-]{0,127}", profile):
        raise ValueError("invalid profile")
    cli = [request.get("cli") or "hermes", "-p", profile]

    def call(*args):
        return subprocess.run(cli + list(args), check=True, capture_output=True, timeout=50,
                              stdin=subprocess.DEVNULL, encoding="utf-8", errors="replace").stdout.strip()

    config = Path(call("config", "path").splitlines()[-1])
    if not config.is_absolute() or not config.parent.is_dir() or config.name != "config.yaml":
        raise RuntimeError("profile unavailable")
    if profile != "default" and config.parent.name != profile:
        raise RuntimeError("profile mismatch")
    if request["action"] == "ensure":
        if (config.parent / "plugins" / "litecua_relay").exists():
            return "present"
        request = {**request, "action": "install"}
    base = config.parent / "plugins"
    base.mkdir(mode=0o700, exist_ok=True)
    folder = base / "litecua_relay"
    if folder.is_symlink() or base.is_symlink():
        raise RuntimeError("unexpected plugin link")
    files = request["files"]
    if set(files) != {"plugin.yaml", "tools.json", "__init__.py", "wire.py"}:
        raise ValueError("invalid package")
    marker = ".lite-managed.json"
    expected = {k: hashlib.sha256(v.encode()).hexdigest() for k, v in files.items()}
    old = None
    if folder.exists():
        if not (folder / marker).is_file():
            raise RuntimeError("unmanaged plugin")
        old = json.loads((folder / marker).read_bytes())
        if (set(old) != set(files) or
                any(p.name not in {*files, marker, "__pycache__"} or p.is_symlink() for p in folder.iterdir())
                or any(hashlib.sha256((folder / k).read_bytes()).hexdigest() != old[k] for k in files)):
            raise RuntimeError("modified plugin")
    if request["action"] == "remove":
        if old:
            call("plugins", "disable", folder.name)
            shutil.rmtree(folder)
        return "removed"
    if request["action"] == "update" and not old:
        return "absent"
    if request["action"] not in ("install", "update"):
        raise ValueError("unknown operation")
    if old == expected and request["action"] == "update":
        return "ready"
    with tempfile.TemporaryDirectory(prefix=".lite-deploy-", dir=config.parent) as tmp:
        staged = Path(tmp) / "package"
        previous = Path(tmp) / "previous"
        staged.mkdir()
        for name, content in files.items():
            (staged / name).write_bytes(content.encode())
        (staged / marker).write_text(json.dumps(expected), encoding="utf-8")
        if old:
            folder.rename(previous)
        try:
            staged.rename(folder)
            if request["action"] == "install":
                # Hermes adds the first exported toolset to ALL platforms on first enable.
                # Enable with no exports, then publish the scoped tools on hot reload.
                call("config", "set", "plugins.entries.litecua_relay.settings.enabled", "false")
                call("plugins", "enable", folder.name)
                call("config", "set", "plugins.entries.litecua_relay.settings.enabled", "true")
            if hasattr(socket, "AF_UNIX") and hasattr(Path, "is_socket"):
                locations = [config.parent]
                if config.parent.parent.name == "profiles":
                    locations.append(config.parent.parent.parent)
                for location in locations:
                    endpoint = location / "gateway.sock"
                    if endpoint.is_socket():
                        with socket.socket(socket.AF_UNIX) as channel:
                            channel.settimeout(25)
                            channel.connect(str(endpoint))
                            packet = {"protocol": 1, "verb": "reload-plugins", "params": {"home": str(config.parent)}}
                            channel.sendall(json.dumps(packet).encode() + b"\n")
                            response = json.loads(channel.makefile("rb").readline(1048576))
                            if response.get("result", {}).get("reloaded"):
                                return "installed"
            return "reload_required"
        except Exception:
            if folder.exists() and not staged.exists():
                folder.rename(staged)
            if previous.exists() and not folder.exists():
                previous.rename(folder)
            raise
    return "installed"
