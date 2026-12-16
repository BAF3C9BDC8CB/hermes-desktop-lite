"""Build the standalone gateway installer and the plugin-only archive."""
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile


ROOT = Path(__file__).resolve().parents[1]
FILES = ("__init__.py", "tools.json", "plugin.yaml", "wire.py")
PLUGIN = ROOT / "experiments" / "litecua-mcp-relay" / "litecua_relay"
MAIN = '''import argparse
import sys
from zipfile import ZipFile
from desktop_mcp import deploy

parser = argparse.ArgumentParser(description="Manage the Hermes Lite desktop MCP plugin on this gateway.")
parser.add_argument("action", choices=("install", "update", "remove"))
parser.add_argument("--profile", required=True, help="Hermes profile name, e.g. default")
parser.add_argument("--cli", help="Path to the Hermes executable")
args = parser.parse_args()
with ZipFile(sys.argv[0]) as archive:
    files = {name.split("/", 1)[1]: archive.read(name).decode("utf-8")
             for name in archive.namelist() if name.startswith("plugin/")}
try:
    state = deploy(dict(files=files, **vars(args)))
except Exception as exc:
    message = str(exc) if isinstance(exc, (RuntimeError, ValueError)) else type(exc).__name__
    parser.error(f"{message}. Check the local Hermes CLI, plugin ownership and profile permissions.")
print(args.profile, state)
if state == "reload_required":
    print("Reload the gateway plugins and start a new chat.")
'''


def main():
    out = ROOT / "target" / "release"
    out.mkdir(parents=True, exist_ok=True)
    with (ZipFile(out / "hermes-lite-mcp.pyz", "w", ZIP_DEFLATED) as app,
          ZipFile(out / "litecua_relay.zip", "w", ZIP_DEFLATED) as plugin):
        app.writestr("__main__.py", MAIN)
        app.writestr("desktop_mcp.py", (ROOT / "scripts/desktop_mcp.py").read_text(encoding="utf-8"))
        for name in FILES:
            data = (PLUGIN / name).read_text(encoding="utf-8")
            app.writestr("plugin/" + name, data)
            plugin.writestr(name, data)


if __name__ == "__main__":
    main()
