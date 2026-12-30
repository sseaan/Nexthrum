#!/usr/bin/env python3
"""Structural validation for Nexthrum release assets.

Cryptographic verification of latest.json is done by the Rust helper
(scripts/updater-sign: verify-latest-json), which uses minisign-verify.

Usage:
    verify_release.py appcast --file PATH --version V --build-number N --url-prefix P
    verify_release.py assets --dir DIR --version V --build-number N --url-prefix P
"""

from __future__ import annotations

import argparse
import base64
import plistlib
import struct
import sys
import xml.etree.ElementTree as ET
import zipfile
from pathlib import Path

sys.dont_write_bytecode = True
import check_version  # noqa: E402

EXPECTED_SPARKLE_VERSION = "2.10.0"
CPU_TYPE_ARM64 = 0x0100000C
LC_LOAD_DYLIB = 0xC
LC_LOAD_WEAK_DYLIB = 0x80000018
LC_REEXPORT_DYLIB = 0x8000001F
LC_LAZY_LOAD_DYLIB = 0x20
LC_RPATH = 0x8000001C
DYLIB_COMMANDS = {LC_LOAD_DYLIB, LC_LOAD_WEAK_DYLIB, LC_REEXPORT_DYLIB, LC_LAZY_LOAD_DYLIB}


def fail(message: str) -> None:
    print(f"error: {message}", file=sys.stderr)
    raise SystemExit(1)


def local_name(tag: str) -> str:
    return tag.rsplit("}", 1)[-1]


def attr_local(element: ET.Element, name: str) -> str | None:
    for key, value in element.attrib.items():
        if local_name(key) == name:
            return value
    return None


def validate_appcast(path: Path, version: str, build_number: str, url_prefix: str) -> None:
    if not path.is_file():
        fail(f"missing appcast: {path}")
    root = ET.parse(path).getroot()
    items = [el for el in root.iter() if local_name(el.tag) == "item"]
    if len(items) != 1:
        fail(f"appcast must contain exactly one item, found {len(items)}")
    item = items[0]
    values = {}
    for child in item:
        values[local_name(child.tag)] = (child.text or "").strip()
    if values.get("version") != build_number:
        fail(f"appcast sparkle:version={values.get('version')!r}, expected {build_number!r}")
    if values.get("shortVersionString") != version:
        fail(f"appcast shortVersionString={values.get('shortVersionString')!r}, expected {version!r}")
    minimum = values.get("minimumSystemVersion")
    if minimum != check_version.REQUIRED_MIN_SYSTEM:
        fail(f"appcast minimumSystemVersion={minimum!r}, expected {check_version.REQUIRED_MIN_SYSTEM!r}")
    enclosure = next((child for child in item if local_name(child.tag) == "enclosure"), None)
    if enclosure is None:
        fail("appcast item has no enclosure")
    url = enclosure.attrib.get("url", "")
    if not url.startswith(url_prefix) or not url.endswith(f"Nexthrum-{version}.zip"):
        fail(f"appcast enclosure url does not match expected zip under prefix: {url!r}")
    signature = attr_local(enclosure, "edSignature")
    if not signature:
        fail("appcast enclosure is missing edSignature")
    try:
        signature_bytes = base64.b64decode(signature, validate=True)
    except Exception:
        fail("appcast edSignature is not valid base64")
    if len(signature_bytes) != 64:
        fail(f"appcast edSignature has wrong length: {len(signature_bytes)}")
    print(f"appcast ok: version={version} build={build_number} url={url}")



