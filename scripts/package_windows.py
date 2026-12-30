#!/usr/bin/env python3
"""Package the Windows release binary into portable zip + NSIS installer.

Builds no code itself: run `cargo build --release -p nexthrum` first (or pass
--binary). The installer script lives in apps/desktop/packaging/windows/nexthrum.nsi
and installs per-user into %LOCALAPPDATA%\\Nexthrum.

Usage:
    package_windows.py [--binary PATH] [--out-dir DIR] [--suffix test.<sha>]
                       [--skip-installer] [--skip-portable]
"""

from __future__ import annotations

import argparse
import os
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

sys.dont_write_bytecode = True
import check_version  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent


def resolve(path_arg: str) -> Path:
    path = Path(path_arg)
    return path if path.is_absolute() else ROOT / path


def find_binary(explicit: str | None) -> Path:
    candidates = []
    if explicit:
        candidates.append(resolve(explicit))
    candidates += [
        ROOT / "target" / "release" / "nexthrum.exe",
        ROOT / "target" / "x86_64-pc-windows-msvc" / "release" / "nexthrum.exe",
        ROOT / "target" / "x86_64-pc-windows-gnu" / "release" / "nexthrum.exe",
    ]
    for candidate in candidates:
        if candidate.is_file():
            return candidate
    raise SystemExit(
        "error: nexthrum.exe not found; run `cargo build --release -p nexthrum` or pass --binary"
    )


def find_makensis(explicit: str | None) -> Path:
    candidates = []
    if explicit:
        candidates.append(Path(explicit))
    if os.environ.get("MAKENSIS"):
        candidates.append(Path(os.environ["MAKENSIS"]))
    which = shutil.which("makensis")
    if which:
        candidates.append(Path(which))
    for base in [os.environ.get("ProgramFiles(x86)"), os.environ.get("ProgramFiles")]:
        if base:
            candidates.append(Path(base) / "NSIS" / "makensis.exe")
    for candidate in candidates:
        if candidate.is_file():
            return candidate
    raise SystemExit("error: makensis not found; install NSIS or set MAKENSIS")


def make_portable(binary: Path, out_path: Path) -> None:
    with tempfile.TemporaryDirectory() as tmp:
        staged = Path(tmp) / "Nexthrum.exe"
        shutil.copy2(binary, staged)
        with zipfile.ZipFile(out_path, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
            archive.write(staged, arcname="Nexthrum.exe")
    print(f"portable zip: {out_path}")


def make_installer(binary: Path, out_path: Path, version: str, makensis: Path) -> None:
    nsi = ROOT / "apps" / "desktop" / "packaging" / "windows" / "nexthrum.nsi"
    icon = ROOT / "apps" / "desktop" / "assets" / "icon.ico"
    for required in (nsi, icon, binary):
        if not required.is_file():
            raise SystemExit(f"error: required file missing: {required}")
    numbers = [int(part) for part in re.findall(r"\d+", version)]
    while len(numbers) < 3:
        numbers.append(0)
    version4 = f"{numbers[0]}.{numbers[1]}.{numbers[2]}.0"
    define = "/D" if os.name == "nt" else "-D"
    command = [
        str(makensis),
        f"{define}APP_VERSION={version}",
        f"{define}APP_VERSION4={version4}",
        f"{define}SOURCE_EXE={binary.resolve()}",
        f"{define}OUTFILE={out_path.resolve()}",
        f"{define}ICON_PATH={icon.resolve()}",
        str(nsi.resolve()),
    ]
    print("running:", " ".join(command))
    result = subprocess.run(command, cwd=ROOT)
    if result.returncode != 0:
        raise SystemExit(f"error: makensis failed with exit code {result.returncode}")
    if not out_path.is_file() or out_path.stat().st_size == 0:
        raise SystemExit(f"error: NSIS installer was not created: {out_path}")
    with out_path.open("rb") as handle:
        if handle.read(2) != b"MZ":
            raise SystemExit(f"error: installer is not a PE executable: {out_path}")
    print(f"installer: {out_path} ({out_path.stat().st_size} bytes)")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--binary", help="path to nexthrum.exe (default: target/release/nexthrum.exe)")
    parser.add_argument("--out-dir", default="dist", help="output directory (default: dist)")
    parser.add_argument("--suffix", default="", help="optional suffix between x64 and kind, e.g. test.<sha>")
    parser.add_argument("--skip-installer", action="store_true")
    parser.add_argument("--skip-portable", action="store_true")
    parser.add_argument("--makensis", help="explicit makensis path")
    args = parser.parse_args()

    version = check_version.desktop_version(ROOT)
    suffix = args.suffix.strip()
    if suffix and not re.fullmatch(r"[A-Za-z0-9._-]+", suffix):
        raise SystemExit(f"error: invalid --suffix: {suffix!r}")
    middle = f"x64-{suffix}" if suffix else "x64"
    out_dir = resolve(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    binary = find_binary(args.binary)

    portable = out_dir / f"Nexthrum_{version}_{middle}-portable.zip"
    setup = out_dir / f"Nexthrum_{version}_{middle}-setup.exe"
    if not args.skip_portable:
        make_portable(binary, portable)
    if not args.skip_installer:
        make_installer(binary, setup, version, find_makensis(args.makensis))

    print(f"version {version}: {portable.name}" + ("" if args.skip_installer else f", {setup.name}"))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
