"""Disc-free generator checks. All output goes into a temporary directory."""
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import generate


class PortableBuild(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.output = Path(folder.name) / "generated"
        target = patch.object(generate, "GEN", self.output)
        target.start()
        self.addCleanup(target.stop)

    def run_generator(self, *args):
        with patch.object(sys, "argv", ["generate.py", *args]):
            generate.main()

    def test_empty_and_repeatable(self):
        self.run_generator("--stub")
        self.run_generator("--portable")
        stamp = json.loads((self.output / generate.STAMP).read_text())
        self.assertEqual(stamp["kind"], "portable")
        self.assertEqual(stamp["sha256"], generate.digest(self.output))
        for n in range(generate.CRATES):
            self.assertEqual((self.output / f"fns_{n:02d}/src/f{n:02d}.rs").read_bytes(), b"")
        self.assertEqual((self.output / "ffx-dispatch/src/ovl_title.rs").read_bytes(), b"")
        modules = self.output / "modules_aot"
        for n in range(generate.MODULE_CRATES):
            self.assertEqual((modules / f"aot_{n:02d}/src/lib.rs").read_bytes(), b"")
        tables = (modules / "aot/src/tables.rs").read_text().splitlines()
        self.assertEqual(len(tables), 5)
        self.assertTrue(all(line.endswith(" = &[];") for line in tables))
        self.run_generator("--portable")
        self.assertEqual(stamp["sha256"], generate.digest(self.output))

    def test_refuses_to_replace_translated_or_unknown_output(self):
        self.output.mkdir()
        sentinel = self.output / "sentinel"
        sentinel.write_text("preserve me")
        for stamp in (None, "invalid", '{"kind":"game"}', '{"kind":"unknown"}'):
            if stamp is not None:
                (self.output / generate.STAMP).write_text(stamp)
            with self.subTest(stamp=stamp), self.assertRaisesRegex(SystemExit, "--force"):
                self.run_generator("--portable")
            self.assertEqual(sentinel.read_text(), "preserve me")


if __name__ == "__main__":
    unittest.main()