def _parse_thin_macho(blob: bytes) -> tuple[str, list[str], list[str]]:
    magic = blob[:4]
    if magic == b"\xcf\xfa\xed\xfe":
        endian, header_size = "<", 32
    elif magic == b"\xce\xfa\xed\xfe":
        endian, header_size = "<", 28
    else:
        raise ValueError("not a little-endian Mach-O")
    cputype, _, _, ncmds, _ = struct.unpack_from(endian + "IIIII", blob, 4)
    arch = {CPU_TYPE_ARM64: "arm64", 0x01000007: "x86_64", 7: "i386"}.get(cputype, hex(cputype))
    dylibs: list[str] = []
    rpaths: list[str] = []
    offset = header_size
    for _ in range(ncmds):
        if offset + 8 > len(blob):
            break
        command, command_size = struct.unpack_from(endian + "II", blob, offset)
        if command_size < 8 or offset + command_size > len(blob):
            break
        if command in DYLIB_COMMANDS or command == LC_RPATH:
            string_offset = struct.unpack_from(endian + "I", blob, offset + 8)[0]
            start = offset + string_offset
            if start < offset + command_size:
                raw = blob[start : offset + command_size].split(b"\0", 1)[0]
                value = raw.decode("utf-8", "replace")
                (rpaths if command == LC_RPATH else dylibs).append(value)
        offset += command_size
    return arch, dylibs, rpaths


def inspect_macho(data: bytes) -> tuple[list[str], list[str], list[str]]:
    archs: list[str] = []
    dylibs: list[str] = []
    rpaths: list[str] = []
    magic = data[:4]
    slices = []
    if magic in (b"\xcf\xfa\xed\xfe", b"\xce\xfa\xed\xfe"):
        slices = [data]
    elif magic == b"\xca\xfe\xba\xbe" and len(data) >= 8:
        count = struct.unpack_from(">I", data, 4)[0]
        for index in range(count):
            entry = 8 + index * 20
            if entry + 20 > len(data):
                break
            cputype, _, offset, size, _ = struct.unpack_from(">IIIII", data, entry)
            if cputype == CPU_TYPE_ARM64 and offset + size <= len(data):
                slices.append(data[offset : offset + size])
    elif magic == b"\xca\xfe\xba\xbf" and len(data) >= 8:
        count = struct.unpack_from(">I", data, 4)[0]
        for index in range(count):
            entry = 8 + index * 32
            if entry + 32 > len(data):
                break
            cputype, _, offset, size = struct.unpack_from(">IIQQ", data, entry)
            if cputype == CPU_TYPE_ARM64 and offset + size <= len(data):
                slices.append(data[offset : offset + size])
    if not slices:
        fail("binary is not a Mach-O file containing an arm64 slice")
    for slice_data in slices:
        arch, slice_dylibs, slice_rpaths = _parse_thin_macho(slice_data)
        archs.append(arch)
        dylibs.extend(slice_dylibs)
        rpaths.extend(slice_rpaths)
    return archs, dylibs, rpaths


def validate_mac_binary(data: bytes, label: str) -> None:
    archs, dylibs, rpaths = inspect_macho(data)
    if "arm64" not in archs:
        fail(f"{label} has no arm64 slice (archs: {archs})")
    for name in dylibs:
        if "Sparkle.framework" in name:
            fail(f"{label} links Sparkle at build time ({name}); expected runtime dlopen")
        if name.startswith("/") and not name.startswith(("/usr/lib/", "/System/Library/")):
            fail(f"{label} links private absolute path: {name}")
    for path in rpaths:
        if path.startswith("/") and not path.startswith(("/usr/lib/", "/System/Library/")):
            fail(f"{label} embeds private absolute rpath: {path}")


