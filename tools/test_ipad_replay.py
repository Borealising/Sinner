#!/usr/bin/env python3
"""No disc, engine, GPU, SDL, network or recorded saves. All fixtures are synthetic."""
import contextlib
import hashlib
import io
import json
import os
from pathlib import Path
import struct
import tempfile
import unittest
from unittest import mock
import zlib

import ipad_replay as replay

FAKE = r"""#!/usr/bin/env python3
import os
from pathlib import Path
import shutil
import sys
import time

root = Path.cwd()
env = os.environ
assert env["HOME"] == env["FFX_DATA_DIR"] == str(root)
assert env["FFX_PLAY_NOSDL"] == env["SINNER_REPLAY"] == env["FFX_DETERMINISTIC"] == "1"
assert env["SDL_AUDIODRIVER"] == "dummy"
assert "PRIVATE_USER_SETTING" not in env and "FFX_PLAY_PPM_DIR" not in env
for name in ("FFX_SETTINGS", "FFX_MC_DIR", "FFX_STATES", "FFX_SNAPSHOT_LOAD"):
    assert root in Path(env[name]).resolve().parents
assert "mod_detailed=1" in Path(env["FFX_SETTINGS"]).read_text()
source = Path(env["FFX_SNAPSHOT_LOAD"])
second = source.name == "state_2.ffxsnap"
start = 110 if second else 100
if not second:
    assert Path(env["FFX_PAD_SCRIPT"]).read_text() == "103 CROSS 2\n106 LSTICK=0,128+R1 3\n"
    print("PAD-SCRIPT 2 entry(ies) loaded from user-private-path")
    assert Path(env["FFX_MC_DIR"], "test").read_bytes() == b"original"
    Path(env["FFX_MC_DIR"], "test").write_bytes(b"modified")
else:
    assert "FFX_PAD_SCRIPT" not in env and "FFX_SNAPSHOT_SAVE" not in env
if "FFX_SNAPSHOT_SAVE" in env:
    at, dest = env["FFX_SNAPSHOT_SAVE"].split(",", 1)
    assert at == "110" and root in Path(dest).parents
    shutil.copyfile(source, dest)
source.write_bytes(b"modified")
frames = int(env["FFX_PLAY_MAX_VBL"])
print("SNAPSHOT-LOAD resumed pc=0x00000000 vbl=" + str(start))
for v in range(start+1, start+frames+2):
    print(f"SINNER-REPLAY vbl={v} scene=Player place=10 battle=1 prompt={int(v<105)} paused=0")
print("calls=123 syscalls=45 not implemented=0 last=0x0")
print(f"PLAY latest stats vbl={start+frames+1} fps=50.00")
"""


def synthetic(path, checksummed=True):
    size = 32 << 20
    crc = 0
    if checksummed:
        chunk = bytes(1 << 20)
        for _ in range(31):
            crc = zlib.crc32(chunk, crc)
        crc = zlib.crc32(chunk[48:], crc)
    with path.open("wb") as out:
        out.write(struct.pack("<8sIIQIIII4sI", b"FFXSNAP\0", 1, 0x01020304, size, 32 << 20,
                              16 << 10, 4 << 20, 9, b"SNR1" if checksummed else bytes(4), crc))
        out.truncate(size)


def example():
    return {"version": 1, "cases": [{
        "id": "test-bridge", "state": "fixture.ffxsnap", "start": 100, "frames": 20,
        "inputs": [[3, "CROSS", 2], [6, "LSTICK=0,128+R1", 3]], "save_at": 10,
        "checks": [{"at": 2, "battle": True, "prompt": True}, {"at": 6, "prompt": False},
                   {"at": 20, "scene": "Player", "place": 10, "paused": False}],
    }]}


