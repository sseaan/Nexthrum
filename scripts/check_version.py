#!/usr/bin/env python3
"""Validate the single version source and macOS Info.plist metadata.

Version truth lives in apps/desktop/Cargo.toml (package = nexthrum) and must
match CFBundleShortVersionString in apps/macos/Info.plist. CFBundleVersion is a
monotonically increasing integer used by Sparkle.

Usage:
    check_version.py                     # validate repo files, print summary
    check_version.py --version           # print Cargo package version
    check_version.py --build-number      # print CFBundleVersion
    check_version.py --verify-bundle-plist PATH [--min-sdk-major 26]
"""

from __future__ import annotations

import argparse
import plistlib
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CARGO_TOML = ROOT / "apps" / "desktop" / "Cargo.toml"
INFO_PLIST = ROOT / "apps" / "macos" / "Info.plist"
REQUIRED_PACKAGE = "nexthrum"
REQUIRED_BINARY = "nexthrum"
REQUIRED_BUNDLE_ID = "com.nexthrum.app"
REQUIRED_EXECUTABLE = "Nexthrum"
REQUIRED_ICON = "AppIcon"
REQUIRED_MIN_SYSTEM = "14.0"
MIN_SDK_MAJOR_DEFAULT = 26


def _fail(message: str) -> None:
    print(f"error: {message}", file=sys.stderr)
    raise SystemExit(1)


def write_stdout_line(value: str) -> None:
    """Write one LF-terminated line without Windows TextIO CRLF translation."""
    reconfigure = getattr(sys.stdout, "reconfigure", None)
    if reconfigure is not None:
        reconfigure(newline="\n")
    sys.stdout.write(f"{value}\n")
    sys.stdout.flush()


def desktop_version(root: Path = ROOT) -> str:
    cargo_path = root / "apps" / "desktop" / "Cargo.toml"
    if not cargo_path.is_file():
        _fail(f"missing {cargo_path.relative_to(root)}")
    text = cargo_path.read_text(encoding="utf-8")
    package_match = re.search(r"(?ms)^\[package\]\s*(.*?)(?=^\[|\Z)", text)
    if not package_match:
        _fail("apps/desktop/Cargo.toml has no [package] section")
    package = package_match.group(1)
    name_match = re.search(r'(?m)^name\s*=\s*"([^"]+)"', package)
    version_match = re.search(r'(?m)^version\s*=\s*"([^"]+)"', package)
    name = name_match.group(1) if name_match else None
    version = version_match.group(1) if version_match else None
    if name != REQUIRED_PACKAGE:
        _fail(
            f'apps/desktop/Cargo.toml package.name is "{name}", expected "{REQUIRED_PACKAGE}"'
        )
    if not isinstance(version, str) or not re.fullmatch(r"\d+\.\d+\.\d+([.-][0-9A-Za-z.-]+)?", version):
        _fail(f"invalid package.version in apps/desktop/Cargo.toml: {version!r}")

    bin_blocks = re.findall(r"(?ms)^\[\[bin\]\]\s*(.*?)(?=^\[|\Z)", text)
    bin_names = [
        match.group(1)
        for block in bin_blocks
        if (match := re.search(r'(?m)^name\s*=\s*"([^"]+)"', block))
    ]
    if bin_names and REQUIRED_BINARY not in bin_names:
        _fail(
            f"apps/desktop/Cargo.toml defines bins {bin_names}, expected one named {REQUIRED_BINARY!r}"
        )

    return version


def read_plist(path: Path) -> dict:
    try:
        with path.open("rb") as handle:
            data = plistlib.load(handle)
    except FileNotFoundError:
        _fail(f"missing plist: {path}")
    except Exception as error:  # plistlib raises several parser exceptions
        _fail(f"cannot parse plist {path}: {error}")
    if not isinstance(data, dict):
        _fail(f"plist root is not a dictionary: {path}")
    return data


def validate_plist(
    data: dict,
    expected_version: str,
    *,
    path: Path,
    min_sdk_major: int | None = None,
) -> dict:
    label = path.name
    short_version = data.get("CFBundleShortVersionString")
    build_number = data.get("CFBundleVersion")
    if short_version != expected_version:
        _fail(
            f"{label}: CFBundleShortVersionString={short_version!r} does not match "
            f"apps/desktop/Cargo.toml version {expected_version!r}"
        )
    if not isinstance(build_number, str) or not build_number.isdigit() or int(build_number) <= 0:
        _fail(f"{label}: CFBundleVersion must be a positive integer string, got {build_number!r}")
    checks = {
        "CFBundleIdentifier": REQUIRED_BUNDLE_ID,
        "CFBundleExecutable": REQUIRED_EXECUTABLE,
        "CFBundleIconFile": REQUIRED_ICON,
        "CFBundlePackageType": "APPL",
        "LSMinimumSystemVersion": REQUIRED_MIN_SYSTEM,
    }
    for key, expected in checks.items():
        actual = data.get(key)
        if actual != expected:
            _fail(f"{label}: {key}={actual!r}, expected {expected!r}")

    if min_sdk_major is not None:
        sdk = data.get("DTSDKName")
        if not isinstance(sdk, str) or not sdk.startswith("macosx"):
            _fail(f"{label}: missing or invalid DTSDKName ({sdk!r}); package via scripts/package-macos.sh")
        match = re.fullmatch(r"macosx(\d+)(?:\.(\d+))?", sdk)
        if not match:
            _fail(f"{label}: unrecognized DTSDKName {sdk!r}")
        major = int(match.group(1))
        if major < min_sdk_major:
            _fail(
                f"{label}: DTSDKName={sdk!r} uses SDK major {major}; build against macOS "
                f"{min_sdk_major}+ SDK (current SDK) — old SDKs change app appearance"
            )
    return data


def plist_version(root: Path = ROOT) -> tuple[str, str]:
    plist_path = root / "apps" / "macos" / "Info.plist"
    data = read_plist(plist_path)
    version = data.get("CFBundleShortVersionString")
    build = data.get("CFBundleVersion")
    if not isinstance(version, str):
        _fail("apps/macos/Info.plist: CFBundleShortVersionString missing")
    if not isinstance(build, str):
        _fail("apps/macos/Info.plist: CFBundleVersion missing")
    return version, build


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", action="store_true", help="print desktop package version")
    parser.add_argument("--build-number", action="store_true", help="print Info.plist CFBundleVersion")
    parser.add_argument("--verify-bundle-plist", metavar="PATH", help="validate a packaged app Info.plist")
    parser.add_argument(
        "--min-sdk-major",
        type=int,
        default=MIN_SDK_MAJOR_DEFAULT,
        help="minimum accepted DTSDKName major (default: 26)",
    )
    args = parser.parse_args()

    version = desktop_version()
    if args.version:
        write_stdout_line(version)
        return 0

    _, build_number = plist_version()
    if args.build_number:
        write_stdout_line(build_number)
        return 0

    if args.verify_bundle_plist:
        path = Path(args.verify_bundle_plist)
        data = read_plist(path)
        validate_plist(data, version, path=path, min_sdk_major=args.min_sdk_major)
        print(
            f"bundle plist ok: version={version} build={data['CFBundleVersion']} "
            f"sdk={data.get('DTSDKName')} id={data['CFBundleIdentifier']}"
        )
        return 0

    data = read_plist(INFO_PLIST)
    validate_plist(data, version, path=INFO_PLIST)
    print(
        f"versions ok: package={REQUIRED_PACKAGE} version={version} "
        f"CFBundleVersion={data['CFBundleVersion']} minimum={REQUIRED_MIN_SYSTEM}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
