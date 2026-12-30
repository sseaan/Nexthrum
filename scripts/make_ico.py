#!/usr/bin/env python3
"""Assemble a Windows .ico from PNG files (PNG-compressed ICO entries)."""

from __future__ import annotations

import struct
import sys
from pathlib import Path


def png_size(data: bytes) -> tuple[int, int]:
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("not a PNG file")
    width, height = struct.unpack(">II", data[16:24])
    return width, height


def main() -> int:
    if len(sys.argv) < 3:
        print(f"usage: {Path(sys.argv[0]).name} OUT.ico IN.png...", file=sys.stderr)
        return 2
    out = Path(sys.argv[1])
    images = []
    for arg in sys.argv[2:]:
        data = Path(arg).read_bytes()
        width, height = png_size(data)
        if width > 256 or height > 256:
            raise SystemExit(f"error: ICO entry too large ({width}x{height}): {arg}")
        images.append((width, height, data))
    images.sort(key=lambda item: item[0])
    header = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    directory = bytearray()
    payload = bytearray()
    for width, height, data in images:
        directory += struct.pack(
            "<BBBBHHII",
            0 if width >= 256 else width,
            0 if height >= 256 else height,
            0,
            0,
            1,
            32,
            len(data),
            offset,
        )
        offset += len(data)
        payload += data
    out.write_bytes(header + directory + payload)
    print(f"wrote {out} ({len(images)} entries)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