def validate_mac_zip(path: Path, version: str, build_number: str) -> None:
    prefix = "Nexthrum.app/"
    required = {
        f"{prefix}Contents/MacOS/Nexthrum",
        f"{prefix}Contents/Frameworks/Sparkle.framework/Versions/B/Sparkle",
        f"{prefix}Contents/Frameworks/Sparkle.framework/Versions/B/Resources/Info.plist",
        f"{prefix}Contents/Resources/AppIcon.icns",
        f"{prefix}Contents/Info.plist",
    }
    with zipfile.ZipFile(path) as archive:
        names = set(archive.namelist())
        missing = sorted(required - names)
        if missing:
            fail(f"macOS zip is missing entries: {missing}")
        if any("libnexthrum_ffi" in name for name in names):
            fail("macOS zip still contains UniFFI dylib artifacts")
        info = plistlib.loads(archive.read(f"{prefix}Contents/Info.plist"))
        framework_info = plistlib.loads(
            archive.read(
                f"{prefix}Contents/Frameworks/Sparkle.framework/Versions/B/Resources/Info.plist"
            )
        )
        app_binary = archive.read(f"{prefix}Contents/MacOS/Nexthrum")
        framework_binary = archive.read(
            f"{prefix}Contents/Frameworks/Sparkle.framework/Versions/B/Sparkle"
        )
    check_version.validate_plist(
        info,
        version,
        path=Path("Nexthrum.app/Contents/Info.plist"),
        min_sdk_major=check_version.MIN_SDK_MAJOR_DEFAULT,
    )
    if info.get("CFBundleVersion") != build_number:
        fail(f"macOS zip CFBundleVersion={info.get('CFBundleVersion')!r}, expected {build_number!r}")
    if framework_info.get("CFBundleIdentifier") != "org.sparkle-project.Sparkle":
        fail(f"unexpected Sparkle bundle id: {framework_info.get('CFBundleIdentifier')!r}")
    if framework_info.get("CFBundleShortVersionString") != EXPECTED_SPARKLE_VERSION:
        fail(
            "unexpected Sparkle version "
            f"{framework_info.get('CFBundleShortVersionString')!r}; expected {EXPECTED_SPARKLE_VERSION!r}"
        )
    validate_mac_binary(app_binary, "Contents/MacOS/Nexthrum")
    validate_mac_binary(
        framework_binary,
        "Contents/Frameworks/Sparkle.framework/Versions/B/Sparkle",
    )


def validate_assets(directory: Path, version: str, build_number: str, url_prefix: str) -> None:
    if not directory.is_dir():
        fail(f"missing asset directory: {directory}")
    expected = {
        f"Nexthrum_{version}_x64-setup.exe",
        f"Nexthrum_{version}_x64-portable.zip",
        f"Nexthrum-{version}-arm64.dmg",
        f"Nexthrum-{version}.zip",
        "latest.json",
        "appcast.xml",
    }
    present = {path.name for path in directory.iterdir() if path.is_file()}
    missing = sorted(expected - present)
    if missing:
        fail(f"release assets missing: {missing}")
    forbidden = sorted(name for name in present if name.endswith(".sig"))
    if forbidden:
        fail(f"release must not upload standalone .sig assets: {forbidden}")

    setup = directory / f"Nexthrum_{version}_x64-setup.exe"
    with setup.open("rb") as handle:
        if handle.read(2) != b"MZ":
            fail(f"{setup.name} is not a Windows PE executable")
    portable = directory / f"Nexthrum_{version}_x64-portable.zip"
    with zipfile.ZipFile(portable) as archive:
        if "Nexthrum.exe" not in archive.namelist():
            fail(f"{portable.name} does not contain Nexthrum.exe at its root")
    dmg = directory / f"Nexthrum-{version}-arm64.dmg"
    with dmg.open("rb") as handle:
        header = handle.read(512)
        handle.seek(-512, 2)
        trailer = handle.read(512)
    if not header.startswith(b"koly") and not trailer.startswith(b"koly"):
        fail(f"{dmg.name} is not a UDIF/UDZO DMG")
    validate_mac_zip(directory / f"Nexthrum-{version}.zip", version, build_number)
    validate_appcast(directory / "appcast.xml", version, build_number, url_prefix)
    print("release assets structure ok: " + ", ".join(sorted(expected)))


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    appcast = sub.add_parser("appcast")
    appcast.add_argument("--file", required=True)
    appcast.add_argument("--version", required=True)
    appcast.add_argument("--build-number", required=True)
    appcast.add_argument("--url-prefix", required=True)
    assets = sub.add_parser("assets")
    assets.add_argument("--dir", required=True)
    assets.add_argument("--version", required=True)
    assets.add_argument("--build-number", required=True)
    assets.add_argument("--url-prefix", required=True)
    args = parser.parse_args()
    if args.command == "appcast":
        validate_appcast(Path(args.file), args.version, args.build_number, args.url_prefix)
    else:
        validate_assets(Path(args.dir), args.version, args.build_number, args.url_prefix)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