class ReplayTests(unittest.TestCase):
    def setUp(self):
        private = tempfile.TemporaryDirectory()
        self.addCleanup(private.cleanup)
        self.root = Path(private.name).resolve()
        self.fake = self.root / "fake-player"
        self.fake.write_text(FAKE, encoding="ascii")
        self.fake.chmod(0o700)
        self.disc = self.root / "dummy"
        self.disc.write_bytes(b"fixture")
        self.card = self.root / "copy"
        self.card.mkdir()
        (self.card / "test").write_bytes(b"original")
        self.state = self.root / "fixture.ffxsnap"
        self.suite = self.root / "suite.json"
        self.plan = example()

    def invoke(self, ok, timeout=5):
        self.suite.write_text(json.dumps(self.plan), encoding="utf-8")
        stdout = io.StringIO()
        args = ["--suite", str(self.suite), "--player", str(self.fake), "--card", str(self.card),
                "--iso", str(self.disc), "--timeout", str(timeout)]
        with mock.patch.multiple(replay, DISC_SIZE=7, DISC_HASH=hashlib.sha256(b"fixture").hexdigest()), \
                mock.patch.dict(os.environ, {"PRIVATE_USER_SETTING": "secret", "FFX_PLAY_PPM_DIR": "secret"}), \
                contextlib.redirect_stdout(stdout):
            status = replay.main(args)
        text = stdout.getvalue()
        for forbidden in ("user-private-path", "0x00000000", "secret", str(self.root), "fixture.ffxsnap"):
            self.assertNotIn(forbidden, text)
        result = json.loads(text)
        self.assertEqual(status, 0 if ok else 1, text)
        self.assertIs(result["passed"], ok, text)
        return result

    def test_copy_reload_and_redaction(self):
        synthetic(self.state)
        result = self.invoke(True)["results"][0]
        self.assertEqual(result["checks"], 3)
        self.assertTrue(result["reload"])
        self.assertEqual((self.card / "test").read_bytes(), b"original")
        replay.verify_state(self.state)
        self.assertFalse((self.root / "state_2.ffxsnap").exists())

    def test_legacy_and_unexpected_cue(self):
        synthetic(self.state, False)
        self.plan["cases"][0]["checks"][0]["prompt"] = False
        failure = self.invoke(False)["results"][0]
        self.assertIn("prompt at +2", failure["error"])

    def test_no_broken_inputs_or_empty_checks(self):
        for edit in ({"checks": []}, {"checks": [{"at": 99, "prompt": True}]},
                     {"checks": [{"at": 1, "prompt": 1}]}, {"checks": [{"at": 1, "bogus": False}]},
                     {"inputs": [[0, "CROSS", 2]]}, {"inputs": [[1, "CROSS\n4 SELECT", 1]]},
                     {"inputs": [[1, "RSTICK=256,0", 1]]}, {"id": "../name"}, {"state": "../state.ffxsnap"},
                     {"id": "my private path"}, {"start": True}, {"save_at": 20}, {"frames": -1}):
            plan = example()
            plan["cases"][0].update(edit)
            with self.subTest(edit=edit), self.assertRaises(replay.Reject):
                replay.validate_plan(plan)
        with self.assertRaises(replay.Reject):
            replay.validate_plan({"version": 1, "cases": []})

    def test_corruption_and_symlinks(self):
        synthetic(self.state)
        with self.state.open("r+b") as f:
            f.seek(4096)
            f.write(b"bad")
        self.assertEqual(self.invoke(False)["results"][0]["error"], "corrupt snapshot")
        synthetic(self.state, False)
        (self.card / "link").symlink_to(self.disc)
        self.assertIn("regular file", self.invoke(False)["results"][0]["error"])
        self.disc.write_bytes(b"badfile")
        self.assertIn("English PAL", self.invoke(False)["error"])

    def test_trace_rejects_early_exit_missing_samples_and_ignored_inputs(self):
        log = ("SNAPSHOT-LOAD resumed pc=0x1 vbl=100\nPAD-SCRIPT 1 entry(ies) loaded from fixture\n"
               "SINNER-REPLAY vbl=101 scene=Page place=11 battle=0 prompt=1 paused=0\n"
               "SINNER-REPLAY vbl=102 scene=Page place=11 battle=0 prompt=1 paused=0\n"
               "calls=1 syscalls=1 not implemented=0\nPLAY latest stats vbl=102 fps=50\n")
        args = (100, 2, [{"at": 2, "scene": "Page", "prompt": True}], [[1, "CROSS", 1]])
        self.assertEqual(replay.check_run(log, *args), 1)
        for bad in (log.replace("100", "99"), log.replace("102", "101"),
                    log.replace("vbl=101", "vbl=99"), log.replace("SINNER-REPLAY", "OTHER"),
                    log.replace("implemented=0", "implemented=1"), log.replace("1 entry", "0 entry"),
                    log.replace("stats vbl=102", "stats vbl=101"), log + "panicked\n",
                    log + "PAD-SCRIPT line 2 ignored: bad\n", log + "ISO unreadable\n",
                    log + "calls=0 syscalls=0 not implemented=1\n"):
            with self.subTest(bad=bad), self.assertRaises(replay.Reject):
                replay.check_run(bad, *args)

    def test_timeout_crash_and_failed_second_launch(self):
        synthetic(self.state, False)
        for extra, error in (("sys.exit(3)", "status 3"), ("time.sleep(20)", "timeout"),
                             ("if second: sys.exit(4)", "status 4")):
            with self.subTest(extra=extra):
                self.fake.write_text(FAKE + "\n" + extra + "\n", encoding="ascii")
                self.assertIn(error, self.invoke(False, 1 if error == "timeout" else 5)["results"][0]["error"])

    def test_matches_the_on_device_disc_revision(self):
        source = (replay.ROOT / "ios" / "DiscInstaller.m").read_text(encoding="utf-8")
        self.assertIn(str(replay.DISC_SIZE), source)
        self.assertIn(replay.DISC_HASH, source)


if __name__ == "__main__":
    unittest.main()
