"""Refresh the Windows x64 runtime embedded in the Lite executable."""
import argparse
import re
import subprocess
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--git-root", required=True, type=Path)
    args = parser.parse_args()
    git = args.git_root
    files = {}
    files["shell/LICENSE.txt"] = git / "LICENSE.txt"
    files["shell/ReleaseNotes.html"] = git / "ReleaseNotes.html"
    files["shell/etc/fstab"] = git / "etc/fstab"
    for file in (git / "usr/share/licenses").rglob("*"):
        if file.is_file():
            files["shell/" + file.relative_to(git).as_posix()] = file

    # Only ship the shell, the utilities used by device scripts, and their
    # MSYS DLLs. Include transitive DLL imports from the same Git distribution.
    programs = ("bash sh env awk cat base64 basename chmod cp cut cygpath date dd dirname "
                "find grep head ls mkdir mktemp mv nohup od pwd readlink realpath rm sed seq sleep "
                "sort stat tail tee timeout touch tr uname wc which xargs").split()
    directory = git / "usr/bin"
    pending = [directory / (name + ".exe") for name in programs]
    while pending:
        file = pending.pop()
        name = "shell/usr/bin/" + file.name
        if name in files:
            continue
        files[name] = file
        for dll in set(re.findall(rb"(?i)\bmsys-[a-z0-9_.+-]+\.dll\x00", file.read_bytes())):
            dependency = directory / dll[:-1].decode("ascii").lower()
            if dependency.is_file():
                pending.append(dependency)

    version = subprocess.check_output([git / "cmd/git.exe", "--version"], text=True).strip()
    target = Path(__file__).resolve().parents[1] / "assets/device/windows-x64.zip"
    staged = target.with_suffix(".zip.tmp")
    try:
        with ZipFile(staged, "w") as archive:
            for name, file in sorted(files.items()):
                archive.writestr(ZipInfo(name), file.read_bytes(), ZIP_DEFLATED, compresslevel=9)
            archive.writestr(ZipInfo("shell/SOURCES.txt"), version + "\nhttps://gitforwindows.org/please-show-me-the-code.html\n")
        staged.replace(target)
    finally:
        staged.unlink(missing_ok=True)


if __name__ == "__main__":
    main()
