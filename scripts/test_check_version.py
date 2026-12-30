#!/usr/bin/env python3
"""Unit tests for scripts/check_version.py."""

from __future__ import annotations

import io
import sys
import unittest
from pathlib import Path
from unittest import mock

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import check_version  # noqa: E402


class StdoutNewlineTests(unittest.TestCase):
    def test_version_and_build_number_emit_lf_with_windows_textio(self) -> None:
        cases = [
            ("--version", "2.1.0", b"2.1.0\n"),
            ("--build-number", "2004", b"2004\n"),
        ]
        for flag, expected_text, expected_bytes in cases:
            with self.subTest(flag=flag):
                buffer = io.BytesIO()
                # newline="\r\n" simulates Windows TextIO's default CRLF
                # translation so this test is meaningful on every host OS.
                stream = io.TextIOWrapper(buffer, encoding="utf-8", newline="\r\n")
                original_stdout = sys.stdout
                try:
                    with (
                        mock.patch.object(sys, "argv", ["check_version.py", flag]),
                        mock.patch.object(
                            check_version, "desktop_version", return_value=expected_text
                        ),
                        mock.patch.object(
                            check_version,
                            "plist_version",
                            return_value=(expected_text, expected_text),
                        ),
                    ):
                        sys.stdout = stream
                        self.assertEqual(check_version.main(), 0)
                    stream.flush()
                finally:
                    sys.stdout = original_stdout
                self.assertEqual(buffer.getvalue(), expected_bytes)


if __name__ == "__main__":
    unittest.main()
